# Configuration

Bobbin stores its configuration in `.bobbin/config.toml`, created by `bobbin init`.

## Full Default Configuration

This is the configuration `bobbin init` writes (`Config::default()`), with
comments added. Keys that are unset by default (`Option` fields and empty
tables) are shown commented out. A test in `src/config_tests.rs` loads this
block with the project's config loader and fails if any key is missing,
misnested, unknown to the config types, or carries a different value.

TOML assigns every key after a `[table]` header to that table, so top-level
keys come before the first header and each sub-table comes after its parent's
plain keys.

```toml
# Quipu knowledge-graph endpoint (e.g. "http://quipu.example"). When set, search
# results are annotated with entity spotlight data. Unset by default.
# Top-level key — must appear before the first [section] header.
# quipu_endpoint = "http://quipu.example"

# Publish each index run's governed code-entity graph as a replaceable
# snapshot. Uses quipu_endpoint when configured, otherwise the embedded store.
quipu_push_chunks = false

# Run the inferred-track extractor over markdown prose during indexing and
# publish its candidates to the quarantined inferred plane as a replaceable
# snapshot. Requires the `knowledge` feature build.
quipu_push_inferred = false

[server]
# Remote URL, bind address and repository path prefix are unset by default.

# Remote bobbin HTTP server URL for thin-client mode. When set, this machine
# queries the remote server instead of using a local index.
# url = "http://search.example"

# Bind address for `bobbin serve --http`. Runtime fallback when unset: "0.0.0.0".
# bind_address = "127.0.0.1"

# Local HTTP and MCP queries share these slots in one server process.
max_parallel_queries = 4
query_wait_seconds = 5

# Filesystem prefix for indexed repos on the server, used to normalize absolute
# result paths back to repo-relative. Returned as-is when unset.
# repo_path_prefix = "/var/lib/bobbin/repos/"

[index]
# Glob patterns for files to include
include = [
    "**/*.rs",
    "**/*.ts",
    "**/*.tsx",
    "**/*.js",
    "**/*.jsx",
    "**/*.py",
    "**/*.go",
    "**/*.java",
    "**/*.cpp",
    "**/*.cc",
    "**/*.hpp",
    "**/*.yml",
    "**/*.yaml",
    "**/*.j2",
    "**/*.tf",
    "**/*.sh",
    "**/*.md",
]

# Glob patterns for files to exclude (in addition to .gitignore)
exclude = [
    "**/node_modules/**",
    "**/target/**",
    "**/dist/**",
    "**/.git/**",
    "**/build/**",
    "**/__pycache__/**",
    "**/CONTRIBUTING.md",
    "**/contributing.md",
    "**/searchindex*.js",
    "**/*.min.js",
    "**/*.min.css",
    "**/.scratch/**",
    "**/vendor/**",
    "**/.venv/**",
    "**/book/book/**",
]

# Whether to respect .gitignore files
use_gitignore = true

# Line-based chunker (unknown languages): lines per chunk and overlap.
# Chunks are also clamped to the embedding model's token window so dense
# chunks aren't silently truncated at embed time.
chunk_size = 50
chunk_overlap = 10

# Also index PDF text (language "pdf")
multimodal = false

# Also index HTML/HTM text through the markdown chunker (language "html")
documents = false

# Derive semantic entities (CodeModule/CodeSymbol/Document/Section) from parsed
# chunks into the local entities table; adds a second, small embed pass
entities = false

[embedding]
# Embedding backend: "onnx" (local) or "openai-api"
backend = "onnx"

# Embedding model (downloaded automatically on first run)
model = "all-MiniLM-L6-v2"

# Batch size for embedding generation
batch_size = 32

# ONNX GPU (CUDA) acceleration; BOBBIN_GPU=1 also enables it
gpu = false

# Embedding dimensions. Unset by default: auto-detected for built-in ONNX
# models, required for custom and API models.
# dimensions = 384

# OpenAI-compatible embedding endpoint. Unset by default; required when
# backend = "openai-api".
# [embedding.api]
# url = "http://localhost:11434/v1/embeddings"
# # Literal key, or "env:VAR_NAME" to read it from the environment
# api_key = "env:EMBEDDING_API_KEY"

# Custom local ONNX model. Unset by default.
# [embedding.custom_model]
# model_path = "/models/model.onnx"
# tokenizer_path = "/models/tokenizer.json"
# max_seq_len = 512

[embedding.context]
# Number of context lines to include before and after a chunk
# when generating its embedding. More context improves retrieval
# quality at the cost of slightly longer indexing time.
context_lines = 5

# Languages where contextual embedding is enabled.
# Contextual embedding enriches each chunk with surrounding
# lines before computing its vector, improving search relevance.
enabled_languages = ["markdown"]

[search]
# Default number of search results
default_limit = 10

# Weight for semantic vs keyword search in hybrid mode.
# 0.0 = keyword only, 1.0 = semantic only, default 0.9.
semantic_weight = 0.9

# Recency decay half-life in days (0.0 disables recency boosting)
recency_half_life_days = 30.0

# How much recency affects the final score (0.0-1.0)
recency_weight = 0.3

# Reciprocal Rank Fusion constant k
rrf_k = 60.0

# Score multiplier for documentation/config files (1.0 = no demotion)
doc_demotion = 0.3

# Personalized PageRank boost weight. Default 0.3 in `knowledge` builds and 0.0
# otherwise; a non-zero value is refused by a build without `knowledge`.
ppr_weight = 0.3

# Optional cross-encoder reranking stage. Unset (off) by default.
# [search.reranker]
# model_path = "/models/reranker.onnx"
# tokenizer_path = "/models/reranker-tokenizer.json"
# max_seq_len = 512
# top_k = 50
# rerank_weight = 1.0

[hooks]
# Per-result filter on normalized RRF scores
threshold = 0.5

# Max lines of injected context
budget = 300

# Content display mode: full | preview | none
content_mode = "full"

# Skip injection for prompts shorter than this
min_prompt_length = 20

# Min raw semantic similarity to inject at all.
# The top semantic result's cosine similarity (before RRF normalization)
# must exceed this value, or the entire injection is skipped.
gate_threshold = 0.45

# Skip injection when search results haven't changed since last prompt.
# Uses a session ID derived from the top-10 chunk keys.
dedup_enabled = true

# Include documentation files in injected output (they still feed bridging)
show_docs = true

# Injection output format: standard | minimal | verbose | xml
format_mode = "standard"

# Inject only chunks new or changed since earlier turns of the session
reducing_enabled = true

# Score multiplier for files from the agent's current repo (1.0 disables)
repo_affinity_boost = 2.0

# Ask agents to rate injections every N injections (0 disables)
feedback_prompt_interval = 5

# Prompt prefixes (case-insensitive) that skip injection entirely
skip_prefixes = []

# Inject matched bundles' member lists inline instead of a signpost
bundle_auto_inject = true

# Max lines per auto-injected bundle, and max bundles per query
bundle_inject_lines = 30
bundle_max_inject = 2

# Keyword-triggered repo scoping. None by default; uncomment to add:
# [[hooks.keyword_repos]]
# keywords = ["ansible", "playbook"]
# repos = ["goldblum"]

[git]
# Enable temporal coupling analysis (tracks which files
# frequently change together in git history)
coupling_enabled = true

# Number of commits to analyze for coupling relationships
coupling_depth = 5000

# Minimum number of co-changes required to establish a coupling link
coupling_threshold = 3

# Coupling score weight on co-change frequency; recency gets 1.0 - this
coupling_freq_weight = 0.7

# Recency knee in days: a pair last changed together this long ago scores 0.5
# on the recency component
coupling_recency_days = 30.0

# Embed commit messages for semantic commit search
commits_enabled = true

# Commits to index for commit search (0 = all)
commits_depth = 0

[context]
# Score multiplier for bridge-boosted files: final_score *= (1.0 + factor).
# Only used in boost / boost_inject bridge modes.
bridge_boost_factor = 0.3

# Max bridged files to fetch chunks for (prevents doc->source bridge explosion)
max_bridged_files = 2

# Max chunks kept per bridged file (first N by start line)
max_bridged_chunks_per_file = 1

# Minimum temporal-coupling SCORE (float 0.0-1.0) for a coupled file to enter
# context. Distinct from [git].coupling_threshold (an integer co-change COUNT).
coupling_threshold = 0.1

# Percent of the line budget reserved for knowledge-graph expansion
# (requires the `knowledge` feature build)
knowledge_budget_pct = 15.0
neighbor_budget_pct = 10.0

# Max graph-traversal hops for knowledge expansion
knowledge_max_hops = 2

# Unit the context budget is enforced in: "line" (count source lines) or
# "token" (estimate tokens per chunk, ~chars/4). Token mode makes injection
# size predictable against the model window. The budget value (e.g. the hook
# `budget`) is then interpreted in this unit.
budget_unit = "line"

[feedback]
# Maximum feedback boost multiplier. Actual boost = min(score * boost_weight, boost_max).
boost_max = 0.3

# Weight multiplier applied to raw cross-agent feedback scores
boost_weight = 0.2

[dependencies]
# Enable dependency extraction and storage
enabled = true

# Enable import path resolution
resolve_imports = true

[beads]
# Index beads (issue tracker) content
enabled = false

# Which store to read beads from: "dolt" (MySQL protocol), "jsonl" (a br
# store's exported .beads/issues.jsonl) or "seeds" (a live board in a Quipu
# graph, see [beads.seeds]). Defaults to "dolt".
source = "dolt"

# --- source = "dolt" ---
# Dolt server hostname
host = "localhost"

# Dolt server port
port = 3306

# Dolt user
user = "root"

# Database names to index (e.g. ["beads_aegis", "beads_gastown"]). None by default.
# This is the RIG IDENTITY for both sources, not a Dolt-only field: chunk keys
# are `beads:<rig>:<id>` with the rig derived from these names, so the list must
# stay the same across a source switch or the whole corpus re-keys.
databases = []

# Include bead comments in indexed content
include_comments = true

# Include closed beads in the index
include_closed = false

# Skip beads older than this many days (0 = no limit)
max_age_days = 90

# Exclude beads carrying any of these labels (case-insensitive) — keeps sensitive
# beads out of the index entirely (e.g. ["security", "escalation"])
exclude_labels = []

# Sub-tables come last: every key after a [table] header belongs to it.

# --- source = "jsonl" ---
# One path per configured database. Every entry in `databases` needs one;
# a configured database with no path is an ERROR, not an empty rig.
# [beads.jsonl_paths]
# beads_aegis = "/var/lib/bobbin/repos/aegis/.beads/issues.jsonl"

# --- source = "seeds" ---
[beads.seeds]
# Base URL of the Quipu server holding the board. Empty is an ERROR when
# source = "seeds", not an empty rig.
url = ""

# Rows per bounded board query page
page_size = 500

# Database name -> board graph IRI. Unset entries default to
# "https://seeds.local/project/<rig>".
# [beads.seeds.graphs]
# beads_aegis = "https://seeds.local/project/aegis"

[sql]
# Index rows from MySQL-protocol databases as searchable chunks
enabled = false

# SQL sources to index. None by default; uncomment to add:
# [[sql.sources]]
# # Label — rows index under repo key "sql-{name}" and paths "sql:{name}:{id}"
# name = "tickets"
# # Environment variable holding the mysql://user:pass@host:port/db URL.
# # Credentials never live in this file.
# url_env = "BOBBIN_SQL_TICKETS_URL"
# # Query producing the rows to index; must include id_column
# query = "SELECT id, title, body, status FROM tickets"
# id_column = "id"
# # Columns embedded as content (empty = all) and rendered as tags
# text_columns = ["title", "body"]
# tag_columns = ["status"]

[archive]
# Index archive sources (directories of markdown files with YAML frontmatter)
enabled = false

# HMAC-SHA256 secret for push notifications. Empty = reject all webhooks.
webhook_secret = ""

# Archive sources to index. None by default; uncomment to add:
# [[archive.sources]]
# # Label — used as the chunk language tag, path prefix, and search `source` filter
# name = "hla"
# # Filesystem path to the records directory
# path = "/mnt/hla/records"
# # String matched in YAML frontmatter to identify records
# # (e.g. "human-intent" matches `schema: human-intent/v2`)
# schema = "human-intent"
# # Frontmatter field used as the chunk-name prefix (empty = just the record id)
# name_field = "channel"

[access]
# When true, repos not named in any role rule are visible to ALL roles.
# When false, repos must be explicitly granted by a role's allow list.
default_allow = true

# Role-based access rules. None by default; deny beats allow. Uncomment to restrict:
# [[access.roles]]
# # Role name or glob (e.g. "human", "aegis/*", "bobbin/polecats/*")
# name = "bobbin/polecats/*"
# # Repos this role CAN see (globs; ["*"] = all)
# allow = ["bobbin", "aegis"]
# # Repos this role CANNOT see (globs; deny beats allow)
# deny = ["secrets"]
# # File-path patterns denied within allowed repos (globs)
# deny_paths = ["**/*.env", "**/secrets/**"]

[sources]
# Template applied to ALL auto-detected git remotes. Empty (default) =
# auto-detect forge type (GitHub/GitLab/Forgejo/Bitbucket). Placeholders:
# {remote_base}, {path}, {line}
remote_template = ""

# Fallback URL template for repos with no git remote and no per-repo override.
# Placeholders: {repo}, {path}, {line}
default_url = ""

# Per-repo URL overrides (highest priority). Empty by default.
# [sources.repos]
# beads = "https://github.com/scbrown/beads/blob/main/{path}#L{line}"

# Override forge detection per host. Empty by default.
# [sources.forge_overrides]
# "git.internal.example.com" = "gitlab"

# Named repo groups for scoped search (--group CLI flag / ?group= HTTP param).
# None by default; groups compose with role-based access filtering.
# [[groups]]
# name = "infra"
# repos = ["goldblum", "homelab-mcp", "aegis"]

# Custom file-type classification rules. None by default; evaluated in order,
# first match wins. Unmatched files fall back to the built-in classifier.
# Built-in categories: "source", "test", "documentation", "config"; custom
# names (e.g. "generated") are stored/displayed as-is.
# [[file_types]]
# name = "generated"
# patterns = ["*.pb.go", "*.generated.ts", "migrations/*.sql"]
```

