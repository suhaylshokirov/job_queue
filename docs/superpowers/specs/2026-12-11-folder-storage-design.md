# Folder-per-state storage (one queue) — design

Date: 2026-12-11. Status: approved 2026-12-11.

## Why

The mentors didn't like `jobs.log`: one file with every change in it, with no way to see a job's
story or to tell queues apart once there are several. This replaces the log with a folder
per job state, one small `key=value` file per job, holding the times it was created, taken and
confirmed. You can see the queue's state with `ls` and a job's story with `cat`.

This is step one of the stretch work. Later steps, each brainstormed separately:
1. **This doc:** one queue, folder storage.
2. Several named queues (`add emails ...`, `take emails`). These need no threads: one thread with a
   `HashMap<String, Queue>` is enough.
3. Several clients connected at once (threads), so a backend and workers can stay connected.
4. A small std-only backend that adds jobs and a worker that takes and confirms them, plus a
   demo that kills a worker mid-job.

## Goals

- Every job is one file, in the folder for its state: `waiting/`, `taken/`, `done/`, `dead/`.
- Each file records `created`, `taken` and `confirmed` times (wall clock), plus what the queue
  needs to rebuild itself after a restart.
- Same guarantees as Part 4: a change is on disk before the reply (D14, D22), and a `kill -9` at
  any moment loses nothing that was replied to.
- Same code style: plain, short functions, the same tools the code already uses (`split_once`,
  `parse`, `match`), and something you can rewrite from a blank file.

## Non-goals

