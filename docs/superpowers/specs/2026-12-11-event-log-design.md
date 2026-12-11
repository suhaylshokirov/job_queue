# Event log in the server terminal — design (short)

Date: 2026-12-11. Status: approved 2026-12-11.

**Why:** the server terminal prints nothing but errors. During the demo, mentors should see jobs
move; while debugging, the user needs the history of what happened, in order. Showing the
`logs/queue/` folders is not good enough.

**Goal:** one line per saved change, with the counts after that change, plus startup and
client connect/disconnect lines:

```
loaded logs/queue: waiting 2 | taken 1 | done 5 | dead 0
listening on 127.0.0.1:4747
client 127.0.0.1:53412 connected
12:04:01  ADD    job 7   "send welcome email"            waiting 3 | taken 1 | done 5 | dead 0
12:04:02  TAKE   job 7   try 1 of 3                      waiting 2 | taken 2 | done 5 | dead 0
12:04:06  RETRY  job 7   timed out, back to waiting      waiting 3 | taken 1 | done 5 | dead 0
12:04:09  DONE   job 7   confirmed                       waiting 2 | taken 1 | done 6 | dead 0
12:04:20  DEAD   job 4   failed 3 tries                  waiting 2 | taken 0 | done 6 | dead 1
client 127.0.0.1:53412 disconnected
```

**Non-goals:** a live board (approach B), printing every command and reply, a countdown timer
(needs a second thread).

**Anti-goals:** printing a change before it is saved; changing `queue.rs` or how `storage` saves.

## Approaches
- **A. Scrolling event log** ← chosen. Best for debugging (full history, can be redirected to a
  file), little code.
- B. Live board redrawn after every command: best for a demo at a glance, but history is lost and
  it needs more code.
- C. Both, chosen by a flag: more than needed now; B can be added later on top of A.

## Design
- **New module `monitor.rs`:** `Monitor` keeps the counts (waiting, taken, done, dead) and each
  job's tries, and updates them per change: Add w+1; Take w−1 t+1 tries+1; Retry t−1 w+1;
  Confirm t−1 d+1; Dead t−1 dead+1. It is built from what startup loads, so the counts are exact
  after every single change, even when one command makes two.
- `monitor.record(&change, now_secs) -> String` returns the line; `main` prints it. Time is passed
  in (D13), so lines are tested exactly.
- **Order in `handle_client`:** drain changes → save → print each line → reply.
- `storage::Loaded` gains `done: usize` (the number of files in `done/`).
- **Times are UTC `HH:MM:SS`** (std has no time zones).
- Payloads longer than 40 characters are cut to 40 and end in `...`.
- Events and info lines use `println!` (stdout); errors stay on `eprintln!` (stderr).
- Labels: `ADD`, `TAKE`, `RETRY`, `DONE`, `DEAD`; columns padded so the counts line up (the detail
  column is 45 wide, enough for a cut payload in quotes).
- `queue.rs` doesn't change; `storage`'s saving code doesn't change.