## Section Reference

### `[index]`

Controls which files are indexed.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `include` | string[] | See above | Glob patterns for files to include |
| `exclude` | string[] | See above | Additional exclusion patterns (on top of `.gitignore`) |
| `use_gitignore` | bool | `true` | Whether to respect `.gitignore` files |
| `chunk_size` | int | `50` | Lines per chunk for the line-based (unknown-language) chunker. |
| `chunk_overlap` | int | `10` | Overlapping lines between consecutive line-based chunks. Capped below `chunk_size`. |
| `multimodal` | bool | `false` | Also walk `**/*.pdf`, extract their text and chunk it as plain text (language `pdf`). |
| `documents` | bool | `false` | Also walk `**/*.html` / `**/*.htm`, strip tags and chunk with the markdown chunker (language `html`). |
| `entities` | bool | `false` | Derive semantic entities (CodeModule/CodeSymbol/Document/Section, live-lane IRIs) from parsed chunks into the local entities table on each index run. Adds a second, small embed pass. |

Line-based chunks are additionally clamped to the embedding model's token window (`max_seq`) so a dense chunk never silently overflows and gets truncated at embed time — chunks are split to fit. The default model (`all-MiniLM-L6-v2`) has a 256-token window; `bge-small-en-v1.5` and `gte-small` allow 512.

