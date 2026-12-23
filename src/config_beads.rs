//! Bead source selection for `[beads]`.
use serde::{Deserialize, Serialize};

/// Which store bead content is read from.
///
/// `Dolt` is the original MySQL-protocol backend. `Jsonl` reads the br store's
/// exported `issues.jsonl`, which is what the crew store became at the clbx2
/// cutover (2026-08-29) — see aegis-205llh, where bobbin was found still
/// answering bead search out of the frozen Dolt snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BeadsSource {
    /// Dolt / MySQL protocol (`host`, `port`, `user`, `databases`).
    #[default]
    Dolt,
    /// br JSONL export, one path per configured database (`jsonl_paths`).
    Jsonl,
    /// The live seeds board: items read from its Quipu named graph
    /// (`[beads.seeds]`), refreshed from the graph's `/changes` feed.
    Seeds,
}

/// Where the live seeds board is read from (`[beads.seeds]`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SeedsBoard {
    /// Base URL of the Quipu server holding the board (e.g. `http://quipu.svc`).
    /// Empty is an error, never an empty rig.
    pub url: String,
    /// Database name -> board graph IRI. Unset entries default to
    /// `https://seeds.local/project/<rig>`.
    pub graphs: std::collections::BTreeMap<String, String>,
    /// Opt in per database to a dedicated project owner. Never fall back to
    /// the legacy server when a configured owner fails.
    pub owners: std::collections::BTreeMap<String, SeedsOwner>,
    /// Rows per bounded board query page.
    pub page_size: usize,
}

impl Default for SeedsBoard {
    fn default() -> Self {
        Self {
            url: String::new(),
            graphs: std::collections::BTreeMap::new(),
            owners: Default::default(),
            page_size: 500,
        }
    }
}

/// The endpoint must serve the board locally and expose only the project's
/// feed. Update the expected identity when moving or rebuilding the store.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedsOwner {
    pub url: String,
    pub store_id: String,
    pub log_epoch: String,
    /// Optional read-only bearer file, reloaded for each board refresh.
    #[serde(default)]
    pub token_file: Option<std::path::PathBuf>,
    /// Exact host names permitted to receive this token over non-loopback HTTP.
    #[serde(default)]
    pub allow_plain_http_hosts: Vec<String>,
}
