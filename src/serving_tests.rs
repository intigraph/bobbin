use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[tokio::test(flavor = "current_thread")]
async fn concurrent_initialization_shares_one_model_and_failure_is_retryable() {
    let cache = Arc::new(ModelCache::default());
    let calls = Arc::new(AtomicUsize::new(0));
    assert!(cache
        .get_or_init("model".into(), || anyhow::bail!("missing model"))
        .await
        .is_err());
    let mut tasks = Vec::new();
    for _ in 0..20 {
        let cache = cache.clone();
        let calls = calls.clone();
        tasks.push(tokio::spawn(async move {
            cache
                .get_or_init("model".into(), move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(25));
                    Ok(42)
                })
                .await
                .unwrap()
        }));
    }
    for task in tasks {
        assert_eq!(task.await.unwrap(), 42);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(cache
        .get_or_init("changed".into(), || Ok(99))
        .await
        .is_err());
}

#[tokio::test(flavor = "current_thread")]
async fn cancelled_initialization_keeps_ownership_until_native_work_finishes() {
    let cache = Arc::new(ModelCache::default());
    let first_cache = cache.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let first = tokio::spawn(async move {
        first_cache
            .get_or_init("model".into(), move || {
                let _ = started_tx.send(());
                std::thread::sleep(Duration::from_millis(100));
                Ok(7)
            })
            .await
    });
    started_rx.await.unwrap();
    first.abort();
    let value = cache
        .get_or_init("model".into(), || {
            panic!("duplicate initialization after cancellation")
        })
        .await
        .unwrap();
    assert_eq!(value, 7);
}

#[tokio::test(flavor = "current_thread")]
async fn slow_native_work_does_not_starve_http_or_mcp_listeners() {
    // Actual HTTP and stateless MCP transports, without loading ONNX. A
    // single Tokio worker makes synchronous native work on it a real failure.
    let dir = tempfile::tempdir().unwrap();
    let config_path = crate::config::Config::config_path(dir.path());
    std::fs::create_dir_all(config_path.parent().unwrap()).unwrap();
    let mut config = crate::config::Config::default();
    config.server.bind_address = Some("127.0.0.1".into());
    std::fs::write(&config_path, toml::to_string(&config).unwrap()).unwrap();
    // Reserve both together so the OS cannot return the same port twice.
    let http_reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mcp_reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let http_port = http_reservation.local_addr().unwrap().port();
    let mcp_port = mcp_reservation.local_addr().unwrap().port();
    drop((http_reservation, mcp_reservation));
    let http = tokio::spawn(crate::http::run_server(dir.path().to_path_buf(), http_port));
    let mcp = tokio::spawn(crate::mcp::run_http_server(
        dir.path().to_path_buf(),
        mcp_port,
        None,
        "default".into(),
    ));
    let client = reqwest::Client::new();
    let health = format!("http://127.0.0.1:{http_port}/healthz");
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if client.get(&health).send().await.is_ok()
                && tokio::net::TcpStream::connect(("127.0.0.1", mcp_port))
                    .await
                    .is_ok()
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let slow = tokio::spawn(blocking(move || {
        let _ = started_tx.send(());
        std::thread::sleep(Duration::from_secs(2));
        Ok(())
    }));
    started_rx.await.unwrap();
    assert!(
        !slow.is_finished(),
        "native work blocked the runtime before probes could run"
    );
    tokio::time::timeout(Duration::from_secs(1), async {
        assert!(client.get(&health).send().await.unwrap().status().is_success());
        let response = client.post(format!("http://127.0.0.1:{mcp_port}/mcp"))
            .header("Accept", "application/json, text/event-stream")
            .json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}))
            .send().await.unwrap();
        assert!(response.status().is_success());
        assert!(response.text().await.unwrap().contains("serverInfo"));
    }).await.expect("native work blocked listener progress");
    assert!(
        !slow.is_finished(),
        "probes only completed after native work ended"
    );
    slow.await.unwrap().unwrap();
    http.abort();
    mcp.abort();
}

#[tokio::test(flavor = "current_thread")]
async fn blocking_budget_bounds_bursts_and_releases_after_error() {
    let active = Arc::new(AtomicUsize::new(0));
    let peak = Arc::new(AtomicUsize::new(0));
    let mut tasks = Vec::new();
    for n in 0..12 {
        let active = active.clone();
        let peak = peak.clone();
        tasks.push(tokio::spawn(blocking(move || {
            let count = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(count, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(10));
            active.fetch_sub(1, Ordering::SeqCst);
            anyhow::ensure!(n != 0, "injected native failure");
            Ok(())
        })));
    }
    let mut failures = 0;
    for task in tasks {
        if task.await.unwrap().is_err() {
            failures += 1;
        }
    }
    assert_eq!(failures, 1);
    assert_eq!(active.load(Ordering::SeqCst), 0);
    assert!(peak.load(Ordering::SeqCst) <= 2);
    blocking(|| Ok(())).await.unwrap();
}
