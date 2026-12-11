# Decisions

Every design decision for the job queue, newest at the bottom.

- **Decided**: settled; build on it.
- **Tentative**: our best guess until the command text and test scripts arrive; may change.
- **Open**: not decided yet.

## Constraints (from the brief, not ours to change)

- Rust standard library only. No crates.
- The server runs on one thread.
- Three commands: add, take, confirm. The mentors leave the exact text to us (D33).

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
**Since 2026-12-11:** a fifth part, `monitor.rs` (D54), prints the terminal lines. It follows the same
rule: only `main` calls it.

### D13. The queue never touches the network, files or the clock. (Tentative, 2026-12-07)
The caller passes the current time in (`now`). The queue returns its answer plus what changed
(collected in a list, see D41), and `main` hands the changes to `storage`.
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

### D17. Persistence is an append-only log, `jobs.log`, replayed on startup. (Tentative, 2026-12-07; superseded by D47, 2026-12-11)
One line per change, only ever added at the end. Startup replays it into an empty queue.
See [diagram 5](diagrams/05-startup-and-restart.md).
**Why:** matches the brief ("write every change to a file"), and each save is one small append.
**Rejected:** rewriting a snapshot of the whole queue on every change. Simpler to load, but every
command would rewrite the entire file.

### D18. Log lines: `add <id> <payload>`, `take <id>`, `confirm <id>`, `retry <id>`, `dead <id>`. (Tentative, 2026-12-07; superseded by D48, 2026-12-11)
The payload is everything after the second space. This is the file's own format, separate from
the client command text (D12).
**Why:** each line records one change from D8's table, and nothing else is needed to rebuild the queue.

### D19. Replay applies recorded changes; it never re-decides them. (Tentative, 2026-12-07)
`retry 7` in the file moves job 7 back to waiting, whatever the clock says at replay time.
**Why:** replay must end in exactly the state the server was in, not a state recomputed with today's clock.

### D20. After a restart, taken jobs stay taken with a fresh deadline. (Tentative, 2026-12-07)
Replay passes the startup time as `now`, so each taken job gets a full time limit from the restart.
**Why:** an `Instant` means nothing after a restart, so the old deadline can't be kept. A worker that
is still busy with the job gets the chance to confirm it. Worst case, a retry happens one time limit late.
**Rejected:** putting taken jobs straight back in waiting. A second worker could start a job the
first is still running.

### D21. A half-written last line is cut off; any other bad line stops the server. (Decided, 2026-12-07)
A last line with no newline was being written when the server was killed: it was never saved and never
replied to, so it is cut from the file before anything new is appended. A complete line that doesn't
make sense means the file is damaged, and the server refuses to start rather than guess.
**Why:** if the half line stayed, the next change would be glued onto it.

### D22. `sync_all()` before replying. (Decided, 2026-12-07)
Write all of a command's lines, sync once, then reply. Part of D14.
**Why:** without it, a power cut can lose bytes the operating system hadn't written to disk yet.

### D23. `next_id` is rebuilt as the highest ID in the log + 1. (Decided, 2026-12-07)
**Why:** IDs must never be reused (D6), even across restarts. `add` lines are never removed, so
the highest ID is always in the file.

### D24. Job IDs start at 1. (Decided, 2026-12-07)
`Queue::new()` sets `next_id` to 1. With an empty log, replay leaves it at 1 (D23).
**Why:** these numbers name jobs; they aren't positions, so starting at 0 has no advantage.
Parsing an ID from text can turn a bad or missing number into 0 (e.g. `unwrap_or(0)`), and
with IDs starting at 1 that mistake can never match a real job. "Job 1" is also the first job
when reading the log. Change it if the mentors' test scripts expect 0.

### D25. `add` takes an owned `String` and returns the new job's ID as `u64`. (Decided, 2026-12-08)
`fn add(&mut self, payload: String) -> u64`.
**Why:** the queue keeps the payload, so it takes ownership; a `&str` would force a copy. It
returns the bare ID, not reply text, because turning results into text is the network code's
job (D7) and the command text isn't known yet. A number is also simpler to test.

### D26. The time limit is a 7-second constant. (Decided, 2026-12-08; changed from 2 to 3 seconds on 2026-12-09, and from 3 to 7 seconds on 2026-12-11)
`const TIME_LIMIT: Duration = Duration::from_secs(7);` at the top of `queue.rs`. `take` sets
`deadline = now + TIME_LIMIT`, so every take gets its own fresh 7 seconds to be confirmed;
time spent in `waiting` has no limit.
**Why:** the user's choice. A constant keeps `new()` unchanged, and tests can use
`now + TIME_LIMIT` too. If the mentors give another limit, only this line changes.
**Rejected:** a `time_limit` field passed to `new(limit)`: more flexible, but nothing needs
that yet, and it would mean changing `new()` and every existing test.

### D27. `take` returns `Option<(u64, String)>`: the ID and a copy of the payload. (Decided, 2026-12-08)
`fn take(&mut self, now: Instant) -> Option<(u64, String)>`. `None` means nothing is waiting
(`pop_front()?`). The payload is cloned because the job itself moves into `taken`.
**Why:** the worker needs the ID to confirm and the payload to do the work. Returning owned
values keeps the borrow simple: the caller can keep the result and still call the queue again.
**Rejected:** `Option<&Job>`: `q` would stay mutably borrowed while the result is held, and
getting a reference back out of the map after `insert` needs the `entry` API.

