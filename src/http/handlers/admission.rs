use std::sync::Arc;

use crate::operational_metrics::queries::Budget;
use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;

use super::{ErrorBody, Json, StatusCode};

/// Share one budget across query routes, including internal command dispatch.
/// Hold the permit through JSON serialization, independent of model workers.
pub(super) async fn limit_query(
    State(slots): State<Arc<Budget>>,
    request: Request,
    next: Next,
) -> Result<Response, (StatusCode, Json<ErrorBody>)> {
    let _permit = slots.acquire().await.map_err(|message| {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(ErrorBody {
                error: message.into(),
            }),
        )
    })?;
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::http::AppState;
    use axum::body::Body;
    use tower::ServiceExt;

    fn test_state() -> (tempfile::TempDir, Arc<AppState>) {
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
        (dir, state)
    }

    #[tokio::test]
    async fn query_memory_slots_are_shared_and_health_is_independent() {
        let (_dir, state) = test_state();
        let slots = Arc::new(Budget::new(1, 5));
        let app = super::super::router_with_slots(state, slots.clone());
        let get = |uri: &str| {
            app.clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        };
        let held = slots.acquire().await.unwrap();
        let mut search = Box::pin(get("/search?q=example"));
        let mut context = Box::pin(get("/context?q=example"));
        assert!(futures::poll!(&mut search).is_pending());
        assert!(futures::poll!(&mut context).is_pending());
        assert_eq!(get("/healthz").await.unwrap().status(), StatusCode::OK);
        drop(held);
        assert_eq!(search.await.unwrap().status(), StatusCode::OK);
        assert_eq!(context.await.unwrap().status(), StatusCode::OK);
        assert!(slots.render().contains("bobbin_queries_running 0\n"));
        assert!(slots.render().contains("bobbin_queries_waiting 0\n"));
    }

    #[tokio::test]
    async fn mcp_queries_consume_the_http_budget() {
        let (_dir, state) = test_state();
        let app = super::super::router(state);
        let mut held = Vec::new();
        for _ in 0..Config::default().server.max_parallel_queries {
            held.push(crate::mcp::admit_query().await.unwrap());
        }
        // Missing q makes this return immediately once admitted.
        let mut search = Box::pin(
            app.oneshot(
                Request::builder()
                    .uri("/search")
                    .body(Body::empty())
                    .unwrap(),
            ),
        );
        assert!(futures::poll!(&mut search).is_pending());
        drop(held);
        assert_eq!(search.await.unwrap().status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn cancellation_and_handler_errors_release_capacity() {
        use axum::routing::get;
        let slots = Arc::new(Budget::new(1, 5));
        let app = axum::Router::new()
            .route("/hang", get(std::future::pending::<StatusCode>))
            .route(
                "/error",
                get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
            )
            .route_layer(axum::middleware::from_fn_with_state(
                slots.clone(),
                limit_query,
            ));
        let request = |uri: &str| {
            app.clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        };
        let mut active = Box::pin(request("/hang"));
        assert!(futures::poll!(&mut active).is_pending());
        let mut waiting = Box::pin(request("/error"));
        assert!(futures::poll!(&mut waiting).is_pending());
        assert!(slots.render().contains("bobbin_queries_waiting 1\n"));
        drop(waiting);
        assert!(slots.render().contains("bobbin_queries_waiting 0\n"));
        assert!(slots.render().contains("bobbin_queries_refused_total 0\n"));
        drop(active);
        assert_eq!(
            request("/error").await.unwrap().status(),
            StatusCode::INTERNAL_SERVER_ERROR
        );
        assert!(slots.render().contains("bobbin_queries_running 0\n"));
        assert!(slots.acquire().await.is_ok());
    }

    #[tokio::test]
    async fn saturated_routes_return_unavailable() {
        let slots = Arc::new(Budget::new(1, 0));
        let _held = slots.acquire().await.unwrap();
        let (_dir, state) = test_state();
        let app = super::super::router_with_slots(state, slots.clone());
        let get = |uri: &str| {
            app.clone()
                .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        };
        for path in ["/search", "/context", "/grep", "/review", "/similar"] {
            assert_eq!(
                get(path).await.unwrap().status(),
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
    }

    #[test]
    fn query_settings() {
        let config = Config::default().server;
        assert_eq!(config.max_parallel_queries, 4);
        assert_eq!(config.query_wait_seconds, 5);
        let config: Config =
            toml::from_str("[server]\nmax_parallel_queries = 0\nquery_wait_seconds = 2").unwrap();
        assert_eq!(config.server.max_parallel_queries, 0);
        assert_eq!(config.server.query_wait_seconds, 2);
        for bad in [
            "max_parallel_queries = -1",
            "max_parallel_queries = 65536",
            "query_wait_seconds = -1",
            "query_wait_seconds = '5'",
        ] {
            let error = toml::from_str::<Config>(&format!("[server]\n{bad}")).unwrap_err();
            assert!(error
                .to_string()
                .contains(bad.split_whitespace().next().unwrap()));
        }
    }

    #[tokio::test]
    async fn timeout_counts_one_refusal_and_clears_waiter() {
        let budget = Budget::new(1, 1);
        let _held = budget.acquire().await.unwrap();
        assert!(budget.acquire().await.is_err());
        assert!(budget.render().contains("bobbin_queries_waiting 0\n"));
        assert!(budget.render().contains("bobbin_queries_refused_total 1\n"));
    }

    #[tokio::test]
    async fn query_limits_and_refusals() {
        for limit in [1, 4, 0] {
            let budget = Budget::new(limit, 0);
            let mut held = vec![];
            let count = if limit == 0 { 8 } else { limit };
            for _ in 0..count {
                held.push(budget.acquire().await.unwrap());
            }
            assert!(budget
                .render()
                .contains(&format!("bobbin_queries_running {count}\n")));
            if limit != 0 {
                assert!(budget.acquire().await.is_err());
                assert!(budget.render().contains("bobbin_queries_refused_total 1\n"));
            }
            drop(held);
            assert!(budget.render().contains("bobbin_queries_running 0\n"));
            assert!(budget.acquire().await.is_ok());
        }
    }
}
