use serde::{Deserialize, Serialize};

/// Configuration for local serving and remote access
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Remote bobbin HTTP server URL (e.g. "http://search.example")
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Bind address for `bobbin serve --http` (default: "0.0.0.0").
    /// Use "127.0.0.1" to restrict to localhost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bind_address: Option<String>,
    /// Filesystem prefix for indexed repos on the server.
    /// Used to normalize absolute paths in search results back to
    /// repo-relative paths (e.g., "/var/lib/bobbin/repos/").
    /// If unset, absolute paths are returned as-is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_path_prefix: Option<String>,
    /// Shared local HTTP and MCP query limit. Zero disables the limit.
    pub max_parallel_queries: u16,
    /// Seconds to wait for a slot. Zero rejects immediately at capacity.
    pub query_wait_seconds: u32,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            url: None,
            bind_address: None,
            repo_path_prefix: None,
            max_parallel_queries: 4,
            query_wait_seconds: 5,
        }
    }
}