### `[embedding]`

Controls embedding model and batch processing.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `backend` | string | `"onnx"` | `"onnx"` (local inference) or `"openai-api"` (any OpenAI-compatible embeddings endpoint) |
| `model` | string | `"all-MiniLM-L6-v2"` | ONNX embedding model name. Downloaded to `~/.cache/bobbin/models/` on first use. With `openai-api`, the API model identifier. |
| `batch_size` | int | `32` | Number of chunks to embed per batch |
| `gpu` | bool | `false` | CUDA acceleration for ONNX inference. `BOBBIN_GPU=1` also enables it. |
| `dimensions` | int | _(unset)_ | Embedding dimensions. Auto-detected for built-in ONNX models; required for custom and API models. |
| `api` | table | _(unset)_ | `[embedding.api]`: `url` (required, the embeddings endpoint) and optional `api_key` (a literal or `"env:VAR_NAME"`). Required when `backend = "openai-api"`. |
| `custom_model` | table | _(unset)_ | `[embedding.custom_model]`: `model_path`, `tokenizer_path` (required) and optional `max_seq_len` for a non-built-in ONNX model. |

### `[embedding.context]`

Controls contextual embedding, where chunks are embedded with surrounding source lines for better retrieval.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `context_lines` | int | `5` | Lines of context before and after each chunk |
| `enabled_languages` | string[] | `["markdown"]` | Languages where contextual embedding is active |

