//! MCP (Model Context Protocol) server implementation for Bobbin.
//!
//! This module exposes Bobbin's code search and analysis capabilities via the
//! Model Context Protocol, allowing AI agents (Claude, Cursor) to use Bobbin as a tool.

mod bead_response;
mod feedback_text;
mod knowledge_tools;
mod local_graph_tools;
mod remote;
mod server;
mod tool_annotations;
mod tools;

pub use server::{run_http_server, run_server};

use crate::operational_metrics::queries;

pub(crate) async fn admit_query() -> Result<queries::Query<'static>, rmcp::ErrorData> {
    queries::shared()
        .acquire()
        .await
        .map_err(|message| rmcp::ErrorData::internal_error(message, None))
}

#[cfg(test)]
mod access_inventory;
