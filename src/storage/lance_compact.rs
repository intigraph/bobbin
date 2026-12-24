//! Compaction, and its retry policy when a concurrent writer preempts it.
//!
//! Compaction is an optimistic rewrite: Lance reads the fragments, writes the
//! merged ones, then commits, and any delete that touched one of those
//! fragments in the meantime rejects the commit as a retryable conflict. That
//! window is as long as the rewrite, so the short [`retry_on_conflict!`] used
//! for row writes (three tries within 300ms) is over before a concurrent
//! indexer's burst of deletes is, and one lost race failed the whole reindex.
use super::*;
use std::time::Duration as StdDuration;

/// How long to keep retrying a compaction that lost its commit race.
///
/// Bounded twice, because each attempt repeats the rewrite: by attempts, and
/// by elapsed time after which no new attempt starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ConflictBackoff {
    max_attempts: u32,
    first_delay: StdDuration,
    max_delay: StdDuration,
    max_elapsed: StdDuration,
}

impl ConflictBackoff {
    /// Read-path compaction runs inside a request, so it gives up quickly: a
    /// deferred courtesy compaction costs nothing.
    pub(super) const OPPORTUNISTIC: Self = Self {
        max_attempts: 3,
        first_delay: StdDuration::from_millis(100),
        max_delay: StdDuration::from_millis(200),
        max_elapsed: StdDuration::from_secs(10),
    };

    /// The scheduled sweep fails its caller when compaction fails, so it
    /// outlasts a burst of deletes: about a minute of backoff in total.
    pub(super) const SCHEDULED: Self = Self {
        max_attempts: 8,
        first_delay: StdDuration::from_millis(500),
        max_delay: StdDuration::from_secs(30),
        max_elapsed: StdDuration::from_secs(600),
    };

    /// The same split as the lock wait: a caller that will not queue for the
    /// lock will not queue behind a writer either.
    pub(super) fn for_wait(wait: LockWait) -> Self {
        match wait {
            LockWait::NoWait => Self::OPPORTUNISTIC,
            LockWait::UpTo(_) => Self::SCHEDULED,
        }
    }

    /// Delay after the given failed attempt (1-based): doubling, capped.
    fn delay_after(&self, attempt: u32) -> StdDuration {
        self.first_delay
            .saturating_mul(2u32.saturating_pow(attempt.saturating_sub(1)))
            .min(self.max_delay)
    }

    /// Run `op`, retrying only commit conflicts. `refresh` runs AFTER the
    /// delay: replanning from the version seen before a long sleep would lose
    /// to every commit made during it.
    pub(super) async fn run<T, E, Op, OpF, Rf, RfF, Sl, SlF>(
        self,
        mut op: Op,
        mut refresh: Rf,
        mut sleep: Sl,
    ) -> std::result::Result<T, E>
    where
        E: std::fmt::Display,
        Op: FnMut() -> OpF,
        OpF: std::future::Future<Output = std::result::Result<T, E>>,
        Rf: FnMut() -> RfF,
        RfF: std::future::Future<Output = ()>,
        Sl: FnMut(StdDuration) -> SlF,
        SlF: std::future::Future<Output = ()>,
    {
        let started = std::time::Instant::now();
        let mut attempt = 1;
        loop {
            let error = match op().await {
                Ok(value) => return Ok(value),
                Err(error) => error,
            };
            let delay = self.delay_after(attempt);
            if !is_commit_conflict(&error)
                || attempt >= self.max_attempts
                || started.elapsed() + delay >= self.max_elapsed
            {
                return Err(error);
            }
            tracing::info!(attempt, ?delay, %error, "compaction preempted by a concurrent write; retrying");
            sleep(delay).await;
            refresh().await;
            attempt += 1;
        }
    }
}

/// Compact one table, retrying commit conflicts within `backoff`.
async fn compact_table(
    table: &Table,
    backoff: ConflictBackoff,
) -> lancedb::Result<lancedb::table::OptimizeStats> {
    backoff
        .run(
            || {
                table.optimize(OptimizeAction::Compact {
                    options: bounded_compaction_options(),
                    remap_options: None,
                })
            },
            || async {
                let _ = table.checkout_latest().await;
            },
            tokio::time::sleep,
        )
        .await
}

impl VectorStore {
    /// Compact every table. CALLER MUST HOLD the maintenance lock.
    ///
    /// One table's failure must not skip the rest — they are independent
    /// datasets and a partial sweep still reclaims.
    pub(super) async fn compact_locked(
        &self,
        tables: &[(&'static str, &Table)],
        backoff: ConflictBackoff,
    ) -> Result<()> {
        let mut first_err = None;
        for (name, table) in tables {
            let mut r = compact_table(table, backoff)
                .await
                .with_context(|| format!("Failed to compact {name} table"));

            // Lance's incremental FTS-index remap can panic while compacting
            // the chunks table. A full replacement build is the upstream-safe
            // recovery path: it discards the broken incremental generation,
            // after which the same bounded compaction can proceed. Never apply
            // this to unrelated compaction errors (I/O, schema, OOM, etc.).
            if should_rebuild_fts_after(name, &r) {
                tracing::warn!(
                    error = %r.as_ref().expect_err("checked above"),
                    "FTS incremental compaction panicked; rebuilding the FTS index and retrying once"
                );
                r = match self.rebuild_fts_index().await {
                    Err(e) => Err(
                        e.context("Failed to rebuild FTS index after incremental compaction panic")
                    ),
                    Ok(()) => compact_table(table, backoff)
                        .await
                        .context("Failed to compact chunks table after FTS rebuild"),
                };
            }
            if let Err(e) = r {
                first_err.get_or_insert(e);
            }
        }
        first_err.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
#[path = "lance_compact_tests.rs"]
mod tests;