### `[search]`

Controls search behavior defaults.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `default_limit` | int | `10` | Default number of results returned |
| `semantic_weight` | float | `0.9` | Balance between semantic (1.0) and keyword (0.0) in hybrid mode |
| `recency_half_life_days` | float | `30.0` | Days after which a result's recency boost drops to 50%. `0.0` disables recency boosting. |
| `recency_weight` | float | `0.3` | How much recency affects the score: `score * (1.0 - weight + weight * decay)` |
| `rrf_k` | float | `60.0` | Reciprocal Rank Fusion constant `k`. Lower values make top ranks dominate. |
| `doc_demotion` | float | `0.3` | Score multiplier for documentation/config files (`1.0` = no demotion). Source and test files are unaffected. |
| `ppr_weight` | float | `0.3` (`knowledge` builds) / `0.0` (other builds) | Personalized PageRank boost: `score *= 1.0 + ppr_weight * ppr_score`. A non-zero value is refused by a build without the `knowledge` feature. |
| `reranker` | table | _(unset)_ | `[search.reranker]` cross-encoder stage; absent = off. `model_path` and `tokenizer_path` must name existing files or the server refuses to start. Optional `max_seq_len` (`512`), `top_k` (`50`), `rerank_weight` (`1.0`). |

### `[hooks]`

