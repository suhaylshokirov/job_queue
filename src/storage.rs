use crate::queue::Change;
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

// One line of the old jobs.log back into a Change (D18). Removed in step 32.
fn parse_line(line: &str) -> Result<Change, String> {
    let (word, rest) = line
        .split_once(' ')
        .ok_or(format!("'{}' has no job ID", line))?;

    match word {
        // the payload is everything after the second space (D18), so it may hold spaces
        "add" => {
            let (id, payload) = rest
                .split_once(' ')
                .ok_or(format!("'{}' has no payload", line))?;
            Ok(Change::Add(parse_id(id)?, String::from(payload)))
        }
        "take" => Ok(Change::Take(parse_id(rest)?)),
        "confirm" => Ok(Change::Confirm(parse_id(rest)?)),
        "retry" => Ok(Change::Retry(parse_id(rest)?)),
        "dead" => Ok(Change::Dead(parse_id(rest)?)),
        _ => Err(format!("unknown word '{}'", word)),
    }
}

fn parse_id(text: &str) -> Result<u64, String> {
    text.parse().map_err(|_| format!("'{}' is not a job ID", text))
}

// One job as it is saved in its .job file (D48). Times are whole seconds since 1970 (D49);
// `None` means "hasn't happened yet" and is written as an empty value.
#[derive(Debug, PartialEq)]
struct SavedJob {
    id: u64,
    payload: String,
    tries: u32,
    created: u64,
    queued: u64, // when the job last went into waiting/: orders the waiting jobs after a restart
    taken: Option<u64>,
    confirmed: Option<u64>,
}

// The text of a .job file: one `key=value` per line, always in this order (D48).
fn to_text(job: &SavedJob) -> String {
    format!(
        "id={}\npayload={}\ntries={}\ncreated={}\nqueued={}\ntaken={}\nconfirmed={}\n",
        job.id,
        job.payload,
        job.tries,
        job.created,
        job.queued,
        time_text(job.taken),
        time_text(job.confirmed),
    )
}

// A time that may not have happened yet: its number, or nothing at all.
fn time_text(time: Option<u64>) -> String {
    match time {
        Some(seconds) => seconds.to_string(),
        None => String::new(),
    }
}

// The reverse of to_text. Every key must be there; an unknown key or a bad number is an error.
fn parse_text(text: &str) -> Result<SavedJob, String> {
    // Each key starts as "not seen yet" (None) and is filled in when its line is read.
    let mut id = None;
    let mut payload = None;
    let mut tries = None;
    let mut created = None;
    let mut queued = None;
    let mut taken = None;
    let mut confirmed = None;

    for line in text.lines() {
        // split at the first '=' only, so a payload may hold '=' itself
        let (key, value) = line
            .split_once('=')
            .ok_or(format!("'{}' has no '='", line))?;

        match key {
            "id" => id = Some(parse_number(key, value)?),
            "payload" => payload = Some(String::from(value)),
            // tries is a u32 like Job's (not u64), so it gets its own parse
            "tries" => {
                let number = value.parse::<u32>();
                tries = Some(number.map_err(|_| format!("tries '{}' is not a number", value))?);
            }
            "created" => created = Some(parse_number(key, value)?),
            "queued" => queued = Some(parse_number(key, value)?),
            "taken" => taken = Some(parse_time(key, value)?),
            "confirmed" => confirmed = Some(parse_time(key, value)?),
            _ => return Err(format!("unknown key '{}'", key)),
        }
    }

    // `?` on a missing key: ok_or turns None into an error that names the key
    Ok(SavedJob {
        id: id.ok_or("missing key 'id'")?,
        payload: payload.ok_or("missing key 'payload'")?,
        tries: tries.ok_or("missing key 'tries'")?,
        created: created.ok_or("missing key 'created'")?,
        queued: queued.ok_or("missing key 'queued'")?,
        taken: taken.ok_or("missing key 'taken'")?,
        confirmed: confirmed.ok_or("missing key 'confirmed'")?,
    })
}

