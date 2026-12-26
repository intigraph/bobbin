//! Which repositories own a path that a store recorded without one.
//!
//! Coupling and import rows, and anything read from the server's own checkout,
//! carry a relative path only. The index and the source registry know the owner.

use std::collections::{BTreeMap, BTreeSet};

use crate::access::RepoFilter;
use crate::storage::VectorStore;

use super::super::{open_metadata_store, AppState};

/// Repositories that hold each looked-up path.
pub(super) struct PathOwners(BTreeMap<String, BTreeSet<String>>);

impl PathOwners {
    /// Look `paths` up in the index. Skipped when `access` hides nothing.
    pub(super) async fn lookup(
        store: &VectorStore,
        access: &RepoFilter,
        paths: &[&str],
    ) -> anyhow::Result<Self> {
        if access.is_unrestricted() {
            return Ok(Self(BTreeMap::new()));
        }
        Ok(Self(store.repos_for_paths(paths).await?))
    }

    /// A path held by several repositories needs all of them allowed: the row
    /// does not say which one it came from.
    pub(super) fn allow(&self, access: &RepoFilter, path: &str) -> bool {
        access.is_allowed_in_all(self.0.get(path).into_iter().flatten(), path)
    }
}

/// Names under which the server's own checkout was indexed. Empty if it was not,
/// or if `access` hides nothing and the names do not matter.
pub(super) fn checkout_repos(state: &AppState, access: &RepoFilter) -> anyhow::Result<Vec<String>> {
    if access.is_unrestricted() {
        return Ok(vec![]);
    }
    let root = state.repo_root.canonicalize()?;
    let sources = open_metadata_store(state)?.get_meta_by_prefix("repo_source:")?;
    Ok(sources
        .into_iter()
        .filter(|(_, source)| std::path::Path::new(source) == root)
        .filter_map(|(key, _)| key.strip_prefix("repo_source:").map(str::to_string))
        .collect())
}
