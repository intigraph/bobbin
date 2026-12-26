use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use tokio::sync::Semaphore;

use super::{ErrorBody, Json, StatusCode};

/// Share one budget across query routes, including internal command dispatch.
/// Hold the permit through JSON serialization, independent of model workers.
pub(super) async fn limit_query(
    State(slots): State<Arc<Semaphore>>,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<ErrorBody>)> {
    let Ok(Ok(_permit)) = tokio::time::timeout(Duration::from_secs(5), slots.acquire()).await
    else {
        return Err((
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorBody {
                error: "Query capacity exhausted. Retry later.".into(),
            }),
        ));
    };
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::AppState;
    use axum::body::Body;
    use tower::ServiceExt;

    #[tokio::test]
    async fn query_memory_slots_are_shared_and_health_is_independent() {
        let dir = tempfile::tempdir().unwrap();
        let state = Arc::new(AppState {
            repo_root: dir.path().to_owned(),
            config: Default::default(),
            resolved_sources: Default::default(),
            inner_router: Default::default(),
            tags_config: Default::default(),
            embedder: Default::default(),
            index_queue: Default::default(),
        });
        let slots = Arc::new(Semaphore::new(2));
        let app = super::super::router_with_slots(state, slots.clone());
        let get = |uri: &str| {
            app.clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        };
        let held = slots.acquire_many(2).await.unwrap();
        let mut search = Box::pin(get("/search?q=example"));
        let mut context = Box::pin(get("/context?q=example"));
        assert!(futures::poll!(&mut search).is_pending());
        assert!(futures::poll!(&mut context).is_pending());
        assert_eq!(get("/healthz").await.unwrap().status(), StatusCode::OK);
        drop(held);
        assert_eq!(search.await.unwrap().status(), StatusCode::OK);
        assert_eq!(context.await.unwrap().status(), StatusCode::OK);
        assert_eq!(slots.available_permits(), 2);

        slots.close();
        for path in ["/search", "/context", "/grep", "/review", "/similar"] {
            assert_eq!(
                get(path).await.unwrap().status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
    }
}