fn parse_number(key: &str, value: &str) -> Result<u64, String> {
    value
        .parse()
        .map_err(|_| format!("{} '{}' is not a number", key, value))
}

// A time that may be empty: "" means it hasn't happened yet.
fn parse_time(key: &str, value: &str) -> Result<Option<u64>, String> {
    if value.is_empty() {
        Ok(None)
    } else {
        Ok(Some(parse_number(key, value)?))
    }
}

// Saves a job as <dir>/<id>.job without ever leaving a half-written .job file (D50).
// The text goes to <id>.tmp first and reaches the disk; only then is it renamed to <id>.job.
// A rename is all-or-nothing, so <id>.job is always the old version or the new one.
fn write_job(dir: &Path, job: &SavedJob) -> io::Result<()> {
    let tmp_path = dir.join(format!("{}.tmp", job.id));

    let mut file = File::create(&tmp_path)?;
    file.write_all(to_text(job).as_bytes())?;
    file.sync_all()?; // the text is on the disk before any .job name points at it

    fs::rename(&tmp_path, dir.join(format!("{}.job", job.id)))?;
    sync_dir(dir) // and the rename itself is on the disk too
}

// Reads one .job file. A file that doesn't parse is an InvalidData error naming the file.
fn read_job(path: &Path) -> io::Result<SavedJob> {
    let text = fs::read_to_string(path)?;

    parse_text(&text).map_err(|reason| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {}", path.display(), reason),
        )
    })
}

// Moves job <id> from one state folder to another, e.g. waiting/ to taken/ (D50).
// One rename, so the job is always in exactly one folder, never two and never none.
fn move_job(from: &Path, to: &Path, id: u64) -> io::Result<()> {
    let name = format!("{}.job", id);
    fs::rename(from.join(&name), to.join(&name))?;

    // both folders changed: one lost a file, the other gained one
    sync_dir(from)?;
    sync_dir(to)
}

// A folder's list of files is saved on the disk like a file's text is, so after a rename
// the folder needs its own sync_all, or a power cut could undo the rename (D50).
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

// The part of the text that is made of complete lines: everything up to and including the
// last '\n'. A last line with no '\n' was still being written when the server was killed (D21).
fn whole_lines(text: &str) -> &str {
    match text.rfind('\n') {
        Some(index) => &text[..=index],
        None => "", // no '\n' at all: the only line is a half line (or the file is empty)
    }
}

// Reads jobs.log back into the changes it holds, in order (D17). A missing file is a
// server that never ran here before: no changes.
// A last line with no '\n' is cut off the file and ignored: it was never saved and never
// replied to (D21), and left there, the next change would be glued onto it.
// Any other line that makes no sense is an error, not something to skip (D21).
pub fn load(path: &str) -> io::Result<Vec<Change>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };

    let whole = whole_lines(&text);

    let mut changes = Vec::new();
    for (index, line) in whole.lines().enumerate() {
        let change = parse_line(line).map_err(|reason| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("line {}: {}", index + 1, reason),
            )
        })?;
        changes.push(change);
    }

    // Cut the half line only now that the rest is known to be good: a damaged file
    // stays exactly as it was, so a person can look at it.
    if whole.len() < text.len() {
        let file = OpenOptions::new().write(true).open(path)?;
        file.set_len(whole.len() as u64)?;
        file.sync_all()?;
    }

    Ok(changes)
}

// The queue's folder (D47), e.g. logs/queue. It holds one folder per job state.
pub struct Storage {
    dir: PathBuf,
}

const FOLDERS: [&str; 4] = ["waiting", "taken", "done", "dead"];

impl Storage {
    // Opens the queue's folder; creates it and its four state folders if they are missing.
    pub fn open(dir: &str) -> io::Result<Storage> {
        for folder in FOLDERS {
            fs::create_dir_all(Path::new(dir).join(folder))?;
        }
        Ok(Storage { dir: PathBuf::from(dir) })
    }

