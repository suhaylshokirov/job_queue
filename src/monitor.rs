use crate::queue::Change;
use crate::storage::Loaded;
use std::collections::HashMap;

// A job goes to dead/ after this many tries. Must match the 3 in queue::expire (D5).
const MAX_TRIES: u32 = 3;

// Turns each saved change into one line for the server terminal (D54). It keeps its own
// counts and each job's tries, so every line can show the numbers right after its change,
// and queue.rs doesn't have to change to report them.
pub struct Monitor {
    waiting: usize,
    taken: usize,
    done: usize,
    dead: usize,
    tries: HashMap<u64, u32>, // job id -> tries so far, for "try 2 of 3"
}

impl Monitor {
    pub fn new(
        waiting: usize,
        taken: usize,
        done: usize,
        dead: usize,
        tries: HashMap<u64, u32>,
    ) -> Monitor {
        Monitor { waiting, taken, done, dead, tries }
    }

    // Starts from what startup read back from the folders (D51), so the counts and tries
    // carry on from before the restart.
    pub fn from_loaded(loaded: &Loaded) -> Monitor {
        let mut tries = HashMap::new();
        // chain joins the three lists into one, so a single loop walks them all
        for (id, _, job_tries) in loaded.waiting.iter().chain(&loaded.taken).chain(&loaded.dead) {
            tries.insert(*id, *job_tries);
        }

        Monitor::new(
            loaded.waiting.len(),
            loaded.taken.len(),
            loaded.done,
            loaded.dead.len(),
            tries,
        )
    }

    // "waiting 2 | taken 1 | done 5 | dead 0"
    pub fn counts(&self) -> String {
        format!(
            "waiting {} | taken {} | done {} | dead {}",
            self.waiting, self.taken, self.done, self.dead
        )
    }

    // Updates the counts for one change, then returns its line, e.g.
    // "12:04:02  TAKE   job 7   try 1 of 3      waiting 2 | taken 2 | done 5 | dead 0".
    // `now_secs` is passed in (seconds since 1970) so tests can choose the time (D13).
    pub fn record(&mut self, change: &Change, now_secs: u64) -> String {
        let (label, id, detail) = match change {
            Change::Add(id, payload) => {
                self.waiting += 1;
                self.tries.insert(*id, 0);
                ("ADD", *id, format!("\"{}\"", short(payload)))
            }
            Change::Take(id) => {
                self.waiting -= 1;
                self.taken += 1;
                // entry: the job's tries, starting at 0 if we haven't seen it before
                let tries = self.tries.entry(*id).or_insert(0);
                *tries += 1;
                ("TAKE", *id, format!("try {} of {}", tries, MAX_TRIES))
            }
            Change::Retry(id) => {
                self.taken -= 1;
                self.waiting += 1;
                ("RETRY", *id, String::from("timed out, back to waiting"))
            }
            Change::Confirm(id) => {
                self.taken -= 1;
                self.done += 1;
                self.tries.remove(id); // finished: no more tries to count
                ("DONE", *id, String::from("confirmed"))
            }
            Change::Dead(id) => {
                self.taken -= 1;
                self.dead += 1;
                let tries = self.tries.remove(id).unwrap_or(MAX_TRIES);
                ("DEAD", *id, format!("failed {} tries", tries))
            }
        };

        // {:<6} pads to 6 characters, so the columns line up from line to line. The detail
        // column is 45 wide: the longest detail is a cut payload, 40 + "..." + 2 quotes.
        format!(
            "{}  {:<6} {:<7} {:<45} {}",
            clock(now_secs),
            label,
            format!("job {}", id),
            detail,
            self.counts()
        )
    }
}

// The time of day as "HH:MM:SS", in UTC: std has no time zones (D54).
fn clock(now_secs: u64) -> String {
    let seconds_today = now_secs % 86400; // 86400 seconds in a day
    let hours = seconds_today / 3600;
    let minutes = seconds_today % 3600 / 60;
    let seconds = seconds_today % 60;
    format!("{:02}:{:02}:{:02}", hours, minutes, seconds) // {:02}: at least 2 digits, e.g. 07
}

