# To-do

Where I am and what I write next. Tick a box when it compiles **and** its tests pass.
Decisions referenced as D1, D2… are in [decisions.md](decisions.md).

**Now:** Part 1, step 11: `confirm(id)`: remove from `taken`, job is dropped; what if the ID isn't taken?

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
- [ ] 11. `confirm(id)`: remove from `taken`, job is dropped; what if the ID isn't taken?
- [ ] 12. Tests for `confirm`: known ID; unknown ID; confirming twice
- [ ] 13. Decide what's `pub` (struct, methods) and what stays private (fields)

## Part 2: Time limits (still `src/queue.rs`)

- [ ] 14. `dead: Vec<Job>` field
- [ ] 15. `expire(now)`: expired taken jobs → back of `waiting`, or → `dead` after 3 tries (D4, D5, D10)
      Watch out: collect expired IDs first, then remove (can't remove while looping)
- [ ] 16. Tests with fake time (`now + Duration`): expires at the limit; not before; dead after 3 tries; goes to the back

## Part 3: Talking over TCP (`src/protocol.rs`, `src/main.rs`)

**Blocked:** needs the exact command text from the mentors.

- [ ] 17. `protocol.rs`: turn a line of text into a command (and a reply into text)
- [ ] 18. Tests for parsing, including bad input
- [ ] 19. `main.rs`: listen, accept one client at a time (D15), read lines, call the queue, write the reply
- [ ] 20. Call `expire(Instant::now())` at the start of each command (D4)
- [ ] 21. A broken connection ends only that client, never the server; no `unwrap()` on socket I/O (D16)
- [ ] 22. Run the mentors' test scripts

## Part 4: Surviving a restart (`src/storage.rs`)

- [ ] 23. The queue reports what changed; write one line per change to `jobs.log` (D13, D17, D18)
- [ ] 24. Save, then `sync_all()`, **then** reply (D14, D22)
- [ ] 25. Replay `jobs.log` on startup (D19, D20); rebuild `next_id` (D23)
- [ ] 26. Half-written last line: cut it off; any other bad line: refuse to start (D21)
- [ ] 27. Tests: replay gives back the same state; kill the server and restart it

## Optional extras

- [ ] Several clients at once with threads
- [ ] Delayed / scheduled jobs

---

## Waiting on the mentors

See *Open questions* in [decisions.md](decisions.md): the command text, the reply when
nothing is waiting, the reply for an unknown confirm, the time limit, the address and port,
and where `jobs.log` lives.
