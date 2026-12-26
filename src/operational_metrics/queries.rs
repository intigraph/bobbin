//! Process-wide admission for local queries across both server transports.
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Semaphore, SemaphorePermit};

use crate::config::ServerConfig;

static BUDGET: OnceLock<Arc<Budget>> = OnceLock::new();

pub(crate) fn configure(config: &ServerConfig) -> anyhow::Result<()> {
    let budget = Budget::new(config.max_parallel_queries, config.query_wait_seconds);
    BUDGET
        .set(Arc::new(budget))
        .map_err(|_| anyhow::anyhow!("Query budget already configured"))
}

pub(crate) fn shared() -> &'static Arc<Budget> {
    BUDGET.get_or_init(|| {
        let config = ServerConfig::default();
        Arc::new(Budget::new(
            config.max_parallel_queries,
            config.query_wait_seconds,
        ))
    })
}

pub(crate) struct Budget {
    slots: Option<Semaphore>,
    wait: Duration,
    running: AtomicU64,
    waiting: AtomicU64,
    refused: AtomicU64,
}

struct Gauge<'a>(&'a AtomicU64);

impl<'a> Gauge<'a> {
    fn enter(value: &'a AtomicU64) -> Self {
        value.fetch_add(1, Relaxed);
        Self(value)
    }
}

impl Drop for Gauge<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Relaxed);
    }
}

pub(crate) struct Query<'a> {
    _running: Gauge<'a>,
    _slot: Option<SemaphorePermit<'a>>,
}

impl Budget {
    pub(crate) fn new(limit: u16, seconds: u32) -> Self {
        Self {
            slots: (limit != 0).then(|| Semaphore::new(usize::from(limit))),
            wait: Duration::from_secs(seconds.into()),
            running: AtomicU64::new(0),
            waiting: AtomicU64::new(0),
            refused: AtomicU64::new(0),
        }
    }

    pub(crate) async fn acquire(&self) -> Result<Query<'_>, &'static str> {
        let slot = if let Some(slots) = &self.slots {
            let permit = match slots.try_acquire() {
                Ok(permit) => Some(permit),
                Err(_) if self.wait.is_zero() => None,
                Err(_) => {
                    let _waiting = Gauge::enter(&self.waiting);
                    tokio::time::timeout(self.wait, slots.acquire())
                        .await
                        .ok()
                        .and_then(Result::ok)
                }
            };
            if permit.is_none() {
                self.refused.fetch_add(1, Relaxed);
                return Err("Query capacity exhausted. Retry later.");
            }
            permit
        } else {
            None
        };
        Ok(Query {
            _running: Gauge::enter(&self.running),
            _slot: slot,
        })
    }

    pub(crate) fn render(&self) -> String {
        format!(
            "# HELP bobbin_queries_running Local queries currently executing.\n\
             # TYPE bobbin_queries_running gauge\n\
             bobbin_queries_running {}\n\
             # HELP bobbin_queries_waiting Local queries waiting for capacity.\n\
             # TYPE bobbin_queries_waiting gauge\n\
             bobbin_queries_waiting {}\n\
             # HELP bobbin_queries_refused_total Local queries refused at capacity.\n\
             # TYPE bobbin_queries_refused_total counter\n\
             bobbin_queries_refused_total {}\n",
            self.running.load(Relaxed),
            self.waiting.load(Relaxed),
            self.refused.load(Relaxed)
        )
    }
}