Controls Claude Code hook behavior for automatic context injection.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `threshold` | float | `0.5` | Per-result filter on normalized RRF scores |
| `budget` | int | `300` | Maximum lines of injected context |
| `content_mode` | string | `"full"` | Content display mode: `full`, `preview`, or `none` |
| `min_prompt_length` | int | `20` | Skip injection for prompts shorter than this |
| `gate_threshold` | float | `0.45` | Minimum raw semantic similarity (cosine, before RRF) to inject at all. If the top result's score is below this, the entire injection is skipped. |
| `dedup_enabled` | bool | `true` | Skip injection when search results match the previous prompt's session ID (same top-10 chunks = same session) |
| `show_docs` | bool | `true` | Include documentation files in injected output. When false they are left out of the output but still used for bridging. |
| `format_mode` | string | `"standard"` | Injection output format: `standard`, `minimal`, `verbose`, or `xml` |
| `reducing_enabled` | bool | `true` | Track injected chunks across turns and inject only new or changed ones |
| `repo_affinity_boost` | float | `2.0` | Score multiplier for files from the agent's current repo (`1.0` disables) |
| `feedback_prompt_interval` | int | `5` | Ask agents to rate injections every N injections (`0` disables) |
| `skip_prefixes` | string[] | `[]` | Prompt prefixes (case-insensitive, matched on the trimmed prompt) that skip injection |
| `keyword_repos` | table[] | `[]` | `[[hooks.keyword_repos]]` rules with `keywords` and `repos`; a keyword match (case-insensitive substring) scopes search to those repos |
| `bundle_auto_inject` | bool | `true` | Inject matched bundles' member lists inline instead of a signpost |
| `bundle_inject_lines` | int | `30` | Max lines per auto-injected bundle |
| `bundle_max_inject` | int | `2` | Max bundles auto-injected per query |