- Several queues, threads, backend and worker (later steps, above).
- Cleaning up `done/`: it keeps every finished job forever, for now (the user's choice).
- Changing the TCP protocol or the replies. `try.sh` must pass unchanged.

## Anti-goals (would be a failure even if it works)

- JSON, escaping, or a character-by-character parser.
- A crate.
- Two records of the same thing that can disagree (keeping `jobs.log` *and* the folders).
- Clever crash handling you couldn't explain in a 1-1.

## Approaches considered

- **A. The folders replace `jobs.log`, driven by the existing `Change` enum.** ← chosen
  `queue.rs` keeps recording `Change`s (D41); `storage.rs` turns each into a file move instead of
  a log line. Only the storage layer changes, which is the part the mentors criticised.
- B. Keep `jobs.log` as the record and also write the folders for viewing. Rejected: every
  change is written twice, and after a crash between the two writes they disagree.
- C. No queue in memory; every command reads and writes the folders. Rejected: throws away
  `queue.rs` and its tests.

## Decided

### Layout

```
logs/queue/              ← one queue for now
  waiting/7.job
  taken/3.job
  done/1.job  done/2.job
  dead/4.job
```

`logs/queue` is a constant in `main.rs` (replacing `LOG_FILE`), relative to the folder the
server starts in, as `jobs.log` was (D34). Startup creates the four folders if they are missing
(`fs::create_dir_all`).

### File format: one `key=value` per line

```
id=7
payload=send welcome email
tries=1
created=1765459200
queued=1765459200
taken=1765459203
confirmed=
```

- Read back with `.lines()` and `split_once('=')`. It splits at the first `=` only, so a `=`
  inside the payload is fine.
- No escaping needed: a payload arrives as one TCP line, so it can never contain a newline.
- Times are whole seconds since 1970 (`SystemTime::now().duration_since(UNIX_EPOCH)`). An empty
  value means "hasn't happened yet".
- `queued` = when the job last entered `waiting/` (added, or retried). It's only there to put
  waiting jobs back in the right order after a restart (below).
- `tries` is there so "dead after 3 tries" still holds after a restart.
- Keys are always written in this order. The reader doesn't depend on the order, but a missing
  key, an unknown key, or a number that doesn't parse is an error.

### Two clocks

- `Instant` stays in memory for deadlines (it never jumps backwards). `queue.rs` is unchanged
  here (D7, D13).
- `SystemTime` is used only by `storage.rs`, when it writes a file. The queue never sees wall
  time, so D13 ("the queue never touches files or the clock") still holds.

### What each `Change` does on disk

`Storage::append(&[Change])` keeps its name and signature. For each change, in order:

| Change         | Move                  | Then update in the file            |
|----------------|-----------------------|------------------------------------|
| `Add(id, p)`   | — (new file in `waiting/`) | all fields; `created = queued = now` |
| `Take(id)`     | `waiting/` → `taken/` | `tries += 1`, `taken = now`        |
| `Retry(id)`    | `taken/` → `waiting/` | `queued = now`                     |
| `Dead(id)`     | `taken/` → `dead/`    | nothing                            |
| `Confirm(id)`  | `taken/` → `done/`    | `confirmed = now`                  |

`Take` doesn't carry the tries count, so storage reads the file and adds 1 itself, matching what
the queue did in memory.

### Writing safely: "move first, then update; the folder is the truth"

- **A move** is one `fs::rename`, which on the same disk is all-or-nothing: the job is
  always in exactly one folder, never two and never none.
- **An update** never edits a file in place. It writes the whole new text to `<id>.tmp` in the
  same folder, `sync_all()`s it, then `fs::rename`s it over `<id>.job`. So a `.job` file is
  always either the old version or the new one, never half of each.
- **Sync the folder** after renames (`File::open(dir)?.sync_all()`), so the rename itself
  survives a power cut. A move syncs both folders it touched. This is the folder version of D22. All syncs happen before the reply
  (D14).
- **A crash between the move and the update** leaves the job in the right folder with old
  fields: e.g. in `taken/` with the old `tries`, or in `done/` with `confirmed=` empty. The
  client never got a reply for that command (D14). The rule for a person reading it: **the
  folder is the job's state; the fields are details that can be one step behind.** The
  worst effect is one extra try before a job goes dead.
- A failed save still stops the server (D43).

### Startup (replaces `load` + `replay`)

1. Create the four folders if missing.
2. Delete every `*.tmp` file. One left over means a crash before its rename, so it was never
   used. This replaces "cut the half-written last line" (D21, D45).
3. Read every `*.job` file in `waiting/`, `taken/`, `dead/` and `done/`. Any file that doesn't
   parse, or whose `id=` doesn't match its file name, makes the server refuse to start with a
   message naming the file, and nothing is touched (same rule as D21). The same id in two
   folders (only possible if a person copied files by hand) is refused the same way. Other
   files are ignored.
4. Build the queue:
   - `waiting`: sorted by `(queued, id)`. A retried job goes behind jobs that were waiting
     before it (D10).
   - `taken`: each gets a fresh deadline, `now + TIME_LIMIT` (D20).
   - `dead`: loaded as-is.
   - `done`: only used for the next step.
   - `next_id` = the highest id in all four folders + 1, so confirmed jobs' ids are never
     reused (D6, D23).

### Code shape

- **`storage.rs`**: rewritten. Private helpers for the file format (`to_text`, `parse_text`, the
  pair that replaces `to_line` and `parse_line`), one for "write via tmp", one for "move", and
  `pub fn load(dir)` returning the jobs per folder plus the highest id. `Storage { dir }`
  replaces `Storage { file }`.
- **`queue.rs`**: `replay` and `apply` are replaced by `pub fn restore(waiting, taken, dead,
  next_id, now) -> Queue`, which takes plain `(id, payload, tries)` tuples, like `take`
  returns a tuple (D27), so `Job` and `Taken` stay private (D29, D30). `add`, `take`,
  `confirm`, `expire`, `Change` and `drain_changes` don't change.
- **`main.rs`**: `LOG_FILE` → `LOG_DIR`; `restore` calls `storage::load` + `Queue::restore`.
  `execute` and `handle_client` don't change apart from the constant's name in one message.
- **`protocol.rs`**: no change.

### Smaller calls (reviewed by the user)

- The queue folder is named `queue` (the user's choice); step 2 adds named queues next to it.
- Times are whole seconds. Two jobs queued in the same second are ordered by id, so after a
  restart a retried job could swap places with a job added in that same second. Harmless.
- `Dead` doesn't record a time (you asked for created/taken/confirmed). Easy to add later.
- `restore` replaces `replay` instead of rebuilding the folders into a fake list of `Change`s
  for `replay`. Faking the history to bring back `tries` would be harder to explain than a
  20-line function.
- Files that aren't `.job` or `.tmp` are ignored, not refused.

## Tests

- **`storage.rs`**: format round-trip (`to_text` → `parse_text`), a `=` in the payload, bad
  files refused; each `Change` moves the file to the right folder and sets the right field;
  `load` reads back what `append` wrote; leftover `.tmp` files are deleted; `next_id` counts
  `done/`. Each test uses its own temp folder (tests run in parallel), like `temp_log` today.
- **`queue.rs`**: the D46 "same state" test, rewritten: run a scenario, write it through
  `storage`, `load` + `restore`, and compare snapshots. Waiting order after a retry must match.
- **`main.rs`**: the "kill at any byte" test becomes "**kill between any two steps**". The test
  builds each crash state by hand: for every kind of change, the file already moved but with
  its old fields, and a `.tmp` written but not renamed. Startup must succeed with the job in
  the folder it was moved to. One command can cause several changes (expire, then take), and
  they run one after another, so a retried job can be taken again in the same command.
- **`scripts/restart.sh`**: same story with a real `kill -9`, checking `ls` of each folder;
  the half-line case becomes "leftover `.tmp` is deleted"; the bad-line case becomes "a
  broken `.job` file makes the server exit with code 1".
- `scripts/try.sh` passes unchanged.

## Left to the builder

- Exact names of private helpers and test names.
- Whether the job's fields travel as a small private struct inside `storage.rs` or as loose
  variables.
- Updating `docs/decisions.md` (new D-numbers, marking D17, D18, D21, D44, D45 superseded), the
  startup diagram (`docs/diagrams/05-startup-and-restart.md`), `.gitignore` (`logs/`) and
  `docs/todo.md` (a new Part 5).
