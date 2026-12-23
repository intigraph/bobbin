//! A legacy server filters /changes locally. A split board uses its dedicated
//! owner feed and reads canonical facts with FROM on that same owner.
//! No feed position is a historical query pin.

use super::{board_url, check_answer, graph_for, items_to_chunks, read_items, ITEM_PREFIX};
use crate::config::BeadsConfig;
use crate::types::Chunk;
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, PartialEq)]
pub struct ChangesPage {
    pub item_ids: BTreeSet<String>,
    pub next_tx: i64,
    pub watermark_tx: i64,
}

/// Persist only after applying all removals and replacements.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct BoardCursor {
    pub graph: String,
    pub store_id: String,
    pub log_epoch: String,
    pub local_tx: i64,
}

pub struct Refresh {
    /// Replace the entire database when true, including on an empty board.
    pub full: bool,
    /// Otherwise erase these file paths before inserting the returned chunks.
    pub remove: Vec<String>,
    pub chunks: Vec<Chunk>,
    pub cursor: BoardCursor,
}

fn reduce(v: &Value, graph: Option<&str>) -> Result<ChangesPage> {
    check_answer(v)?;
    let records = v["records"].as_array().context("missing feed records")?;
    let next_tx = v["next_tx"].as_i64().context("missing feed next_tx")?;
    let watermark_tx = v["watermark_tx"]
        .as_i64()
        .context("missing feed watermark")?;
    ensure!(
        next_tx >= 0 && next_tx <= watermark_tx,
        "invalid feed position"
    );
    let mut item_ids = BTreeSet::new();
    for record in records {
        let entity = record["entity"]
            .as_str()
            .filter(|e| !e.is_empty())
            .context("missing feed entity")?;
        if let Some(expected) = graph {
            let actual = record["graph"].as_str().context("missing feed graph")?;
            if actual != expected {
                continue;
            }
        }
        if let Some(rest) = entity.strip_prefix(ITEM_PREFIX) {
            let id = rest.split(['/', '#']).next().unwrap_or_default();
            ensure!(!id.is_empty(), "empty feed item id");
            item_ids.insert(id.to_owned());
        }
    }
    Ok(ChangesPage {
        item_ids,
        next_tx,
        watermark_tx,
    })
}

pub fn parse_changes(text: &str) -> Result<ChangesPage> {
    reduce(&serde_json::from_str(text)?, None)
}

async fn page(
    config: &BeadsConfig,
    db: &str,
    since: i64,
    limit: usize,
) -> Result<(ChangesPage, Value)> {
    let base = board_url(config, db)?;
    let graph = graph_for(config, db);
    let split = config.seeds.owners.contains_key(db);
    let mut request = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(30))
        .build()?
        .get(format!("{base}/changes"))
        .query(&[
            ("since", since.to_string()),
            ("limit", limit.max(1).to_string()),
            ("capture", "new_values".to_string()),
        ]);
    if !split {
        request = request.query(&[("graph", &graph)]);
    }
    let response = request.send().await.context("reading board feed")?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "feed returned {}",
        response.status()
    );
    let mut v: Value = response.json().await?;
    let page = reduce(&v, split.then_some(graph.as_str()))?;
    ensure!(
        v["since"].as_i64() == Some(since) && page.next_tx >= since,
        "mismatched feed interval"
    );
    let records = v["records"].as_array().context("missing feed records")?;
    ensure!(
        !split || !records.is_empty() || page.watermark_tx == since,
        "missing owner changes"
    );
    ensure!(
        records.is_empty() == (page.next_tx == since),
        "inconsistent feed progress"
    );
    for record in records {
        let tx = record["tx"].as_i64().context("missing feed transaction")?;
        ensure!(
            tx > since && tx <= page.next_tx,
            "record outside feed interval"
        );
    }
    Ok((page, v["source"].take()))
}

/// Compatibility API for the original single-store feed only.
pub async fn changes_page(
    config: &BeadsConfig,
    db: &str,
    since: i64,
    limit: usize,
) -> Result<ChangesPage> {
    ensure!(
        !config.seeds.owners.contains_key(db),
        "split feeds require refresh with a qualified cursor"
    );
    Ok(page(config, db, since, limit).await?.0)
}

/// Read one whole-transaction page or rebuild from the current board.
/// Sample the watermark BEFORE enumeration so concurrent writes are replayed.
pub async fn refresh(
    config: &BeadsConfig,
    db: &str,
    previous: Option<&BoardCursor>,
    limit: usize,
) -> Result<Refresh> {
    let graph = graph_for(config, db);
    let owner = config.seeds.owners.get(db);
    let prior = previous.filter(|c| {
        c.graph == graph
            && c.local_tx >= 0
            && owner.is_none_or(|o| c.store_id == o.store_id && c.log_epoch == o.log_epoch)
    });
    let since = prior.map_or(0, |c| c.local_tx);
    let (page, source) = page(config, db, since, limit).await?;
    let field = |key: &str| {
        source[key]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .context("missing feed identity")
    };
    let mut cursor = BoardCursor {
        graph,
        store_id: field("store_id")?,
        log_epoch: field("log_epoch")?,
        local_tx: page.next_tx,
    };
    if let Some(o) = owner {
        ensure!(
            o.store_id == cursor.store_id && o.log_epoch == cursor.log_epoch,
            "unexpected board owner or epoch"
        );
    }
    let full =
        !prior.is_some_and(|c| c.store_id == cursor.store_id && c.log_epoch == cursor.log_epoch);
    let ids: Vec<_> = page.item_ids.into_iter().collect();
    let mut remove = Vec::new();
    if full {
        cursor.local_tx = page.watermark_tx;
    } else {
        remove = ids
            .iter()
            .map(|id| super::super::bead_file_path(super::rig_of(db), id))
            .collect();
    }
    let items = read_items(config, db, (!full).then_some(ids.as_slice())).await?;
    Ok(Refresh {
        full,
        remove,
        chunks: items_to_chunks(config, db, items),
        cursor,
    })
}