### `[git]`

Controls temporal coupling analysis from git history.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `coupling_enabled` | bool | `true` | Enable temporal coupling analysis |
| `coupling_depth` | int | `5000` | How many commits back to analyze |
| `coupling_threshold` | int | `3` | Minimum co-changes to establish a coupling relationship |
| `coupling_freq_weight` | float | `0.7` | Weight of co-change frequency in the coupling score; recency gets `1.0 - coupling_freq_weight` |
| `coupling_recency_days` | float | `30.0` | Recency knee: a pair last changed together this many days ago scores 0.5 on the recency component |
| `commits_enabled` | bool | `true` | Embed commit messages for semantic commit search |
| `commits_depth` | int | `0` | Commits to index for commit search (`0` = all) |

### `[context]`

Tunes context assembly — the bridging + knowledge-expansion pipeline that is Bobbin's core differentiator. These knobs were previously hardcoded (and inconsistent) at each call site; surfacing them here lets you tune behavior without recompiling. Defaults match the tuned production values used by the hook and HTTP injection paths. CLI/HTTP request parameters still override these per-call.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `bridge_boost_factor` | float | `0.3` | Score multiplier for bridge-boosted files: `final_score *= (1.0 + factor)`. Only used in `boost`/`boost_inject` bridge modes. |
| `max_bridged_files` | int | `2` | Max bridged files to fetch chunks for. Prevents bridge explosion from doc→source blame chains. |
| `max_bridged_chunks_per_file` | int | `1` | Max chunks kept per bridged file (first N by start line). |
| `coupling_threshold` | float | `0.1` | Minimum coupling **score** (0.0–1.0) for a coupled file to enter context. Distinct from `[git].coupling_threshold`, which is an integer co-change **count** applied during indexing. |
| `knowledge_budget_pct` | float | `15.0` | Percent of the line budget reserved for knowledge-graph expansion (requires the `knowledge` feature). |
| `neighbor_budget_pct` | float | `10.0` | Percent of the line budget reserved for structural neighbors of documentation hits (parent section + adjacent chunks via chunk edges). `0` disables the leg. |
| `knowledge_max_hops` | int | `2` | Max graph-traversal hops for knowledge expansion. |
| `budget_unit` | string | `"line"` | Unit the context budget is enforced in: `"line"` (count source lines) or `"token"` (estimate tokens per chunk, ~chars/4). Token mode makes injection size predictable against the model window; the budget value is then interpreted in tokens. |

### `[feedback]`

Tunes cross-agent feedback boosting. Files rated "useful" by other agents for similar queries get a bounded score boost during context assembly.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `boost_max` | float | `0.3` | Maximum feedback boost multiplier. Actual boost is `min(score * boost_weight, boost_max)`. |
| `boost_weight` | float | `0.2` | Weight multiplier applied to raw feedback scores. |

### `[server]`

Thin-client and server options.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `url` | string | _(unset)_ | Remote bobbin server URL. When set, this machine queries the remote server instead of a local index. |
| `bind_address` | string | _(unset → `"0.0.0.0"`)_ | Bind address for `bobbin serve --http`. Runtime fallback is `0.0.0.0` when unset. |
| `repo_path_prefix` | string | _(unset)_ | Filesystem prefix used to normalize absolute result paths back to repo-relative on the server. |
| `max_parallel_queries` | integer | `4` | Concurrent local queries per process (0–65535). Set to 0 for unlimited concurrency. |
| `query_wait_seconds` | integer | `5` | Seconds to wait for capacity (0–4294967295). Set to 0 to refuse immediately when full. |

