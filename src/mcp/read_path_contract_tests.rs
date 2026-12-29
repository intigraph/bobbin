use super::*;

#[tokio::test]
async fn private_index_definition_is_readable_without_workspace_prefix() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    Config::default().save(&Config::config_path(root)).unwrap();
    let relative = "src/example.rs";
    let content = "fn example() { /* requested content */ }";
    let source = root.join("repos/alpha").join(relative);
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    std::fs::write(&source, content).unwrap();
    let mut store = VectorStore::open(&Config::lance_path(root)).await.unwrap();
    store
        .insert(
            &[crate::types::Chunk {
                id: "private-example".into(),
                file_path: relative.into(),
                chunk_type: ChunkType::Function,
                name: Some("example".into()),
                start_line: 1,
                end_line: 1,
                content: content.into(),
                language: "rust".into(),
                tags: String::new(),
            }],
            &[vec![0.1; 384]],
            &[None],
            "alpha",
            "fixture-hash",
            "2026-01-01T00:00:00Z",
        )
        .await
        .unwrap();
    drop(store);
    let server = BobbinMcpServer::new(root.to_path_buf()).unwrap();
    let result = server
        .find_refs(Parameters(FindRefsRequest {
            symbol: "example".into(),
            repo: Some("alpha".into()),
            r#type: None,
            limit: Some(5),
        }))
        .await
        .unwrap();
    let value: serde_json::Value =
        serde_json::from_str(&result.content[0].as_text().unwrap().text).unwrap();
    let definition = &value["definition"];
    assert_eq!(definition["file_path"], relative);
    for repo in [None, Some("alpha".to_string())] {
        let result = server
            .read_chunk(Parameters(ReadChunkRequest {
                file: definition["file_path"].as_str().unwrap().into(),
                repo,
                start_line: 1,
                end_line: 1,
                context: None,
            }))
            .await
            .unwrap();
        let value: serde_json::Value =
            serde_json::from_str(&result.content[0].as_text().unwrap().text).unwrap();
        assert_eq!(value["content"], content);
    }
    assert!(server
        .read_chunk(Parameters(ReadChunkRequest {
            file: relative.into(),
            repo: Some("unknown".into()),
            start_line: 1,
            end_line: 1,
            context: None,
        }))
        .await
        .unwrap_err()
        .message
        .contains("Unknown repository"));
}

#[tokio::test]
async fn read_access_uses_server_role_and_requires_readable_rules() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let config_path = Config::config_path(root);
    let mut config = Config::default();
    config.access.roles = vec![crate::config::RoleConfig {
        name: "reader".into(),
        allow: vec!["alpha".into()],
        deny: vec![],
        deny_paths: vec!["hidden/**".into()],
    }];
    config.save(&config_path).unwrap();
    for repo in ["alpha", "beta"] {
        for folder in ["src", "hidden"] {
            let path = root.join("repos").join(repo).join(folder);
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(path.join("lib.rs"), format!("{repo}_text")).unwrap();
        }
    }
    let server = BobbinMcpServer::with_remote(root.into(), None, "reader".into()).unwrap();
    let read = |repo: &str, file: &str| {
        server.read_chunk(Parameters(ReadChunkRequest {
            file: file.into(),
            repo: Some(repo.into()),
            start_line: 1,
            end_line: 1,
            context: None,
        }))
    };
    let allowed = read("alpha", "src/lib.rs").await.unwrap();
    assert!(allowed.content[0]
        .as_text()
        .unwrap()
        .text
        .contains("alpha_text"));
    assert!(read("beta", "src/lib.rs").await.is_err());
    assert!(read("alpha", "hidden/lib.rs").await.is_err());
    assert!(read("alpha", "./hidden/lib.rs").await.is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("hidden", root.join("repos/alpha/alias")).unwrap();
        assert!(read("alpha", "alias/lib.rs").await.is_err());
        std::os::unix::fs::symlink("../beta", root.join("repos/alpha/other")).unwrap();
        assert!(read("alpha", "other/src/lib.rs").await.is_err());
    }
    std::fs::remove_file(config_path).unwrap();
    assert!(read("alpha", "src/lib.rs").await.is_err());
}

#[tokio::test]
async fn read_access_forwards_role_and_repo_to_remote() {
    use axum::extract::Query;
    use std::collections::HashMap;

    let app = axum::Router::new().route(
        "/read",
        axum::routing::get(|Query(params): Query<HashMap<String, String>>| async move {
            axum::Json(params)
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let dir = tempfile::tempdir().unwrap();
    let server =
        BobbinMcpServer::with_remote(dir.path().into(), Some(url), "readers/one".into()).unwrap();
    let result = server
        .read_chunk(Parameters(ReadChunkRequest {
            file: "src/lib.rs".into(),
            repo: Some("alpha".into()),
            start_line: 1,
            end_line: 1,
            context: None,
        }))
        .await
        .unwrap();
    task.abort();
    let params: serde_json::Value =
        serde_json::from_str(&result.content[0].as_text().unwrap().text).unwrap();
    assert_eq!(params["role"], "readers/one");
    assert_eq!(params["repo"], "alpha");
}
