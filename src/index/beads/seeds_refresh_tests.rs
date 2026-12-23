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