Set these limits in the served repository’s `.bobbin/config.toml`. Search,
context, grep, review and similar share one limit across HTTP, command
dispatch and local MCP tools. Forwarded calls use the destination server's
limit. When the wait expires, HTTP returns 503 and MCP reports a tool error.
Health checks and metrics stay available. Restart the server to apply changes.
Use the `bobbin_queries_running` and `bobbin_queries_waiting` gauges and
the `bobbin_queries_refused_total` counter on `/metrics` to tune the limit.

For a local server sharing its index with a scheduled indexer, set
`BOBBIN_INDEX_WRITER_LOCK` to the wrapper's existing regular lock file. Stats
reads then try that exclusive advisory lock before opportunistic compaction.
An active writer, missing file, or unsafe path defers compaction while stats
remain available. The reader never creates or truncates the lock. Every writer
must use the same file; this setting cannot serialize writers that ignore it.

Leave the variable unset for the existing standalone behavior. Set it only on
readers: an index wrapper that already holds the lock must keep using explicit
scheduled maintenance, which does not acquire the outer lock again. Deploy the
binary supporting this variable before enabling it in service configuration.

### `[dependencies]`

Controls dependency extraction and import resolution.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `enabled` | bool | `true` | Enable dependency extraction and storage |
| `resolve_imports` | bool | `true` | Enable import-path resolution |

### `[beads]`

Indexes beads (the issue tracker) as searchable content, from a Dolt server, a
br store's JSONL export, or a live seeds board in a Quipu graph.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `enabled` | bool | `false` | Index beads content |
| `source` | string | `"dolt"` | Which store to read: `"dolt"`, `"jsonl"`, or `"seeds"` |
| `host` | string | `"localhost"` | Dolt server hostname (`source = "dolt"`) |
| `port` | int | `3306` | Dolt server port (`source = "dolt"`) |
| `user` | string | `"root"` | Dolt user (`source = "dolt"`) |
| `databases` | string[] | `[]` | Database names to index (e.g. `["beads_aegis"]`). Rig identity for BOTH sources |
| `jsonl_paths` | table | `{}` | `source = "jsonl"`: database name → path of that rig's `issues.jsonl`. Required for every entry in `databases` |
| `seeds` | table | see below | `source = "seeds"`: `[beads.seeds]` with `url` (default `""`; empty is an error for this source), `page_size` (default `500`), and `graphs` (database name → board graph IRI; unset entries default to `https://seeds.local/project/<rig>`) |
| `include_comments` | bool | `true` | Include bead comments in indexed content |
| `include_closed` | bool | `false` | Include closed beads |
| `max_age_days` | int | `90` | Skip beads older than this many days (`0` = no limit) |
| `exclude_labels` | string[] | `[]` | Exclude beads carrying any of these labels (case-insensitive) — keeps sensitive beads out of the index |

#### Choosing a source

`source = "dolt"` talks to a Dolt server over the MySQL protocol.
`source = "jsonl"` reads a br store's `.beads/issues.jsonl` — a plain file, so
it needs no credential, no network, and no server: a host that already clones
the rig's repo for code indexing has the bead corpus on disk already.
`source = "seeds"` reads a live seeds board from the Quipu server named by
`[beads.seeds] url`.

The Dolt and JSONL sources produce the same chunks. `databases` still names the rigs (chunk keys are
`beads:<rig>:<id>`), so switching sources does **not** re-key the corpus, and
`include_closed`, `max_age_days` and `exclude_labels` apply identically —
the JSONL reader applies them as a predicate where the Dolt reader pushes them
down as a `WHERE` clause, and one test walks both rule sets through the same
table of cases.

