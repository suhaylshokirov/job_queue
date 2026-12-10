use crate::queue::Change;
use std::fs::{File, OpenOptions};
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
    use std::fs;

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
}
