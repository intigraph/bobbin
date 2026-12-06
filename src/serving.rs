//! Bounded blocking work for the async serving paths.
//!
//! A cancelled request must not release its slot while native work is still
//! running. Move the permit (and any model-cache guard) INTO the blocking task.
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::sync::{Mutex, Semaphore};

static BLOCKING: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));
const ADMISSION_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = tokio::time::timeout(ADMISSION_TIMEOUT, BLOCKING.clone().acquire_owned())
        .await
        .context("embedding worker admission timed out")??;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    .context("blocking embedding worker failed")?
}

/// One live model configuration per serving process. Configuration changes
/// require a restart rather than retaining a native thread pool per request.
/// Failed initialization leaves the cache empty and retryable.
pub(crate) struct ModelCache<T>(Arc<Mutex<Option<(String, T)>>>);

impl<T> Default for ModelCache<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(None)))
    }
}

impl<T: Clone + Send + 'static> ModelCache<T> {
    pub(crate) async fn get_or_init(
        &self,
        key: String,
        init: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let mut state = tokio::time::timeout(ADMISSION_TIMEOUT, self.0.clone().lock_owned())
            .await
            .context("model initialization admission timed out")?;
        if let Some((cached_key, value)) = state.as_ref() {
            anyhow::ensure!(
                cached_key == &key,
                "embedding configuration changed; restart the server to replace its shared model"
            );
            return Ok(value.clone());
        }
        blocking(move || {
            let value = init()?;
            *state = Some((key, value.clone()));
            Ok(value)
        })
        .await
    }
}

#[cfg(test)]
#[path = "serving_tests.rs"]
mod tests;
