use super::*;

#[tokio::test]
async fn moved_board_rebuilds_then_refreshes_only_touched_items() {
    let legacy = BoardFixture::default().serve(false).await;
    let first = refresh(&legacy, DB, None, 10).await.unwrap();
    assert!(first.full);
    assert_eq!(first.chunks.len(), 3);

    let board = BoardFixture::default();
    let split = board.serve(true).await;
    let reset = refresh(&split, DB, Some(&first.cursor), 10).await.unwrap();
    assert!(reset.full);
    assert_eq!(reset.chunks.len(), 3);
    assert_eq!(board.queries.lock().unwrap().len(), 3);
    assert_eq!(reset.cursor.store_id, "new");
    assert_eq!(reset.cursor.local_tx, 1);

    board
        .changed
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let delta = refresh(&split, DB, Some(&reset.cursor), 10).await.unwrap();
    assert!(!delta.full);
    assert_eq!(delta.cursor.local_tx, 2);
    assert_eq!(delta.chunks.len(), 2);
    assert_eq!(board.queries.lock().unwrap().len(), 5);

    // Apply the delta as an indexer would, replacing every touched key.
    let mut index: HashMap<_, _> = reset
        .chunks
        .into_iter()
        .map(|chunk| (chunk.file_path, chunk.content))
        .collect();
    for key in delta.remove {
        index.remove(&key);
    }
    index.extend(
        delta
            .chunks
            .into_iter()
            .map(|chunk| (chunk.file_path, chunk.content)),
    );
    assert_eq!(index.len(), 3);
    assert!(index["beads:demo:add"].contains("new"));
    assert!(index["beads:demo:edit"].contains("after"));
    assert!(index["beads:demo:stable"].contains("same"));
    assert!(!index.contains_key("beads:demo:drop"));
}

#[tokio::test]
async fn epoch_change_rebuilds_and_wrong_owner_is_refused() {
    let board = BoardFixture::default();
    let mut split = board.serve(true).await;
    let mut cursor = refresh(&split, DB, None, 10).await.unwrap().cursor;
    cursor.log_epoch = "retired".into();
    assert!(refresh(&split, DB, Some(&cursor), 10).await.unwrap().full);
    split.seeds.owners.get_mut(DB).unwrap().store_id = "other".into();
    assert!(refresh(&split, DB, None, 10).await.is_err());
    assert!(changes_page(&split, DB, 1, 10).await.is_err());
    assert_eq!(board.queries.lock().unwrap().len(), 6);
}

#[test]
fn malformed_feed_records_and_unproven_watermarks_are_errors() {
    for page in [
        json!({"records":[{}],"next_tx":1,"watermark_tx":1}),
        json!({"records":[],"next_tx":1,"watermark_tx":0}),
        json!({"records":[],"next_tx":1}),
        json!({"records":[],"next_tx":1,"watermark_tx":1,"truncated":true}),
    ] {
        assert!(parse_changes(&page.to_string()).is_err());
    }
}

#[tokio::test]
async fn unsafe_graph_is_refused_before_sending() {
    let board = BoardFixture::default();
    let mut c = board.serve(false).await;
    c.seeds
        .graphs
        .insert(DB.into(), format!("{BOARD}> FROM <{BOARD}"));
    let err = fetch_from_graph(&c, DB, None).await.unwrap_err();
    assert!(err.to_string().contains("invalid board graph IRI"));
    assert!(board.queries.lock().unwrap().is_empty());
}

fn configure_token(c: &mut BeadsConfig, path: &std::path::Path) {
    let mut seeds = serde_json::to_value(&c.seeds).unwrap();
    seeds["owners"][DB]["token_file"] = json!(path);
    c.seeds = serde_json::from_value(seeds).unwrap();
}

#[tokio::test]
async fn owner_token_rotates_and_stays_off_legacy_requests() {
    let board = BoardFixture::default();
    let mut c = board.serve(true).await;
    let file = tempfile::NamedTempFile::new().unwrap();
    configure_token(&mut c, file.path());
    for token in ["sample-one", "sample-two"] {
        std::fs::write(file.path(), format!("{token}\n")).unwrap();
        refresh(&c, DB, None, 10).await.unwrap();
        assert_eq!(
            *board.auth.lock().unwrap(),
            vec![Some(format!("Bearer {token}")); 4]
        );
        board.auth.lock().unwrap().clear();
        assert!(!format!("{:?}", c.seeds).contains(token));
    }
    let legacy = BoardFixture::default();
    let mut mixed = legacy.serve(false).await;
    mixed
        .seeds
        .owners
        .insert("another".into(), c.seeds.owners.remove(DB).unwrap());
    refresh(&mixed, DB, None, 10).await.unwrap();
    assert_eq!(*legacy.auth.lock().unwrap(), vec![None; 4]);
}

#[tokio::test]
async fn invalid_owner_token_prevents_all_requests() {
    let board = BoardFixture::default();
    let mut c = board.serve(true).await;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("token");
    configure_token(&mut c, &path);
    for content in [None, Some(""), Some("  "), Some("a\nb"), Some("bad token")] {
        if let Some(value) = content {
            std::fs::write(&path, value).unwrap();
        }
        assert!(refresh(&c, DB, None, 10).await.is_err());
        assert!(fetch_from_graph(&c, DB, None).await.is_err());
        assert!(board.auth.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn owner_denials_are_errors_without_echoing_credentials() {
    use axum::{http::StatusCode, routing::any, Router};
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), "example-secret").unwrap();
    for status in [StatusCode::UNAUTHORIZED, StatusCode::FORBIDDEN] {
        let app = Router::new().fallback(any(move || async move { (status, "example-secret") }));
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let mut c = BoardFixture::default().serve(true).await;
        c.seeds.owners.get_mut(DB).unwrap().url =
            format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        configure_token(&mut c, file.path());
        for err in [
            refresh(&c, DB, None, 10).await.err().unwrap(),
            fetch_from_graph(&c, DB, None).await.err().unwrap(),
        ] {
            let message = format!("{err:#}");
            assert!(message.contains(status.as_str()));
            assert!(!message.contains("example-secret"));
        }
    }
}

#[test]
fn owner_token_transport_requires_exact_host_exception() {
    use client::check_transport;
    for url in [
        "https://example.org",
        "http://localhost:8000",
        "http://127.0.0.1",
        "http://[::1]",
    ] {
        check_transport(url, &[]).unwrap();
    }
    let hosts = ["example.org".to_owned()];
    assert!(check_transport("http://example.org", &[]).is_err());
    check_transport("http://example.org:8000", &hosts).unwrap();
    for url in [
        "http://example.org.invalid",
        "http://other.example.org",
        "http://example.org@other.example.org",
        "ftp://example.org",
    ] {
        assert!(check_transport(url, &hosts).is_err());
    }
}
