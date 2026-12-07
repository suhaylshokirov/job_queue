# Diagram 5: Startup and restart

The brief: *write every change to a file; when the server is killed and restarted, nothing
is lost.* "Killed" means the process dies instantly (`kill -9`, a crash, a power cut) with
no chance to save on the way out. So every change is saved **as it happens**, and startup
rebuilds the queue from those saved changes.

## The file: `jobs.log`

An append-only file: one line per change, in the order the changes happened. Lines are
only ever added at the end; nothing is edited or deleted.

| Line | Written when | Replaying it does |
|---|---|---|
| `add <id> <payload>` | a job is added | new job with that ID goes to the back of waiting |
| `take <id>` | a worker takes a job | job moves from waiting to taken, `tries += 1` |
| `confirm <id>` | a worker confirms | job is removed from taken (deleted) |
| `retry <id>` | a taken job ran out of time, tries < 3 | job moves from taken to the back of waiting |
| `dead <id>` | a taken job ran out of time on its 3rd try | job moves from taken to dead |

- The payload is everything after the second space, so it may contain spaces but no newline.
- These lines are the file's own format, not the client command text: `storage` and
  `protocol` stay independent (D12), so a change to the command text never breaks old log files.
- Replaying **applies the recorded change** and never re-decides it. The file says `retry 7`,
  so job 7 goes back to waiting, whatever the clock says now.

## Startup

```
              server starts
                    │
                    ▼
     ┌─────────────────────────────┐
     │ open jobs.log               │
     │ (create it if missing)      │
     └──────────────┬──────────────┘
                    │
                    ▼
     ┌─────────────────────────────┐
     │ read the next line          │ ◄────────────────┐
     └──────────────┬──────────────┘                  │
                    │                                 │
                    ▼                                 │
          ends with a newline? ─── yes ───► apply it to the queue
                    │                       (now = startup time)
                    │ no, or end of file
                    ▼
     ┌─────────────────────────────┐
     │ if the last line is         │
     │ half-written, cut it off    │
     └──────────────┬──────────────┘
                    │
                    ▼
     ┌─────────────────────────────┐
     │ next_id = highest ID + 1    │
     └──────────────┬──────────────┘
                    │
                    ▼
     ┌─────────────────────────────┐
     │ listen on the TCP port      │
     │ serve clients (diagram 4)   │
     └─────────────────────────────┘
```

- **Replay happens before listening.** No client can connect to a half-rebuilt queue.
- **A complete line that doesn't make sense** (unknown word, unknown ID) means the file is
  damaged. The server stops with an error instead of guessing.
- **Cutting off a half-written line matters.** If it stayed, the next change would be appended
  straight onto it, gluing two lines into one broken line.
- **Taken jobs get a fresh deadline.** Replaying `take 7` passes the startup time as `now`, so job 7
  stays taken with a full time limit from the restart. Its old deadline was an `Instant`, which
  means nothing after a restart. A worker that's still busy with job 7 gets the chance to confirm it.

## Replaying an example file

The server was killed while writing the last line. Each row is the state after that line is replayed:

| Line in `jobs.log` | waiting | taken | dead | next_id |
|---|---|---|---|---|
| (empty queue) | | | | 1 |
| `add 1 resize cat.png` | 1 | | | 2 |
| `add 2 send-email bob` | 1, 2 | | | 3 |
| `take 1` | 2 | 1 (try 1) | | 3 |
| `confirm 1` | 2 | | | 3 |
| `take 2` | | 2 (try 1) | | 3 |
| `retry 2` | 2 | | | 3 |
| `add 3 build rep` *(no newline: half-written)* | cut off, not replayed | | | 3 |

After startup: job 2 is waiting with 1 try used, and the next job added gets ID 3.
Job 3 is gone, but nothing that was promised is lost: the server was killed before saving
it, so the client never got a reply for it.

## Where a kill can land

Each command goes through the six steps from [diagram 4](04-one-command.md). What a kill
does depends on where it lands:

```
  read ──► parse ──► expire ──► run ──► save ──► reply
                                     ▲        ▲
                                     A        B
```

| Killed at | On disk? | Client got a reply? | After restart |
|---|---|---|---|
| **A**: anywhere before the save | no | no | The change never happened. The client sees a dropped connection and can send the command again |
| during the save | half a line | no | The half line is cut off at startup, so this is the same as A |
| **B**: after the save, before the reply | yes | no | The change is there. If the client sends *add* again, the job exists twice: at-least-once (D2) |
| after the reply | yes | yes | Nothing to worry about |

There is no point where a client got a reply and the change was lost. That's what
"save before reply" (D14) buys.

## Making "saved" really mean saved

Writing to a file usually puts the bytes in the operating system's memory first; it writes
them to the disk a little later. A power cut in between loses them. So after writing a
command's lines, `storage` calls `sync_all()` on the file, which waits until the bytes are
really on the disk, and only then does `main` reply.

One command can produce several lines (an expired job plus the take). Write them all,
then sync once.

## Not handled (on purpose)

- **The file only grows.** Every job ever added stays in it. Shrinking it (rewriting the file
  with only the current state) is an optional extra.
- **A damaged disk** or someone editing the file by hand: the server refuses to start, as above.
