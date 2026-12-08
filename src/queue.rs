use std::collections::VecDeque;

struct Job {
    id: u64,
    payload: String,
    tries: u32,
}

struct Queue {
    next_id: u64,
    waiting: VecDeque<Job>,
}

impl Queue {
    fn new() -> Self {
        Self {
            next_id: 1,
            waiting: VecDeque::new(),
        }
    }

    fn add(&mut self, payload: String) -> u64 {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_queue() {
        let q = Queue::new();
        assert_eq!(q.next_id, 1);
        assert!(q.waiting.is_empty());
    }
}
