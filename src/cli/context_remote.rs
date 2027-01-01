//! Thin-client path for `bobbin context --server`.

use anyhow::{bail, Context, Result};
use colored::Colorize;

use super::super::OutputConfig;
use super::ContextArgs;
use crate::search::context::ContentMode;

/// Flags the remote `/context` endpoint cannot honour. Proxying them would
/// silently drop them, so `--server` refuses them instead.
fn unsupported_flags(args: &ContextArgs) -> Vec<&'static str> {
    let mut flags = Vec::new();
    if args.capture_assembly.is_some() {
        flags.push("--capture-assembly");
    }
    if args.rrf_k.is_some() {
        flags.push("--rrf-k");
    }
    if args.ppr_weight.is_some() {
        flags.push("--ppr-weight");
    }
    if args.path != std::path::Path::new(".") {
        flags.push("[PATH]");
    }
    flags
}

/// Run context assembly via a remote HTTP server (thin-client mode).
pub(super) async fn run(args: ContextArgs, output: OutputConfig, server_url: &str) -> Result<()> {
    use crate::http::client::{Client, ContextQuery};

    let unsupported = unsupported_flags(&args);
    if !unsupported.is_empty() {
        bail!(
            "`bobbin context --server` cannot forward {} to the remote server. \
             Drop {} or run without --server against a local index.",
            unsupported.join(", "),
            if unsupported.len() == 1 { "it" } else { "them" }
        );
    }

    let content_mode = match args.content {
        Some(m) => m.into(),
        None if output.json => ContentMode::Full,
        None => ContentMode::Preview,
    };

    let client = Client::new(server_url);
    let mut resp = client
        .context_query(&ContextQuery {
            query: &args.query,
            budget: args.budget,
            depth: args.depth,
            max_coupled: args.max_coupled,
            limit: args.limit,
            coupling_threshold: args.coupling_threshold,
            repo: args.repo.as_deref(),
            role: &output.role,
            tags: &args.tags,
            exclude_tags: &args.exclude_tags,
            semantic_weight: args.semantic_weight,
            doc_demotion: args.doc_demotion,
        })
        .await
        .context("Remote context assembly failed")?;

    // The server always returns full content; apply the requested mode here.
    for chunk in resp.files.iter_mut().flat_map(|f| f.chunks.iter_mut()) {
        chunk.content = chunk
            .content
            .take()
            .and_then(|c| crate::search::context::format_content(&c, content_mode));
    }

    if output.json {
        println!("{}", serde_json::to_string_pretty(&resp)?);
    } else if !output.quiet {
        print_human_output(&resp, server_url);
    }
    Ok(())
}

fn print_human_output(resp: &crate::http::client::ContextResponse, server_url: &str) {
    if resp.files.is_empty() {
        println!(
            "{} No context found for: {} (via {})",
            "!".yellow(),
            resp.query.cyan(),
            server_url.dimmed()
        );
        return;
    }

    println!(
        "{} Context for: {} (via {})",
        "✓".green(),
        resp.query.cyan(),
        server_url.dimmed()
    );
    println!(
        "  {} files, {} chunks ({}/{} lines)",
        resp.summary.total_files,
        resp.summary.total_chunks,
        resp.budget.used_lines,
        resp.budget.max_lines
    );
    println!();

    for file in &resp.files {
        let relevance_info = if file.coupled_to.is_empty() {
            format!("{}, score: {:.4}", file.relevance, file.score)
        } else {
            format!(
                "{} via {}, score: {:.4}",
                file.relevance,
                file.coupled_to.join(", "),
                file.score
            )
        };
        println!("--- {} [{}] ---", file.path.blue(), relevance_info.dimmed());
        for chunk in &file.chunks {
            let name_display = chunk
                .name
                .as_ref()
                .map(|n| format!("{} ", n))
                .unwrap_or_default();
            println!(
                "  {}{}, lines {}-{}",
                name_display,
                format!("({})", chunk.chunk_type).magenta(),
                chunk.start_line,
                chunk.end_line
            );
            if let Some(ref content) = chunk.content {
                for line in content.lines() {
                    println!("  {}", line.dimmed());
                }
            }
        }
        println!();
    }
}
