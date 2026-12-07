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
