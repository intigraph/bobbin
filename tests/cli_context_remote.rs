//! `bobbin context --server` proxies through the remote server, as `search` does.
mod common;
use common::TestProject;
use serde_json::{json, Value};
use std::io::{Read, Write};

/// Serve one canned `/context` response; return the request line it received.
fn mock_server() -> (String, std::thread::JoinHandle<String>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let handle = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return String::new();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(e) => panic!("mock accept failed: {e}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let mut buf = [0; 8192];
        let n = stream.read(&mut buf).unwrap();
        let request = String::from_utf8_lossy(&buf[..n])
            .lines()
            .next()
            .unwrap()
            .to_owned();
        let body = json!({
            "query": "refresh token",
            "budget": {"max_lines": 50, "used_lines": 5},
            "files": [{
                "path": "repos/project/remote-only.rs",
                "language": "rust",
                "relevance": "direct",
                "score": 0.9,
                "chunks": [{
                    "name": "refresh_token",
                    "chunk_type": "function",
                    "start_line": 1,
                    "end_line": 5,
                    "score": 0.9,
                    "match_type": "hybrid",
                    "content": "l1\nl2\nl3\nl4\nl5"
                }]
            }],
            "summary": {"total_files": 1, "total_chunks": 1, "direct_hits": 1,
                "coupled_additions": 0, "bridged_additions": 0,
                "source_files": 1, "doc_files": 0}
        })
        .to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .unwrap();
        request
    });
    (url, handle)
}

fn context_cmd(p: &TestProject) -> assert_cmd::Command {
    let home = p.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let mut cmd = TestProject::bobbin_cmd();
    cmd.env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("BOBBIN_GPU", "0")
        .current_dir(p.path());
    cmd
}

#[test]
fn context_proxies_through_server_without_a_local_index() {
    // No `bobbin init`: a local run would fail with "not initialized".
    let p = TestProject::new();
    let (url, server) = mock_server();
    let out = context_cmd(&p)
        .args([
            "--server",
            &url,
            "--json",
            "context",
            "refresh token",
            "--budget",
            "50",
            "--tag",
            "auth",
            "--content",
            "preview",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["files"][0]["path"], "repos/project/remote-only.rs");
    assert_eq!(v["files"][0]["chunks"][0]["content"], "l1\nl2\nl3...");
    let request = server.join().unwrap();
    assert!(request.starts_with("GET /context?"), "request: {request}");
    assert!(request.contains("q=refresh+token"), "request: {request}");
    assert!(request.contains("budget=50"), "request: {request}");
    assert!(request.contains("tag=auth"), "request: {request}");
}

#[test]
fn context_server_refuses_flags_it_cannot_forward() {
    let p = TestProject::new();
    let out = context_cmd(&p)
        .args([
            "--server",
            "http://127.0.0.1:9",
            "context",
            "refresh token",
            "--rrf-k",
            "30",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--rrf-k"), "stderr: {stderr}");
    assert!(stderr.contains("--server"), "stderr: {stderr}");
}
