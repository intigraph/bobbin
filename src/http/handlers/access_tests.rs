//! Role filtering must use the repository stored with each indexed row.
//!
//! Indexed paths are relative to their repository, so the path alone never
//! names it. Two synthetic repositories, `alpha` and `beta`, share
//! `src/lib.rs` (same path, same lines, therefore the same chunk id), and each
//! also has a first folder named after the OTHER one:
//!
//! | repo  | files                              |
//! |-------|------------------------------------|
//! | alpha | `src/lib.rs`, `beta/src/lib.rs`    |
//! | beta  | `src/lib.rs`, `alpha/src/lib.rs`   |
//!
//! Every role here may read `alpha` and not `beta`, so each endpoint must
//! return both alpha files and nothing that belongs to beta.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use serde_json::Value;
use tower::ServiceExt;

use super::AppState;
use crate::config::{ApiEmbeddingConfig, Config, EmbeddingBackend, RoleConfig, SourcesConfig};
use crate::index::Embedder;
use crate::storage::{MetadataStore, VectorStore};
use crate::types::{Chunk, ChunkType, FileCoupling, ImportDependency};

const DIM: usize = 384;

/// Deny list, allow list, and a deny that must beat an allow.
const ALPHA_ONLY_ROLES: [&str; 3] = ["deny-beta", "allow-alpha", "deny-beats-allow"];

fn role(name: &str, allow: &[&str], deny: &[&str], deny_paths: &[&str]) -> RoleConfig {
    let owned = |items: &[&str]| items.iter().map(|s| s.to_string()).collect();
    RoleConfig {
        name: name.to_string(),
        allow: owned(allow),
        deny: owned(deny),
        deny_paths: owned(deny_paths),
    }
}

fn chunk(id: &str, path: &str, name: &str, text: &str) -> Chunk {
    Chunk {
        id: id.to_string(),
        file_path: path.to_string(),
        chunk_type: ChunkType::Function,
        name: Some(name.to_string()),
        start_line: 1,
        end_line: 3,
        content: format!("fn {name}() {{ needle({text}); }}\n// shared_symbol {text}\n"),
        language: "rust".to_string(),
        tags: String::new(),
    }
}

fn unit_vector() -> Vec<f32> {
    let mut v = vec![0.0; DIM];
    v[0] = 1.0;
    v
}

