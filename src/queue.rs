use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const TIME_LIMIT: Duration = Duration::from_secs(7);

struct Job {
    id: u64,
    payload: String,
    tries: u32,
}

struct Taken {
    job: Job,
    deadline: Instant,
}

// One thing that happened to the queue. `storage` turns each one into a file move (D47, D50).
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

    // Rebuilds the queue from the jobs storage found in the folders at startup (D51).
    // Each job comes as (id, payload, tries), and `waiting` is already in line order.
    // Taken jobs get a fresh deadline: the old one was lost with the old process (D20).
    // Nothing is recorded in `changes`: these jobs are already saved.
    pub fn restore(
        waiting: Vec<(u64, String, u32)>,
        taken: Vec<(u64, String, u32)>,
        dead: Vec<(u64, String, u32)>,
        next_id: u64,
        now: Instant,
    ) -> Queue {
        let mut queue = Queue::new();
        queue.next_id = next_id;

        for (id, payload, tries) in waiting {
            queue.waiting.push_back(Job { id, payload, tries });
        }
        for (id, payload, tries) in taken {
            let job = Job { id, payload, tries };
            queue.taken.insert(id, Taken { job, deadline: now + TIME_LIMIT });
        }
        for (id, payload, tries) in dead {
            queue.dead.push(Job { id, payload, tries });
        }

        queue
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

    pub fn is_expired(&self, job_id: u64) -> bool {
        for job in &self.waiting {
            if job.id == job_id && job.tries > 0 {
                return true;
            }
        }
        false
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
    fn check_an_expired_job_is_expired() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.add(String::from("slow job"));
        queue.take(now);
        queue.expire(now + TIME_LIMIT); // back in waiting with tries = 1

        assert!(!queue.confirm(1)); // too late: it is not in taken any more
        assert!(queue.is_expired(1));
        assert_eq!(queue.waiting[0].id, 1); // still waiting: the confirm changed nothing
    }

    #[test]
    fn check_a_job_never_taken_is_not_expired() {
        let mut queue = Queue::new();

        queue.add(String::from("new job")); // waiting, but tries = 0: it never timed out

        assert!(!queue.is_expired(1));
        assert!(!queue.is_expired(99)); // an ID that doesn't exist
    }

    #[test]
    fn check_is_expired_looks_past_other_waiting_jobs() {
        let mut queue = Queue::new();
        let now = Instant::now();

        queue.add(String::from("first")); // id 1
        queue.add(String::from("second")); // id 2
        queue.take(now); // takes job 1
        queue.expire(now + TIME_LIMIT); // waiting is now [2 (tries 0), 1 (tries 1)]

        assert!(queue.is_expired(1)); // the loop has to skip job 2 to find it
        assert!(!queue.is_expired(2)); // right ID, but never taken: both checks are on the same job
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

    // ----- restore: rebuilding the queue from the folders (D51) -----

    #[test]
    fn check_restore_keeps_waiting_order_and_tries() {
        let now = Instant::now();

        let mut queue = Queue::restore(
            vec![(5, String::from("e"), 1), (2, String::from("b"), 0)],
            vec![(3, String::from("c"), 2)],
            vec![(4, String::from("d"), 3)],
            6,
            now,
        );

        assert_eq!(queue.take(now), Some((5, String::from("e"))));
        assert_eq!(queue.taken[&5].job.tries, 2); // 1 saved try + this one
        assert_eq!(queue.waiting[0].id, 2);
        assert_eq!(queue.taken[&3].job.tries, 2);
        assert_eq!(queue.dead[0].id, 4);
        assert_eq!(queue.add(String::from("new")), 6);
    }

    #[test]
    fn check_restore_gives_taken_jobs_a_fresh_deadline() {
        let now = Instant::now();

        let queue = Queue::restore(vec![], vec![(3, String::from("c"), 1)], vec![], 4, now);

        assert_eq!(queue.taken[&3].deadline, now + TIME_LIMIT); // D20
    }

    #[test]
    fn check_restored_job_with_three_tries_goes_dead() {
        let now = Instant::now();
        let mut queue = Queue::restore(vec![], vec![(3, String::from("c"), 3)], vec![], 4, now);

        queue.expire(now + TIME_LIMIT);

        assert!(queue.waiting.is_empty());
        assert_eq!(queue.dead[0].id, 3);
    }

    #[test]
    fn check_restore_records_no_changes() {
        let mut queue = Queue::restore(
            vec![(1, String::from("a"), 0)],
            vec![(2, String::from("b"), 1)],
            vec![],
            3,
            Instant::now(),
        );

        // these jobs are already in the folders: saving them again would be wrong
        assert!(queue.drain_changes().is_empty());
    }
}
