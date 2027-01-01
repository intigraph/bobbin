//! Tests for compaction's conflict retry (sidecar of `lance_compact.rs`).
use super::*;
use arrow_array::Int32Array;
use std::cell::{Cell, RefCell};

const CONFLICT: &str = "Retryable commit conflict for version 630141: This Rewrite transaction \
                        was preempted by concurrent transaction Delete at version 630141.";

/// Drive the policy with an op that fails `failures` times. Returns the
/// result, the number of attempts, and the delays requested.
async fn drive(
    backoff: ConflictBackoff,
    failures: u32,
    message: &str,
) -> (std::result::Result<(), String>, u32, Vec<StdDuration>) {
    let attempts = Cell::new(0);
    let delays = RefCell::new(Vec::new());
    let result = backoff
        .run(
            || {
                attempts.set(attempts.get() + 1);
                let failed = attempts.get() <= failures;
                async move {
                    if failed {
                        Err(message.to_string())
                    } else {
                        Ok(())
                    }
                }
            },
            || async {},
            |delay| {
                delays.borrow_mut().push(delay);
                async {}
            },
        )
        .await;
    (result, attempts.get(), delays.into_inner())
}

#[tokio::test]
async fn scheduled_retry_is_bounded_with_growing_capped_delays() {
    let backoff = ConflictBackoff::SCHEDULED;
    let (result, attempts, delays) = drive(backoff, u32::MAX, CONFLICT).await;
    assert_eq!(result.unwrap_err(), CONFLICT, "the conflict is surfaced");
    assert_eq!(attempts, backoff.max_attempts);
    assert_eq!(delays.len() as u32, backoff.max_attempts - 1);
    assert_eq!(delays[0], backoff.first_delay);
    assert!(delays.windows(2).all(|w| w[1] > w[0]), "{delays:?}");
    assert!(delays.iter().all(|d| *d <= backoff.max_delay));
    let total: StdDuration = delays.iter().sum();
    assert!(total >= StdDuration::from_secs(30), "too short: {total:?}");
}

#[tokio::test]
async fn an_unrelated_error_is_not_retried() {
    let (result, attempts, delays) =
        drive(ConflictBackoff::SCHEDULED, u32::MAX, "corrupt manifest").await;
    assert!(result.is_err());
    assert_eq!(attempts, 1);
    assert!(delays.is_empty());
}

#[tokio::test]
async fn no_attempt_starts_past_the_elapsed_budget() {
    let spent = ConflictBackoff {
        max_elapsed: StdDuration::ZERO,
        ..ConflictBackoff::SCHEDULED
    };
    let (result, attempts, _) = drive(spent, u32::MAX, CONFLICT).await;
    assert!(result.is_err());
    assert_eq!(attempts, 1);
}

#[test]
fn only_a_scheduled_caller_gets_the_long_retry() {
    // Read-path compaction runs inline in a request and must stay short.
    assert_eq!(
        ConflictBackoff::for_wait(LockWait::NoWait),
        ConflictBackoff::OPPORTUNISTIC
    );
    assert_eq!(
        ConflictBackoff::for_wait(LockWait::UpTo(StdDuration::from_secs(1))),
        ConflictBackoff::SCHEDULED
    );
}

/// A table of three ten-row fragments, plus a second handle on it, as another
/// process would have.
async fn table_with_second_handle(path: &str) -> (Table, Table) {
    let schema = Arc::new(Schema::new(vec![Field::new("i", DataType::Int32, false)]));
    let rows = |from: i32| {
        let ids = Arc::new(Int32Array::from_iter_values(from..from + 10));
        let batch = RecordBatch::try_new(schema.clone(), vec![ids]).unwrap();
        VectorStore::batch_to_reader(batch, schema.clone())
    };
    let conn = connect(path).execute().await.unwrap();
    let table = conn.create_table("t", rows(0)).execute().await.unwrap();
    for from in [10, 20] {
        table.add(rows(from)).execute().await.unwrap();
    }
    let other = connect(path).execute().await.unwrap();
    let other = other.open_table("t").execute().await.unwrap();
    (table, other)
}

/// Compact while another handle deletes a row before each of the first
/// `deletes` attempts, so that Lance itself rejects each of those commits.
async fn compact_against_deletes(backoff: ConflictBackoff, deletes: i32) -> (Result<()>, i32) {
    let dir = tempfile::tempdir().unwrap();
    let (table, other) = table_with_second_handle(dir.path().to_str().unwrap()).await;
    let (table, other) = (&table, &other);
    let attempts = Cell::new(0);
    let result = backoff
        .run(
            || {
                let n = attempts.replace(attempts.get() + 1);
                async move {
                    if n < deletes {
                        other.delete(&format!("i = {n}")).await.unwrap();
                    }
                    table
                        .optimize(OptimizeAction::Compact {
                            options: bounded_compaction_options(),
                            remap_options: None,
                        })
                        .await
                }
            },
            || async { table.checkout_latest().await.unwrap() },
            |_| async {},
        )
        .await;
    if result.is_ok() {
        let left = table.count_rows(None).await.unwrap();
        assert_eq!(left as i32, 30 - deletes, "deletes must survive compaction");
    }
    (result.map(|_| ()).map_err(Into::into), attempts.get())
}

#[tokio::test]
async fn compaction_outlasts_a_burst_of_real_concurrent_deletes() {
    // The former three tries lose to four deletes; this is the reported failure.
    let (result, attempts) = compact_against_deletes(ConflictBackoff::OPPORTUNISTIC, 4).await;
    let error = result.expect_err("three attempts lose to four deletes");
    assert!(is_commit_conflict(&error), "{error:#}");
    assert_eq!(attempts, 3);

    let (result, attempts) = compact_against_deletes(ConflictBackoff::SCHEDULED, 4).await;
    result.expect("the scheduled sweep retries past the burst");
    assert_eq!(attempts, 5);
}
