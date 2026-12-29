use super::*;
use crate::types::{Chunk, ChunkType};

fn page(rig: &str, tx: i64, titles: &[&str]) -> seeds::Refresh {
    seeds::Refresh {
        full: tx == 1,
        remove: vec![],
        chunks: titles
            .iter()
            .enumerate()
            .map(|(i, title)| {
                let path = bead_file_path(rig, &i.to_string());
                Chunk {
                    id: path.clone(),
                    file_path: path,
                    name: Some(title.to_string()),
                    content: title.to_string(),
                    chunk_type: ChunkType::Issue,
                    language: "beads".into(),
                    tags: String::new(),
                    start_line: 1,
                    end_line: 1,
                }
            })
            .collect(),
        cursor: seeds::BoardCursor {
            graph: format!("urn:{rig}"),
            store_id: "test".into(),
            log_epoch: "one".into(),
            local_tx: tx,
        },
    }
}

#[tokio::test]
async fn failed_checkpoint_replays_without_duplicates_and_sweeps_only_one_rig() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("index.db");
    let mut vectors = VectorStore::open_with_dim(&dir.path().join("vectors"), 4).await?;
    let store = MetadataStore::open(&db)?;
    let key = "seeds.cursor:demo";
    let first = page("demo", 1, &["old", "deleted", "mail"]);
    apply(
        &store,
        &mut vectors,
        "demo",
        key,
        &first,
        &vec![vec![1.; 4]; 3],
    )
    .await?;
    apply(
        &store,
        &mut vectors,
        "other",
        "seeds.cursor:other",
        &page("other", 1, &["keep"]),
        &[vec![1.; 4]],
    )
    .await?;

    let mut delta = page("demo", 2, &["edited", " Inbox: pointer"]);
    delta.remove = first.chunks.iter().map(|c| c.file_path.clone()).collect();
    exclude_inbox(&mut delta);
    assert_eq!(delta.chunks.len(), 1);
    let fault = rusqlite::Connection::open(&db)?;
    fault.execute_batch("CREATE TRIGGER fail_checkpoint BEFORE INSERT ON meta BEGIN SELECT RAISE(ABORT,'checkpoint failure'); END;")?;
    let embeddings = [vec![2.; 4]];
    let err = apply(&store, &mut vectors, "demo", key, &delta, &embeddings)
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("checkpoint failure"));
    fault.execute_batch("DROP TRIGGER fail_checkpoint")?;
    drop(store);
    let store = MetadataStore::open(&db)?;
    assert_eq!(previous(&store, key)?, Some(first.cursor));
    apply(&store, &mut vectors, "demo", key, &delta, &embeddings).await?;
    assert_eq!(previous(&store, key)?, Some(delta.cursor));
    assert_eq!(vectors.count().await?, 2);
    assert_eq!(store.get_all_indexed_files(BEADS_HASH_REPO)?.len(), 2);
    assert_eq!(
        store.get_file_hash(BEADS_HASH_REPO, "beads:demo:0")?,
        Some(content_hash("edited"))
    );
    apply(
        &store,
        &mut vectors,
        "demo",
        key,
        &page("demo", 1, &[]),
        &[],
    )
    .await?;
    assert_eq!(
        vectors.get_all_file_paths(Some(BEADS_HASH_REPO)).await?,
        vec!["beads:other:0"]
    );
    assert_eq!(store.get_all_indexed_files(BEADS_HASH_REPO)?.len(), 1);
    Ok(())
}
