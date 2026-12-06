//! At most one webhook index worker and one pending pass per repository.
//! A push DURING a pass queues a follow-up (it must not be lost as a duplicate).
use std::collections::VecDeque;
use std::sync::Mutex;

const CAPACITY: usize = 32;

#[derive(Default)]
struct State {
    pending: VecDeque<String>,
    active: bool,
}

#[derive(Default)]
pub(crate) struct IndexQueue(Mutex<State>);

impl IndexQueue {
    /// Returns whether the caller must start the worker. A full queue refuses
    /// BEFORE acknowledging the webhook, letting the sender retry the delivery.
    pub(crate) fn enqueue(&self, repo: String) -> anyhow::Result<bool> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if !state.pending.contains(&repo) {
            anyhow::ensure!(
                state.pending.len() < CAPACITY,
                "webhook indexing queue is full"
            );
            state.pending.push_back(repo);
        }
        let start = !state.active;
        state.active = true;
        Ok(start)
    }

    pub(crate) fn next(&self) -> Option<String> {
        let mut state = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let repo = state.pending.pop_front();
        if repo.is_none() {
            state.active = false;
        }
        repo
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bursts_coalesce_but_push_during_work_gets_followup() {
        let queue = IndexQueue::default();
        assert!(queue.enqueue("repo".into()).unwrap());
        for _ in 0..1000 {
            assert!(!queue.enqueue("repo".into()).unwrap());
        }
        assert_eq!(queue.next().as_deref(), Some("repo"));
        assert!(!queue.enqueue("repo".into()).unwrap());
        assert!(!queue.enqueue("other".into()).unwrap());
        assert_eq!(queue.next().as_deref(), Some("repo"));
        assert_eq!(queue.next().as_deref(), Some("other"));
        assert_eq!(queue.next(), None);
        assert!(queue.enqueue("after-idle".into()).unwrap());
    }

    #[test]
    fn overflow_refuses_without_losing_previously_accepted_work() {
        let queue = IndexQueue::default();
        for n in 0..CAPACITY {
            queue.enqueue(format!("repo-{n}")).unwrap();
        }
        assert!(queue.enqueue("overflow".into()).is_err());
        assert!(!queue.enqueue("repo-0".into()).unwrap());
        for n in 0..CAPACITY {
            assert_eq!(queue.next(), Some(format!("repo-{n}")));
        }
        assert_eq!(queue.next(), None);
        assert!(queue.enqueue("overflow".into()).unwrap());
    }
}
