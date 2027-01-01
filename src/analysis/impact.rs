use std::collections::{HashMap, HashSet};

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::access::RepoFilter;
use crate::index::Embedder;
use crate::storage::{MetadataStore, VectorStore};

/// Maximum transitive expansion depth to prevent runaway analysis.
const MAX_DEPTH: u32 = 3;

/// What signal produced this impact prediction
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImpactSignal {
    Coupling { co_changes: u32 },
    Semantic { similarity: f32 },
    Dependency,
    Combined,
}

/// A single impact prediction: "if you change the target, this file is likely affected"
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImpactResult {
    pub path: String,
    pub signal: ImpactSignal,
    pub score: f32,
    pub reason: String,
}

/// Which signals to use
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImpactMode {
    Combined,
    Coupling,
    Semantic,
    Deps,
}

/// Configuration for impact analysis
pub struct ImpactConfig {
    pub mode: ImpactMode,
    pub threshold: f32,
    pub limit: usize,
}

impl Default for ImpactConfig {
    fn default() -> Self {
        Self {
            mode: ImpactMode::Combined,
            threshold: 0.1,
            limit: 15,
        }
    }
}

/// Analyzes what code is affected when a target file or function changes,
/// by combining coupling, semantic similarity, and dependency signals.
///
/// Borrows its stores rather than owning them so it can sit behind the
/// structural-backend seam ([`crate::analysis::backend::StructuralBackend`]),
/// where the backend holds the store handles and constructs analyzers per-op.
/// The borrows are mutable not because the ops mutate — every store call is
/// `&self` — but because `&mut T` keeps the handler futures `Send` without
/// requiring `Sync` from stores that don't have it (`MetadataStore` wraps a
/// `rusqlite::Connection`: `Send`, not `Sync`).
pub struct ImpactAnalyzer<'a> {
    metadata_store: &'a mut MetadataStore,
    vector_store: &'a mut VectorStore,
    embedder: &'a mut Embedder,
    access: RepoFilter,
}

impl<'a> ImpactAnalyzer<'a> {
    pub fn new(
        metadata_store: &'a mut MetadataStore,
        vector_store: &'a mut VectorStore,
        embedder: &'a mut Embedder,
    ) -> Self {
        Self {
            metadata_store,
            vector_store,
            embedder,
            access: RepoFilter::allow_all(),
        }
    }

    /// Use only signals from files this filter allows. Denied files are dropped
    /// before signals merge, so they neither appear nor lead to other files.
    pub fn with_access(mut self, access: RepoFilter) -> Self {
        self.access = access;
        self
    }

    /// Analyze impact of changing the given target, with transitive expansion.
    ///
    /// `target` can be a file path (e.g. "src/auth.rs") or file:function syntax
    /// (e.g. "src/auth.rs:validate_token").
    ///
    /// `depth` controls transitive expansion: 1 = direct only, 2+ = expand
    /// through results with score decay of 0.5 per level. Capped at 3.
    pub async fn analyze(
        &mut self,
        target: &str,
        config: &ImpactConfig,
        depth: u32,
        repo: Option<&str>,
    ) -> Result<Vec<ImpactResult>> {
        if config.mode == ImpactMode::Deps {
            bail!("Dependency graph impact analysis is not yet available. This will be enabled when bobbin-graph lands.");
        }

        let depth = depth.clamp(1, MAX_DEPTH);
        let decay_factor: f32 = 0.5;

        let mut all_results: HashMap<String, ImpactResult> = HashMap::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut current_targets = vec![target.to_string()];

        for level in 0..depth {
            let decay = decay_factor.powi(level as i32);
            let mut next_targets = Vec::new();

            for t in &current_targets {
                if !visited.insert(t.clone()) {
                    continue;
                }

                let results = self.analyze_single(t, config, repo).await?;
                for mut r in results {
                    r.score *= decay;
                    if r.score < config.threshold {
                        continue;
                    }
                    next_targets.push(r.path.clone());
                    all_results
                        .entry(r.path.clone())
                        .and_modify(|existing| {
                            if r.score > existing.score {
                                *existing = r.clone();
                            }
                        })
                        .or_insert(r);
                }
            }

            current_targets = next_targets;
            if current_targets.is_empty() {
                break;
            }
        }

        let mut results: Vec<ImpactResult> = all_results.into_values().collect();

        // Filter by threshold (decay may have pushed some below)
        results.retain(|r| r.score >= config.threshold);

        // Sort by score descending
        results.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        // Limit
        results.truncate(config.limit);

        Ok(results)
    }

