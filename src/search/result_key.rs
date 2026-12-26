//! Identity of an indexed row across repositories.

use crate::types::SearchResult;

/// Identity of an indexed row: `(repository, chunk id)`.
///
/// The id alone is not unique. It is derived from the relative path and line
/// range, so two repositories can hold different content under the same id.
pub type ResultKey = (Option<String>, String);

impl SearchResult {
    pub fn key(&self) -> ResultKey {
        (self.repo.clone(), self.chunk.id.clone())
    }
}