/// An embedding endpoint that maps every text to the same vector.
async fn embedding_server() -> String {
    let app = axum::Router::new().route(
        "/v1/embeddings",
        axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
            let count = body["input"].as_array().map_or(1, Vec::len);
            let data: Vec<Value> = (0..count)
                .map(|index| serde_json::json!({"index": index, "embedding": unit_vector()}))
                .collect();
            axum::Json(serde_json::json!({ "data": data }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/embeddings", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    url
}

struct Fixture {
    dir: tempfile::TempDir,
    app: axum::Router,
}

impl Fixture {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir_all(Config::lance_path(&root)).unwrap();

        // beta first: any "take the first row" shortcut then picks the denied one.
        let mut store = VectorStore::open(&Config::lance_path(&root)).await.unwrap();
        for (repo, chunks) in [
            (
                "beta",
                [
                    chunk("same-id", "src/lib.rs", "shared_symbol", "beta_text"),
                    chunk("beta-id", "alpha/src/lib.rs", "beta_nested", "beta_text"),
                ],
            ),
            (
                "alpha",
                [
                    chunk("same-id", "src/lib.rs", "shared_symbol", "alpha_text"),
                    chunk("alpha-id", "beta/src/lib.rs", "alpha_nested", "alpha_text"),
                ],
            ),
        ] {
            store
                .insert_bulk(
                    &chunks,
                    &[unit_vector(), unit_vector()],
                    &[None, None],
                    repo,
                    &["h", "h"],
                    &["1", "1"],
                )
                .await
                .unwrap();
        }
        let import = |target: &str| ImportDependency {
            file_a: "beta/src/lib.rs".into(),
            file_b: target.into(),
            dep_type: "use".into(),
            import_statement: format!("use {target}"),
            symbol: None,
            resolved: true,
        };
        store
            .upsert_dependencies(&[import("beta/src/lib.rs"), import("alpha/src/lib.rs")])
            .await
            .unwrap();

        let metadata = MetadataStore::open(&Config::db_path(&root)).unwrap();
        for other in ["alpha/src/lib.rs", "beta/src/lib.rs"] {
            metadata
                .upsert_coupling(&FileCoupling {
                    file_a: other.into(),
                    file_b: "src/lib.rs".into(),
                    score: 0.9,
                    co_changes: 5,
                    last_co_change: 1,
                })
                .unwrap();
        }

        let mut config = Config::default();
        config.embedding.backend = EmbeddingBackend::OpenaiApi;
        config.embedding.dimensions = Some(DIM);
        config.embedding.api = Some(ApiEmbeddingConfig {
            url: embedding_server().await,
            api_key: None,
        });
        config.access.default_allow = true;
        config.access.roles = vec![
            role("deny-beta", &[], &["beta"], &[]),
            role("allow-alpha", &["alpha"], &[], &[]),
            role("deny-beats-allow", &["alpha", "beta"], &["beta"], &[]),
            role("deny-beta-and-nested", &[], &["beta"], &["beta/**"]),
            role("open", &["*"], &[], &[]),
        ];

        // Seeded directly: the process-wide model cache holds one configuration.
        let embedder = Embedder::from_config(&config.embedding, &root).unwrap();
        let state = Arc::new(AppState {
            repo_root: root,
            config,
            resolved_sources: SourcesConfig::default(),
            inner_router: std::sync::OnceLock::new(),
            tags_config: Default::default(),
            embedder: tokio::sync::OnceCell::new_with(Some(embedder)),
            index_queue: Default::default(),
        });
        Self {
            dir,
            app: super::router(state),
        }
    }

    fn metadata(&self) -> MetadataStore {
        MetadataStore::open(&Config::db_path(self.dir.path())).unwrap()
    }

    async fn get(&self, uri: &str) -> (StatusCode, Value) {
        let request = Request::get(uri).body(Body::empty()).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    async fn ok(&self, uri: &str) -> Value {
        let (status, body) = self.get(uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {body}");
        body
    }
}

/// The values of `field` across the objects of a JSON array.
fn field_set(items: &Value, field: &str) -> BTreeSet<String> {
    items
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item[field].as_str().unwrap_or("<missing>").to_string())
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

fn alpha_files() -> BTreeSet<String> {
    set(&["beta/src/lib.rs", "src/lib.rs"])
}

fn assert_no_beta_text(uri: &str, body: &Value) {
    assert!(!body.to_string().contains("beta_text"), "{uri}: {body}");
}

#[tokio::test]
async fn search_and_grep_filter_on_the_stored_repo() {
    let fx = Fixture::new().await;
    for role in ALPHA_ONLY_ROLES {
        for request in [
            "/search?q=needle&mode=keyword",
            "/search?q=needle&mode=semantic",
            "/search?q=needle&mode=hybrid",
            "/search?q=needle+OR+shared_symbol&mode=keyword",
            "/grep?pattern=needle",
        ] {
            let uri = format!("{request}&role={role}");
            let body = fx.ok(&uri).await;
            assert_no_beta_text(&uri, &body);
            assert_eq!(
                field_set(&body["results"], "file_path"),
                alpha_files(),
                "{uri}"
            );
            assert_eq!(
                field_set(&body["results"], "repo"),
                set(&["alpha"]),
                "{uri}"
            );
        }
    }
}

#[tokio::test]
async fn path_rules_match_the_whole_repo_relative_path() {
    let fx = Fixture::new().await;
    for request in ["/search?q=needle&mode=keyword", "/grep?pattern=needle"] {
        let uri = format!("{request}&role=deny-beta-and-nested");
        let body = fx.ok(&uri).await;
        assert_no_beta_text(&uri, &body);
        assert_eq!(
            field_set(&body["results"], "file_path"),
            set(&["src/lib.rs"]),
            "{uri}"
        );
    }
}

#[tokio::test]
async fn an_unrestricted_role_still_sees_both_repos() {
    let fx = Fixture::new().await;
    for request in ["/search?q=needle&mode=hybrid", "/grep?pattern=needle"] {
        let uri = format!("{request}&role=open");
        let body = fx.ok(&uri).await;
        assert_eq!(body["count"], 4, "{uri}: {body}");
        assert_eq!(field_set(&body["results"], "repo"), set(&["alpha", "beta"]));
    }
}

#[tokio::test]
async fn context_and_its_expansions_filter_on_the_stored_repo() {
    let fx = Fixture::new().await;
    for role in ALPHA_ONLY_ROLES {
        // A limit of one yields one direct hit, so the other file must come from
        // an expansion. Its query matches our text only: hits are filtered after
        // the limit applies, and a denied hit would use up the only place.
        for query in ["q=alpha_text&limit=1", "q=needle&limit=20"] {
            let uri = format!("/context?{query}&role={role}");
            let body = fx.ok(&uri).await;
            assert_no_beta_text(&uri, &body);
            assert_eq!(field_set(&body["files"], "path"), alpha_files(), "{uri}");
            assert_eq!(field_set(&body["files"], "repo"), set(&["alpha"]), "{uri}");
        }
    }
}

#[tokio::test]
async fn refs_and_symbols_filter_on_the_stored_repo() {
    let fx = Fixture::new().await;
    for role in ALPHA_ONLY_ROLES {
        let uri = format!("/refs?symbol=shared_symbol&role={role}");
        let body = fx.ok(&uri).await;
        assert_no_beta_text(&uri, &body);
        // The denied repo's definition is stored first and must not mask ours.
        assert_eq!(body["definition"]["file_path"], "src/lib.rs", "{uri}");
        assert_eq!(
            field_set(&body["usages"], "file_path"),
            set(&["beta/src/lib.rs"]),
            "{uri}"
        );

        for (file, name) in [
            ("src/lib.rs", "shared_symbol"),
            ("beta/src/lib.rs", "alpha_nested"),
        ] {
            let uri = format!("/symbols?file={file}&role={role}");
            let body = fx.ok(&uri).await;
            assert_no_beta_text(&uri, &body);
            assert_eq!(field_set(&body["symbols"], "name"), set(&[name]), "{uri}");
            assert_eq!(body["count"], 1, "{uri}");
        }
        let uri = format!("/symbols?file=alpha/src/lib.rs&role={role}");
        assert_eq!(fx.ok(&uri).await["count"], 0, "{uri}");
        let uri = format!("/symbols?file=src/lib.rs&repo=beta&role={role}");
        assert_eq!(fx.get(&uri).await.0, StatusCode::BAD_REQUEST, "{uri}");
    }
}

#[tokio::test]
async fn similar_filters_on_the_stored_repo() {
    let fx = Fixture::new().await;
    for role in ALPHA_ONLY_ROLES {
        let uri = format!("/similar?target=needle&threshold=0.1&role={role}");
        let body = fx.ok(&uri).await;
        assert_eq!(
            field_set(&body["results"], "file_path"),
            alpha_files(),
            "{uri}"
        );
        assert_eq!(body["count"], 2, "{uri}: {body}");

        // Duplicates of a chunk that only the denied repo holds are not reachable.
        let uri = format!("/similar?target=alpha/src/lib.rs:beta_nested&threshold=0.1&role={role}");
        assert_ne!(fx.get(&uri).await.0, StatusCode::OK, "{uri}");

        let uri = format!("/similar?scan=true&threshold=0.1&role={role}");
        let body = fx.ok(&uri).await;
        let text = body.to_string();
        assert_eq!(body["count"], 1, "{uri}: {body}");
        assert!(text.contains("beta/src/lib.rs"), "{uri}: {body}");
        assert!(!text.contains("alpha/src/lib.rs"), "{uri}: {body}");
    }
}

#[tokio::test]
async fn impact_filters_on_the_stored_repo() {
    let fx = Fixture::new().await;
    for role in ALPHA_ONLY_ROLES {
        for mode in ["semantic", "coupling", "combined"] {
            let uri = format!("/impact?target=src/lib.rs&mode={mode}&role={role}");
            let body = fx.ok(&uri).await;
            assert_eq!(
                field_set(&body["results"], "file"),
                set(&["beta/src/lib.rs"]),
                "{uri}"
            );
        }
    }
}

#[tokio::test]
async fn path_keyed_relations_resolve_the_repo_through_the_index() {
    let fx = Fixture::new().await;
    for role in ALPHA_ONLY_ROLES {
        let uri = format!("/related?file=src/lib.rs&role={role}");
        let body = fx.ok(&uri).await;
        assert_eq!(
            field_set(&body["related"], "path"),
            set(&["beta/src/lib.rs"]),
            "{uri}"
        );

        // Coupling rows carry no repo, so a path both repos hold is ambiguous:
        // it stays hidden while either owner is denied.
        let uri = format!("/related?file=beta/src/lib.rs&role={role}");
        assert_eq!(field_set(&fx.ok(&uri).await["related"], "path"), set(&[]));

        let uri = format!("/deps?file=beta/src/lib.rs&both=true&role={role}");
        let body = fx.ok(&uri).await;
        for side in ["imports", "imported_by"] {
            assert_eq!(
                field_set(&body[side], "path"),
                set(&["beta/src/lib.rs"]),
                "{uri} {side}"
            );
        }
        let uri = format!("/deps?file=alpha/src/lib.rs&role={role}");
        assert_eq!(fx.get(&uri).await.0, StatusCode::BAD_REQUEST, "{uri}");
    }
}

fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false", "-c", "core.hooksPath="])
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

/// `/hotspots`, `/history` and `/review` read the checkout the server runs in.
/// Its repository name is the one recorded when that checkout was indexed.
#[tokio::test]
async fn checkout_endpoints_use_the_recorded_name_of_the_checkout() {
    let fx = Fixture::new().await;
    let root = fx.dir.path().canonicalize().unwrap();
    git(&root, &["init", "-q"]);
    let branchy =
        "fn f(a: i32) -> i32 {\n    if a > 1 { if a > 2 { 3 } else { 2 } } else { 1 }\n}\n";
    for file in ["src/lib.rs", "beta/src/lib.rs"] {
        std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
        std::fs::write(root.join(file), branchy).unwrap();
    }
    git(&root, &["add", "src", "beta"]);
    git(&root, &["commit", "-qm", "add files"]);
    std::fs::write(root.join("src/lib.rs"), format!("// edited\n{branchy}")).unwrap();

    // Not recorded: the owner is unknown, so a restricted role gets nothing.
    for role in ALPHA_ONLY_ROLES {
        assert_eq!(
            fx.ok(&format!("/hotspots?role={role}")).await["count"],
            0,
            "{role}"
        );
        let uri = format!("/history?file=src/lib.rs&role={role}");
        assert_eq!(fx.get(&uri).await.0, StatusCode::BAD_REQUEST, "{uri}");
    }
    assert_eq!(fx.ok("/hotspots?role=open").await["count"], 2);

    let source = root.to_string_lossy().to_string();
    fx.metadata()
        .set_meta("repo_source:alpha", &source)
        .unwrap();
    for role in ALPHA_ONLY_ROLES {
        let uri = format!("/hotspots?role={role}");
        assert_eq!(
            field_set(&fx.ok(&uri).await["hotspots"], "file"),
            alpha_files(),
            "{uri}"
        );
        let uri = format!("/history?file=beta/src/lib.rs&role={role}");
        assert_eq!(fx.ok(&uri).await["count"], 1, "{uri}");

        let uri = format!("/review?role={role}");
        let body = fx.ok(&uri).await;
        assert_no_beta_text(&uri, &body);
        assert!(body.to_string().contains("alpha_text"), "{uri}: {body}");
    }

    // The same checkout recorded under a denied name as well: deny wins.
    fx.metadata().set_meta("repo_source:beta", &source).unwrap();
    for role in ALPHA_ONLY_ROLES {
        assert_eq!(
            fx.ok(&format!("/hotspots?role={role}")).await["count"],
            0,
            "{role}"
        );
        let uri = format!("/history?file=src/lib.rs&role={role}");
        assert_eq!(fx.get(&uri).await.0, StatusCode::BAD_REQUEST, "{uri}");
    }
}

#[tokio::test]
async fn chunk_access_filters_before_selecting_a_row() {
    let fx = Fixture::new().await;
    let control = fx.ok("/chunk/beta-id?role=open").await;
    assert!(control["content"].as_str().unwrap().contains("beta_text"));

    for role in ALPHA_ONLY_ROLES {
        let uri = format!("/chunk/beta-id?role={role}");
        let (status, body) = fx.get(&uri).await;
        assert_no_beta_text(&uri, &body);
        assert_eq!(status, StatusCode::NOT_FOUND);

        let uri = format!("/chunk/same-id?role={role}");
        let body = fx.ok(&uri).await;
        assert_no_beta_text(&uri, &body);
        assert!(body["content"].as_str().unwrap().contains("alpha_text"));
    }

    for uri in [
        "/chunk/alpha-id?role=deny-beta-and-nested",
        "/chunk/alpha-id?role=unrecognized",
        "/chunk/missing?role=open",
    ] {
        assert_eq!(fx.get(uri).await.0, StatusCode::NOT_FOUND, "{uri}");
    }
}

#[tokio::test]
async fn read_access_requires_an_allowed_checkout() {
    let fx = Fixture::new().await;
    for repo in ["alpha", "beta"] {
        let dir = fx.dir.path().join("repos").join(repo).join("src");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("lib.rs"), format!("{repo}_text")).unwrap();
    }
    let read = "/read?start_line=1&end_line=1";
    for role in ALPHA_ONLY_ROLES {
        let uri = format!("{read}&role={role}&file=src/lib.rs");
        assert_eq!(
            fx.ok(&format!("{uri}&repo=alpha")).await["content"],
            "alpha_text"
        );
        let (status, body) = fx.get(&format!("{uri}&repo=beta")).await;
        assert_no_beta_text(&uri, &body);
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    for query in [
        "role=deny-beta&file=repos/beta/src/lib.rs",
        "role=deny-beta&repo=beta/&file=src/lib.rs",
        "role=unrecognized&repo=alpha&file=src/lib.rs",
    ] {
        assert_eq!(
            fx.get(&format!("{read}&{query}")).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        fx.ok(&format!("{read}&role=open&file=repos/beta/src/lib.rs"))
            .await["content"],
        "beta_text"
    );
}