    /// Single-level (non-transitive) impact analysis for one target.
    async fn analyze_single(
        &mut self,
        target: &str,
        config: &ImpactConfig,
        repo: Option<&str>,
    ) -> Result<Vec<ImpactResult>> {
        let (file_path, function_name) = parse_target(target);

        let mut signal_map: HashMap<String, Vec<(ImpactSignal, f32, String)>> = HashMap::new();

        if config.mode == ImpactMode::Coupling || config.mode == ImpactMode::Combined {
            self.gather_coupling_signal(file_path, &mut signal_map, config)
                .await?;
        }

        if config.mode == ImpactMode::Semantic || config.mode == ImpactMode::Combined {
            self.gather_semantic_signal(file_path, function_name, &mut signal_map, config, repo)
                .await?;
        }

        let mut results = merge_signals(signal_map, config.mode);

        results.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });

        Ok(results)
    }

    async fn gather_coupling_signal(
        &mut self,
        file_path: &str,
        signal_map: &mut HashMap<String, Vec<(ImpactSignal, f32, String)>>,
        config: &ImpactConfig,
    ) -> Result<()> {
        let mut couplings = self.metadata_store.get_coupling(file_path, config.limit)?;
        if !self.access.is_unrestricted() {
            // Coupling is stored by path alone; the index knows who holds the path.
            let others: Vec<&str> = couplings.iter().map(|c| c.other(file_path)).collect();
            let owners = self.vector_store.repos_for_paths(&others).await?;
            couplings.retain(|c| {
                let other = c.other(file_path);
                self.access
                    .is_allowed_in_all(owners.get(other).into_iter().flatten(), other)
            });
        }

        if couplings.is_empty() {
            return Ok(());
        }

        // Find max score for normalization
        let max_score = couplings.iter().map(|c| c.score).fold(0.0f32, f32::max);

        for coupling in &couplings {
            // The "other" file in the coupling pair
            let other = coupling.other(file_path);

            let normalized = if max_score > 0.0 {
                coupling.score / max_score
            } else {
                0.0
            };

            let reason = format!(
                "Co-changed {} times (coupling score {:.2})",
                coupling.co_changes, coupling.score
            );

            signal_map.entry(other.to_string()).or_default().push((
                ImpactSignal::Coupling {
                    co_changes: coupling.co_changes,
                },
                normalized,
                reason,
            ));
        }

        Ok(())
    }

    async fn gather_semantic_signal(
        &mut self,
        file_path: &str,
        function_name: Option<&str>,
        signal_map: &mut HashMap<String, Vec<(ImpactSignal, f32, String)>>,
        config: &ImpactConfig,
        repo: Option<&str>,
    ) -> Result<()> {
        // Get chunks for the target file to find the right content to embed
        let chunks = self
            .vector_store
            .get_chunks_for_file_with_repo(file_path, repo)
            .await?;
        let chunks: Vec<_> = self
            .access
            .filter_chunks(chunks)
            .into_iter()
            .map(|(chunk, _)| chunk)
            .collect();

        if chunks.is_empty() {
            return Ok(());
        }

        // Find the target chunk content
        let target_content = if let Some(func) = function_name {
            // Look for a chunk matching the function name
            chunks
                .iter()
                .find(|c| c.name.as_deref() == Some(func))
                .map(|c| c.content.as_str())
                .unwrap_or_else(|| chunks[0].content.as_str())
        } else {
            // Use the first chunk as representative (typically the largest/most important)
            chunks[0].content.as_str()
        };

        // Get embedding for the target content
        let embedding = self.embedder.embed(target_content).await?;

        // Search for similar chunks, requesting more than limit to account for
        // filtering out same-file results
        let search_limit = config.limit * 3;
        let results = self
            .vector_store
            .search(&embedding, search_limit, repo)
            .await?;
        let results = self.access.filter_results(results);

        for result in &results {
            // Skip results from the same file
            if result.chunk.file_path == file_path {
                continue;
            }

            let reason = format!(
                "Semantically similar (score {:.3}, chunk: {})",
                result.score,
                result
                    .chunk
                    .name
                    .as_deref()
                    .unwrap_or(&result.chunk.chunk_type.to_string())
            );

            signal_map
                .entry(result.chunk.file_path.clone())
                .or_default()
                .push((
                    ImpactSignal::Semantic {
                        similarity: result.score,
                    },
                    result.score,
                    reason,
                ));
        }

        Ok(())
    }
}

/// Parse "file:function" or just "file" target syntax
fn parse_target(target: &str) -> (&str, Option<&str>) {
    if let Some(idx) = target.rfind(':') {
        let file = &target[..idx];
        let func = &target[idx + 1..];
        // Guard against Windows paths like "C:\foo" — only split if the part
        // after ':' looks like a function name (no slashes/backslashes)
        if !func.is_empty() && !func.contains('/') && !func.contains('\\') {
            return (file, Some(func));
        }
    }
    (target, None)
}

/// Merge per-file signals into final ImpactResults.
/// For Combined mode, take max score across all signals per file.
/// For single-signal mode, only that signal's results are present.
fn merge_signals(
    signal_map: HashMap<String, Vec<(ImpactSignal, f32, String)>>,
    mode: ImpactMode,
) -> Vec<ImpactResult> {
    signal_map
        .into_iter()
        .map(|(path, signals)| {
            if signals.len() == 1 || mode != ImpactMode::Combined {
                // Single signal: use it directly (signals is non-empty since it's from a HashMap value)
                let (signal, score, reason) = signals
                    .into_iter()
                    .next()
                    .expect("signal_map values are always non-empty");
                ImpactResult {
                    path,
                    signal,
                    score,
                    reason,
                }
            } else {
                // Combined: take the best score, note all signals (signals.len() > 1 here)
                let best = signals
                    .iter()
                    .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
                    .expect("signals is non-empty in Combined branch");
                let best_score = best.1;

                let reasons: Vec<&str> = signals.iter().map(|(_, _, r)| r.as_str()).collect();
                let combined_reason = reasons.join("; ");

                ImpactResult {
                    path,
                    signal: ImpactSignal::Combined,
                    score: best_score,
                    reason: combined_reason,
                }
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "impact_tests.rs"]
mod tests;