// A payload short enough for one line: up to 40 characters, or the first 40 and "...".
// It counts characters, not bytes: cutting a String in the middle of a character panics.
fn short(payload: &str) -> String {
    if payload.chars().count() <= 40 {
        String::from(payload)
    } else {
        let start: String = payload.chars().take(40).collect();
        format!("{}...", start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Monitor {
        Monitor::new(0, 0, 0, 0, HashMap::new())
    }

    #[test]
    fn check_from_loaded_counts_and_keeps_tries() {
        let loaded = Loaded {
            waiting: vec![(5, String::from("e"), 2)],
            taken: vec![(3, String::from("c"), 1)],
            dead: vec![],
            next_id: 9,
            done: 4,
        };

        let mut monitor = Monitor::from_loaded(&loaded);

        assert_eq!(monitor.counts(), "waiting 1 | taken 1 | done 4 | dead 0");
        // job 5 was tried twice before the restart: this is its last try
        assert!(monitor.record(&Change::Take(5), 0).contains("try 3 of 3"));
    }

    #[test]
    fn check_clock_is_utc_hours_minutes_seconds() {
        assert_eq!(clock(0), "00:00:00");
        assert_eq!(clock(14 * 3600 + 4 * 60 + 1), "14:04:01");
        assert_eq!(clock(86399), "23:59:59");
        assert_eq!(clock(86400), "00:00:00"); // the next day starts again at midnight
    }

    #[test]
    fn check_short_cuts_long_payloads_by_characters() {
        let forty = "a".repeat(40);

        assert_eq!(short(&forty), forty);
        assert_eq!(short(&"a".repeat(41)), format!("{}...", forty));
        // é takes 2 bytes: cutting by bytes could split it in half and panic
        assert_eq!(short(&"é".repeat(41)), format!("{}...", "é".repeat(40)));
    }

    #[test]
    fn check_add_line() {
        let line = empty().record(&Change::Add(7, String::from("send welcome email")), 14 * 3600 + 4 * 60 + 1);

        assert_eq!(
            line,
            format!(
                "14:04:01  ADD    job 7   {:<45} waiting 1 | taken 0 | done 0 | dead 0",
                "\"send welcome email\""
            )
        );
    }

    #[test]
    fn check_counts_line_up_even_for_the_longest_payload() {
        let short_line = empty().record(&Change::Add(1, String::from("a")), 0);
        let long_line = empty().record(&Change::Add(1, "x".repeat(100)), 0);

        assert_eq!(short_line.find("waiting"), long_line.find("waiting"));
    }

    #[test]
    fn check_a_job_s_whole_life() {
        let mut monitor = empty();
        monitor.record(&Change::Add(7, String::from("a")), 0);

        assert!(monitor.record(&Change::Take(7), 0).contains("TAKE   job 7   try 1 of 3"));

        // expire, then take, in one command: each line has the counts after its own change
        let retry = monitor.record(&Change::Retry(7), 0);
        assert!(retry.contains("RETRY  job 7   timed out, back to waiting"));
        assert!(retry.ends_with("waiting 1 | taken 0 | done 0 | dead 0"));
        let take = monitor.record(&Change::Take(7), 0);
        assert!(take.contains("try 2 of 3"));
        assert!(take.ends_with("waiting 0 | taken 1 | done 0 | dead 0"));

        let done = monitor.record(&Change::Confirm(7), 0);
        assert!(done.contains("DONE   job 7   confirmed"));
        assert!(done.ends_with("waiting 0 | taken 0 | done 1 | dead 0"));
    }

    #[test]
    fn check_dead_line() {
        let mut monitor = empty();
        monitor.record(&Change::Add(4, String::from("a")), 0);
        for _ in 0..2 {
            monitor.record(&Change::Take(4), 0);
            monitor.record(&Change::Retry(4), 0);
        }
        monitor.record(&Change::Take(4), 0);

        let line = monitor.record(&Change::Dead(4), 0);

        assert!(line.contains("DEAD   job 4   failed 3 tries"));
        assert!(line.ends_with("waiting 0 | taken 0 | done 0 | dead 1"));
    }
}