### D28. `confirm` returns `Option<Job>`: the removed job, or `None` for an unknown ID. (Superseded by D29, 2026-12-09)
`fn confirm(&mut self, id: u64) -> Option<Job>`. It removes the entry from `taken` and hands
back the `Job` inside it. `None` means the ID wasn't in `taken`; that is a normal outcome, not
a panic. An ID can be missing because it was never issued, is still in `waiting`, was already
confirmed, or timed out and moved back to `waiting` or to `dead` (Part 2).
**Why:** it mirrors `pop_front` and `HashMap::remove`, which hand back what they removed. It
returns the domain thing (`Job`), not queue internals (`Taken` carries the `deadline`). Part 4
may want the job to write the log line, so the signature won't need to change later. Turning
`None` into reply text is the network code's job (D7), and the reply is still an open question.
**Rejected:** `Option<Taken>`: it's exactly what `remove` returns, but it exposes `deadline`.
`Option<()>` / `bool`: enough to say "it was there", but throws away the job for no gain.

### D29. `confirm` returns `bool`: `true` if the job was taken and is now confirmed, `false` otherwise. (Decided, 2026-12-09)
`pub fn confirm(&mut self, job_id: u64) -> bool`. It removes the entry from `taken`; `false`
means the ID wasn't in `taken` (never issued, still waiting, already confirmed, or timed out).
**Why:** the caller only needs ok or error, and there is one way to fail. Returning `Job` would
make `Job` part of the public API, because a `pub fn` can't hand out a private type. This way
`Job` and `Taken` stay internal and can gain fields later (Part 4, delayed jobs) without
breaking `main.rs`. Turning `true`/`false` into reply text is the network code's job (D7).
**Rejected:** `Option<Job>` (D28): leaks `Job`, and nothing outside needs the job back.
`Result<(), E>`: with a single failure reason `E` would carry no information; switching from
`bool` later is a small change if more error kinds appear.

### D30. What is `pub`: the `Queue` struct and `new`, `add`, `take`, `confirm`, `expire`. Everything else stays private. (Decided, 2026-12-09)
`Queue`'s fields (`next_id`, `waiting`, `taken`, `dead`, and later `changes`), `Job` and `Taken` are private.
(D41 adds `Change` and `drain_changes` to the public items.) `pub` is set per
item: `pub struct Queue` doesn't open the fields, and `impl` blocks take no `pub` of their own.
**Why:** `main.rs` is outside the `queue` module, so it needs the type and the five methods and
nothing more. With private fields the only way to change a queue is through its methods: nobody
can push into `waiting` and skip the `next_id` increment in `add`. Tests live in a child module,
so they can still read the private fields.
**Rejected:** `pub` fields: would let outside code break the queue's invariants.

### D31. `expire(now)` returns nothing; it moves jobs between the trays. (Decided, 2026-12-09)
`pub fn expire(&mut self, now: Instant)`. It first collects the IDs of taken jobs with
`now >= deadline` (a job is expired exactly at its deadline), then removes each from `taken`:
to the back of `waiting` if `tries < 3`, to `dead` otherwise (D5, D10).
**Why:** the caller doesn't need anything back, and turning results into text is the network
code's job (D7). Tests can look at `waiting`, `taken` and `dead` directly.
**Why two loops:** you can't remove from `taken` while looping over it; the collected `Vec<u64>`
ends the borrow first. The `unwrap()` is safe because each ID was just read from `taken`.
**Revisit:** Part 4 (step 23) needs to log `retry <id>` / `dead <id>` (D18). Done in D41: `expire` still
returns nothing; it records `Retry`/`Dead` changes on the side.
**Known gap:** `HashMap` order is random, so if several jobs expire in one call their order in
`waiting` is undefined. Sorting `expired` would fix it; not done yet.

### D32. The "plain text network connection" is TCP, one command per line. (Decided, 2026-12-09)
The server uses `std::net::TcpListener` / `TcpStream`. A command is one line ending in `\n`
(a trailing `\r` is tolerated); each reply is one line ending in `\n`.
**Why:** the brief only says "plain text network connection". TCP is the reading that fits:
a connection that stays open, lines in and lines out, and test scripts that need an address and
port. UDP has no connection to read lines from. The user chose TCP on 2026-12-09.
**Revisit:** if the mentors' command text turns out to use another framing (for example
`\r\n` only, or a length prefix), only `protocol.rs` changes (D12).

### D33. The protocol: three lowercase commands, one-line replies. (Decided, 2026-12-09)
The mentors leave the command text to us, so we chose it. Case-sensitive, one command per line.

| Client sends | Server replies | When |
|---|---|---|
| `add <payload>` | `ok <id>` | Payload is everything after the first space (may contain spaces, never a newline). |
| `take` | `job <id> <payload>` | A job was waiting. |
| `take` | `empty` | Nothing is waiting. |
| `confirm <id>` | `confirmed!` | The job was taken and is now done. |
| `confirm <id>` | `error, reason: that job is not taken` | Unknown ID, already confirmed, never taken, or dead. |
| `confirm <id>` | `error, reason: that job is expired and is waiting` | Its time limit ran out and it is back in `waiting` (D60). |
| anything else | `error, reason: <reason>` | Unknown command, empty payload, missing or non-numeric ID, extra text after `take`. |

- Every reply is one line and starts with a word that says what kind it is (`ok`, `job`, `empty`, `confirmed`, `error`).
- **Changed 2026-12-10:** the reply words were changed to the ones in `Reply::to_line` (the table above
  shows them). ~~Known oddity: the "nothing is waiting" reply says `invalid command!`.~~ Fixed since:
  `to_line` now says `empty` (D37).
