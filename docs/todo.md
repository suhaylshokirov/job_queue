# To-do

Where I am and what I write next. Tick a box when it compiles **and** its tests pass.
Decisions referenced as D1, D2… are in [decisions.md](decisions.md).

**Now:** Parts 1 to 6 are done. Next: brainstorm several named queues (open question: one id counter for the whole server?), then threads for several clients, then the backend + worker demo.

---

## Part 1: The queue in memory (`src/queue.rs`)

No network, files or clock: the caller passes `now` in (D7, D13).

- [x] 1. `mod queue;` in `main.rs`
- [x] 2. `Job { id, payload, tries }`
- [x] 3. `Queue { next_id, waiting }`: only the fields needed so far
- [x] 4. `Queue::new()`: `next_id` starts at 1 (D24)
- [x] 5. First test: a new queue has an empty `waiting` and `next_id == 1`
      (`#[cfg(test)]`, `use super::*;`, `#[test]`, `assert_eq!`)
- [x] 6. `add(payload)`: decide first: `&self` or `&mut self`? `String` or `&str`? What does it return?
- [x] 7. Tests for `add`: first ID is 1; IDs go up (D6); jobs stay in the order they were added
- [x] 8. `Taken { job, deadline }` + `taken: HashMap<u64, Taken>` field (D8, D9)
- [x] 9. `take(now)`: front of `waiting` → `taken`, `tries` + 1 (D5); what if `waiting` is empty?
- [x] 10. Tests for `take`: oldest job first; empty queue; `tries` goes up
- [x] 11. `confirm(id)`: remove from `taken`, job is dropped; what if the ID isn't taken?
- [x] 12. Tests for `confirm`: known ID; unknown ID; confirming twice
- [x] 13. Decide what's `pub` (struct, methods) and what stays private (fields)

## Part 2: Time limits (still `src/queue.rs`)

- [x] 14. `dead: Vec<Job>` field
- [x] 15. `expire(now)`: expired taken jobs → back of `waiting`, or → `dead` after 3 tries (D4, D5, D10)
      Watch out: collect expired IDs first, then remove (can't remove while looping)
- [x] 16. Tests with fake time (`now + Duration`): expires at the limit; not before; dead after 3 tries; goes to the back

## Part 3: Talking over TCP (`src/protocol.rs`, `src/main.rs`)

The command text is our own design (D33). Address and port: `127.0.0.1:4747` (D34).

- [x] 17. `protocol.rs`: turn a line of text into a command (and a reply into text)
- [x] 18. Tests for parsing, including bad input
- [x] 19. `main.rs`: listen, accept one client at a time (D15), read lines, call the queue, write the reply
- [x] 20. Call `expire(Instant::now())` at the start of each command (D4)
- [x] 21. A broken connection ends only that client, never the server; no `unwrap()` on socket I/O (D16)
- [x] 22. Try it by hand with `nc` (and write our own test script)

## Part 4: Surviving a restart (`src/storage.rs`)

- [x] 23. The queue reports what changed; write one line per change to `jobs.log` (D13, D17, D18)
- [x] 24. Save, then `sync_all()`, **then** reply (D14, D22)
- [x] 25. Replay `jobs.log` on startup (D19, D20); rebuild `next_id` (D23)
- [x] 26. Half-written last line: cut it off; any other bad line: refuse to start (D21, D45)
- [x] 27. Tests: replay gives back the same state; kill the server and restart it
      (`queue.rs` snapshot test, `main.rs` kill-at-any-byte test, `scripts/restart.sh`: D46)

## Part 5: A folder per state (`src/storage.rs`, D47 to D51)

Plan: [folder storage plan](superpowers/plans/2026-12-11-folder-storage.md). Layout: `logs/queue/{waiting,taken,done,dead}/job_<id>.log` (named `<id>.job` until step 34).

- [x] 28. The `.job` text format: `SavedJob`, `to_text`, `parse_text` (D48)
- [x] 29. Write a job through `<id>.tmp` + rename; move a job between folders; sync the folders (D50)
- [x] 30. `Storage::open` makes the four folders; `append` turns each `Change` into a move + update (D47, D50)
- [x] 31. `load` reads the folders back: deletes `.tmp` files, refuses broken files, sorts waiting, finds `next_id` (D51)
- [x] 32. `Queue::restore` replaces `replay`; startup uses the folders; `jobs.log` code is deleted (D51)
- [x] 33. `restart.sh` checks the folders after `kill -9`; diagram 05 and decisions updated
- [x] 34. Job files are named `job_<id>.log` (temp: `job_<id>.tmp`) instead of `<id>.job` (D53)

## Part 6: The server terminal shows what happens (D54)

Plan: [event log plan](superpowers/plans/2026-12-11-event-log.md).

- [x] 35. `monitor.rs`: turn each change into a line with the counts (UTC clock, payload cut at 40)
- [x] 36. `Loaded` gains `done`; `Monitor::from_loaded`
- [x] 37. `main` prints the startup, connect/disconnect and event lines, after the save and before the reply
- [x] 38. `Makefile` shortcuts for running, crashing and checking by hand; `make` lists them (D55)

## Optional extras

- [ ] Several clients at once with threads
- [ ] Delayed / scheduled jobs

---

## Open questions

None right now. See [decisions.md](decisions.md).
