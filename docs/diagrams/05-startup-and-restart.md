# Diagram 5: Startup and restart

The brief: *write every change to a file; when the server is killed and restarted, nothing
is lost.* "Killed" means the process dies instantly (`kill -9`, a crash, a power cut) with
no chance to save on the way out. So every change is saved **as it happens**, and startup
rebuilds the queue from what was saved.

(Until Part 5 this was one append-only `jobs.log`. It was replaced by a folder per state:
D47 to D51.)

## The folders: `logs/queue/`

```
logs/queue/
  waiting/   job_3.log  job_5.log   ← in line, waiting for a worker
  taken/     job_2.log              ← a worker has it; deadline running
  done/      job_1.log              ← confirmed; kept forever, for now
  dead/      job_4.log              ← ran out of tries
```

Each job is **one plain-text file**, `job_<id>.log` (D53), in the folder for its state. One
`key=value` per line (D48):

```
id=2
payload=send email to bob
tries=1
created=1765459200
queued=1765459200
taken=1765459203
confirmed=
```

Times are seconds since 1970 (`SystemTime`, D49); an empty value means "hasn't happened
yet". `queued` is when the job last entered `waiting/`, used to put the line back in
order after a restart.

## What each change does on disk

| Change | Move | Then update inside the file |
|---|---|---|
| `Add(id, payload)` | (new file in `waiting/`) | everything; `created = queued = now` |
| `Take(id)` | `waiting/` → `taken/` | `tries += 1`, `taken = now` |
| `Retry(id)` | `taken/` → `waiting/` | `queued = now` |
| `Dead(id)` | `taken/` → `dead/` | nothing |
| `Confirm(id)` | `taken/` → `done/` | `confirmed = now` |

**Move first, then update; the folder is the truth (D50).**
- A move is one `fs::rename`: all-or-nothing, so a job is always in exactly one folder.
- An update never edits the file in place. It writes the new text to `job_<id>.tmp`, syncs it,
  and renames it over `job_<id>.log`. A job file is never half-written.
- After a rename, the folder is synced too, so a power cut can't undo the rename.

## Startup

```
              server starts
                    │
                    ▼
     ┌─────────────────────────────┐
     │ create the four folders     │
     │ (if they are missing)       │
     └──────────────┬──────────────┘
                    │
                    ▼
     ┌─────────────────────────────┐
     │ read every job_*.log file   │──── broken file, wrong id,
     └──────────────┬──────────────┘     same job in two folders?
                    │                    ──► refuse to start,
                    │                        touch nothing
                    ▼
     ┌─────────────────────────────┐
     │ delete leftover job_*.tmp   │
     └──────────────┬──────────────┘
                    │
                    ▼
     ┌─────────────────────────────┐
     │ waiting: sort by (queued,id)│
     │ taken: fresh deadline       │
     │ next_id = highest id + 1    │
     │ (done/ counts too)          │
     └──────────────┬──────────────┘
                    │
                    ▼
     ┌─────────────────────────────┐
     │ listen on the TCP port      │
     │ serve clients (diagram 4)   │
     └─────────────────────────────┘
```

- **Reading happens before listening.** No client can connect to a half-rebuilt queue.
- **The terminal's counts come from the same folders.** `Monitor::from_loaded` counts the jobs and
  their tries, and the server prints `loaded logs/queue: waiting … | taken … | done … | dead …`.
- **If startup refuses**, `main` prints `cannot read logs/queue: <why>; not starting` and exits
  with code 1. `make damage` / `make repair` fake this by hand.
- **Taken jobs get a fresh deadline (D20).** The old deadline was an `Instant`, which means
  nothing after a restart. A worker that's still busy with the job gets the chance to confirm it.
- **`.tmp` files are deleted only after everything else read cleanly.** If startup refuses,
  a person sees the folders exactly as the crash left them.

## Where a kill can land

Each command goes through the seven steps from [diagram 4](04-one-command.md):

```
  read ──► parse ──► expire ──► run ──► save ──► print ──► reply
                                     ▲        ▲
                                     A        B
```

| Killed at | On disk? | Client got a reply? | After restart |
|---|---|---|---|
| **A**: anywhere before the save | no | no | The change never happened. The client sees a dropped connection and can send the command again |
| while writing a `.tmp` | a broken `.tmp` | no | Deleted at startup, so this is the same as A |
| between a move and its update | moved, fields one step behind | no | The job is in the right folder; e.g. `tries` is one lower, so it may get one extra try |
| **B**: after the save, before the reply (the terminal line may or may not be out) | yes | no | The change is there. If the client sends *add* again, the job exists twice: at-least-once (D2) |
| after the reply | yes | yes | Nothing to worry about |

There is no point where a client got a reply and the change was lost. That's what
"save before reply" (D14) buys.

## Not handled (on purpose)

- **`done/` only grows.** Every finished job stays there. Cleaning it up is for later.
- **A damaged disk** or someone editing the files by hand: the server refuses to start, as above.
- **A real power cut** is not tested. The folder syncs (D50) are there for it, but only pulling the
  plug would prove it (D52).

## How it is tested (D52)

- `cargo test` (`make test`): restore gives back the same state, and startup survives a kill
  between any two steps (each crash state built by hand).
- `scripts/restart.sh` (`make restart`): a real server, a real `kill -9`, then a check of the
  folders, a leftover `.tmp` being deleted, and a broken file making the server exit with code 1.
