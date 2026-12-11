# Folder-per-state storage Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **This project's workflow:** each task is one `docs/todo.md` step (28 to 33). Claude writes the
> step's code and explains it line by line, then the user rewrites it from a blank file. A task
> is ticked in `todo.md` only when it compiles and its tests pass.

**Goal:** Replace `jobs.log` with `logs/queue/{waiting,taken,done,dead}/<id>.job` files (plain `key=value` text) while keeping every Part 4 guarantee.

**Architecture:** `queue.rs` keeps recording `Change`s (D41). `storage.rs` turns each one into a file move, plus an update written through a `.tmp` file and a rename (D50). Startup reads the folders back (`storage::load`) and rebuilds the queue with a new `Queue::restore` that replaces `replay` (D51).

**Tech Stack:** Rust 2024, standard library only (`std::fs`, `std::path`, `std::time::SystemTime`).

**Spec:** `docs/superpowers/specs/2026-12-11-folder-storage-design.md` (decisions D47 to D51 in `docs/decisions.md`).

## Global Constraints

- No crates. `Cargo.toml` `[dependencies]` stays empty.
- Folder: `logs/queue`, relative to the folder the server starts in. The four state folders are `waiting`, `taken`, `done` and `dead`.
- File name `<id>.job`; temp file `<id>.tmp` in the **same** folder.
- Keys, written in exactly this order: `id`, `payload`, `tries`, `created`, `queued`, `taken`, `confirmed`. Times are whole seconds since `UNIX_EPOCH`; `taken`/`confirmed` are empty until they happen.
- Every write: `sync_all()` the file, rename, then `sync_all()` each folder the rename touched. All before the reply (D14, D22). A failed save still stops the server (D43).
- The protocol, `protocol.rs`, `execute` and `scripts/try.sh` don't change.
- Same code style as today: short functions, `match`, `split_once`, `parse`, `?`, a comment on every non-obvious line, and test names `check_...`.
- Commits: one per task. **No `Co-Authored-By` trailer** (user's rule). Don't push until Part 5 is done, and then only with the user's go-ahead.

## Review Focus

1. **A payload with leading, trailing or doubled spaces, or an `=` in it** (`add  a = b `), must come back byte for byte after a restart. Never `trim()` the value. Tested in Task 1.
2. **One command can cause several changes on the same job**: `expire` retries job 1, then `take` takes it again in the same command (`[Retry(1), Take(1)]`). Each change must read the file where the previous change left it. Tested in Task 3.
3. **The server started in a fresh folder** has no `logs/` at all; `Storage::open` must create all four folders. Tested in Task 3.
4. **Stray files in a state folder** (a `README`, an editor's `.7.job.swp`) are ignored, but a `.job` whose name isn't a number (`abc.job`) is refused. Tested in Task 4.
5. **A restored taken job keeps its `tries`**: with `tries=3`, its next expiry sends it to `dead`, not back to `waiting`. Tested in Task 5.

---

### Task 1 (step 28): The `.job` text format

**Files:**
- Modify: `src/storage.rs`. Add next to the old code; the old `jobs.log` code stays until Task 5.

**Interfaces:**
- Produces (all private to `storage.rs`):
  ```rust
  #[derive(Debug, PartialEq)]
  struct SavedJob { id: u64, payload: String, tries: u32,
                    created: u64, queued: u64, taken: Option<u64>, confirmed: Option<u64> }
  fn to_text(job: &SavedJob) -> String
  fn parse_text(text: &str) -> Result<SavedJob, String>
  ```

- [ ] **Step 1: Write the failing tests** in `storage.rs`'s `tests` module:

```rust
fn sample() -> SavedJob {
    SavedJob { id: 7, payload: String::from("send welcome email"), tries: 1,
               created: 100, queued: 100, taken: Some(103), confirmed: None }
}

#[test]
fn check_to_text_writes_one_key_per_line() {
    assert_eq!(to_text(&sample()),
        "id=7\npayload=send welcome email\ntries=1\ncreated=100\nqueued=100\ntaken=103\nconfirmed=\n");
}

#[test]
fn check_text_parses_back_into_the_same_job() {
    assert_eq!(parse_text(&to_text(&sample())), Ok(sample()));
}

#[test]
fn check_payload_keeps_equals_and_spaces() {
    let mut job = sample();
    job.payload = String::from(" a = b  c ");
    assert_eq!(parse_text(&to_text(&job)).unwrap().payload, " a = b  c ");
}

#[test]
fn check_parse_text_refuses_bad_files() {
    let good = to_text(&sample());
    assert!(parse_text(&good.replace("tries=1\n", "")).is_err());           // missing key
    assert!(parse_text(&format!("{good}colour=red\n")).is_err());           // unknown key
    assert!(parse_text(&good.replace("tries=1", "tries=one")).is_err());    // bad number
    assert!(parse_text(&good.replace("created=100", "created=")).is_err()); // created can't be empty
    assert!(parse_text("id 7\n").is_err());                                 // no '='
}
```

- [ ] **Step 2: Run the tests to check they fail.** Run: `cargo test storage`. Expected: compile error, `to_text` / `SavedJob` not found.

- [ ] **Step 3: Implement `SavedJob`, `to_text` and `parse_text`.** `to_text` uses `format!`, with an empty string for `None`. `parse_text` sets each field to `None` first (as local `Option`s), loops over `text.lines()`, splits each with `split_once('=')`, matches on the key, and at the end turns each missing required key into `Err("missing key 'tries'")`-style messages. A small private `parse_number(key, value) -> Result<u64, String>` keeps the `match` short. Empty `taken=`/`confirmed=` → `None`.

- [ ] **Step 4: Run the tests to check they pass.** Run: `cargo test storage`. Expected: all pass. Dead-code warnings for the new functions are expected until Task 3.

- [ ] **Step 5: Tick step 28 in `docs/todo.md`, then commit**
```bash
git add src/storage.rs docs/todo.md
git commit -m "feat: a job saves as key=value lines and reads back the same (D48)"
```

### Task 2 (step 29): Writing and moving one file safely

**Files:**
- Modify: `src/storage.rs`

**Interfaces:**
- Consumes: `SavedJob`, `to_text`, `parse_text` (Task 1).
- Produces (private):
  ```rust
  fn sync_dir(dir: &Path) -> io::Result<()>                      // File::open(dir)?.sync_all()
  fn write_job(dir: &Path, job: &SavedJob) -> io::Result<()>     // <id>.tmp, sync, rename to <id>.job, sync_dir
  fn read_job(path: &Path) -> io::Result<SavedJob>               // read_to_string + parse_text; bad text → InvalidData naming the path
  fn move_job(from: &Path, to: &Path, id: u64) -> io::Result<()> // rename from/<id>.job → to/<id>.job, sync both dirs
  #[cfg(test)] pub fn temp_dir(name: &str) -> String              // fresh empty folder in env::temp_dir(), "job_queue_test_<name>"
  ```

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn check_write_job_then_read_it_back() {
    let dir = PathBuf::from(temp_dir("write_read"));
    write_job(&dir, &sample()).unwrap();
    assert_eq!(read_job(&dir.join("7.job")).unwrap(), sample());
}

#[test]
fn check_write_job_leaves_no_tmp_file() {
    let dir = PathBuf::from(temp_dir("no_tmp"));
    write_job(&dir, &sample()).unwrap();
    assert!(!dir.join("7.tmp").exists());
}

#[test]
fn check_writing_again_replaces_the_file() {
    let dir = PathBuf::from(temp_dir("replace"));
    write_job(&dir, &sample()).unwrap();
    let mut job = sample();
    job.tries = 2;
    write_job(&dir, &job).unwrap();
    assert_eq!(read_job(&dir.join("7.job")).unwrap().tries, 2);
}

#[test]
fn check_move_job_changes_folder() {
    let base = PathBuf::from(temp_dir("move"));
    let (from, to) = (base.join("waiting"), base.join("taken"));
    fs::create_dir_all(&from).unwrap();
    fs::create_dir_all(&to).unwrap();
    write_job(&from, &sample()).unwrap();

    move_job(&from, &to, 7).unwrap();

    assert!(!from.join("7.job").exists());
    assert_eq!(read_job(&to.join("7.job")).unwrap(), sample());
}

#[test]
fn check_read_job_names_the_broken_file() {
    let dir = PathBuf::from(temp_dir("broken"));
    fs::write(dir.join("7.job"), "id=7\n").unwrap();
    let error = read_job(&dir.join("7.job")).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("7.job"), "got: {error}");
}
```

- [ ] **Step 2: Run the tests to check they fail.** Run: `cargo test storage`. Expected: compile error, `write_job` not found.
- [ ] **Step 3: Implement the five functions above.** `temp_dir` does `remove_dir_all` (ignore its error) then `create_dir_all`, the folder version of `temp_log`.
- [ ] **Step 4: Run the tests to check they pass.** Run: `cargo test storage`. Expected: all pass.
- [ ] **Step 5: Tick step 29, then commit**
```bash
git add src/storage.rs docs/todo.md
git commit -m "feat: a job file is written through a .tmp and a rename, and moves between folders (D50)"
```

### Task 3 (step 30): `Storage` writes changes as file moves

**Files:**
- Modify: `src/storage.rs`. Replace `Storage { file }`, `open` and `append`, and delete `to_line`. Delete every old test that writes `jobs.log` through `Storage`: `check_every_change_has_its_line`, `check_append_writes_one_line_per_change`, `check_reopening_adds_to_the_end`, `check_appending_no_changes_writes_nothing`, `check_append_reports_a_failed_write`, `check_load_reads_back_what_append_wrote` and `check_the_next_append_after_a_cut_starts_on_a_clean_line`. Two of them come back below in their folder versions. `check_every_line_parses_back_into_its_change` builds its lines by hand, not with `to_line`, so it stays until Task 5.
- Modify: `src/main.rs`. `LOG_FILE` → `const LOG_DIR: &str = "logs/queue";` (the comment says it's relative to the start folder, D34). `check_handle_client_answers_every_line` and `check_handle_client_drops_a_half_sent_line` use `storage::temp_dir`. Rewrite `check_handle_client_saves_changes_to_the_log` as `check_handle_client_saves_changes_to_the_folders`. Delete `check_restore_does_not_write_the_replayed_changes_again` and `check_restore_survives_a_kill_at_any_byte_of_the_log`: they write `jobs.log` through `Storage`, and Task 5 replaces them. `restore` still uses the old `load`/`replay` until Task 5: give it its own `const OLD_LOG_FILE: &str = "jobs.log";` for that one task. **Between Tasks 3 and 5, restarts lose jobs** (startup reads `jobs.log` while commands write folders). That's expected; `restart.sh` isn't run until Task 6.

**Interfaces:**
- Consumes: Task 2's functions.
- Produces:
  ```rust
  pub struct Storage { dir: PathBuf }
  pub fn open(dir: &str) -> io::Result<Storage>                // create_dir_all for waiting, taken, done, dead
  pub fn append(&mut self, changes: &[Change]) -> io::Result<()> // same name and signature as today
  fn now_secs() -> u64                                         // SystemTime::now().duration_since(UNIX_EPOCH), as_secs; before 1970 → 0
  ```
  `append` follows the spec's table, one change after another:
  - `Add` → `write_job(waiting, …)` with `tries 0`, `created = queued = now`.
  - `Take` → `move_job(waiting → taken)`, read it, `tries += 1`, `taken = Some(now)`, `write_job(taken, …)`.
  - `Retry` → move `taken → waiting`, `queued = now`.
  - `Dead` → move `taken → dead`, nothing else.
  - `Confirm` → move `taken → done`, `confirmed = Some(now)`.

- [ ] **Step 1: Write the failing tests** (`storage.rs`). Use a helper `fn job_in(dir: &str, folder: &str, id: u64) -> SavedJob` that reads `<dir>/<folder>/<id>.job`.

```rust
#[test]
fn check_open_creates_the_four_folders() {
    let dir = temp_dir("open");
    Storage::open(&dir).unwrap();
    for folder in ["waiting", "taken", "done", "dead"] {
        assert!(Path::new(&dir).join(folder).is_dir(), "{folder} missing");
    }
}

#[test]
fn check_add_writes_a_waiting_job() {
    let dir = temp_dir("add");
    Storage::open(&dir).unwrap().append(&[Change::Add(1, String::from("a b"))]).unwrap();
    let job = job_in(&dir, "waiting", 1);
    assert_eq!((job.payload.as_str(), job.tries, job.taken, job.confirmed), ("a b", 0, None, None));
    assert_eq!(job.created, job.queued);
}

#[test]
fn check_take_moves_the_job_and_counts_a_try() {
    let dir = temp_dir("take");
    let mut storage = Storage::open(&dir).unwrap();
    storage.append(&[Change::Add(1, String::from("a")), Change::Take(1)]).unwrap();
    assert!(!Path::new(&dir).join("waiting/1.job").exists());
    let job = job_in(&dir, "taken", 1);
    assert_eq!(job.tries, 1);
    assert!(job.taken.is_some());
}

#[test]
fn check_confirm_moves_to_done_with_a_time() {
    // Add, Take, Confirm → done/1.job with confirmed = Some(..), nothing left in taken/
}

#[test]
fn check_retry_goes_back_to_waiting_and_dead_goes_to_dead() {
    // Add(1), Add(2), Take(1), Take(2), Retry(1), Dead(2)
    // → waiting/1.job (tries 1, queued >= created), dead/2.job (tries 1)
}

#[test]
fn check_retry_then_take_in_one_command() {
    // Add(1), Take(1), then append(&[Retry(1), Take(1)]) → taken/1.job with tries 2
}

#[test]
fn check_appending_no_changes_writes_nothing() {
    // append(&[]) → all four folders still empty
}

#[test]
fn check_append_reports_a_failed_write() {
    let dir = temp_dir("failed_write");
    let mut storage = Storage::open(&dir).unwrap();
    fs::remove_dir_all(Path::new(&dir).join("waiting")).unwrap(); // nowhere to write
    assert!(storage.append(&[Change::Add(1, String::from("a"))]).is_err());
}
```

In `main.rs`, the rewritten test sends `"add resize cat.png\ntake\nbogus\nconfirm 9\nconfirm 1\n"` and checks that `done/1.job` exists and that `waiting/` and `taken/` are empty.

- [ ] **Step 2: Run the tests to check they fail.** Run: `cargo test`. Expected: compile errors in `storage.rs`, plus the new `main.rs` test.
- [ ] **Step 3: Implement `Storage`, `open`, `append` and `now_secs`.** Use one private `fn` per change if `append`'s `match` grows past a few lines each.
- [ ] **Step 4: Run all the tests, then `try.sh`.** Run: `cargo test && ./scripts/try.sh`. Expected: all pass, and `try.sh` passes unchanged.
- [ ] **Step 5: Add `logs/` to `.gitignore`, tick step 30, then commit**
```bash
git add src/storage.rs src/main.rs .gitignore docs/todo.md
git commit -m "feat: every change moves a job file between the state folders (D47, D50)"
```

### Task 4 (step 31): `load` reads the folders back

**Files:**
- Modify: `src/storage.rs`. Add the new `load` under a temporary name, `load_folders`; Task 5 renames it to `load` when the old one goes.

**Interfaces:**
- Consumes: `read_job` (Task 2).
- Produces:
  ```rust
  pub struct Loaded {
      pub waiting: Vec<(u64, String, u32)>, // sorted by (queued, id)
      pub taken: Vec<(u64, String, u32)>,   // any order
      pub dead: Vec<(u64, String, u32)>,    // any order
      pub next_id: u64,                     // highest id in all four folders + 1; 1 if none
  }
  pub fn load_folders(dir: &str) -> io::Result<Loaded>
  ```
  Order: create the four folders → delete every `*.tmp` in each → read every `*.job` → refuse (`InvalidData`, message naming the file) a broken file, a name that isn't `<number>.job`, an `id=` that doesn't match the name, or one id in two folders (the message names both folders) → sort waiting → build `Loaded`. Ignore files that end in neither `.job` nor `.tmp`. If anything is refused, nothing is deleted: do the `.tmp` cleanup only after every `.job` has read cleanly.

- [ ] **Step 1: Write the failing tests.** Write the files with `Storage::append` where possible, or by hand with `fs::write` + `to_text` for crash states.

```rust
#[test]
fn check_load_gives_back_what_append_wrote() {
    // Add 1,2,3; Take 1; Confirm 1; Take 2  → waiting [(3,..)], taken [(2,..,1)], dead [], next_id 4
}

#[test]
fn check_load_orders_waiting_by_queued_then_id() {
    // hand-written: waiting/5.job queued=10, waiting/2.job queued=20, waiting/9.job queued=10
    // → waiting ids [5, 9, 2]
}

#[test]
fn check_load_counts_done_for_next_id() {
    // only done/8.job → next_id 9, all lists empty
}

#[test]
fn check_load_of_a_new_folder_is_empty() {
    // temp_dir with nothing in it → all lists empty, next_id 1, and the four folders now exist
}

#[test]
fn check_load_deletes_leftover_tmp_files() {
    // waiting/4.tmp containing "id=4\npay" → load ok, 4.tmp gone, job 4 not in waiting
}

#[test]
fn check_load_ignores_other_files_but_refuses_bad_job_names() {
    // waiting/README → ignored (load ok); then waiting/abc.job → Err(InvalidData)
}

#[test]
fn check_load_refuses_a_broken_file_and_touches_nothing() {
    // waiting/1.job = "id=1\n", waiting/2.tmp present → Err naming "1.job"; 2.tmp still exists
}

#[test]
fn check_load_refuses_a_wrong_id_and_a_job_in_two_folders() {
    // waiting/3.job with id=4 → Err; separately: waiting/5.job and taken/5.job → Err
}
```

- [ ] **Step 2: Run the tests to check they fail.** Run: `cargo test storage`. Expected: compile error, `load_folders` not found.
- [ ] **Step 3: Implement `Loaded` and `load_folders`.** `fs::read_dir` per folder; check names with `strip_suffix(".job")` / `ends_with(".tmp")` and `parse::<u64>()`. Use a private `fn read_folder(path: &Path) -> io::Result<Vec<SavedJob>>` called once per state folder. Catch duplicate ids with a `HashMap<u64, &str>` (id → folder name).
- [ ] **Step 4: Run the tests to check they pass.** Run: `cargo test`. Expected: all pass.
- [ ] **Step 5: Tick step 31, then commit**
```bash
git add src/storage.rs docs/todo.md
git commit -m "feat: startup can read the state folders back, deleting leftover .tmp files (D51)"
```

### Task 5 (step 32): Startup uses the folders; `restore` replaces `replay`

**Files:**
- Modify: `src/queue.rs`. Add `restore`. Delete `replay`, `apply` and the `check_replay_*` tests, plus `check_replaying_the_changes_gives_back_the_same_state`. The `summary`/`snapshot` helpers stay if a new test uses them; otherwise delete them.
- Modify: `src/storage.rs`. Delete the old `load`, `parse_line`, `parse_id`, `whole_lines`, `temp_log` and their tests. Rename `load_folders` → `load`.
- Modify: `src/main.rs`. `restore(dir, now)` = `storage::load(dir)` + `Queue::restore`. Remove `OLD_LOG_FILE`. Messages say `{LOG_DIR}`. Replace the four `check_restore_*` tests.

**Interfaces:**
- Consumes: `storage::load(dir: &str) -> io::Result<Loaded>` (Task 4, renamed).
- Produces:
  ```rust
  // queue.rs
  pub fn restore(waiting: Vec<(u64, String, u32)>, taken: Vec<(u64, String, u32)>,
                 dead: Vec<(u64, String, u32)>, next_id: u64, now: Instant) -> Queue
  // main.rs (signature unchanged in shape)
  fn restore(dir: &str, now: Instant) -> Result<Queue, String>
  ```
  `restore` keeps `waiting`'s order, gives every taken job `now + TIME_LIMIT` (D20) and records no changes.

- [ ] **Step 1: Write the failing tests**

`queue.rs`:
```rust
#[test]
fn check_restore_keeps_waiting_order_and_tries() {
    let now = Instant::now();
    let mut queue = Queue::restore(
        vec![(5, String::from("e"), 1), (2, String::from("b"), 0)],
        vec![(3, String::from("c"), 2)], vec![(4, String::from("d"), 3)], 6, now);
    assert_eq!(queue.take(now), Some((5, String::from("e"))));
    assert_eq!(queue.waiting[0].id, 2);
    assert_eq!(queue.dead[0].id, 4);
    assert_eq!(queue.add(String::from("new")), 6);
}

#[test]
fn check_restore_gives_taken_jobs_a_fresh_deadline() {
    // taken (3,"c",1) at `now` → taken[&3].deadline == now + TIME_LIMIT
}

#[test]
fn check_restored_job_with_three_tries_goes_dead() {
    // taken (3,"c",3) → expire(now + TIME_LIMIT) → dead has job 3, waiting is empty
}

#[test]
fn check_restore_records_no_changes() {
    // any restore → drain_changes() is empty
}
```

`main.rs`:
```rust
#[test]
fn check_restore_gives_back_the_state_after_a_restart() {
    // talk "add first\nadd second job\ntake\nconfirm 1\ntake\nadd third\n" into temp_dir("restart")
    // restore(dir) → take = job 3 "third"; confirm 2 = Confirmed; add new = Added(4)
}

#[test]
fn check_restore_survives_a_kill_between_any_two_steps() {
    // Hand-built crash states, each in its own temp_dir; restore must be Ok for each:
    //  - taken/2.job with tries=0, taken= (moved by Take, not updated) → confirm 2 = Confirmed
    //  - done/1.job with confirmed= empty (moved by Confirm, not updated) → add = Added(2)
    //  - waiting/1.job with an old queued (moved by Retry, not updated) → take = job 1
    //  - waiting/3.tmp with half a file and no 3.job (killed during Add) → take = Empty, 3.tmp gone
}

#[test]
fn check_restore_refuses_a_damaged_folder() {
    // waiting/1.job = "bogus\n" → restore is Err, and the message names 1.job
}
```

- [ ] **Step 2: Run the tests to check they fail.** Run: `cargo test`. Expected: compile errors, `Queue::restore` not found.
- [ ] **Step 3: Implement `Queue::restore`, then rewrite `main.rs`'s `restore` and `main`.** Delete the old code listed under Files.
- [ ] **Step 4: Run all checks.** Run: `cargo test && ./scripts/try.sh && cargo build 2>&1 | grep -c warning`. Expected: all tests pass, `try.sh` passes, and the warning count is `0` (no dead code left over).
- [ ] **Step 5: Tick step 32, then commit**
```bash
git add src/queue.rs src/storage.rs src/main.rs docs/todo.md
git commit -m "feat: startup rebuilds the queue from the state folders; jobs.log is gone (D51)"
```

### Task 6 (step 33): The real `kill -9` script and the docs

**Files:**
- Modify: `scripts/restart.sh`
- Modify: `docs/diagrams/05-startup-and-restart.md`, `docs/decisions.md`, `docs/todo.md`

**Interfaces:** none (no Rust code).

- [ ] **Step 1: Update `restart.sh`.** Keep the first two blocks (before and after the first `kill -9`) and their `check` lines as they are. Then:
  - After the first kill, add `check_true` lines: `taken/2.job` exists; `done/1.job` exists and has a `confirmed=` with a number.
  - Replace "a kill in the middle of writing a line" with **"a kill in the middle of writing a file"**: `printf 'id=9\npay' > "$WORKDIR/logs/queue/waiting/9.tmp"`, start the server, `check "take" "job 4 write tests"`, `check "add after the cut" "ok 5"`, `check_true` that `9.tmp` is gone.
  - Replace "a damaged log is refused" with **"a damaged job file is refused"**: `printf 'bogus\n' > "$WORKDIR/logs/queue/waiting/6.job"`. The server exits with code 1 and says `not starting`.
  - Update the header comment (D17/D19 → D50/D51).
- [ ] **Step 2: Run it.** Run: `./scripts/restart.sh`. Expected: last line `passed: N   failed: 0`.
- [ ] **Step 3: Update the docs.**
  - Diagram 05: replace the `jobs.log` table and the startup flow with the folders, the "move, then update" table and the 4-step startup.
  - `decisions.md`: mark D17, D18, D44 and D45 `(Superseded by D47/D51, <date>)`. Add a D52 for the testing approach (same-state test, kill between steps, `restart.sh`), replacing D46's middle bullet.
  - `todo.md`: tick 33; **Now:** points at the next stretch step (several named queues).
- [ ] **Step 4: Run everything once more.** Run: `cargo test && ./scripts/try.sh && ./scripts/restart.sh`. Expected: all pass.
- [ ] **Step 5: Commit, then ask the user before pushing (end of Part 5)**
```bash
git add scripts/restart.sh docs/
git commit -m "test: restart.sh checks the folders after kill -9; docs move from jobs.log to folders (D52)"
```
