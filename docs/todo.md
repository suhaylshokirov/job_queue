# To-do

Where I am and what I write next. Tick a box when it compiles **and** its tests pass.
Decisions referenced as D1, D2… are in [decisions.md](decisions.md).

**Now:** Part 8 is done. Try the demo yourself: `make fresh` in one terminal, then `make db-load db-reset seed worker-drain` in another. Next: several named queues, threads for several clients. Parts 1 to 7 are done. Later: several named queues, threads for several clients.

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

## Part 7: The Netflix cleaning demo (`data/`, `sql/`, `worker/`, D56 to D64)

Plan (exact test cases and names): [Netflix cleaning plan](superpowers/plans/2026-12-11-netflix-cleaning.md).
Design: [Netflix cleaning design](superpowers/specs/2026-12-11-netflix-cleaning-design.md).
Nothing in `src/` changes. The worker is Python (D59) and cleans with pandas (D65); Claude writes it and explains each step.

Rules for every task:
- It reads only `raw_titles`, which never changes, and writes only the columns it owns (D61).
- It runs as one transaction (D62). The connection is opened with `autocommit=True`, so that
  `conn.transaction()` really commits instead of only making a savepoint.
- A value that can't be fixed becomes NULL (numbers, dates) or `Unknown` (text) (D64).

Which task owns which columns:

| Task | Owns |
|---|---|
| `fill_nulls` | `title`, `director`, `rating` |
| `normalize_type` | `type` |
| `normalize_countries` | `country` |
| `parse_dates` | `date_added` |
| `fix_release_year` | `release_year` |
| `parse_duration` | `duration_minutes`, `seasons` |
| `split_genres` | the `title_genres` table |

- [x] 39. **The dirty CSV** (`data/netflix_titles.csv`, `worker/test_csv.py`)
  - [x] Test first: the 10 columns in order (`show_id,type,title,director,country,date_added,release_year,rating,duration,listed_in`),
        rows `s1` to `s50`, one country per row, every kind of dirt appears at least once
  - [x] Write the 50 rows by hand: real titles, mostly clean, dirty on purpose (`usA`, `'2019`, `90min`, `N/A`…),
        quotes around values with commas, no newlines inside a value
  - [x] `python3 -m unittest discover -s worker -v` → 4 tests OK
- [x] 40. **Tables and the one-time loader** (`sql/schema.sql`, `worker/db.py`, `worker/load_raw.py`, `worker/test_load.py`)
  - [x] Once, by hand: `sudo -u postgres createuser --createdb vntrxz`
  - [x] `.venv` with `psycopg[binary]>=3.1` and `pandas>=2.2` (D65); `.gitignore` gets `.venv/` and `__pycache__/`
  - [x] `make venv`, `make db-setup` (creates `netflix` and `netflix_test`), `make db-load`
  - [x] `sql/schema.sql`: `raw_titles` (all TEXT), `titles` (typed, `show_id` primary key), `title_genres` (`show_id`, `genre`)
  - [x] `db.py`: `connect(dbname=None)` (`$DATABASE_URL`, else `dbname=netflix`), `create_tables`, `reset_clean`, `CSV_PATH`
  - [x] `load_raw(conn) -> int`: in one transaction, empty `raw_titles` and COPY the CSV in (file opened in binary mode)
  - [x] Tests (in `netflix_test`): 50 rows; loading twice is still 50; raw values kept as they are; `reset_clean` leaves raw alone
- [x] 41. **The cleaning rules with pandas** (`worker/clean.py`, `worker/test_clean.py`, D65)
  - [x] Tests first, exact cases, each function takes and returns a `pd.Series`: `blank_mask`, `clean_title`, `clean_director`, `clean_rating`, `clean_type`,
        `clean_country`, `clean_date`, `clean_year`, `clean_duration`, `clean_genres`
  - [x] Write them (vectorised, no row loops): country lookup (`COUNTRY_ALIASES`, unknown spellings title-cased, so `south korea` → `South Korea`); three date formats (`11/27/2019` is month first);
        `'2019` / `2019.0` → `2019`; `90min` → (90, None), `3 Seasons` → (None, 3); genres split, trimmed, no repeats or empty pieces
  - [x] Run the rules over the real CSV: only the deliberate `unknown` year may come out as None
- [x] 42. **The 7 tasks** (`worker/tasks.py`, `worker/run_task.py`, `worker/test_tasks.py`)
  - [x] Tests first: each task writes only its columns; countries normalized; `split_genres` works on an empty `titles`;
        **every task twice, shuffled, gives the same tables as once in order (D58)**; empty raw → 0 rows; unknown task → `ValueError`
  - [x] `tasks.py`: the 7 tasks, `TASKS`, `run_task(conn, name)`; insert-or-update on `show_id`
  - [x] `run_task.py <name>` prints `<name>: 50 rows` (or says to run `make db-load`)
  - [x] `make task NAME=...`, `make db-show`, `make db-reset`, `make test-worker`
  - [x] By hand: run the tasks in any order and watch `make db-show` fill up, one column at a time
  - [x] Diagram `docs/diagrams/06-cleaning-tasks.md`: CSV → `raw_titles` → 7 arrows into the columns each task owns

## Part 8: The worker loop over TCP (`worker/`, D66 to D70)

Plan: [worker loop plan](superpowers/plans/2026-12-11-worker-loop.md).
Design: [worker loop design](superpowers/specs/2026-12-11-worker-loop-design.md).
Nothing in `src/` changes. A failed task is not confirmed; the server's time limit does the retrying (D67).

- [x] 43. **The TCP client** (`worker/client.py`, `worker/test_client.py`, D69)
  - [x] Tests first, against a fake server in a thread: `add`, `take` (a job, with spaces in the payload, and `empty`), `confirm` (ok and rejected), a closed connection, an unknown reply
  - [x] `QueueClient` with `add`, `take`, `confirm`, `close`; `Rejected` and `ProtocolError`
- [x] 44. **The loop** (`worker/worker.py`, `worker/test_worker.py`, D66 to D68, D70)
  - [x] Tests first, with a fake client and `netflix_test`: done, unknown task, task raises, late confirm, idle, `--drain` stops, no drain waits 1 s
  - [x] `work_once`, `run`, `main` (`--host`, `--port`, `--drain`); one line per event
- [x] 45. **Seeding and shortcuts** (`worker/enqueue.py`, `Makefile`, `scripts/worker.sh`)
  - [x] `make seed`, `make worker`, `make worker-drain`, `make worker-try` (`scripts/worker.sh`: real server + worker + one bad job, 8 checks, about 25 s)
  - [x] By hand: server in one terminal, `make seed` then `make worker-drain` in another; watch `make status` and `make db-show`
- [x] 46. **Documentation**
  - [x] Diagrams `07-worker-loop.md` and `08-whole-system.md` (every piece on one page)

Next part: several named queues, threads for several clients.

## Optional extras

- [ ] Several clients at once with threads
- [ ] Delayed / scheduled jobs

---

## Open questions

None right now. See [decisions.md](decisions.md).
