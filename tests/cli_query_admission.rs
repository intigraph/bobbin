//! Exercise the process-wide query budget through real local transports.
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::{routing::post, Json, Router};
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::sync::Notify;
use tokio::time::{sleep, timeout};

fn bobbin(root: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_bobbin"));
    cmd.current_dir(root)
        .kill_on_drop(true)
        .env("HOME", root.join("home"))
        .env("XDG_CONFIG_HOME", root.join("home/config"))
        .env("XDG_CACHE_HOME", root.join("home/cache"))
        .env("BOBBIN_SERVER", "")
        .env("BOBBIN_QUIPU_REMOTE", "")
        .env("NO_PROXY", "*")
        .env("no_proxy", "*")
        .env("TOKIO_WORKER_THREADS", "2");
    cmd
}

#[derive(Default)]
struct Gate {
    hold_next: AtomicBool,
    entered: Notify,
    release: Notify,
}

async fn seed(root: &Path) -> Arc<Gate> {
    let gate = Arc::new(Gate::default());
    let stub = gate.clone();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = Router::new().route(
        "/embed",
        post(move |Json(body): Json<Value>| {
            let stub = stub.clone();
            async move {
                if stub.hold_next.swap(false, Ordering::SeqCst) {
                    stub.entered.notify_one();
                    stub.release.notified().await;
                }
                let data: Vec<_> = (0..body["input"].as_array().unwrap().len())
                    .map(|index| json!({"index":index,"embedding":[1.0,0.0,0.0,0.0]}))
                    .collect();
                Json(json!({"data": data}))
            }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    for dir in [".bobbin", "home/config", "source/src"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(
        root.join(".bobbin/config.toml"),
        format!(
            r#"
[server]
bind_address = "127.0.0.1"
max_parallel_queries = 1
query_wait_seconds = 0
[embedding]
backend = "openai-api"
model = "fixture"
dimensions = 4
[embedding.api]
url = "http://{addr}/embed"
[git]
coupling_enabled = false
commits_enabled = false
"#
        ),
    )
    .unwrap();
    std::fs::write(
        root.join(".bobbin/commands.json"),
        r#"{"commands":{"lookup":{"description":"fixture","endpoint":"/context"}}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("source/src/needle.rs"),
        "pub fn find_needle() -> usize { 42 }\n",
    )
    .unwrap();
    assert!(bobbin(root)
        .args([
            "index",
            "--repo",
            "fixture",
            "--source",
            "source",
            "--no-quipu-publish",
            "--skip-calibrate",
            "--maintenance",
            "never"
        ])
        .status()
        .await
        .unwrap()
        .success());
    gate
}

struct Rpc {
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
}

impl Rpc {
    async fn send(&mut self, message: Value) {
        self.input
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn read(&mut self, id: u32) -> Value {
        loop {
            let line = self.output.next_line().await.unwrap().expect("MCP EOF");
            let reply: Value = serde_json::from_str(&line).unwrap();
            if reply.get("id").is_some() {
                assert_eq!(reply["id"], id, "{reply}");
                return reply;
            }
        }
    }

    async fn initialize(&mut self) {
        self.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{
            "protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"test","version":"1"}
        }})).await;
        assert!(self.read(0).await["result"].is_object());
        self.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await;
    }
}

#[derive(Clone, Copy, Debug)]
enum Transport {
    Command,
    Stdio,
    McpHttp,
}

struct Server {
    client: Client,
    http: String,
    mcp: String,
    rpc: Rpc,
}

// Split sending from reading so a busy stdio reply can arrive before
// the deliberately suspended request on the same pipe.
enum Pending {
    Stdio,
    Http(tokio::task::JoinHandle<reqwest::Response>),
}

impl Server {
    async fn check_metrics(&self, running: usize, refused: usize) {
        let metrics = self
            .client
            .get(format!("{}/metrics", self.http))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        for line in [
            format!("bobbin_queries_running {running}"),
            "bobbin_queries_waiting 0".to_owned(),
            format!("bobbin_queries_refused_total {refused}"),
        ] {
            assert!(metrics.lines().any(|s| s == line), "missing {line}");
        }
    }

    async fn start(&mut self, transport: Transport, id: u32) -> Pending {
        let request = json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":"context","arguments":{"query":"find_needle","depth":0}}});
        let req = match transport {
            Transport::Command => self
                .client
                .get(format!("{}/cmd/lookup?q=find_needle&depth=0", self.http)),
            Transport::Stdio => {
                self.rpc.send(request).await;
                return Pending::Stdio;
            }
            Transport::McpHttp => self
                .client
                .post(&self.mcp)
                .header("accept", "application/json, text/event-stream")
                .json(&request),
        };
        Pending::Http(tokio::spawn(async move { req.send().await.unwrap() }))
    }

    async fn check(&mut self, pending: Pending, transport: Transport, id: u32, busy: bool) {
        let reply = match pending {
            Pending::Stdio => self.rpc.read(id).await,
            Pending::Http(task) => {
                let response = task.await.unwrap();
                if matches!(transport, Transport::Command) {
                    let expected = if busy {
                        StatusCode::SERVICE_UNAVAILABLE
                    } else {
                        StatusCode::OK
                    };
                    assert_eq!(response.status(), expected);
                    let body = response.json::<Value>().await.unwrap();
                    if busy {
                        assert_eq!(body["error"], "Query capacity exhausted. Retry later.");
                    } else {
                        assert!(body["files"].to_string().contains("needle.rs"), "{body}");
                    }
                    return;
                }
                let body = response.error_for_status().unwrap().text().await.unwrap();
                body.lines()
                    .filter_map(|line| line.strip_prefix("data:"))
                    .find_map(|data| serde_json::from_str::<Value>(data).ok())
                    .unwrap_or_else(|| panic!("missing MCP reply: {body}"))
            }
        };
        assert_eq!(reply["id"], id);
        if busy {
            assert_eq!(
                reply["error"]["message"], "Query capacity exhausted. Retry later.",
                "{reply}"
            );
        } else {
            assert!(
                reply["result"]["content"].to_string().contains("needle.rs"),
                "{reply}"
            );
        }
    }
}

async fn exercise(root: &Path, gate: &Gate, transports: &[Transport]) {
    use Transport::*;
    let http = transports.iter().any(|t| matches!(t, Command));
    let stdio = transports.iter().any(|t| matches!(t, Stdio));
    let stream = transports.iter().any(|t| matches!(t, McpHttp));
    let mut cmd = bobbin(root);
    cmd.args(["serve", "--no-remote"]);
    if stdio {
        cmd.arg("--mcp");
    }
    let mut listeners = vec![];
    let mut urls = [String::new(), String::new()];
    for (i, enabled, flag, port) in [
        (0, http, "--http", "--port"),
        (1, stream, "--mcp-http", "--mcp-port"),
    ] {
        if enabled {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            urls[i] = format!("http://{addr}");
            cmd.args([flag, port]).arg(addr.port().to_string());
            listeners.push(listener);
        }
    }
    let addresses: Vec<_> = listeners.iter().map(|l| l.local_addr().unwrap()).collect();
    drop(listeners);
    let mut child = cmd
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let [api, mcp] = urls;
    let mut server = Server {
        client: Client::builder().no_proxy().build().unwrap(),
        http: api,
        mcp: format!("{mcp}/mcp"),
        rpc: Rpc {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()).lines(),
        },
    };
    if stdio {
        server.rpc.initialize().await;
    }
    for addr in addresses {
        while TcpStream::connect(addr).await.is_err() {
            assert!(child.try_wait().unwrap().is_none(), "server exited");
            sleep(Duration::from_millis(20)).await;
        }
    }

    // Block the first embedding only. A second admission would complete and
    // return the fixture instead of the required immediate capacity error.
    gate.hold_next.store(true, Ordering::SeqCst);
    let first = transports[0];
    let active = server.start(first, 1).await;
    gate.entered.notified().await;
    for (i, &transport) in transports.iter().enumerate() {
        let id = 2 + i as u32;
        timeout(Duration::from_millis(900), async {
            let busy = server.start(transport, id).await;
            server.check(busy, transport, id, true).await;
        })
        .await
        .expect("zero wait must refuse immediately");
    }
    if http {
        server.check_metrics(1, transports.len()).await;
    }
    gate.release.notify_one();
    server.check(active, first, 1, false).await;
    for (i, &transport) in transports.iter().enumerate() {
        let id = 4 + i as u32;
        let recovered = server.start(transport, id).await;
        server.check(recovered, transport, id, false).await;
    }
    if http {
        server.check_metrics(0, transports.len()).await;
    }
    child.kill().await.unwrap();
}

#[tokio::test]
async fn local_context_shares_one_configured_slot() {
    use Transport::*;
    let dir = tempfile::tempdir().unwrap();
    let gate = timeout(Duration::from_secs(60), seed(dir.path()))
        .await
        .expect("fixture indexing timed out");
    for transports in [
        &[Command][..],
        &[Stdio],
        &[McpHttp],
        &[Stdio, Command],
        &[McpHttp, Command],
    ] {
        eprintln!("testing {transports:?}");
        timeout(
            Duration::from_secs(30),
            exercise(dir.path(), &gate, transports),
        )
        .await
        .expect("server startup or context timed out");
    }
}
