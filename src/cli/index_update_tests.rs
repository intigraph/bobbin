use super::*;
use serde_json::{json, Value};

fn batch(rig: &str, value: Value) -> Result<Batch> {
    prepare(value.to_string().as_bytes(), &BeadsConfig::default(), rig)
}

#[test]
fn rejects_oversized_and_ambiguous_updates() {
    for remove in [
        vec!["a".to_string()],
        (0..500).map(|n| n.to_string()).collect(),
    ] {
        assert!(batch(
            "demo",
            json!({"checkpoint":"next","upsert":[{"id":"a","title":"work"}],"remove":remove})
        )
        .is_err());
    }
    let mut bytes = json!({"checkpoint":"n","upsert":[],"remove":[]})
        .to_string()
        .into_bytes();
    bytes.resize(MAX_BYTES as usize + 1, b' ');
    assert!(prepare(&bytes[..], &BeadsConfig::default(), "demo").is_err());
}

#[test]
fn bounds_id_bytes_before_comment_expansion() {
    let id = "é".repeat(64);
    let update = |id: &str| {
        json!({"checkpoint":"next","remove":[],
        "upsert":[{"id":id,"title":"Inbox: pointer","comments":[{},{}]}]})
    };
    assert!(batch("demo", update(&id)).is_ok());
    let oversized = format!("{id}x");
    for value in [
        update(&oversized),
        json!({"checkpoint":"next","remove":[oversized],"upsert":[]}),
    ] {
        let err = batch("demo", value).err().expect("oversized ID accepted");
        assert_eq!(err.to_string(), "Item ID exceeds 128 bytes");
    }
}

#[tokio::test]
async fn hash_failure_keeps_checkpoint_and_replay_restores_exact_keys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("index.db");
    let path = dir.path().join("vectors");
    let mut vectors = VectorStore::open_with_dim(&path, 4).await?;
    let store = MetadataStore::open(&db)?;
    let key = "index.checkpoint:beads-issues:demo";
    let first = batch(
        "demo",
        json!({"previous":null,"checkpoint":"opaque/old","remove":[],
        "upsert":[{"id":"a","title":"old"},{"id":"b","title":"deleted"},{"id":"c","title":"mail"}]}),
    )?;
    apply(&store, &mut vectors, key, &first, &vec![vec![1.; 4]; 3]).await?;
    let other = batch(
        "other",
        json!({"checkpoint":"keep","remove":[],"upsert":[{"id":"a","title":"keep"}]}),
    )?;
    apply(&store, &mut vectors, "other", &other, &[vec![1.; 4]]).await?;

    let delta = batch(
        "demo",
        json!({"previous":"opaque/old","checkpoint":"new?","remove":["b"],
        "upsert":[{"id":"a","title":"edited"},{"id":"c","title":" Inbox: pointer"}]}),
    )?;
    assert_eq!(delta.chunks.len(), 1);
    let fault = rusqlite::Connection::open(&db)?;
    fault.execute_batch("CREATE TRIGGER fail_hash BEFORE INSERT ON file_hashes BEGIN SELECT RAISE(ABORT,'hash failure'); END;")?;
    store.set_meta("probe", "writable")?;
    let embeddings = [vec![2.; 4]];
    let err = apply(&store, &mut vectors, key, &delta, &embeddings)
        .await
        .unwrap_err();
    assert!(format!("{err:#}").contains("hash failure"));
    drop(store);
    drop(vectors);
    fault.execute_batch("DROP TRIGGER fail_hash")?;
    drop(fault);

    let store = MetadataStore::open(&db)?;
    assert_eq!(store.get_meta(key)?.as_deref(), Some("opaque/old"));
    assert_eq!(store.get_meta("probe")?.as_deref(), Some("writable"));
    assert_eq!(store.get_file_hash(BEADS_HASH_REPO, "beads:demo:a")?, None);
    let mut vectors = VectorStore::open_with_dim(&path, 4).await?;
    assert_eq!(vectors.count().await?, 2);
    for _ in 0..2 {
        apply(&store, &mut vectors, key, &delta, &embeddings).await?;
        assert_eq!(store.get_meta(key)?.as_deref(), Some("new?"));
        assert_eq!(vectors.count().await?, 2);
        let expected = HashSet::from(["beads:demo:a".to_owned(), "beads:other:a".to_owned()]);
        let rows = vectors
            .get_all_chunks_with_embeddings(Some(BEADS_HASH_REPO))
            .await?;
        assert_eq!(rows.len(), 2);
        assert_eq!(store.get_all_indexed_files(BEADS_HASH_REPO)?, expected);
        for (chunk, embedding) in [(&delta.chunks[0], [2.; 4]), (&other.chunks[0], [1.; 4])] {
            let (stored, vector, _) = rows
                .iter()
                .find(|(row, _, _)| row.file_path == chunk.file_path)
                .expect("missing indexed issue");
            assert_eq!(stored.content, chunk.content);
            assert_eq!(vector.as_slice(), embedding);
            assert_eq!(
                store.get_file_hash(BEADS_HASH_REPO, &chunk.file_path)?,
                Some(content_hash(&chunk.content))
            );
        }
    }
    assert!(
        apply(&store, &mut vectors, key, &first, &vec![vec![1.; 4]; 3])
            .await
            .is_err()
    );
    assert_eq!(store.get_meta(key)?.as_deref(), Some("new?"));
    Ok(())
}