- A late confirm is rejected: after a timeout the job is back in `waiting` or in `dead`, so it
  is not in `taken` and `confirm` returns `false` (D29). Rejecting is the safe side, because
  the job may already be with another worker.
- A bad command gets an `error` reply and the connection stays open. Only an I/O failure ends a client (D16).
- `take` carries no ID: the server picks the oldest job (D1).
- Parsing and reply text live in `protocol.rs` only (D12). The queue never sees text.
- **Confirmed 2026-12-10:** these three commands (`add`, `take`, `confirm`) are the whole protocol.
  No `quit`, `list`, `status` or other commands. Anything else gets `error, reason: Invalid or unknown command!`.
**Revisit:** the reply words are cheap to change before `protocol.rs` has callers.

### D34. Defaults for the rest. (Decided, 2026-12-09)
- Address and port: `127.0.0.1:4747` (changed from 7878 on 2026-12-10: 7878 is the port from
  the Rust book, so many people's servers use it and ours could clash). Valid range for our own
  pick: 1024–49151, because 0–1023 needs root and 49152+ is handed out by the OS to outgoing
  connections. It lives in one constant, `ADDRESS` in `main.rs`.
- `jobs.log` lives in the folder the server is started from.
- No read timeout for now. **Known gap:** a client that connects and says nothing blocks
  everyone (D15). Revisit after Part 4.
- The time limit is a fixed constant (D26): 7 seconds since 2026-12-11.

### D35. `Reply::Error` and `parse` use `String`, not `&'static str`. (Decided, 2026-12-10)
Error reasons are owned `String`s: `Reply::Error(String)` and `parse` returns `Result<Command, String>`.
- A `String` owns its text, so `Reply` borrows from nothing and needs no lifetime reasoning.
- The alternative was `&'static str`: it also works because every reason is a string literal, and
  it avoids a heap allocation per error. We did not pick it because it needs lifetime rules
  (`'static`, and why `parse` must return it too) that are harder to explain than they are worth here.
- Cost: one small allocation per bad command. Irrelevant, since it only happens when a client
  sends a bad line.
- Bonus: a reason can now be built at runtime, e.g. `format!("unknown command {}", word)`.
- Tests compare with `Err(String::from("..."))`.

### D36. `execute(command, queue, now)` is a separate function from `handle_client`. (Decided, 2026-12-10)
`main.rs` has `execute`, which runs one `Command` on the `Queue` and returns a `Reply`. `handle_client` only reads lines, calls `parse` and `execute`, and writes the reply.
- `execute` gets `now` from its caller, like `Queue` does (D7), so it is tested without a socket or a real clock.
- A failed `confirm` replies `Reply::Error("that job is not taken")`; `take` on an empty queue replies `Reply::Empty`.
- A bad line becomes `Reply::Error(reason)` and the connection stays open (D33); only `?` on socket I/O ends the client (D16).

### D37. `take` on an empty queue replies `empty`. (Decided, 2026-12-10)
The reply text was `empty, invalid command!`, which sounded like an error. Found while testing by hand with `nc`. An empty queue is a normal answer, not a mistake by the client, so the reply is just `empty` (changes D33). Errors still start with `error`.

### D38. `execute` calls `expire(now)` before running each command. (Decided, 2026-12-10)
The first line of `execute` is `queue.expire(now)`, so it runs once per command, for all three commands (D4).
- It lives in `execute`, not `handle_client`, because `execute` already receives `now` (D36): the expiry check and the command use the same moment, and it is tested with fake time, no socket needed.
- Effect on `confirm`: a job that expired before the `confirm` arrives is already back in `waiting`, so the confirm gets `error that job is not taken`. Late is too late.
- Effect on `take`: an expired job can be handed out again by the very `take` that noticed it, since `expire` runs first.

### D39. `handle_client` reads with `read_line`, not `lines()`, so a half-sent line is dropped. (Decided, 2026-12-10)
D16 says a line with no newline before the connection closed is thrown away. `BufRead::lines()` cannot do that: it returns the last piece of text even without a newline, so `printf 'add ghost' | nc ...` really added a job. Found by testing the real server by hand.
- `handle_client` loops on `read_line` into one reused `String` (cleared each round). `Ok(0)` = client closed; a line that does not end in `\n` = half-sent, return `Ok(())` without running it.
- It strips `\n`, then one optional `\r`, which is what `lines()` did, so `nc` and telnet-style `\r\n` clients still work.
- Errors (`?`) are unchanged: a reset or a write to a closed socket ends that client only, `main` logs `client error: …` and accepts the next one (D16). Invalid UTF-8 is also an error that ends that client.
- Tested with a real loopback socket on port 0 (`talk` helper in `main.rs` tests).

### D40. The end-to-end check is a bash script, `scripts/try.sh`, using `/dev/tcp`. (Decided, 2026-12-10)
Unit tests (D36, D39) cover the pieces; the script talks to the real binary over a real socket, like a mentor's test script would.
- It builds, starts its own server and stops it on exit (`trap … EXIT`), so it always begins with an empty queue and never leaves a server behind.
- No extra tools: bash opens the socket itself (`exec 3<>/dev/tcp/host/port`). One `ask` sends a line and reads one reply line with a 2 s timeout, so a missing reply fails instead of hanging.
- It covers the happy path, every kind of bad input, a half-sent line (D16, D39), a client leaving and another arriving, and the time limit with 3 tries (D4, D5). It waits `TIME_LIMIT + 1` seconds each time, so it takes about 12 s.

### D41. The queue records its changes in a list; `main` collects them with `drain_changes()`. (Decided, 2026-12-10)
`pub enum Change { Add(u64, String), Take(u64), Confirm(u64), Retry(u64), Dead(u64) }` in `queue.rs`, one variant per log line of D18.
`Queue` gets a private `changes: Vec<Change>`; `add`, `take`, `confirm` and `expire` push to it when something really happened, and `pub fn drain_changes(&mut self) -> Vec<Change>` hands the list over and leaves it empty (`std::mem::take`).
- A failed `confirm`, a `take` on an empty queue and an `expire` that finds nothing push nothing: no change, no line.
- `expire` pushes `Retry(id)` or `Dead(id)` for each job, in the order it handled them. `HashMap` order is random (D31's known gap), but the log records the order that really happened, and replay follows the log (D19), so the gap does not matter for restarts.
- This is how D13 ("the queue returns its answer plus what changed") is done. Same idea, different shape: the changes are not returned from each method, they are collected on the side.
- **Why a list and not a return value:** `expire` returns nothing (D31) and `add`/`take`/`confirm` already return their answers (D25, D27, D29). Returning `(answer, Vec<Change>)` from each would change every signature and every test. One command can also cause several changes (expire + take), and a list holds any number of them.
- **Cost:** a caller who never drains lets the list grow. There is one caller (`handle_client`) and it drains after every command.
- `Change` holds only `u64` and `String`, so `Job` and `Taken` stay private (D29, D30).
- **Rejected:** `(answer, Vec<Change>)` from every method (above). Letting `Queue` write to the file itself: it would touch files, which D13 forbids.

### D42. `storage.rs`: `Storage::open(path)` and `append(&[Change])`; one write per command. (Decided, 2026-12-10)
`Storage` holds a `File` opened with `create(true).append(true)`: a missing file is created, an existing one is never emptied (D17).
- `append` turns each `Change` into its D18 line with `to_line`, joins them all into one `String` (each ending in `\n`) and writes it with a single `write_all`. One call, so a command's lines are never written as many tiny pieces. `writeln!` straight onto a `File` can split one line into several writes, which makes a half-written line more likely when the server is killed.
- `to_line` is private to `storage.rs`: the file format belongs to `storage` (D12). It depends on the `Change` type from `queue`, but never calls the queue.
- `handle_client` calls `storage.append(&queue.drain_changes())?` after the command ran and **before** the reply is written (D14). `LOG_FILE = "jobs.log"` is a constant in `main.rs` (D34); `jobs.log` is in `.gitignore`.
- `main` opens the log before accepting clients and stops with a message if it cannot (`expect`): a server that can't save must not make promises.
- `sync_all()` and the failed-save rule were added in step 24: see D43.
- **Step 25:** `scripts/try.sh` starts its server in the repo folder, so once startup replays `jobs.log` the script needs an empty log (e.g. run the server from a temp folder).
- Tests use `storage::temp_log(name)`: a fresh file in the system temp folder, one name per test, because tests run in parallel.

### D43. `append` syncs before returning; a failed save stops the server. (Decided, 2026-12-10)
`Storage::append` writes the text, then calls `self.file.sync_all()`, and only then returns `Ok` (D22). It returns early without touching the file when the change list is empty, so a bad command or an empty `take` costs no disk sync.
- **Why sync:** `write_all` only hands the bytes to the operating system, which may hold them in memory for a while. A power cut then loses a change the client was already told about (D14).
- **A failed save stops the server:** in `handle_client`, if `append` returns `Err`, print the reason to stderr and `std::process::exit(1)`. No reply is sent.
- **Why stop and not carry on:** when `append` fails, the queue in memory has already changed and the log has not. If the server kept running, later commands would be saved on top of a log that is missing that change, and after a restart the queue would not match what clients were told. Stopping loses nothing: a restart replays the log (D19) and ends in the last state that really was saved.
- **Other options rejected:** (1) end only that client with `?` (the old behaviour): memory and log stay different. (2) Reply with an error and undo the change in memory: needs an "undo" for every change, a lot of code for a disk that is already failing.
- **Not covered by a test:** `process::exit` cannot run inside a test. The part that can fail, `append` returning `Err` on a failed write, is tested with a file opened read-only. Real durability after `sync_all` cannot be tested without pulling the plug.

### D44. Startup replays `jobs.log`: `storage::load` reads it, `Queue::replay` applies it. (Decided, 2026-12-10; superseded by D51, 2026-12-11)
Startup order in `main`: `restore(LOG_FILE, now)` (load + replay) → open the log for appending → bind the port. Any failure before the port is bound stops the server with a message and exit code 1.
- **`storage::load(path) -> io::Result<Vec<Change>>`:** reads the whole file and turns each line into a `Change` with `parse_line`, the reverse of `to_line`. The file format stays inside `storage.rs` (D12, D42). A missing file means "first run": an empty list. A line that does not parse is an `InvalidData` error naming the line number.
- **`Queue::replay(changes, now) -> Result<Queue, String>`:** starts from `Queue::new()` and calls a private `apply` for each change. `apply` *does* what the line says and never re-decides it (D19): `Take(id)` finds the job by ID in `waiting` (it does not assume it is at the front), `Retry` puts it at the back, `Dead` moves it to `dead`.
- **`apply` records nothing in `changes`.** These changes are already in the file; recording them would make `handle_client` append them a second time after the first command. A test checks this.
- **`next_id`** is `max(next_id, id + 1)` on every `Add` (D23). A job that was confirmed long ago still has its `add` line, so its ID is never handed out again (D6).
- **Taken jobs** get `now + TIME_LIMIT` with `now` = the startup time (D20); `tries` is rebuilt by counting `Take` lines, because `apply` adds 1 on each.
- **A change that makes no sense** (`take 5` when job 5 is not waiting, `confirm` of a job that is not taken) makes `replay` return `Err("line N: ...")`: the file is damaged and the server refuses to start (D21). One change per line, so the change number is the line number.
- **Why `replay` is on `Queue` and not a loop in `main`:** `Job` and `Taken` stay private (D29, D30), so only `queue.rs` can build them; and replay can be tested without a file.
- **Why load everything into a `Vec` first:** the log is small and it makes `load` and `replay` testable on their own. A huge log would want a line-by-line read; not needed here.
- **Half-written last line (step 26, D21):** see D45.
- `scripts/try.sh` now starts its server in a fresh temp folder, so replay finds an empty log and the script never touches a real `jobs.log` (D42's note).

### D45. `load` cuts a half-written last line off the file; it never guesses. (Decided, 2026-12-10; superseded by D51, 2026-12-11)
Every complete line of `jobs.log` ends in `\n`, so a last line with no `\n` was being written when the server was killed. It was never synced and never replied to (D14, D22), so nothing is lost by dropping it (D21).
- **`whole_lines(text)`** (private, pure) returns the text up to and including the last `\n`, or `""` if there is no `\n`. `load` parses only that part, so `lines()` can no longer mistake a half line for a whole one.
- **`load` also truncates the file** to that length (`OpenOptions::new().write(true)`, `set_len`, `sync_all`). Without this the next `append` would be glued onto the half line and make a broken line in the middle of the file, which the next start would refuse.
- **A half line that looks valid** (`take 1` with no `\n`) is cut too. A valid-looking line is not proof the whole command was written: `add 1 hello` could be a cut `add 1 hello world`.
- **Order: parse first, cut after.** If a complete line is bad, `load` returns the error and does not touch the file, so a person can look at the damaged log. The cut happens only when everything else is good.
- **Why in `load` and not in a separate function:** `load` is the only place that reads the file at startup, and a caller who forgot a second "repair" call would get the glued-line bug back. Cost: `load` writes to disk in one case, which the doc comment says.
- **Not covered:** a command that wrote several lines and was killed in the middle leaves its first lines in the file (they end in `\n`). They are valid changes and replay accepts them; the client never got a reply, so it will retry.

### D46. Restart is tested three ways: same state, a kill at every byte, and a real `kill -9`. (Decided, 2026-12-10; superseded by D52, 2026-12-11)
Step 27 checks the brief's promise, "kill it, restart it, nothing is lost", at three levels. Each one catches something the others can't.
- **Same state (`queue.rs`):** `check_replaying_the_changes_gives_back_the_same_state` runs a scenario through the real methods (add, take, confirm, expire to a retry, expire to dead), collects every change from `drain_changes`, replays them, and compares a `snapshot` of both queues: `next_id`, and `(id, payload, tries)` for waiting (in order), taken (sorted, a `HashMap` has no order) and dead. Deadlines are left out on purpose: they are new after a restart (D20). It lives in `queue.rs` because only that file can see the private fields (D29, D30). The scenario ends with a retried job in `waiting` behind another job, so putting a retried job at the front instead of the back makes the test fail (checked by breaking `apply` on purpose).
- **A kill at every byte (`main.rs`):** `check_restore_survives_a_kill_at_any_byte_of_the_log` writes a real log through `talk`, then for every length from 0 to the whole file writes that many bytes to a new file and requires `restore` to succeed. This is the "killed during a write" case of diagram 5, at every possible point, without needing real timing. The whole file must also give back the whole state.
- **A real `kill -9` (`scripts/restart.sh`):** starts the real server in a temp folder, sends commands, kills it with `kill -9` (it cannot catch that, so it cannot tidy up), starts it again in the same folder and checks the replies: a confirmed job stays confirmed, a taken job is still taken and can be confirmed, IDs keep going up. Then it appends a half line by hand, restarts, and checks the half line is cut and the file still ends in `\n`. Last, it appends a bad line and checks the server exits with code 1 and says "not starting". 16 checks.
- **Why a separate script and not part of `try.sh`:** `try.sh` takes 12 seconds because of the time limit and starts one server; this one starts four and kills three. Keeping them apart means either can run alone. The few helper functions are copied, not shared: two small scripts do not need a library.
- **Not covered:** the power cut. `sync_all` (D43) is what protects against it, and it cannot be tested without pulling the plug. `kill -9` only proves that what was written reaches the next start, since the operating system keeps the written bytes even when the process dies.

### D47. Jobs are stored as one file each, in a folder per state; this replaces `jobs.log`. (Decided, 2026-12-11)
`logs/queue/{waiting,taken,done,dead}/<id>.job`, relative to the folder the server starts in. Full design: `docs/superpowers/specs/2026-12-11-folder-storage-design.md`.
- **Why:** the mentors found one log of every change hard to read, and impossible to split once there are several queues. With folders, `ls` shows the queue's state and `cat` shows a job's story.
- `queue.rs` still records `Change`s (D41). `storage.rs` turns each one into a file move instead of a log line.
- When Part 5 is built, this replaces D17, D18, D44 and D45. D21's "refuse a damaged file" stays, now for a damaged `.job` file.
- **Rejected:** keeping `jobs.log` and writing the folders too (two records that can disagree after a crash); no queue in memory, reading the folders on every command (throws away `queue.rs`).

### D48. A `.job` file is plain text, one `key=value` per line. (Decided, 2026-12-11)
Keys, always in this order: `id`, `payload`, `tries`, `created`, `queued`, `taken`, `confirmed`. Read with `.lines()` + `split_once('=')`.
- **No escaping:** a payload arrives as one TCP line, so it never contains a newline (Q21).
- `queued` = when the job last entered `waiting/`; it is only used to order waiting jobs after a restart. `tries` keeps "dead after 3 tries" true across restarts.
- A missing key, an unknown key or a number that doesn't parse is an error.
- **Rejected:** JSON (escaping and a character-by-character parser); one space-separated line (hard to read).

### D49. `Instant` in memory, `SystemTime` in files. (Decided, 2026-12-11)
Deadlines stay `Instant` (D7). Only `storage.rs` reads `SystemTime` and writes whole seconds since 1970; an empty value means "hasn't happened yet". The queue never sees wall time, so D13 holds.
- Two jobs queued in the same second are ordered by id after a restart. That's harmless.

### D50. Move first, then update through a `.tmp` file; the folder is the truth. (Decided, 2026-12-11)
- A move is one `fs::rename`, so a job is always in exactly one folder.
- An update writes `<id>.tmp`, `sync_all()`s it, and renames it over `<id>.job`. A `.job` file is never half-written.
- Folders touched by a rename are synced too (`File::open(dir)?.sync_all()`). All of this happens before the reply (D14, D22), and a failed save still stops the server (D43).
- A crash between the move and the update leaves the job in the right folder with fields one step behind. The worst effect is one extra try.
- `Dead` records no time. `done/` keeps every finished job forever, for now.

### D51. Startup reads the folders; `Queue::restore` replaces `replay`. (Decided, 2026-12-11)
1. Create the folders. 2. Read every `*.job` file. If a file is broken, its `id=` doesn't match its name, or one id is in two folders, refuse to start and touch nothing (D21). Other files are ignored. 3. Only when everything read cleanly, delete leftover `*.tmp` files (the folder version of D45), so a refused start leaves the folders as the crash left them. 4. Build the queue: waiting sorted by `(queued, id)`, taken jobs with a fresh deadline (D20), dead as-is, `next_id` = the highest id in all four folders + 1 (D6, D23).
- `restore` takes plain `(id, payload, tries)` tuples, so `Job` and `Taken` stay private (D29, D30).
- **Rejected:** turning the folders back into a made-up list of `Change`s so `replay` could be kept. Faking the history to bring back `tries` is harder to explain than a short function.

### D52. Restart is tested three ways, now with folders: same state, a kill between any two steps, and a real `kill -9`. (Decided, 2026-12-11)
This replaces D46: same three levels, for the folders instead of `jobs.log`.
- **Same state (`main.rs`):** `check_restore_gives_back_the_state_after_a_restart` runs commands through `talk` into a temp folder, restores from it, and checks with `execute`: the confirmed job stays done, the taken job can still be confirmed, the waiting job is next, and IDs keep going up. `queue.rs` tests `restore` on its own (waiting order and tries kept, fresh deadline, a job with 3 tries goes dead on its next timeout, no changes recorded).
- **A kill between any two steps (`main.rs`):** `check_restore_survives_a_kill_between_any_two_steps` builds each crash state by hand: a job moved by Take, Confirm or Retry but not updated yet, and a half-written `.tmp` from Add. Startup must succeed every time, with the job in the folder it was moved to. This replaces "a kill at every byte": with `.tmp` + rename there are no half-written `.job` files left to test.
- **A real `kill -9` (`scripts/restart.sh`):** like D46, but it also checks the folders (`done/1.job` with a `confirmed=` time, `taken/2.job`, `waiting/3.job`), that a leftover `9.tmp` is deleted, and that a broken `.job` makes the server exit with code 1. 19 checks.
- `storage.rs` tests each piece (`.job` format, write through `.tmp`, moves, `load` refusing broken files, wrong ids and a job in two folders) in its own temp folder from `temp_dir(name)`.
- **Not covered:** the power cut, as in D46. The folder syncs (D50) protect against it, but only pulling the plug would prove it.

### D53. Job files are named `job_<id>.log`, temp files `job_<id>.tmp`. (Decided, 2026-12-11)
Replaces the `<id>.job` / `<id>.tmp` names of D47, D50 and D51; nothing else changes (same `key=value` text, D48).
- **Why:** the user's choice. The file is a job's log, its story from created to confirmed, and `job_7.log` reads as that.
- Two private helpers in `storage.rs`, `file_name(id)` and `tmp_name(id)`, are the only places the names are spelled out.
- **Startup:** only names that start with `job_` and end in `.log` are job files. `job_abc.log` is refused (D51); anything else, like `server.log` or a `README`, is ignored. Only `job_*.tmp` files are deleted; other `.tmp` files aren't ours.
- **No migration:** files with the old `<id>.job` names are ignored. Part 5 was only just finished, so there was no real data to carry over.

### D54. The server terminal prints one line per saved change, with the counts. (Decided, 2026-12-11)
Design: `docs/superpowers/specs/2026-12-11-event-log-design.md`.
- **Why:** for the demo (mentors see jobs move) and for debugging (the history, in order). Chosen over a live redrawn board, which loses the history.
- A new `monitor.rs` keeps its own counts and tries, updated from each `Change`, so `queue.rs` doesn't change and every line has the exact counts after that change.
- Printed only **after** the change is saved (like D14): the terminal never shows what the disk doesn't have.
- Times are UTC `HH:MM:SS`, because std has no time zones. Payloads are cut to 40 characters. Events go to stdout, errors to stderr.
- Plus: a startup summary line, a `listening on` line, and client connect/disconnect lines.

### D55. A `Makefile` holds the shortcuts for running and testing by hand. (Decided, 2026-12-11)
`make` alone lists them. Running: `build`, `server`, `fresh` (delete `logs/`, then start), `client` (`nc`), `crash` (`pkill -9 -x job_queue`). Looking: `status` (the jobs in each folder), `job ID=n` (one job's file). Faking crash leftovers, with the server stopped: `tmp`, `damage`, `repair`, `clean-logs`. Tests: `test`, `try`, `restart`, `check`.
- **Why:** the manual crash test was too much typing. The user knew `make` from Django projects, and it's already installed. It's a tool for running things, not a crate, so the std-only rule still holds.
- `server` runs `./target/debug/job_queue` directly, not `cargo run`, so `crash` kills the server itself. After a crash, make prints `*** ... Killed`; that's expected.
- **Rejected:** more `scripts/*.sh` (no single list of what exists); `just` (has to be installed); cargo aliases (they can only run cargo commands).

### D56. The demo: a worker cleans a dirty Netflix CSV into PostgreSQL; each job is a cleaning task. (Decided, 2026-12-11)
The input is a 50-row CSV of Netflix titles, dirty on purpose: nulls, numbers stored as text, and inconsistent country spellings (`US`, `USA`, `usA`…). A job's payload names a task (`add normalize_countries`), not a row. The worker takes the job, runs that task on the data, then confirms.
- **Why:** it shows the queue doing real work, with jobs that mentors can read in the server terminal (D54).

### D57. The data sits in a raw table in Postgres between tasks. (Decided, 2026-12-11)
The CSV is loaded once into a raw table, and the tasks work on the database, not on the file.
- **Why:** a task that crashes while rewriting a CSV leaves a broken file. A database change either happens completely or not at all, and SQL updates can safely run again.
- **Rejected:** rewriting the CSV file in each task.

### D58. Every task must be safe to run twice and must not depend on the order of the tasks. (Decided, 2026-12-11)
- **Why:** delivery is at-least-once (D2), so a job can run twice. A job that times out goes to the back of the line (D10), so tasks can run in any order.

### D59. The worker is written in Python. (Decided, 2026-12-11)
- **Why:** the std-only rule (no crates) is for the Rust server. What the user has to defend is the architecture, what happens at each step, and the Rust code. The worker is a client that only has to speak the text protocol (D33).

### D60. A late `confirm` says the job expired, not "not taken". (Decided, 2026-12-11)
`confirm` stays as it was and still returns `bool`. A new `pub fn is_expired(&self, id) -> bool` looks in `waiting`: a job there with `tries > 0` was handed out before, so it can only be back because its time ran out. When `confirm` returns `false`, `execute` asks `is_expired` and replies `error, reason: that job is expired and is waiting` if it says yes. The confirm is still rejected and nothing changes (D33): the job may already be with another worker.
- **Why:** a worker that was too slow should learn why its confirm failed. "Not taken" sounded as if the ID was wrong.
- **Why a second method and not the text:** the queue never sees text (D13, D33); `main` picks the words. `is_expired` only reads (`&self`), so `confirm` didn't have to change.
- **Rejected:** an `expired: bool` field on `Taken`: `expire` drops the `Taken` when it moves the job back, so the flag is gone before the late confirm arrives. A flag on `Job`: it would only repeat what `tries > 0` already says, and `storage` would have to save it. A `ConfirmOutcome` enum returned by `confirm`: works, but the user preferred keeping `confirm` as it was.
- **Why `tries > 0`:** a job that was only added is also in `waiting`, but it never timed out, so it still gets "not taken".
- **Not covered:** a job that expired and was taken again is in `taken`, so a late confirm from the first worker succeeds (at-least-once, D2). A job that went to `dead` still gets "not taken".

### D61. `raw_titles` is never changed; each clean column has exactly one owner task. (Decided, 2026-12-11)
Design: `docs/superpowers/specs/2026-12-11-netflix-cleaning-design.md`. Each task reads only `raw_titles` and writes only its own columns of `titles` (or its own table, `title_genres`), with an insert-or-update on `show_id`. There is no "load" task: `titles` fills up one column at a time as jobs finish.
- **Why:** a task's result depends only on the raw data, so running it twice writes the same values, and no two tasks share a column, so order can't matter. That's D58 by construction.
- **Rejected:** cleaning `raw_titles` in place plus a last `load` task that doesn't confirm until the others are done (it can use up its 3 tries and go dead, and "not confirming" ends up meaning "not yet"); one big `clean_all` job (one job means there's almost nothing to see in the demo).

### D62. Each task is one transaction: read raw → clean with pure functions → upsert → commit. (Decided, 2026-12-11)
- **Why:** a worker killed halfway leaves the tables as they were, so the retry starts clean. The pure `clean_*` functions can be tested without a database.

### D63. Loading the CSV into `raw_titles` is a setup step, not a job. (Decided, 2026-12-11)
- **Why:** every task needs the raw data, so a `load_raw` job would make every other job depend on it, against D58. The loader empties `raw_titles` and copies the CSV in, so running it twice is harmless.

### D64. A value that can't be fixed becomes NULL (number and date columns) or `Unknown` (text columns); it never stops the task. (Decided, 2026-12-11, Claude's call)
- **Why:** one bad cell shouldn't fail a whole job and send it toward `dead/`. Making a job fail on purpose to show `dead/` is an idea for later.
- Also Claude's calls in the design: the payload is only the task name (7 jobs); the CSV is written by hand with real titles; Python uses a `.venv` with `psycopg` 3; tests use `unittest`, and the database test uses its own `netflix_test` database.

### D65. The cleaning rules use pandas, on whole columns. (Decided, 2026-12-11, the user's call)
Amends D59 and D62. The worker is still Python, but a `clean_*` function now takes a pandas `Series` (a whole raw column) and returns a cleaned `Series`, instead of cleaning one value. It is still pure: no database, no files. A task reads its raw columns into a `DataFrame`, cleans them, and upserts the frame's rows (D61, D62).
- **Why:** it is how a data engineer would clean this data: vectorised `str` methods, `pd.to_datetime(errors="coerce")`, `pd.to_numeric(errors="coerce")`, nullable `Int64`. It also reads shorter than a loop and a `try/except` per value.
- **Dates are read month first:** `11/27/2019` is November 27. The CSV has this form, and Netflix's own export is month-first. An ambiguous `03/04/2021` is March 4. The formats are tried one by one (`%B %d, %Y`, `%Y-%m-%d`, `%m/%d/%Y`), not with `format="mixed"`, so the answer never depends on a guess.
- **Reading from the database:** `cursor.fetchall()` into `pd.DataFrame(rows, columns=...)`, not `pd.read_sql`. pandas only supports SQLAlchemy and sqlite3 connections, and warns (`UserWarning`) on a psycopg one.
- **Writing:** `NaN`, `NaT` and `pd.NA` become `None` before the insert, so they are stored as NULL (D64).
- Packages in `.venv`: `psycopg[binary]>=3.1` and `pandas>=2.2`. The tests still use `unittest`, with `pd.Series(...).tolist()` for the exact cases.
- **Rejected:** plain-Python loops (the user: "nobody cleans data in pure Python"); cleaning in SQL (rules are harder to test one by one); `pd.read_sql` through a SQLAlchemy engine (one more package for no gain).

### D66. The worker is a loop of `take` → `run_task` → `confirm`, one job at a time, on one connection. (Decided, 2026-12-11)
Design: `docs/superpowers/specs/2026-12-11-worker-loop-design.md`. The worker (`worker/worker.py`) connects once, asks for a job, runs `run_task(conn, payload)` with the payload as the task name, and sends `confirm <id>` only after the task returned. The server doesn't change.
- **Why:** it is the whole point of the queue: `take` hands out a job, `confirm` says it was finished. One job at a time because the server handles one client at a time (D15) and a task is one transaction (D62).
- **Not covered:** two workers at once (the "threads" extra); a task that takes longer than the 7 s limit (D26): its confirm is late and gets rejected (D60), the job runs again, which is safe because tasks can be repeated (D58).

### D67. A task that fails is not confirmed; the worker does no retrying of its own. (Decided, 2026-12-11, the user's call)
Any exception from `run_task` (unknown name, database down, a bug) is printed as `FAILED` and the loop goes on to the next `take`. The job stays in `taken/`, the 7 s limit runs out, the server puts it back in the line, and after 3 takes it goes to `dead/` (D4, D5).
- **Why:** the server already has retries and a dead folder; copying them into the worker would be two retry systems that can disagree. The server's terminal shows `RETRY` and `DEAD` lines (D54), which is a good demo of failure handling. The protocol has no "failed" reply anyway (D3).
- **Why not confirm failed jobs:** `confirm` means "done"; confirming a failure would delete the job for good.
- **Side effect:** a bad payload such as `add foo` is retried 3 times and ends in `dead/`; a good demo of the dead folder, and the worker never crashes on it.
- **Rejected:** the worker counting its own tries (a second counter next to `tries` in the server).

### D68. When the queue is empty the worker waits 1 second and asks again; `--drain` stops instead. (Decided, 2026-12-11, Claude's call)
`IDLE` is printed once per empty stretch, not once per second.
- **Why:** a real worker runs until stopped; polling once a second is cheap for a server this size and a new job is picked up within a second. `--drain` makes a demo or a test end by itself when the line is empty.
- **Rejected:** exit when empty by default (a worker that stops as soon as the producer is a little slow is useless); a longer or growing wait (more code and nothing to show for it).

### D69. The protocol words live in `worker/client.py`; the loop only sees Python values. (Decided, 2026-12-11, Claude's call)
`QueueClient` has `add(payload) -> id`, `take() -> (id, payload) | None`, `confirm(id)`. A rejected confirm (`error, reason: …`) raises `Rejected(reason)`; a connection that closed or a reply it doesn't know raises `ProtocolError`.
- **Why:** same split as the server (D12): one place knows the text, so a changed reply word (the "invalid command!" oddity in D33 showed that can happen) changes one file. The loop can be tested with a fake client, the client with a fake server in a thread, and neither needs the Rust server.
- **Why `Rejected` is not the same as `ProtocolError`:** a late confirm is a normal answer (D60): the worker prints `LATE` and goes on. A closed connection is not (D70).

### D70. If the server goes away, the worker stops with a message. (Decided, 2026-12-11, Claude's call)
A connection error or `ProtocolError` ends the loop with exit code 1. The job the worker was holding comes back through its time limit (D2).
- **Why:** reconnect logic is extra code, and a restart is one command (`make worker`); the server keeps its jobs on disk (D47), so nothing is lost.
- **Rejected:** retrying the connection forever (hides a wrong port).

## Open questions

None right now.
