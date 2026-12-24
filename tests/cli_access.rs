//! Role filters use the repository recorded in the index, in every CLI command
//! that applies one.
//!
//! Two repositories are indexed for real. Both hold `src/lib.rs`, and each also
//! has a folder named after the other, so a repository guessed from the path is
//! wrong for every file.

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

/// Roles that may read `alpha` and must not read `beta`.
const ALPHA_ONLY_ROLES: [&str; 2] = ["deny-beta", "allow-alpha"];

/// An embedding endpoint that maps every text to the same vector.
fn embedding_server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1/embeddings", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; length];
                if reader.read_exact(&mut body).is_err() {
                    return;
                }
                let Ok(body) = serde_json::from_slice::<Value>(&body) else {
                    return;
                };
                let count = body["input"].as_array().map_or(1, Vec::len);
                let data: Vec<Value> = (0..count)
                    .map(|i| serde_json::json!({"index": i, "embedding": [1.0, 0.0, 0.0, 0.0]}))
                    .collect();
                let reply = serde_json::json!({ "data": data }).to_string();
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
            });
        }
    });
    url
}

struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fixture = Self { dir };
        let write = |path: &str, text: &str| {
            let path = fixture.root().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            ".bobbin/config.toml",
            &format!(
                r#"[embedding]
backend = "openai-api"
model = "fixture"
dimensions = 4
[embedding.api]
url = "{}"
[git]
coupling_enabled = false
commits_enabled = false
[access]
default_allow = true
[[access.roles]]
name = "deny-beta"
deny = ["beta"]
[[access.roles]]
name = "allow-alpha"
allow = ["alpha"]
[[access.roles]]
name = "open"
allow = ["*"]
"#,
                embedding_server()
            ),
        );
        write("home/config/.keep", "");
        // Different line ranges: chunk ids derive from path and lines.
        for (repo, other, padding) in [("beta", "alpha", ""), ("alpha", "beta", "\n\n")] {
            write(
                &format!("sources/{repo}/src/lib.rs"),
                &format!("{padding}pub fn shared_symbol() {{\n    needle(\"{repo}_text\");\n}}\n"),
            );
            write(
                &format!("sources/{repo}/{other}/src/lib.rs"),
                &format!("{padding}pub fn {repo}_nested() {{\n    needle(\"{repo}_text\");\n}}\n"),
            );
            let source = fixture.root().join("sources").join(repo);
            fixture.run(
                "open",
                &[
                    "index",
                    "--repo",
                    repo,
                    "--source",
                    source.to_str().unwrap(),
                    "--skip-calibrate",
                    fixture.root().to_str().unwrap(),
                ],
                "",
            );
        }
        fixture
    }

    fn root(&self) -> &Path {
        self.dir.path()
    }

    fn command(&self, program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .current_dir(self.root())
            .env("HOME", self.root().join("home"))
            .env("XDG_CONFIG_HOME", self.root().join("home/config"))
            .env("BOBBIN_SERVER", "")
            .env("BOBBIN_QUIPU_REMOTE", "");
        command
    }

    fn run(&self, role: &str, args: &[&str], stdin: &str) -> String {
        let mut child = self
            .command(env!("CARGO_BIN_EXE_bobbin"))
            .env("BOBBIN_ROLE", role)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let _ = child.stdin.take().unwrap().write_all(stdin.as_bytes());
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{args:?} as {role}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn json(&self, role: &str, args: &[&str]) -> Value {
        let mut args = args.to_vec();
        args.push("--json");
        let output = self.run(role, &args, "");
        serde_json::from_str(&output).unwrap_or_else(|e| panic!("{args:?}: {e}: {output}"))
    }

    fn git(&self, args: &[&str]) {
        let output = self
            .command("git")
            .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn paths(items: &Value, field: &str) -> BTreeSet<String> {
    let items = items.as_array().unwrap();
    items
        .iter()
        .map(|item| item[field].as_str().unwrap().to_string())
        .collect()
}

fn set(items: &[&str]) -> BTreeSet<String> {
    items.iter().map(|s| s.to_string()).collect()
}

#[test]
fn every_filtered_command_uses_the_recorded_repository() {
    let fx = Fixture::new();
    let alpha_files = set(&["src/lib.rs", "beta/src/lib.rs"]);
    let all_files = set(&["src/lib.rs", "beta/src/lib.rs", "alpha/src/lib.rs"]);

    // (command, array in its JSON output, path field)
    let commands: [(&[&str], &str, &str); 6] = [
        (
            &["search", "needle", "--mode", "hybrid"],
            "results",
            "file_path",
        ),
        (
            &["search", "needle", "--mode", "keyword"],
            "results",
            "file_path",
        ),
        (&["grep", "needle"], "results", "file_path"),
        (&["context", "needle", "--content", "full"], "files", "path"),
        (&["similar", "needle", "-t", "0.1"], "results", "file_path"),
        (
            &["impact", "src/lib.rs", "-m", "semantic"],
            "results",
            "file",
        ),
    ];
    for (args, array, field) in commands {
        // `impact` leaves the target itself out.
        let expected = |files: &BTreeSet<String>| {
            let mut files = files.clone();
            if args[0] == "impact" {
                files.remove("src/lib.rs");
            }
            files
        };
        for role in ALPHA_ONLY_ROLES {
            let body = fx.json(role, args);
            assert_eq!(
                paths(&body[array], field),
                expected(&alpha_files),
                "{args:?} as {role}"
            );
            assert!(
                !body.to_string().contains("beta_text"),
                "{args:?} as {role}: {body}"
            );
        }
        // Control: the denied rows are there for a role that may read them.
        let body = fx.json("open", args);
        assert_eq!(
            paths(&body[array], field),
            expected(&all_files),
            "{args:?} as open"
        );
    }
}

#[test]
fn review_uses_the_recorded_repository() {
    let fx = Fixture::new();
    std::fs::create_dir_all(fx.root().join("src")).unwrap();
    let file = fx.root().join("src/lib.rs");
    std::fs::write(&file, "one\ntwo\nthree\nfour\nfive\n").unwrap();
    fx.git(&["init", "-q"]);
    fx.git(&["add", "src/lib.rs"]);
    fx.git(&["commit", "-qm", "test: base"]);
    std::fs::write(&file, "1\n2\n3\n4\n5\n").unwrap();
    fx.git(&["add", "src/lib.rs"]);

    let args = ["review", "--staged", "--content", "full"];
    for role in ALPHA_ONLY_ROLES {
        let body = fx.json(role, &args).to_string();
        assert!(body.contains("alpha_text"), "{role}: {body}");
        assert!(!body.contains("beta_text"), "{role}: {body}");
    }
    let body = fx.json("open", &args).to_string();
    assert!(body.contains("beta_text"), "{body}");
}

#[test]
fn injected_context_uses_the_recorded_repository() {
    let fx = Fixture::new();
    let inject = |role: &str| {
        let input = serde_json::json!({
            "prompt": "where is the needle function defined and called",
            "cwd": fx.root(),
            "session_id": role,
        });
        let args = ["hook", "inject-context", "--gate-threshold", "0"];
        fx.run(role, &args, &input.to_string())
    };
    for role in ALPHA_ONLY_ROLES {
        let output = inject(role);
        assert!(output.contains("alpha_text"), "{role}: {output}");
        assert!(!output.contains("beta_text"), "{role}: {output}");
    }
    let output = inject("open");
    assert!(output.contains("beta_text"), "{output}");
}
