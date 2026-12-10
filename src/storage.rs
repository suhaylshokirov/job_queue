use crate::queue::Change;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};

// The file format of jobs.log (D18). One line per change.
fn to_line(change: &Change) -> String {
    match change {
        Change::Add(id, payload) => format!("add {} {}", id, payload),
        Change::Take(id) => format!("take {}", id),
        Change::Confirm(id) => format!("confirm {}", id),
        Change::Retry(id) => format!("retry {}", id),
        Change::Dead(id) => format!("dead {}", id),
    }
}

// The reverse of to_line: one line of jobs.log back into a Change.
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

pub struct Storage {
    file: File,
}

impl Storage {
    // Opens the log for appending; creates it if it doesn't exist (D17).
    pub fn open(path: &str) -> io::Result<Storage> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Storage { file })
    }

    // Writes one line per change, at the end of the file, and makes sure they
    // reached the disk before returning (D22).
    pub fn append(&mut self, changes: &[Change]) -> io::Result<()> {
        // Nothing changed (a bad command, an empty take...): nothing to write, and no
        // reason to pay for a slow sync.
        if changes.is_empty() {
            return Ok(());
        }

        // Build the whole text first and write it with a single call, so a command's
        // lines go to the file together, not in many tiny pieces.
        let mut text = String::new();
        for change in changes {
            text.push_str(&to_line(change));
            text.push('\n');
        }
        self.file.write_all(text.as_bytes())?;

        // write_all only hands the bytes to the operating system, which may keep them in
        // memory for a while. sync_all waits until they are really on the disk.
        self.file.sync_all()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_every_change_has_its_line() {
        assert_eq!(
            to_line(&Change::Add(1, String::from("send email to bob"))),
            "add 1 send email to bob"
        );
        assert_eq!(to_line(&Change::Take(2)), "take 2");
        assert_eq!(to_line(&Change::Confirm(2)), "confirm 2");
        assert_eq!(to_line(&Change::Retry(3)), "retry 3");
        assert_eq!(to_line(&Change::Dead(3)), "dead 3");
    }

    #[test]
    fn check_append_writes_one_line_per_change() {
        let path = temp_log("one_line_per_change");
        let mut storage = Storage::open(&path).unwrap();

        storage
            .append(&[Change::Add(1, String::from("a b")), Change::Take(1)])
            .unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "add 1 a b\ntake 1\n");
    }

    #[test]
    fn check_reopening_adds_to_the_end() {
        let path = temp_log("reopening");

        Storage::open(&path).unwrap().append(&[Change::Take(1)]).unwrap();
        Storage::open(&path).unwrap().append(&[Change::Confirm(1)]).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "take 1\nconfirm 1\n");
    }

    #[test]
    fn check_appending_no_changes_writes_nothing() {
        let path = temp_log("no_changes");
        let mut storage = Storage::open(&path).unwrap();

        storage.append(&[]).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "");
    }

    #[test]
    fn check_append_reports_a_failed_write() {
        let path = temp_log("failed_write");
        fs::write(&path, "").unwrap(); // the file must exist to be opened read-only

        // A file opened for reading only: every write to it fails.
        let file = File::open(&path).unwrap();
        let mut storage = Storage { file };

        assert!(storage.append(&[Change::Take(1)]).is_err());
    }

    #[test]
    fn check_every_line_parses_back_into_its_change() {
        let changes = [
            Change::Add(1, String::from("send email to bob")),
            Change::Take(2),
            Change::Confirm(2),
            Change::Retry(3),
            Change::Dead(3),
        ];

        for change in changes {
            assert_eq!(parse_line(&to_line(&change)), Ok(change));
        }
    }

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
    fn check_load_reads_back_what_append_wrote() {
        let path = temp_log("load_round_trip");
        let changes = vec![
            Change::Add(1, String::from("resize cat.png")),
            Change::Take(1),
            Change::Retry(1),
            Change::Take(1),
            Change::Confirm(1),
        ];
        Storage::open(&path).unwrap().append(&changes).unwrap();

        assert_eq!(load(&path).unwrap(), changes);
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
    fn check_the_next_append_after_a_cut_starts_on_a_clean_line() {
        let path = temp_log("append_after_cut");
        fs::write(&path, "add 1 a\nadd 2 hal").unwrap();

        load(&path).unwrap();
        Storage::open(&path).unwrap().append(&[Change::Take(1)]).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "add 1 a\ntake 1\n");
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
}
