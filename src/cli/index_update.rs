//! One adapter-supplied update. Only the adapter interprets checkpoint strings.
use super::{
    load_embedder, open_vectors, IndexBeadArgs, OutputConfig, BEADS_HASH_REPO, BEADS_SOURCE_LABEL,
};
use crate::config::{BeadsConfig, Config};
use crate::index::beads::{bead_file_path, chunks_from_records, content_hash, rig_of, IssueRecord};
use crate::storage::MetadataStore;
use crate::types::Chunk;
use anyhow::{ensure, Context, Result};
use fs4::FileExt;
use std::{collections::HashSet, io::Read, path::Path};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_ID_BYTES: usize = 128;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    previous: Option<String>,
    checkpoint: String,
    upsert: Vec<IssueRecord>,
    remove: Vec<String>,
}

struct Batch {
    previous: Option<String>,
    checkpoint: String,
    keys: Vec<String>,
    chunks: Vec<Chunk>,
}

fn prepare(input: impl Read, config: &BeadsConfig, rig: &str) -> Result<Batch> {
    let mut bytes = Vec::new();
    input.take(MAX_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "Update exceeds 4 MiB");
    let update: Update = serde_json::from_slice(&bytes)?;
    ensure!(
        update.upsert.len() + update.remove.len() <= 500,
        "Update exceeds 500 items"
    );
    ensure!(
        Some(&update.checkpoint) != update.previous.as_ref(),
        "Checkpoint must change"
    );
    // Include filtered rows in the replacement set so newly hidden items disappear.
    let mut keys = HashSet::new();
    for id in update
        .remove
        .iter()
        .chain(update.upsert.iter().map(|row| &row.id))
    {
        // Comment assembly copies the issue ID once per comment.
        ensure!(
            id.len() <= MAX_ID_BYTES,
            "Item ID exceeds {MAX_ID_BYTES} bytes"
        );
        ensure!(
            !id.trim().is_empty() && keys.insert(bead_file_path(rig, id)),
            "Empty or duplicate item ID"
        );
    }
    Ok(Batch {
        previous: update.previous,
        checkpoint: update.checkpoint,
        keys: keys.into_iter().collect(),
        chunks: chunks_from_records(config, rig, update.upsert),
    })
}

pub(super) async fn run(
    root: &Path,
    config: &Config,
    args: &IndexBeadArgs,
    output: OutputConfig,
) -> Result<()> {
    let db = &args.bead_id;
    let rig = rig_of(db);
    let board = &config.beads;
    ensure!(
        board.enabled
            && !rig.is_empty()
            && !rig.contains(':')
            && board.databases.contains(db)
            && board.databases.iter().filter(|d| rig_of(d) == rig).count() == 1,
        "Expected an enabled, unambiguous configured database"
    );
    let key = format!("index.checkpoint:{BEADS_HASH_REPO}:{rig}");
    let path = Config::db_path(root);
    if args.checkpoint {
        let value = MetadataStore::open(&path)?.get_meta(&key)?;
        println!("{}", serde_json::to_string(&value)?);
        return Ok(());
    }
    let batch = prepare(std::io::stdin().lock(), board, rig)?;
    apply(root, config, &key, &batch, async || {
        let texts: Vec<_> = batch.chunks.iter().map(|c| c.content.as_str()).collect();
        if texts.is_empty() {
            return Ok(vec![]);
        }
        load_embedder(config).await?.embed_batch(&texts).await
    })
    .await?;
    if output.json || !output.quiet {
        println!("{}", serde_json::to_string(&batch.checkpoint)?);
    }
    Ok(())
}

async fn apply(
    root: &Path,
    config: &Config,
    key: &str,
    batch: &Batch,
    embed: impl AsyncFnOnce() -> Result<Vec<Vec<f32>>>,
) -> Result<()> {
    let path = Config::db_path(root);
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path.with_extension("update.lock"))?;
    lock.try_lock_exclusive()
        .context("Another index update is in progress")?;
    let store = MetadataStore::open(&path)?;
    let repo = BEADS_HASH_REPO;
    let current = store.get_meta(key)?;
    if current.as_ref() == Some(&batch.checkpoint) {
        return Ok(());
    }
    ensure!(current == batch.previous, "Stale update checkpoint");
    let mut vectors = open_vectors(root, config, &store).await?;
    let embeddings = embed().await?;
    ensure!(
        embeddings.len() == batch.chunks.len(),
        "Incomplete embeddings"
    );
    vectors.delete_by_file(&batch.keys, Some(repo)).await?;
    store.delete_file_hashes(Some(repo), &batch.keys)?;
    if !batch.chunks.is_empty() {
        vectors
            .insert(
                &batch.chunks,
                &embeddings,
                &vec![None; batch.chunks.len()],
                repo,
                BEADS_SOURCE_LABEL,
                &chrono::Utc::now().timestamp().to_string(),
            )
            .await?;
        let hashes: Vec<_> = batch
            .chunks
            .iter()
            .map(|c| content_hash(&c.content))
            .collect();
        let entries: Vec<_> = batch
            .chunks
            .iter()
            .zip(&hashes)
            .map(|(c, h)| (c.file_path.as_str(), h.as_str()))
            .collect();
        store.set_file_hashes_bulk(repo, &entries)?;
    }
    store.set_meta(key, &batch.checkpoint)
}

#[cfg(test)]
#[path = "index_update_tests.rs"]
mod tests;
