use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const TIME_LIMIT: Duration = Duration::from_secs(3);

struct Job {
    id: u64,
    payload: String,
    tries: u32,
}

struct Taken {
    job: Job,
    deadline: Instant,
}

// One thing that happened to the queue. `storage` turns each one into a line of jobs.log (D18).
#[derive(Debug, PartialEq)]
pub enum Change {
    Add(u64, String),
    Take(u64),
    Confirm(u64),
    Retry(u64),
    Dead(u64),
}

pub struct Queue {
    next_id: u64,
    waiting: VecDeque<Job>,
    taken: HashMap<u64, Taken>,
    dead: Vec<Job>,
    changes: Vec<Change>, // changes nobody has collected yet
}

impl Queue {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            waiting: VecDeque::new(),
            taken: HashMap::new(),
            dead: Vec::new(),
            changes: Vec::new(),
        }
    }

    // Rebuilds a queue from the changes read out of jobs.log (D19, D20, D23).
    // Fails on the first change that makes no sense, e.g. `take 5` when job 5 is not waiting.
    pub fn replay(changes: Vec<Change>, now: Instant) -> Result<Queue, String> {
        let mut queue = Queue::new();

        for (index, change) in changes.into_iter().enumerate() {
            // one change per line, so the change number is the line number
            queue
                .apply(change, now)
                .map_err(|reason| format!("line {}: {}", index + 1, reason))?;
        }

        Ok(queue)
    }

    // Does what the log says happened. It never decides anything itself (D19): `retry 7`
    // moves job 7 back to waiting, whatever the clock says. It records nothing in `changes`:
    // these changes are already in the file, so writing them again would double the log.
    fn apply(&mut self, change: Change, now: Instant) -> Result<(), String> {
        match change {
            Change::Add(id, payload) => {
                self.waiting.push_back(Job { id, payload, tries: 0 });
                // IDs are never reused (D6, D23): stay above the highest ID seen so far
                self.next_id = self.next_id.max(id + 1);
            }
            Change::Take(id) => {
                // the log names the job, so look it up by ID instead of taking the front
                let position = self
                    .waiting
                    .iter()
                    .position(|job| job.id == id)
                    .ok_or(format!("take {}: job {} is not waiting", id, id))?;
                let mut job = self.waiting.remove(position).unwrap();
                job.tries += 1;
                // the old deadline is gone with the old process: a fresh one (D20)
                self.taken.insert(id, Taken { job, deadline: now + TIME_LIMIT });
            }
            Change::Confirm(id) => {
                self.taken
                    .remove(&id)
                    .ok_or(format!("confirm {}: job {} is not taken", id, id))?;
            }
            Change::Retry(id) => {
                let taken = self
                    .taken
                    .remove(&id)
                    .ok_or(format!("retry {}: job {} is not taken", id, id))?;
                self.waiting.push_back(taken.job);
            }
            Change::Dead(id) => {
                let taken = self
                    .taken
                    .remove(&id)
                    .ok_or(format!("dead {}: job {} is not taken", id, id))?;
                self.dead.push(taken.job);
            }
        }

        Ok(())
    }

    // Hands over every change since the last call and leaves the list empty.
    pub fn drain_changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.changes)
    }

    pub fn add(&mut self, payload: String) -> u64 {
        // the job below takes the payload, so the change gets its own copy
        self.changes.push(Change::Add(self.next_id, payload.clone()));

        let new_job = Job {
            id: self.next_id,
            payload: payload,
            tries: 0,
        };

        let id = new_job.id;
        self.waiting.push_back(new_job);
        self.next_id += 1;

        // returning a copy of job's id, because queue takes ownership of job
        id
    }

    pub fn take(&mut self, now: Instant) -> Option<(u64, String)> {
        let mut job = self.waiting.pop_front()?; // ? used when a function returns an Option
        job.tries += 1;
        let id = job.id;
        let payload = job.payload.clone();

        let taken = Taken {
            job,
            deadline: now + TIME_LIMIT,
        };
        self.taken.insert(id, taken);
        self.changes.push(Change::Take(id));

        Some((id, payload))
    }

    pub fn confirm(&mut self, job_id: u64) -> bool {
        // remove() returns Option<Taken>, so we need to unpack what's inside
        match self.taken.remove(&job_id) {
            Some(_) => {
                self.changes.push(Change::Confirm(job_id));
                true
            }
            None => false, // nothing happened, so nothing to record
        }
    }

    pub fn expire(&mut self, now: Instant) {
        let mut expired = Vec::new();

        for (id, taken) in &self.taken {
            if now >= taken.deadline {
                expired.push(*id);
            }
        }

        for id in expired {
            let t = self.taken.remove(&id).unwrap();
            let job = t.job;
            if job.tries >= 3 {
                self.dead.push(job);
                self.changes.push(Change::Dead(id));
            } else {
                self.waiting.push_back(job);
                self.changes.push(Change::Retry(id));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_queue_has_an_empty_waiting() {
        let q = Queue::new();
        assert_eq!(q.next_id, 1);
        assert!(q.waiting.is_empty());
        assert!(q.taken.is_empty());
    }

    #[test]
    fn check_add_returns_1() {
        let mut q = Queue::new();
        assert_eq!(q.add(String::from("docs: add todo")), 1);
    }

    #[test]
    fn check_ids_go_up() {
        let mut new_q = Queue::new();
        for i in 1..=5 {
            assert_eq!(new_q.add(String::from("write something")), i);
        }
    }

    #[test]
    fn check_jobs_order() {
        let mut queue = Queue::new();

        queue.add(String::from("write an essay"));
        queue.add(String::from("search for Real Madrid"));
        queue.add(String::from("delete the response"));

        assert_eq!(queue.waiting[0].payload, "write an essay");
        assert_eq!(queue.waiting[1].payload, "search for Real Madrid");
        assert_eq!(queue.waiting[2].id, 3);
    }

    #[test]
    fn check_take_order() {
        let mut queue = Queue::new();

        queue.add(String::from("new payload"));
        queue.add(String::from("Chelsea"));
        queue.add(String::from("Drake"));

        assert_eq!(
            queue.take(Instant::now()),
            Some((1, String::from("new payload")))
        );
        assert_eq!(
            queue.take(Instant::now()),
            Some((2, String::from("Chelsea")))
        );
        assert_eq!(queue.take(Instant::now()), Some((3, String::from("Drake"))));
    }

    #[test]
    fn check_take_on_empty_queue() {
        let mut queue = Queue::new();

        assert_eq!(queue.take(Instant::now()), None);
    }

    #[test]
    fn check_tries_go_up() {
        let mut queue = Queue::new();

        let job_id = queue.add(String::from("Music"));
        queue.take(Instant::now());

        let taken = queue.taken.get(&job_id).unwrap();
        assert_eq!(taken.job.tries, 1);
    }

    #[test]
    fn check_known_id() {
        let mut queue = Queue::new();

        queue.add(String::from("A new job"));
        let (id, _) = queue.take(Instant::now()).unwrap();

        assert!(queue.confirm(id));
        assert!(queue.taken.is_empty());
    }

    #[test]
    fn check_unknown_id() {
        let mut q = Queue::new();

        q.add(String::from("A new job"));
        let (id, _) = q.take(Instant::now()).unwrap();

        assert!(!q.confirm(999));
        assert!(q.taken.contains_key(&id));
    }

    #[test]
    fn check_confirming_twice() {
        let mut queue = Queue::new();

        queue.add(String::from("A new job"));
        let (id, _) = queue.take(Instant::now()).unwrap();

        assert!(queue.confirm(id));
        assert!(!queue.confirm(id));
    }

    #[test]
    fn check_expires_at_the_limit() {
        let mut q = Queue::new();
        let now = Instant::now();

        q.add(String::from("Some job"));
        q.take(now);
        q.expire(now + TIME_LIMIT);

        assert!(q.taken.is_empty());
        assert_eq!(q.waiting.len(), 1);
    }

    #[test]
    fn check_does_not_expire_before_the_limit() {
        let mut queue = Queue::new();
        let now = Instant::now();

        let id = queue.add(String::from("slow job"));
        queue.take(now);

        // one millisecond early
        queue.expire(now + TIME_LIMIT - Duration::from_millis(1));

        assert!(queue.taken.contains_key(&id));
        assert!(queue.waiting.is_empty());
    }

    #[test]
    fn check_dead_after_three_tries() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.add(String::from("doomed job"));

        // take + expire three times
        for _ in 0..3 {
            queue.take(now);
            queue.expire(now + TIME_LIMIT);
        }

        assert_eq!(queue.dead.len(), 1);
        assert_eq!(queue.dead[0].tries, 3);
        assert!(queue.waiting.is_empty());
        assert!(queue.taken.is_empty());
    }

    #[test]
    fn check_expired_job_goes_to_the_back() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.add(String::from("first")); // id 1
        queue.add(String::from("second")); // id 2

        queue.take(now);
        queue.expire(now + TIME_LIMIT);

        // job 2 is now in front, job 1 is behind it
        assert_eq!(queue.waiting[0].id, 2);
        assert_eq!(queue.waiting[1].id, 1);
    }

    #[test]
    fn check_changes_are_recorded_in_order() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.add(String::from("resize cat.png"));
        queue.take(now);
        queue.confirm(1);

        assert_eq!(
            queue.drain_changes(),
            vec![
                Change::Add(1, String::from("resize cat.png")),
                Change::Take(1),
                Change::Confirm(1),
            ]
        );
    }

    #[test]
    fn check_drain_changes_empties_the_list() {
        let mut queue = Queue::new();

        queue.add(String::from("job"));

        assert_eq!(queue.drain_changes().len(), 1);
        assert!(queue.drain_changes().is_empty());
    }

    #[test]
    fn check_nothing_recorded_when_nothing_happened() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.take(now); // empty queue
        queue.confirm(999); // unknown id
        queue.expire(now); // nothing taken

        assert!(queue.drain_changes().is_empty());
    }

    #[test]
    fn check_expire_records_retry_then_dead() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.add(String::from("doomed job"));
        queue.drain_changes(); // forget the add

        for _ in 0..3 {
            queue.take(now);
            queue.expire(now + TIME_LIMIT);
        }

        assert_eq!(
            queue.drain_changes(),
            vec![
                Change::Take(1),
                Change::Retry(1),
                Change::Take(1),
                Change::Retry(1),
                Change::Take(1),
                Change::Dead(1),
            ]
        );
    }

    #[test]
    fn check_replay_add_and_take() {
        let now = Instant::now();
        let changes = vec![
            Change::Add(1, String::from("first")),
            Change::Add(2, String::from("second")),
            Change::Take(1),
        ];

        let queue = Queue::replay(changes, now).unwrap();

        assert_eq!(queue.waiting.len(), 1);
        assert_eq!(queue.waiting[0].id, 2);
        assert_eq!(queue.taken[&1].job.payload, "first");
        assert_eq!(queue.taken[&1].job.tries, 1);
    }

    #[test]
    fn check_replay_confirm_removes_the_job() {
        let changes = vec![
            Change::Add(1, String::from("job")),
            Change::Take(1),
            Change::Confirm(1),
        ];

        let queue = Queue::replay(changes, Instant::now()).unwrap();

        assert!(queue.waiting.is_empty());
        assert!(queue.taken.is_empty());
        assert!(queue.dead.is_empty());
    }

    #[test]
    fn check_replay_retry_goes_to_the_back_and_keeps_its_tries() {
        let changes = vec![
            Change::Add(1, String::from("first")),
            Change::Add(2, String::from("second")),
            Change::Take(1),
            Change::Retry(1),
        ];

        let queue = Queue::replay(changes, Instant::now()).unwrap();

        assert_eq!(queue.waiting[0].id, 2);
        assert_eq!(queue.waiting[1].id, 1);
        assert_eq!(queue.waiting[1].tries, 1);
    }

    #[test]
    fn check_replay_dead() {
        let changes = vec![
            Change::Add(1, String::from("doomed")),
            Change::Take(1),
            Change::Retry(1),
            Change::Take(1),
            Change::Retry(1),
            Change::Take(1),
            Change::Dead(1),
        ];

        let queue = Queue::replay(changes, Instant::now()).unwrap();

        assert_eq!(queue.dead.len(), 1);
        assert_eq!(queue.dead[0].tries, 3);
        assert!(queue.waiting.is_empty());
        assert!(queue.taken.is_empty());
    }

    #[test]
    fn check_replay_next_id_is_highest_plus_one() {
        // job 1 and 2 are long gone (confirmed), but their IDs must not be reused (D23)
        let changes = vec![
            Change::Add(1, String::from("a")),
            Change::Take(1),
            Change::Confirm(1),
            Change::Add(2, String::from("b")),
            Change::Take(2),
            Change::Confirm(2),
        ];

        let mut queue = Queue::replay(changes, Instant::now()).unwrap();

        assert_eq!(queue.add(String::from("c")), 3);
    }

    #[test]
    fn check_replay_of_nothing_is_a_new_queue() {
        let mut queue = Queue::replay(Vec::new(), Instant::now()).unwrap();

        assert_eq!(queue.add(String::from("first ever")), 1);
    }

    #[test]
    fn check_replay_gives_taken_jobs_a_fresh_deadline() {
        let now = Instant::now();
        let changes = vec![Change::Add(1, String::from("busy")), Change::Take(1)];

        let mut queue = Queue::replay(changes, now).unwrap();

        assert_eq!(queue.taken[&1].deadline, now + TIME_LIMIT);
        // still taken just before the limit, back in waiting at the limit
        queue.expire(now + TIME_LIMIT - Duration::from_millis(1));
        assert!(queue.taken.contains_key(&1));
        queue.expire(now + TIME_LIMIT);
        assert!(queue.taken.is_empty());
    }

    #[test]
    fn check_replay_records_no_changes() {
        let changes = vec![Change::Add(1, String::from("job")), Change::Take(1)];

        let mut queue = Queue::replay(changes, Instant::now()).unwrap();

        // these are already in the file; recording them would write them a second time
        assert!(queue.drain_changes().is_empty());
    }

    #[test]
    fn check_replay_refuses_a_change_that_makes_no_sense() {
        let now = Instant::now();

        // each of these names a job that is not where the change expects it
        for changes in [
            vec![Change::Take(5)],
            vec![Change::Confirm(1)],
            vec![Change::Retry(1)],
            vec![Change::Dead(1)],
            vec![Change::Add(1, String::from("a")), Change::Confirm(1)], // waiting, not taken
        ] {
            assert!(Queue::replay(changes, now).is_err());
        }
    }

    // The jobs of one list as (id, payload, tries). Deadlines are left out on purpose: after a
    // restart they are new (D20), so they are the one thing that may differ.
    fn summary(job: &Job) -> (u64, String, u32) {
        (job.id, job.payload.clone(), job.tries)
    }

    type Summary = Vec<(u64, String, u32)>;

    // Everything about a queue that has to survive a restart.
    fn snapshot(queue: &Queue) -> (u64, Summary, Summary, Summary) {
        let waiting = queue.waiting.iter().map(summary).collect();
        let mut taken: Summary = queue.taken.values().map(|t| summary(&t.job)).collect();
        taken.sort(); // a HashMap has no order, so sort before comparing
        let dead = queue.dead.iter().map(summary).collect();

        (queue.next_id, waiting, taken, dead)
    }

    #[test]
    fn check_replaying_the_changes_gives_back_the_same_state() {
        let now = Instant::now();
        let mut queue = Queue::new();
        let mut log = Vec::new(); // what jobs.log would hold: every change, in order

        queue.add(String::from("one"));
        queue.add(String::from("two"));
        queue.add(String::from("three"));
        queue.take(now); // job 1
        queue.confirm(1);

        // jobs 2 and 3 are taken and never confirmed: back to waiting twice, then dead
        for round in 1..=2 {
            queue.take(now);
            queue.take(now);
            queue.expire(now + TIME_LIMIT * round);
        }
        queue.add(String::from("four"));
        queue.take(now);
        queue.take(now);
        queue.expire(now + TIME_LIMIT * 3);

        // and some jobs left in the middle of their life
        queue.add(String::from("five"));
        queue.add(String::from("six with spaces"));
        queue.take(now + TIME_LIMIT * 10); // job 4: its deadline is far away, it stays taken
        queue.take(now); // job 5: expires below and goes behind job 6, with 1 try used
        queue.expire(now + TIME_LIMIT * 4);

        log.extend(queue.drain_changes());
        let replayed = Queue::replay(log, now).unwrap();

        // all four lists have something in them, so the comparison means something
        assert_eq!(queue.dead.len(), 2);
        assert_eq!(queue.taken.len(), 1);
        assert_eq!(queue.waiting.len(), 2);
        assert_eq!(snapshot(&replayed), snapshot(&queue));
    }

    #[test]
    fn check_replay_error_names_the_line() {
        let changes = vec![Change::Add(1, String::from("a")), Change::Take(7)];

        let error = Queue::replay(changes, Instant::now()).err().unwrap();

        assert!(error.starts_with("line 2:"), "got: {error}");
    }
}
