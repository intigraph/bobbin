//! Role-based repository access filtering (§69).
//!
//! Provides [`RepoFilter`] which determines which repos a caller can see
//! based on their role and the `[access]` config section.

use std::collections::HashSet;

use glob::Pattern;

use crate::config::{AccessConfig, RoleConfig};
use crate::index::beads::BEADS_HASH_REPO;
use crate::types::{Chunk, SearchResult};

/// Determines which repositories are visible to a given role.
#[derive(Debug, Clone)]
pub struct RepoFilter {
    /// Repos explicitly allowed (None = allow all per default_allow)
    allowed: Option<HashSet<String>>,
    /// Repos explicitly denied (always takes precedence)
    denied: HashSet<String>,
    /// Whether unlisted repos are visible
    default_allow: bool,
    /// File path patterns to deny within allowed repos
    denied_paths: Vec<Pattern>,
}

impl RepoFilter {
    /// Build a filter from config and the caller's role string.
    ///
    /// If no `[access]` section is configured (empty roles list), returns
    /// a permissive filter that allows everything.
    pub fn from_config(config: &AccessConfig, role: &str) -> Self {
        if config.roles.is_empty() {
            return Self::allow_all();
        }

        // Find matching role config (most specific wins)
        let matched = Self::find_matching_role(&config.roles, role);

        match matched {
            Some(role_config) => {
                let allowed = if role_config.allow.is_empty() {
                    None // No allow list = use default_allow
                } else {
                    Some(role_config.allow.iter().cloned().collect())
                };
                let denied = role_config.deny.iter().cloned().collect();
                let denied_paths = role_config
                    .deny_paths
                    .iter()
                    .filter_map(|p| Pattern::new(p).ok())
                    .collect();
                Self {
                    allowed,
                    denied,
                    default_allow: config.default_allow,
                    denied_paths,
                }
            }
            None => {
                // No matching role — use default_allow with no explicit grants
                Self {
                    allowed: None,
                    denied: HashSet::new(),
                    default_allow: config.default_allow,
                    denied_paths: Vec::new(),
                }
            }
        }
    }

    /// Create a filter that allows everything (for backward compat / no config).
    pub fn allow_all() -> Self {
        Self {
            allowed: None,
            denied: HashSet::new(),
            default_allow: true,
            denied_paths: Vec::new(),
        }
    }

    /// Check if a repository name is visible under this filter.
    pub fn is_allowed(&self, repo_name: &str) -> bool {
        // Deny always wins
        if self.matches_any(&self.denied, repo_name) {
            return false;
        }

        // If there's an explicit allow list, repo must match it
        if let Some(ref allowed) = self.allowed {
            return self.matches_any(allowed, repo_name);
        }

        // No explicit allow list — use default_allow
        self.default_allow
    }

    /// Check one indexed row: `repo` is the repository stored with it, `file_path`
    /// its stored path.
    ///
    /// The stored repository decides, because indexed paths are relative to their
    /// repository: `src/lib.rs` names no repository, and the first folder of
    /// `other/src/lib.rs` is only a folder. Two things in a path still count:
    ///
    /// - Issue rows share one stored repository; the project that owns the issue
    ///   is in the generated key `beads:<project>:<id>`.
    /// - An explicit `repos/<name>/` checkout in the path can only add a denial.
    ///
    /// Without a stored repository, only such an explicit scope identifies the
    /// owner. Otherwise the owner is unknown and the row is visible only to a role
    /// that may read every repository.
    pub fn is_result_allowed(&self, repo: Option<&str>, file_path: &str) -> bool {
        let repo = repo.map(str::trim).filter(|r| !r.is_empty());
        let owner_allowed = match Self::owner(repo, file_path) {
            Some(owner) => self.is_allowed(owner),
            None => self.allows_every_repo(),
        };
        let explicitly_denied = [repo, Self::explicit_scope(file_path)]
            .into_iter()
            .flatten()
            .any(|name| self.matches_any(&self.denied, name));
        owner_allowed && !explicitly_denied && !self.is_path_denied(repo, file_path)
    }

    /// The repository a row belongs to, or the project for an issue row. `None`
    /// if nothing recorded it.
    pub fn owner<'r>(repo: Option<&'r str>, file_path: &'r str) -> Option<&'r str> {
        match repo {
            Some(BEADS_HASH_REPO) if file_path.starts_with("beads:") => {
                Self::explicit_scope(file_path)
            }
            Some(repo) => Some(repo),
            None => Self::explicit_scope(file_path),
        }
    }

    /// Check a path whose repository was not recorded. See [`Self::is_result_allowed`].
    pub fn is_path_allowed(&self, file_path: &str) -> bool {
        self.is_result_allowed(None, file_path)
    }

