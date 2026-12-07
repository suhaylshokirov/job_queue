# Decisions

Every design decision for the job queue, newest at the bottom.

- **Decided**: settled; build on it.
- **Tentative**: our best guess until the command text and test scripts arrive; may change.
- **Open**: not decided yet.

## Constraints (from the brief, not ours to change)

- Rust standard library only. No crates.
- The server runs on one thread.
- Three commands: add, take, confirm. Their exact text comes from the mentors with the test scripts.

## Decision log

### D1. Workers pull jobs; the server never pushes. (Decided, 2026-12-07)
Adding a job only stores it. A job leaves the line only when a worker sends *take*.
**Why:** the server doesn't know which workers exist or when they're free; workers do.

### D2. Success is a confirm; silence is failure. (Decided, 2026-12-07)
There is no "failed" reply. A job not confirmed before its time limit is treated as failed.
**Why:** the brief has only three commands, and a crashed worker can't send anything anyway.
**Consequence:** a job can run more than once (at-least-once delivery), e.g. when a worker
finishes but dies before confirming.

### D3. The queue logs what it sees; workers log why. (Decided, 2026-12-07)
The server records state changes (taken, timed out, set aside). The cause of a failure is
the worker's to log. Set-aside jobs are where a human starts looking.
**Why:** from the server's side, every failure looks the same: nothing arrives.

### D4. Expired jobs are found when a command arrives, not by a timer. (Decided, 2026-12-07)
At the start of handling each command, the server moves expired taken jobs back to
waiting (or to dead).
**Why:** one thread means nothing runs between commands. A job expiring with no one
around to notice is harmless, since nobody can take it until the next command anyway.

### D5. A job is set aside after 3 takes in total. (Tentative, 2026-12-07)
`tries` goes up by 1 on each take. When a taken job's time runs out with `tries == 3`,
it goes to dead instead of back to waiting.
**Why:** our reading of "after three tries it is set aside". Check against the test scripts.

### D6. The server assigns job IDs from a counter that only goes up. (Decided, 2026-12-07)
**Why:** IDs are never reused, so a late confirm can never hit a different job that
happens to have the same ID.

### D7. Queue logic is separate from network code. (Decided, 2026-12-07)
A `Queue` type with `add`, `take` and `confirm` in its own module, tested directly. The
network code only reads a line, calls the method, and writes the reply.
**Why:** the queue can be built and tested before the command text arrives, and the
command text then only touches the network code.

### D8. One collection per state: the "three trays". (Decided, 2026-12-07)
`waiting: VecDeque<Job>`, `taken: HashMap<u64, Taken>`, `dead: Vec<Job>`. A job's state is
which collection holds it; changing state moves the job. See [diagram 2](diagrams/02-data-in-memory.md).
**Rejected:** one `HashMap` of all jobs with a `state` field plus a `VecDeque` of IDs. The
field and the ID line can fall out of sync, and finding expired jobs means scanning every job.

### D9. The deadline lives in `Taken`, not in `Job`. (Decided, 2026-12-07)
`Taken { job, deadline }`, where `deadline` = time taken + the time limit.
**Why:** only taken jobs have a deadline, so no waiting or dead job can carry a stale one.
Checking expiry is a single comparison: `now >= deadline`.

### D10. A timed-out job goes to the back of the line. (Tentative, 2026-12-07)
**Why:** keeps the line fair: other waiting jobs aren't stuck behind one that keeps failing.

### D11. Job payload is a `String`. (Tentative, 2026-12-07)
**Why:** the commands are plain text. Revisit if the command text allows anything that isn't UTF-8.

### D12. Four parts: `main`, `protocol`, `queue`, `storage`. (Tentative, 2026-12-07)
`main.rs` runs the server loop and is the only part that calls the others; the other three
never call each other. See [diagram 3](diagrams/03-big-picture.md).
**Why:** each part can be tested on its own, and a change to the command text, the file
format or the queue rules touches one file.

### D13. The queue never touches the network, files or the clock. (Tentative, 2026-12-07)
The caller passes the current time in (`now`). The queue returns its answer plus what changed,
and `main` hands the changes to `storage`.
**Why:** tests can fake the passing of time instead of sleeping, and need no sockets or files.

### D14. Save the change before replying. (Tentative, 2026-12-07)
For each command: parse → expire → run → save to `jobs.log` → reply.
**Why:** a reply is a promise that the change happened. Replying first and crashing before the
save would break that promise.

### D15. One connection at a time. (Decided, 2026-12-07)
The server finishes with one client before accepting the next.
**Why:** a consequence of one thread with blocking sockets; the brief allows it. Handling
several clients at once is the optional extra.

### D16. A broken connection never stops the server. (Decided, 2026-12-07)
Any read or write error on a client's connection, or the client closing it, ends that
connection only; the server goes back to accepting the next client. No `unwrap()` on socket I/O.
A job that client had taken stays taken and comes back through its time limit (D2, D4).
A half-sent line (no newline before the connection closed) is thrown away, never run.
**Why:** clients crash all the time; the server must outlive them.

## Open questions

- What does *take* reply when nothing is waiting?
- What does *confirm* reply for an unknown ID, or for a job that already timed out?
- A worker confirms after its time ran out and the job went to someone else: accept or reject?
- What is the time limit? Fixed, or set per job?
- On restart, jobs that were taken when the server died: back to waiting straight away?
- Persistence format: an append-only log (`jobs.log`) replayed on startup is the plan, but not decided yet.
- Which TCP address and port does the server listen on? (The test scripts will expect one.)
- A client connects and then sends nothing: with one connection at a time it blocks everyone.
  Add a read timeout that drops silent clients? How long?
