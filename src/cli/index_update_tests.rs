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

fn fixture(root: &Path) -> Result<Config> {
    std::fs::create_dir_all(Config::data_dir(root))?;
    let mut config = Config::default();
    config.embedding.dimensions = Some(4);
    MetadataStore::open(&Config::db_path(root))?
        .set_meta("embedding_model", &config.embedding.model)?;
    Ok(config)
}

#[tokio::test]
async fn old_schema_preserves_unrelated_vector_and_checkpoint() -> Result<()> {
    use arrow_array::{
        types::Float32Type, FixedSizeListArray, RecordBatch, RecordBatchIterator, StringArray,
    };
    use futures::TryStreamExt;
    use lancedb::query::{ExecutableQuery, QueryBase};
    use std::sync::Arc;

    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let config = fixture(root)?;
    let db = Config::db_path(root);
    let key = "index.checkpoint:beads-issues:demo";
    MetadataStore::open(&db)?.set_meta(key, "current")?;

    let path = Config::lance_path(root);
    let conn = lancedb::connect(path.to_str().unwrap()).execute().await?;
    let vector =
        FixedSizeListArray::from_iter_primitive::<Float32Type, _, _>([Some([Some(7.0); 4])], 4);
    let row = RecordBatch::try_from_iter([
        (
            "id",
            Arc::new(StringArray::from(vec!["unrelated"])) as arrow_array::ArrayRef,
        ),
        ("vector", Arc::new(vector)),
    ])?;
    let schema = row.schema();
    let reader = RecordBatchIterator::new(std::iter::once(Ok(row)), schema);
    conn.create_table(
        "chunks",
        Box::new(reader) as Box<dyn arrow_array::RecordBatchReader + Send>,
    )
    .execute()
    .await?;

    for (previous, checkpoint, error) in [
        ("old", "current", None),
        ("old", "next", Some("Stale update checkpoint")),
        ("current", "next", Some("Incompatible chunks schema")),
    ] {
        let page = batch(
            "demo",
            json!({"previous":previous,"checkpoint":checkpoint,
            "upsert":[{"id":"a","title":"new"}],"remove":[]}),
        )?;
        let result = apply(root, &config, key, &page, async || {
            panic!("unexpected embedding")
        })
        .await;
        if let Some(message) = error {
            let err = result.unwrap_err();
            assert!(format!("{err:#}").contains(message), "{err:#}");
        } else {
            result?;
        }
        assert_eq!(
            MetadataStore::open(&db)?.get_meta(key)?.as_deref(),
            Some("current")
        );
        let table = conn.open_table("chunks").execute().await?;
        assert_eq!(table.count_rows(None).await?, 1);
        let mut rows = table.query().only_if("id = 'unrelated'").execute().await?;
        let row = rows.try_next().await?.expect("missing unrelated row");
        let vectors = row
            .column_by_name("vector")
            .unwrap()
            .as_any()
            .downcast_ref::<FixedSizeListArray>()
            .unwrap();
        assert_eq!(
            vectors
                .value(0)
                .as_any()
                .downcast_ref::<arrow_array::Float32Array>()
                .unwrap()
                .values()
                .as_ref(),
            &[7.0; 4]
        );
    }
    Ok(())
}

#[tokio::test]
async fn hash_failure_keeps_checkpoint_and_replay_restores_exact_keys() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let config = fixture(root)?;
    let db = Config::db_path(root);
    let path = Config::lance_path(root);
    let key = "index.checkpoint:beads-issues:demo";
    let first = batch(
        "demo",
        json!({"previous":null,"checkpoint":"opaque/old","remove":[],
        "upsert":[{"id":"a","title":"old"},{"id":"b","title":"deleted"},{"id":"c","title":"mail"}]}),
    )?;
    apply(root, &config, key, &first, async || {
        Ok(vec![vec![1.; 4]; 3])
    })
    .await?;
    let other = batch(
        "other",
        json!({"checkpoint":"keep","remove":[],"upsert":[{"id":"a","title":"keep"}]}),
    )?;
    apply(root, &config, "other", &other, async || {
        Ok(vec![vec![1.; 4]])
    })
    .await?;

    let delta = batch(
        "demo",
        json!({"previous":"opaque/old","checkpoint":"new?","remove":["b"],
        "upsert":[{"id":"a","title":"edited"},{"id":"c","title":" Inbox: pointer"}]}),
    )?;
    assert_eq!(delta.chunks.len(), 1);
    let fault = rusqlite::Connection::open(&db)?;
    fault.execute_batch("CREATE TRIGGER fail_hash BEFORE INSERT ON file_hashes BEGIN SELECT RAISE(ABORT,'hash failure'); END;")?;
    let store = MetadataStore::open(&db)?;
    store.set_meta("probe", "writable")?;
    let embed = async || Ok(vec![vec![2.; 4]]);
    let err = apply(root, &config, key, &delta, embed).await.unwrap_err();
    assert!(format!("{err:#}").contains("hash failure"));
    drop(store);
    fault.execute_batch("DROP TRIGGER fail_hash")?;
    drop(fault);

    let store = MetadataStore::open(&db)?;
    assert_eq!(store.get_meta(key)?.as_deref(), Some("opaque/old"));
    assert_eq!(store.get_meta("probe")?.as_deref(), Some("writable"));
    assert_eq!(store.get_file_hash(BEADS_HASH_REPO, "beads:demo:a")?, None);
    let vectors = crate::storage::VectorStore::open_incremental(&path, 4).await?;
    assert_eq!(vectors.count().await?, 2);
    drop(vectors);
    for _ in 0..2 {
        apply(root, &config, key, &delta, embed).await?;
        let vectors = crate::storage::VectorStore::open_incremental(&path, 4).await?;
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
    assert!(apply(root, &config, key, &first, async || Ok(vec![
        vec![1.; 4];
        3
    ]))
    .await
    .is_err());
    assert_eq!(store.get_meta(key)?.as_deref(), Some("new?"));
    Ok(())
}