A JSONL export only moves when its producer writes it, and a producer that has
stopped is as quiet as a dead server. Every indexing run therefore prints the
path **and its age**:

```text
  Indexing beads from br JSONL (/var/lib/bobbin/repos/aegis/.beads/issues.jsonl [12m old])...
```

Watch that number. bobbin once answered bead search from a store that had
stopped receiving writes and reported nothing unusual for 18 days.

### `[archive]`

Indexes archive sources — directories of markdown files with YAML frontmatter.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `enabled` | bool | `false` | Index archive sources |
| `webhook_secret` | string | `""` | HMAC-SHA256 secret for push notifications (empty = reject all webhooks) |
| `sources` | table[] | `[]` | Archive sources — each `[[archive.sources]]` has `name`, `path`, `schema` (required) and optional `name_field` |

### `[access]`

Role-based access filtering — restricts which repos a calling role can see.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `default_allow` | bool | `true` | When true, repos not named in any rule are visible to all roles; when false, repos must be explicitly granted |
| `roles` | table[] | `[]` | Role rules — each `[[access.roles]]` has `name` (required) and optional `allow`, `deny`, `deny_paths` globs. `deny` beats `allow`. |

### `[sources]`

Source-link generation — maps indexed files to clickable forge URLs.

| Key | Type | Default | Description |
|-----|------|---------|-------------|
| `remote_template` | string | `""` | Template for all auto-detected remotes; empty = auto-detect forge type. Placeholders `{remote_base}`, `{path}`, `{line}` |
| `default_url` | string | `""` | Fallback template for repos with no remote/override. Placeholders `{repo}`, `{path}`, `{line}` |
| `repos` | table | `{}` | Per-repo URL overrides under `[sources.repos]` (highest priority) |
| `forge_overrides` | table | `{}` | Per-host forge-type overrides under `[sources.forge_overrides]` |

### `groups`

Named repo groups for scoped search (`--group` CLI flag / `?group=` HTTP param). None by default; groups compose with `[access]` filtering. Each entry is an `[[groups]]` table with `name` and `repos` (both required).

### `file_types`

Custom file-type classification rules. None by default; evaluated in order, first match wins, with unmatched files falling back to the built-in classifier. Each entry is a `[[file_types]]` table with `name` and `patterns` (both required). Built-in category names are `source`, `test`, `documentation`, `config`; custom names are stored and displayed as-is.

### `quipu_endpoint`

Top-level key (not a table). Quipu knowledge-graph endpoint (e.g. `"http://quipu.example"`); unset by default. When set, search results are annotated with entity spotlight data. Must appear before the first `[section]` header in the TOML.

### `quipu_push_chunks`

Top-level key (not a table). Default `false`. When `true` (and bobbin is built with the `knowledge` feature), each index run publishes a governed code-entity graph as a diffed snapshot replacement under the producer key `bobbin-chunks:{repo}` — `CodeModule`, `CodeSymbol`, `Document`, and `Section` facts plus chunk identity, membership, order, and adjacency, never chunk content. When `quipu_endpoint` is configured, Bobbin sends the snapshot to its authenticated `/knot` endpoint using `QUIPU_AUTH_TOKEN`, `QUIPU_AUTH_TOKEN_FILE`, or `~/.config/aegis/quipu_token` (in that order); without a remote endpoint, Bobbin uses its embedded Quipu store. The target must support `replace_snapshot`; Bobbin refuses a response that does not confirm replacement rather than letting facts accumulate per run. A failed publication reports `dropped_pushes=1` and makes the index command exit nonzero, without retrying an abandoned request. Remote requests carry `X-Quipu-Client: ingest-cron`.

### `quipu_push_inferred`

Top-level key (not a table). Default `false`. When `true` (and bobbin is built with the `knowledge` feature), each index run extracts candidates from markdown prose and publishes them to the quarantined inferred plane as a diffed snapshot replacement. `bobbin index --no-quipu-publish` turns off both this and `quipu_push_chunks` for one run.
