//! One notification, one feed page. A failed write leaves the old position
//! intact so redelivery replaces the same keys, even after partial insertion.
use super::{index::BEADS_HASH_REPO, index_bead::open_index, OutputConfig};
use crate::config::{BeadsSource, Config};
use crate::index::beads::{bead_file_path, is_inbox_pointer, rig_of, seeds};
use crate::index::source::content_hash;
use crate::storage::{MetadataStore, VectorStore};
use anyhow::{ensure, Context, Result};
use fs4::FileExt;
use std::path::PathBuf;

#[derive(clap::Args)]
pub struct Args {
    /// Exact database name from [beads].databases
    database: String,
    /// Directory containing .bobbin/
    #[arg(default_value = ".")]
    path: PathBuf,
}

fn previous(store: &MetadataStore, key: &str) -> Result<Option<seeds::BoardCursor>> {
    store
        .get_meta(key)?
        .map(|s| serde_json::from_str(&s))
        .transpose()
        .context("Invalid Seeds cursor")
}

pub async fn run(args: Args, output: OutputConfig) -> Result<()> {
    let root = args.path.canonicalize()?;
    let config = Config::load(&Config::config_path(&root))?;
    let board = &config.beads;
    let db = &args.database;
    let rig = rig_of(db);
    ensure!(
        board.enabled && board.source == BeadsSource::Seeds,
        "Enable the Seeds bead source first"
    );
    ensure!(
        !rig.is_empty()
            && !rig.contains(':')
            && board.databases.contains(db)
            && board.databases.iter().filter(|d| rig_of(d) == rig).count() == 1,
        "Unknown or ambiguous Seeds database"
    );

    // Serialize from cursor read through commit, including across CLI processes.
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(Config::db_path(&root).with_extension("seeds.lock"))?;
    lock.try_lock_exclusive()
        .context("Another Seeds event is in progress, retry delivery")?;
    let (store, mut vectors, embedder) = open_index(&root, &config).await?;
    let key = format!("seeds.cursor:{db}");
    let prior = previous(&store, &key)?;
    let mut page = seeds::refresh(
        board,
        db,
        prior.as_ref(),
        board.seeds.page_size.clamp(1, 500),
    )
    .await?;
    exclude_inbox(&mut page);
    let texts: Vec<_> = page.chunks.iter().map(|c| c.content.as_str()).collect();
    let embeddings = if texts.is_empty() {
        vec![]
    } else {
        embedder.embed_batch(&texts).await?
    };
    apply(&store, &mut vectors, rig, &key, &page, &embeddings).await?;
    if output.json {
        println!("{}", serde_json::to_string(&page.cursor)?);
    } else if !output.quiet {
        println!("Seeds {db} through transaction {}", page.cursor.local_tx);
    }
    Ok(())
}

fn exclude_inbox(page: &mut seeds::Refresh) {
    page.chunks
        .retain(|c| !c.name.as_deref().is_some_and(is_inbox_pointer));
}

async fn apply(
    store: &MetadataStore,
    vectors: &mut VectorStore,
    rig: &str,
    key: &str,
    page: &seeds::Refresh,
    embeddings: &[Vec<f32>],
) -> Result<()> {
    let repo = BEADS_HASH_REPO;
    let prefix = bead_file_path(rig, "");
    let mut keys = if page.full {
        let mut all = store.get_all_indexed_files(repo)?;
        all.extend(vectors.get_all_file_paths(Some(repo)).await?);
        all.retain(|k| k.starts_with(&prefix));
        all
    } else {
        page.remove.iter().cloned().collect()
    };
    keys.extend(page.chunks.iter().map(|c| c.file_path.clone()));
    ensure!(
        keys.iter().all(|k| k.starts_with(&prefix)),
        "Seeds page crosses rigs"
    );
    ensure!(
        embeddings.len() == page.chunks.len(),
        "Incomplete Seeds embeddings"
    );
    let keys: Vec<_> = keys.into_iter().collect();
    vectors.delete_by_file(&keys, Some(repo)).await?;
    store.delete_file_hashes(Some(repo), &keys)?;
    if !page.chunks.is_empty() {
        vectors
            .insert(
                &page.chunks,
                embeddings,
                &vec![None; page.chunks.len()],
                repo,
                "beads",
                &chrono::Utc::now().timestamp().to_string(),
            )
            .await?;
        let hashes: Vec<_> = page
            .chunks
            .iter()
            .map(|c| content_hash(&c.content))
            .collect();
        let entries: Vec<_> = page
            .chunks
            .iter()
            .zip(&hashes)
            .map(|(c, h)| (c.file_path.as_str(), h.as_str()))
            .collect();
        store.set_file_hashes_bulk(repo, &entries)?;
    }
    store.set_meta(key, &serde_json::to_string(&page.cursor)?)
}

#[cfg(test)]
#[path = "seeds_event_tests.rs"]
mod tests;