    // Saves every change, in order, and makes sure each reached the disk before returning
    // (D22, D50). No changes (a bad command, an empty take...): nothing to do.
    pub fn append(&mut self, changes: &[Change]) -> io::Result<()> {
        for change in changes {
            self.save(change)?;
        }
        Ok(())
    }

    // One change on the disk: move the job's file first, then update what's inside (D50).
    fn save(&self, change: &Change) -> io::Result<()> {
        let now = now_secs();

        match change {
            Change::Add(id, payload) => {
                let job = SavedJob {
                    id: *id,
                    payload: payload.clone(),
                    tries: 0,
                    created: now,
                    queued: now,
                    taken: None,
                    confirmed: None,
                };
                write_job(&self.folder("waiting"), &job)
            }
            Change::Take(id) => {
                let mut job = self.move_and_read(*id, "waiting", "taken")?;
                job.tries += 1; // the same +1 the queue did in memory
                job.taken = Some(now);
                write_job(&self.folder("taken"), &job)
            }
            Change::Retry(id) => {
                let mut job = self.move_and_read(*id, "taken", "waiting")?;
                job.queued = now; // it joins the back of the line now (D10)
                write_job(&self.folder("waiting"), &job)
            }
            Change::Dead(id) => {
                self.move_and_read(*id, "taken", "dead")?; // nothing to update inside
                Ok(())
            }
            Change::Confirm(id) => {
                let mut job = self.move_and_read(*id, "taken", "done")?;
                job.confirmed = Some(now);
                write_job(&self.folder("done"), &job)
            }
        }
    }

    fn folder(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    // Moves job <id> from one state folder to another and reads what its file holds.
    fn move_and_read(&self, id: u64, from: &str, to: &str) -> io::Result<SavedJob> {
        move_job(&self.folder(from), &self.folder(to), id)?;
        read_job(&self.folder(to).join(format!("{}.job", id)))
    }
}

// What startup finds in the folders, ready for Queue::restore (D51). Each job is
// (id, payload, tries): plain values, so Job stays private to queue.rs (D29, D30).
pub struct Loaded {
    pub waiting: Vec<(u64, String, u32)>, // in line order
    pub taken: Vec<(u64, String, u32)>,
    pub dead: Vec<(u64, String, u32)>,
    pub next_id: u64,
}

// Reads the queue's folders back at startup (D51). A broken file, a file name that isn't
// a job ID, an id= that doesn't match its file name, or one job in two folders is an
// InvalidData error, and then nothing on the disk is changed (D21).
pub fn load_folders(dir: &str) -> io::Result<Loaded> {
    let storage = Storage::open(dir)?; // a first run: creates the four folders

    let mut waiting = read_folder(&storage.folder("waiting"))?;
    let taken = read_folder(&storage.folder("taken"))?;
    let dead = read_folder(&storage.folder("dead"))?;
    let done = read_folder(&storage.folder("done"))?;

    // Each job must be in exactly one folder (D50). Two copies only happen if a person
    // copied files by hand, and then we can't know which one is right.
    let mut seen: HashMap<u64, &str> = HashMap::new();
    let all = [("waiting", &waiting), ("taken", &taken), ("dead", &dead), ("done", &done)];
    for (folder, jobs) in all {
        for job in jobs {
            if let Some(first) = seen.insert(job.id, folder) {
                let reason = format!("job {} is in both {}/ and {}/", job.id, first, folder);
                return Err(io::Error::new(io::ErrorKind::InvalidData, reason));
            }
        }
    }

    // IDs are never reused, not even those of finished jobs (D6, D23).
    let next_id = match seen.keys().max() {
        Some(highest) => highest + 1,
        None => 1, // no jobs at all: start at 1 (D24)
    };

    // Everything read cleanly, so now the leftovers can go: a .tmp file is a write that
    // was killed before its rename, so it was never saved and never replied to (D51).
    for folder in FOLDERS {
        delete_tmp_files(&storage.folder(folder))?;
    }

    // Back in line: whoever entered waiting/ first goes first (D10). Same second: lower id first.
    waiting.sort_by_key(|job| (job.queued, job.id));

    Ok(Loaded {
        waiting: parts(waiting),
        taken: parts(taken),
        dead: parts(dead),
        next_id,
    })
}

// Reads every <id>.job file in one folder. Any other file (a README...) isn't ours: skip it.
fn read_folder(folder: &Path) -> io::Result<Vec<SavedJob>> {
    let mut jobs = Vec::new();

    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        let Some(id_text) = name.strip_suffix(".job") else {
            continue;
        };

        let bad = |reason: String| {
            io::Error::new(io::ErrorKind::InvalidData, format!("{}: {}", path.display(), reason))
        };
        let id: u64 = id_text
            .parse()
            .map_err(|_| bad(String::from("the file name is not a job ID")))?;
        let job = read_job(&path)?;
        if job.id != id {
            return Err(bad(format!("the file says id={}", job.id)));
        }
        jobs.push(job);
    }

