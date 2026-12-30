//! Offline sensitivity test at the retrieval/scoring boundary. The terse adapter
//! matches by keyword while prose dominates semantic retrieval. Hold both lists
//! fixed across intents so a change in retrieval cannot explain a rank change.

use super::apply_tag_effects;
use crate::config::SearchConfig;
use crate::search::intent::{apply_doc_demotion_factor, classify_intent, intent_adjustments};
use crate::search::HybridSearch;
use crate::tags::TagsConfig;
use crate::types::{Chunk, ChunkType, SearchResult};

const CODE: &str = "src/adapters/orbit.rs";
const PLAN: &str = "docs/plans/archive/orbit.md";
const NOTES: &str = "docs/releases/v1.md";

fn candidate(path: &str) -> SearchResult {
    let (chunk_type, language, content) = match path {
        CODE => (
            ChunkType::Function,
            "rust",
            "fn supports(harness: Harness) -> bool { harness == Harness::Orbit }",
        ),
        PLAN => (
            ChunkType::Section,
            "markdown",
            "Proposed design for Orbit harness support before launch.",
        ),
        NOTES => (
            ChunkType::Section,
            "markdown",
            "Version 1 introduced Orbit harness support.",
        ),
        _ => unreachable!(),
    };
    SearchResult {
        chunk: Chunk {
            id: path.into(),
            file_path: path.into(),
            chunk_type,
            name: None,
            start_line: 1,
            end_line: 1,
            content: content.into(),
            language: language.into(),
            tags: String::new(),
        },
        score: 0.0, // Fusion uses list position.
        match_type: None,
        indexed_at: None,
        repo: None,
    }
}

#[test]
fn adapter_relevance() {
    let cfg = SearchConfig::default();
    let tags = TagsConfig::default();
    // These are observed baselines. Keep the desired answer separate so the
    // support miss is visible even when the characterization test passes.
    for (prompt, target, baseline) in [
        (
            "Does the Orbit harness have support today?",
            CODE,
            [PLAN, NOTES, CODE],
        ),
        (
            "Where is Orbit harness support implemented?",
            CODE,
            [CODE, PLAN, NOTES],
        ),
        (
            "Explain the original design in the archived Orbit harness support plan.",
            PLAN,
            [PLAN, NOTES, CODE],
        ),
    ] {
        let intent = classify_intent(prompt);
        let adj = intent_adjustments(intent);
        let weight = (cfg.semantic_weight * adj.semantic_weight_factor).clamp(0.0, 1.0);
        let demotion = apply_doc_demotion_factor(cfg.doc_demotion, adj.doc_demotion_factor, 0.01);
        let mut results = HybridSearch::combine_with_recency(
            [PLAN, NOTES].map(candidate).into(),
            [CODE, PLAN, NOTES].map(candidate).into(),
            weight,
            3,
            0.0,
            0.0,
            cfg.rrf_k,
        )
        .unwrap();
        for result in &mut results {
            result.score = apply_tag_effects(
                &tags,
                &result.chunk.tags,
                None,
                result.score,
                demotion,
                &result.chunk.file_path,
                &[],
            );
        }
        results.sort_by(|a, b| b.score.total_cmp(&a.score));
        let order: Vec<_> = results.iter().map(|r| r.chunk.file_path.as_str()).collect();
        let rank = order.iter().position(|&p| p == target).unwrap() + 1;
        println!("{prompt} {intent:?} target={target} rank={rank} order={order:?}");
        assert_eq!(order, baseline, "{prompt}");
    }
}
