//! Chunk lookups by id, name and file.
//!
//! Paths are relative to their repository, so a path or a chunk id can exist in
//! several repositories. The `*_with_repo` lookups return the stored repository
//! with each chunk; callers that filter by repository must use those.
use std::collections::{BTreeMap, BTreeSet};

use super::*;

const PATH_LOOKUP_BATCH_SIZE: usize = 100;

fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

/// Read the repository column. Absent or blank means the owner was not recorded.
fn stored_repo(repos: Option<&StringArray>, row: usize) -> Option<String> {
    repos
        .filter(|column| !column.is_null(row))
        .map(|column| column.value(row).to_string())
        .filter(|repo| !repo.is_empty())
}

impl VectorStore {
    /// Get a single chunk by its ID
    pub async fn get_chunk_by_id(&self, chunk_id: &str) -> Result<Option<Chunk>> {
        let chunks = self.chunks_matching("id", chunk_id, None).await?;
        Ok(chunks.into_iter().next().map(|(chunk, _)| chunk))
    }

    /// Get every chunk with this ID, each with its stored repository.
    pub async fn get_chunks_by_id_with_repo(
        &self,
        chunk_id: &str,
        repo: Option<&str>,
    ) -> Result<Vec<(Chunk, Option<String>)>> {
        self.chunks_matching("id", chunk_id, repo).await
    }

    /// Get all chunks for a specific file path, ordered by start_line
    pub async fn get_chunks_for_file(
        &self,
        file_path: &str,
        repo: Option<&str>,
    ) -> Result<Vec<Chunk>> {
        let chunks = self.get_chunks_for_file_with_repo(file_path, repo).await?;
        Ok(chunks.into_iter().map(|(chunk, _)| chunk).collect())
    }

    /// Like [`Self::get_chunks_for_file`], with each chunk's stored repository.
    pub async fn get_chunks_for_file_with_repo(
        &self,
        file_path: &str,
        repo: Option<&str>,
    ) -> Result<Vec<(Chunk, Option<String>)>> {
        let mut chunks = self.chunks_matching("file_path", file_path, repo).await?;
        chunks.sort_by_key(|(chunk, _)| chunk.start_line);
        Ok(chunks)
    }

    /// Get all chunks whose chunk_name matches the given name, optionally filtered by repo
    pub async fn get_chunks_by_name(&self, name: &str, repo: Option<&str>) -> Result<Vec<Chunk>> {
        let chunks = self.get_chunks_by_name_with_repo(name, repo).await?;
        Ok(chunks.into_iter().map(|(chunk, _)| chunk).collect())
    }

    /// Like [`Self::get_chunks_by_name`], with each chunk's stored repository.
    pub async fn get_chunks_by_name_with_repo(
        &self,
        name: &str,
        repo: Option<&str>,
    ) -> Result<Vec<(Chunk, Option<String>)>> {
        self.chunks_matching("chunk_name", name, repo).await
    }

    /// Every repository that holds each of `paths`. A path that is not indexed
    /// has no entry.
    pub async fn repos_for_paths(
        &self,
        paths: &[&str],
    ) -> Result<BTreeMap<String, BTreeSet<String>>> {
        let mut owners: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let Some(table) = &self.table else {
            return Ok(owners);
        };
        for batch_paths in paths.chunks(PATH_LOOKUP_BATCH_SIZE) {
            let values: Vec<String> = batch_paths.iter().map(|path| quoted(path)).collect();
            let batches: Vec<RecordBatch> = table
                .query()
                .only_if(format!("file_path IN ({})", values.join(",")))
                .select(lancedb::query::Select::Columns(vec![
                    "file_path".to_string(),
                    "repo".to_string(),
                ]))
                .limit(SCAN_ALL_LIMIT)
                .execute()
                .await
                .context("Failed to query repositories for paths")?
                .try_collect()
                .await
                .context("Failed to collect repositories for paths")?;
            for batch in &batches {
                let file_paths = string_column(batch, "file_path")?;
                let repos = string_column(batch, "repo")?;
                for row in 0..batch.num_rows() {
                    // A blank owner is kept: it must not vanish beside a named one.
                    owners
                        .entry(file_paths.value(row).to_string())
                        .or_default()
                        .insert(stored_repo(Some(repos), row).unwrap_or_default());
                }
            }
        }
        Ok(owners)
    }

    async fn chunks_matching(
        &self,
        column: &str,
        value: &str,
        repo: Option<&str>,
    ) -> Result<Vec<(Chunk, Option<String>)>> {
        let Some(table) = &self.table else {
            return Ok(vec![]);
        };
        let mut filter = format!("{column} = {}", quoted(value));
        if let Some(repo) = repo {
            filter.push_str(&format!(" AND repo = {}", quoted(repo)));
        }
        let batches: Vec<RecordBatch> = table
            .query()
            .only_if(filter)
            .limit(SCAN_ALL_LIMIT)
            .execute()
            .await
            .with_context(|| format!("Failed to query chunks by {column}"))?
            .try_collect()
            .await
            .with_context(|| format!("Failed to collect chunks by {column}"))?;

        let mut chunks = Vec::new();
        for batch in &batches {
            let ids = string_column(batch, "id")?;
            let file_paths = string_column(batch, "file_path")?;
            let names = string_column(batch, "chunk_name")?;
            let types = string_column(batch, "chunk_type")?;
            let contents = string_column(batch, "content")?;
            let languages = string_column(batch, "language")?;
            let line_column = |name: &str| {
                batch
                    .column_by_name(name)
                    .with_context(|| format!("Missing {name} column"))?
                    .as_any()
                    .downcast_ref::<UInt32Array>()
                    .with_context(|| format!("{name} column has wrong type"))
            };
            let start_lines = line_column("start_line")?;
            let end_lines = line_column("end_line")?;
            let optional = |name: &str| {
                batch
                    .column_by_name(name)
                    .and_then(|c| c.as_any().downcast_ref::<StringArray>())
            };
            let tags = optional("tags");
            let repos = optional("repo");

            for row in 0..batch.num_rows() {
                let chunk = Chunk {
                    id: ids.value(row).to_string(),
                    file_path: file_paths.value(row).to_string(),
                    chunk_type: str_to_chunk_type(types.value(row)),
                    name: (!names.is_null(row)).then(|| names.value(row).to_string()),
                    start_line: start_lines.value(row),
                    end_line: end_lines.value(row),
                    content: contents.value(row).to_string(),
                    language: languages.value(row).to_string(),
                    tags: tags.map(|t| t.value(row).to_string()).unwrap_or_default(),
                };
                chunks.push((chunk, stored_repo(repos, row)));
            }
        }
        Ok(chunks)
    }
}