    Ok(jobs)
}

fn delete_tmp_files(folder: &Path) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.to_string_lossy().ends_with(".tmp") {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

// The values Queue::restore needs from each job; the times stay in the files.
fn parts(jobs: Vec<SavedJob>) -> Vec<(u64, String, u32)> {
    jobs.into_iter()
        .map(|job| (job.id, job.payload, job.tries))
        .collect()
}

// Wall-clock time in whole seconds since 1970 (D49). Only the files use it: deadlines use
// Instant, which can't be saved but never jumps backwards.
fn now_secs() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_secs(),
        Err(_) => 0, // the clock is set before 1970: save 0 rather than stop the server
    }
}

// A fresh, empty log file path for a test. Each test passes its own name,
// because tests run at the same time and must not share a file.
#[cfg(test)]
pub fn temp_log(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("job_queue_test_{}.log", name));
    let _ = std::fs::remove_file(&path); // ignore the error: the file may not exist yet
    path.to_str().unwrap().to_string()
}

// A fresh, empty folder for a test, the folder version of temp_log. Each test passes its
// own name, because tests run at the same time and must not share a folder.
#[cfg(test)]
pub fn temp_dir(name: &str) -> String {
    let path = std::env::temp_dir().join(format!("job_queue_test_{}", name));
    let _ = fs::remove_dir_all(&path); // ignore the error: the folder may not exist yet
    fs::create_dir_all(&path).unwrap();
    path.to_str().unwrap().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_parse_keeps_spaces_in_the_payload() {
        assert_eq!(
            parse_line("add 7 a  b c "),
            Ok(Change::Add(7, String::from("a  b c ")))
        );
    }

    #[test]
    fn check_parse_refuses_bad_lines() {
        for line in [
            "",
            "take",           // no ID
            "take x",         // ID is not a number
            "take -1",
            "take 1 2",       // too much
            "add 1",          // no payload
            "add x job",
            "frobnicate 1",   // unknown word
            "ADD 1 job",      // words are lowercase
        ] {
            assert!(parse_line(line).is_err(), "should refuse: '{}'", line);
        }
    }

    #[test]
    fn check_load_of_a_missing_file_is_no_changes() {
        let path = temp_log("load_missing"); // temp_log deletes the file

        assert_eq!(load(&path).unwrap(), Vec::new());
    }

    #[test]
    fn check_whole_lines_drops_only_the_unfinished_last_line() {
        assert_eq!(whole_lines(""), "");
        assert_eq!(whole_lines("add 1 a\n"), "add 1 a\n");
        assert_eq!(whole_lines("add 1 a\nadd 2 ha"), "add 1 a\n");
        assert_eq!(whole_lines("add 1 ha"), "");
        assert_eq!(whole_lines("\n"), "\n");
    }

    #[test]
    fn check_load_cuts_a_half_written_last_line_off_the_file() {
        let path = temp_log("load_half_line");
        fs::write(&path, "add 1 a\nadd 2 hal").unwrap();

        assert_eq!(load(&path).unwrap(), vec![Change::Add(1, String::from("a"))]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "add 1 a\n");
    }

    #[test]
    fn check_load_cuts_a_half_line_even_if_it_looks_complete() {
        // "take 1" parses, but without its '\n' it was never saved or replied to.
        let path = temp_log("load_looks_complete");
        fs::write(&path, "add 1 a\ntake 1").unwrap();

        assert_eq!(load(&path).unwrap(), vec![Change::Add(1, String::from("a"))]);
        assert_eq!(fs::read_to_string(&path).unwrap(), "add 1 a\n");
    }

    #[test]
    fn check_load_of_a_file_with_only_a_half_line_empties_it() {
        let path = temp_log("load_only_half_line");
        fs::write(&path, "add 1 ha").unwrap();

        assert_eq!(load(&path).unwrap(), Vec::new());
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
    }

    #[test]
    fn check_a_damaged_file_is_refused_and_left_untouched() {
        let path = temp_log("load_damaged_untouched");
        fs::write(&path, "bogus 1\nadd 2 hal").unwrap();

        assert!(load(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "bogus 1\nadd 2 hal");
    }

    #[test]
    fn check_load_names_the_bad_line() {
        let path = temp_log("load_bad_line");
        fs::write(&path, "add 1 job\nbogus 1\ntake 1\n").unwrap();

        let error = load(&path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert!(error.to_string().starts_with("line 2:"), "got: {error}");
    }

    // ----- the .job file format (D48) -----

    fn sample() -> SavedJob {
        SavedJob {
            id: 7,
            payload: String::from("send welcome email"),
            tries: 1,
            created: 100,
            queued: 100,
            taken: Some(103),
            confirmed: None,
        }
    }

    #[test]
    fn check_to_text_writes_one_key_per_line() {
        assert_eq!(
            to_text(&sample()),
            "id=7\npayload=send welcome email\ntries=1\ncreated=100\nqueued=100\ntaken=103\nconfirmed=\n"
        );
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

        assert!(parse_text(&good.replace("tries=1\n", "")).is_err()); // missing key
        assert!(parse_text(&format!("{good}colour=red\n")).is_err()); // unknown key
        assert!(parse_text(&good.replace("tries=1", "tries=one")).is_err()); // bad number
        assert!(parse_text(&good.replace("created=100", "created=")).is_err()); // must have a time
        assert!(parse_text("id 7\n").is_err()); // no '='
    }

    // ----- writing and moving a job file (D50) -----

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
        let from = base.join("waiting");
        let to = base.join("taken");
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

    // ----- Storage: each change moves a job file (D47, D50) -----

    // Reads <dir>/<folder>/<id>.job, so tests can check where a job is and what it holds.
    fn job_in(dir: &str, folder: &str, id: u64) -> SavedJob {
        read_job(&Path::new(dir).join(folder).join(format!("{}.job", id))).unwrap()
    }

    fn is_empty(dir: &str, folder: &str) -> bool {
        fs::read_dir(Path::new(dir).join(folder)).unwrap().next().is_none()
    }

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

        Storage::open(&dir)
            .unwrap()
            .append(&[Change::Add(1, String::from("a b"))])
            .unwrap();

        let job = job_in(&dir, "waiting", 1);
        assert_eq!(job.payload, "a b");
        assert_eq!(job.tries, 0);
        assert_eq!(job.created, job.queued);
        assert_eq!(job.taken, None);
        assert_eq!(job.confirmed, None);
    }

    #[test]
    fn check_take_moves_the_job_and_counts_a_try() {
        let dir = temp_dir("take");
        let mut storage = Storage::open(&dir).unwrap();

        storage
            .append(&[Change::Add(1, String::from("a")), Change::Take(1)])
            .unwrap();

        assert!(is_empty(&dir, "waiting"));
        let job = job_in(&dir, "taken", 1);
        assert_eq!(job.tries, 1);
        assert!(job.taken.is_some());
    }

    #[test]
    fn check_confirm_moves_to_done_with_a_time() {
        let dir = temp_dir("confirm");
        let mut storage = Storage::open(&dir).unwrap();

        storage
            .append(&[Change::Add(1, String::from("a")), Change::Take(1), Change::Confirm(1)])
            .unwrap();

        assert!(is_empty(&dir, "taken"));
        assert!(job_in(&dir, "done", 1).confirmed.is_some());
    }

    #[test]
    fn check_retry_goes_back_to_waiting_and_dead_goes_to_dead() {
        let dir = temp_dir("retry_dead");
        let mut storage = Storage::open(&dir).unwrap();

        storage
            .append(&[
                Change::Add(1, String::from("a")),
                Change::Add(2, String::from("b")),
                Change::Take(1),
                Change::Take(2),
                Change::Retry(1),
                Change::Dead(2),
            ])
            .unwrap();

        assert!(is_empty(&dir, "taken"));
        let retried = job_in(&dir, "waiting", 1);
        assert_eq!(retried.tries, 1);
        assert!(retried.queued >= retried.created);
        assert_eq!(job_in(&dir, "dead", 2).tries, 1);
    }

    #[test]
    fn check_retry_then_take_in_one_command() {
        let dir = temp_dir("retry_take");
        let mut storage = Storage::open(&dir).unwrap();
        storage
            .append(&[Change::Add(1, String::from("a")), Change::Take(1)])
            .unwrap();

        // expire puts job 1 back, then take takes it again: one command, two changes
        storage.append(&[Change::Retry(1), Change::Take(1)]).unwrap();

        assert!(is_empty(&dir, "waiting"));
        assert_eq!(job_in(&dir, "taken", 1).tries, 2);
    }

    #[test]
    fn check_appending_no_changes_writes_nothing() {
        let dir = temp_dir("no_changes");
        let mut storage = Storage::open(&dir).unwrap();

        storage.append(&[]).unwrap();

        for folder in ["waiting", "taken", "done", "dead"] {
            assert!(is_empty(&dir, folder), "{folder} is not empty");
        }
    }

    #[test]
    fn check_append_reports_a_failed_write() {
        let dir = temp_dir("failed_write");
        let mut storage = Storage::open(&dir).unwrap();
        fs::remove_dir_all(Path::new(&dir).join("waiting")).unwrap(); // nowhere to write

        assert!(storage.append(&[Change::Add(1, String::from("a"))]).is_err());
    }

    // ----- load: reading the folders back at startup (D51) -----

    // Writes a .job file by hand, the way a crash or a person might have left it.
    fn put(dir: &str, folder: &str, id: u64, queued: u64) {
        let job = SavedJob { id, queued, ..sample() };
        let folder = Path::new(dir).join(folder);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("{}.job", id)), to_text(&job)).unwrap();
    }

    fn ids(jobs: &[(u64, String, u32)]) -> Vec<u64> {
        jobs.iter().map(|job| job.0).collect()
    }

    #[test]
    fn check_load_gives_back_what_append_wrote() {
        let dir = temp_dir("load_back");
        Storage::open(&dir)
            .unwrap()
            .append(&[
                Change::Add(1, String::from("one")),
                Change::Add(2, String::from("two")),
                Change::Add(3, String::from("three")),
                Change::Take(1),
                Change::Confirm(1),
                Change::Take(2),
            ])
            .unwrap();

        let loaded = load_folders(&dir).unwrap();

        assert_eq!(loaded.waiting, vec![(3, String::from("three"), 0)]);
        assert_eq!(loaded.taken, vec![(2, String::from("two"), 1)]);
        assert_eq!(loaded.dead, vec![]);
        assert_eq!(loaded.next_id, 4);
    }

    #[test]
    fn check_load_orders_waiting_by_queued_then_id() {
        let dir = temp_dir("load_order");
        put(&dir, "waiting", 5, 10);
        put(&dir, "waiting", 2, 20); // retried later: behind the others
        put(&dir, "waiting", 9, 10);

        assert_eq!(ids(&load_folders(&dir).unwrap().waiting), vec![5, 9, 2]);
    }

    #[test]
    fn check_load_counts_done_for_next_id() {
        let dir = temp_dir("load_done");
        put(&dir, "done", 8, 1);

        let loaded = load_folders(&dir).unwrap();

        assert_eq!(loaded.next_id, 9); // job 8's ID is never handed out again (D6)
        assert!(loaded.waiting.is_empty() && loaded.taken.is_empty() && loaded.dead.is_empty());
    }

    #[test]
    fn check_load_of_a_new_folder_is_empty() {
        let dir = temp_dir("load_new");

        let loaded = load_folders(&dir).unwrap();

        assert_eq!(loaded.next_id, 1);
        assert!(loaded.waiting.is_empty() && loaded.taken.is_empty() && loaded.dead.is_empty());
        for folder in ["waiting", "taken", "done", "dead"] {
            assert!(Path::new(&dir).join(folder).is_dir(), "{folder} missing");
        }
    }

    #[test]
    fn check_load_deletes_leftover_tmp_files() {
        let dir = temp_dir("load_tmp");
        Storage::open(&dir).unwrap();
        let tmp = Path::new(&dir).join("waiting/4.tmp");
        fs::write(&tmp, "id=4\npay").unwrap(); // killed in the middle of writing it

        let loaded = load_folders(&dir).unwrap();

        assert!(!tmp.exists());
        assert!(loaded.waiting.is_empty());
        assert_eq!(loaded.next_id, 1); // job 4 never existed: its client got no reply
    }

    #[test]
    fn check_load_ignores_other_files_but_refuses_bad_job_names() {
        let dir = temp_dir("load_names");
        Storage::open(&dir).unwrap();
        fs::write(Path::new(&dir).join("waiting/README"), "notes").unwrap();
        assert!(load_folders(&dir).is_ok());

        fs::write(Path::new(&dir).join("waiting/abc.job"), "").unwrap();
        let error = load_folders(&dir).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }

    #[test]
    fn check_load_refuses_a_broken_file_and_touches_nothing() {
        let dir = temp_dir("load_broken");
        Storage::open(&dir).unwrap();
        fs::write(Path::new(&dir).join("waiting/1.job"), "id=1\n").unwrap();
        let tmp = Path::new(&dir).join("waiting/2.tmp");
        fs::write(&tmp, "id=2").unwrap();

        let error = load_folders(&dir).err().unwrap();

        assert!(error.to_string().contains("1.job"), "got: {error}");
        assert!(tmp.exists()); // a person may want to look at everything as it was
    }

    #[test]
    fn check_load_refuses_a_wrong_id() {
        let dir = temp_dir("load_wrong_id");
        put(&dir, "waiting", 4, 1);
        fs::rename(
            Path::new(&dir).join("waiting/4.job"),
            Path::new(&dir).join("waiting/3.job"),
        )
        .unwrap(); // 3.job now says id=4

        assert!(load_folders(&dir).is_err());
    }

    #[test]
    fn check_load_refuses_a_job_in_two_folders() {
        let dir = temp_dir("load_twice");
        put(&dir, "waiting", 5, 1);
        put(&dir, "taken", 5, 1);

        let error = load_folders(&dir).err().unwrap();

        assert!(error.to_string().contains("waiting"), "got: {error}");
        assert!(error.to_string().contains("taken"), "got: {error}");
    }
}