    /// Check a path that may belong to any of `repos`: every one must be allowed.
    ///
    /// For relations that are stored by path alone. An empty list means the owner
    /// is unknown.
    pub fn is_allowed_in_all<'r>(
        &self,
        repos: impl IntoIterator<Item = &'r String>,
        file_path: &str,
    ) -> bool {
        let mut repos = repos.into_iter().peekable();
        if repos.peek().is_none() {
            return self.is_path_allowed(file_path);
        }
        repos.all(|repo| self.is_result_allowed(Some(repo), file_path))
    }

    /// Whether this filter can never hide anything.
    pub fn is_unrestricted(&self) -> bool {
        self.allows_every_repo() && self.denied_paths.is_empty()
    }

    /// Keep the results whose stored `(repository, path)` is allowed.
    pub fn filter_vec_by_path<T, F>(&self, mut items: Vec<T>, identity: F) -> Vec<T>
    where
        F: Fn(&T) -> (Option<&str>, &str),
    {
        items.retain(|item| {
            let (repo, path) = identity(item);
            self.is_result_allowed(repo, path)
        });
        items
    }

    /// [`Self::filter_vec_by_path`] for search results.
    pub fn filter_results(&self, results: Vec<SearchResult>) -> Vec<SearchResult> {
        self.filter_vec_by_path(results, |r| (r.repo.as_deref(), &r.chunk.file_path))
    }

    /// [`Self::filter_vec_by_path`] for chunks looked up with their repository.
    pub fn filter_chunks(
        &self,
        chunks: Vec<(Chunk, Option<String>)>,
    ) -> Vec<(Chunk, Option<String>)> {
        self.filter_vec_by_path(chunks, |(c, repo)| (repo.as_deref(), &c.file_path))
    }

    fn allows_every_repo(&self) -> bool {
        self.denied.is_empty()
            && match &self.allowed {
                Some(allowed) => allowed.contains("*"),
                None => self.default_allow,
            }
    }

    /// Whether a `deny_paths` pattern matches the path relative to its repository.
    ///
    /// A path can be stored relative, absolute, or under `repos/<name>/`, so each
    /// reading is tried; an extra reading can only add a denial.
    fn is_path_denied(&self, repo: Option<&str>, file_path: &str) -> bool {
        if self.denied_paths.is_empty() {
            return false;
        }
        let below_checkout = Self::split_checkout(file_path).map(|(_, rest)| rest);
        let below_repo = repo
            .filter(|_| file_path.starts_with('/'))
            .and_then(|repo| {
                let dir = format!("/{repo}/");
                file_path.find(&dir).map(|i| &file_path[i + dir.len()..])
            });
        // Owner unknown: the first folder may be the repository.
        let below_first = match repo {
            None => file_path.split_once('/').map(|(_, rest)| rest),
            Some(_) => None,
        };
        [Some(file_path), below_checkout, below_repo, below_first]
            .into_iter()
            .flatten()
            .any(|path| self.denied_paths.iter().any(|p| p.matches(path)))
    }

    /// The owner a path names explicitly: the project of an issue key, or the
    /// checkout below `repos/`. A plain relative path names none.
    fn explicit_scope(path: &str) -> Option<&str> {
        if let Some(rest) = path.strip_prefix("beads:") {
            return Some(rest.split(':').next().unwrap_or(rest));
        }
        Self::split_checkout(path).map(|(name, _)| name)
    }

    /// Split `[<prefix>/]repos/<name>/<rest>` into `(name, rest)`.
    fn split_checkout(path: &str) -> Option<(&str, &str)> {
        let after = match path.find("/repos/") {
            Some(i) => &path[i + "/repos/".len()..],
            None => path.strip_prefix("repos/")?,
        };
        Some(after.split_once('/').unwrap_or((after, "")))
    }

    /// Resolve the effective role from explicit value, env vars, or default.
    ///
    /// Priority: explicit > BOBBIN_ROLE > GT_ROLE > BD_ACTOR > "default"
    pub fn resolve_role(explicit: Option<&str>) -> String {
        if let Some(role) = explicit {
            if !role.is_empty() {
                return role.to_string();
            }
        }
        if let Ok(role) = std::env::var("BOBBIN_ROLE") {
            if !role.is_empty() {
                return role;
            }
        }
        if let Ok(role) = std::env::var("GT_ROLE") {
            if !role.is_empty() {
                return role;
            }
        }
        if let Ok(role) = std::env::var("BD_ACTOR") {
            if !role.is_empty() {
                return role;
            }
        }
        "default".to_string()
    }

    /// Find the most specific matching role config for a given role string.
    ///
    /// Matching priority:
    /// 1. Exact match (e.g. "aegis/crew/ian" matches "aegis/crew/ian")
    /// 2. Wildcard match, most specific first (e.g. "aegis/crew/*" before "aegis/*")
    /// 3. "default" role as fallback
    fn find_matching_role<'a>(roles: &'a [RoleConfig], role: &str) -> Option<&'a RoleConfig> {
        // 1. Exact match
        if let Some(r) = roles.iter().find(|r| r.name == role) {
            return Some(r);
        }

        // 2. Wildcard match — find all that match, pick most specific (longest prefix)
        let mut best_match: Option<&RoleConfig> = None;
        let mut best_len = 0;
        for r in roles {
            if let Some(prefix) = r.name.strip_suffix("/*") {
                if role.starts_with(prefix)
                    && (role.len() == prefix.len()
                        || role.as_bytes().get(prefix.len()) == Some(&b'/'))
                {
                    if prefix.len() > best_len {
                        best_len = prefix.len();
                        best_match = Some(r);
                    }
                }
            }
        }
        if best_match.is_some() {
            return best_match;
        }

        // 3. "default" fallback
        roles.iter().find(|r| r.name == "default")
    }

    /// Check if a repo name matches any pattern in the set.
    /// Supports "*" (match all) and literal names.
    fn matches_any(&self, patterns: &HashSet<String>, repo_name: &str) -> bool {
        if patterns.contains("*") {
            return true;
        }
        patterns.contains(repo_name)
    }
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
