#[cfg(feature = "explore")]
mod explore_tests {
    use std::fs;
    use std::path::Path;
    use std::sync::{Arc, Mutex};

    use contexta_core::explore::plan::{apply_explore_plan, ExploreDocDraft, ExplorePlan};
    use contexta_core::explore::tools::creative3d::{extract_blend_thumbnail, parse_blend_metadata};
    use contexta_core::explore::tools::docs::inspect_document;
    use contexta_core::explore::tools::ToolEnv;
    use contexta_core::explore::{
        profile_folder, EmbeddedExploreBackend, ExploreBackend, ExploreContext,
        ExploreRunnerOptions, FolderKind,
    };
    use contexta_core::index::IndexHandle;
    use contexta_core::llm::{LlmClient, ToolCallMode};
    use contexta_core::paths::Home;
    use contexta_core::registry::Registry;
    use contexta_core::store::{Store, WriteInput};
    use contexta_core::uri::Uri;
    use serde_json::json;
    use tempfile::TempDir;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// Build a minimal valid 64-bit little-endian Blender 3.6 `.blend` file with a `TEST`
    /// thumbnail block (2x2 RGBA) and an `OB` block named `OBHeroCube`.
    fn make_minimal_blend(path: &Path) {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"BLENDER-v306");

        // TEST block: 2x2 RGBA = 8 + 16 = 24 bytes
        let mut test_data = Vec::new();
        test_data.extend_from_slice(&2i32.to_le_bytes());
        test_data.extend_from_slice(&2i32.to_le_bytes());
        // Row 0 (bottom): red, green
        test_data.extend_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
        // Row 1 (top): blue, white
        test_data.extend_from_slice(&[0, 0, 255, 255, 255, 255, 255, 255]);
        write_block(&mut buf, b"TEST", &test_data);

        // OB block: next(8) + prev(8) + name[66]
        let mut ob_data = vec![0u8; 8 + 8 + 66];
        let name = b"OBHeroCube\0";
        ob_data[16..16 + name.len()].copy_from_slice(name);
        write_block(&mut buf, b"OB\0\0", &ob_data);

        // MA block: next(8) + prev(8) + name[66]
        let mut ma_data = vec![0u8; 8 + 8 + 66];
        let mat_name = b"MAConcrete\0";
        ma_data[16..16 + mat_name.len()].copy_from_slice(mat_name);
        write_block(&mut buf, b"MA\0\0", &ma_data);

        write_block(&mut buf, b"ENDB", &[]);
        fs::write(path, buf).unwrap();
    }

    fn write_block(out: &mut Vec<u8>, code: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(code);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&0u64.to_le_bytes()); // old ptr
        out.extend_from_slice(&0u32.to_le_bytes()); // sdna_nr
        out.extend_from_slice(&1u32.to_le_bytes()); // nr
        out.extend_from_slice(data);
    }

    async fn spawn_mock_llm_server(replies: Vec<serde_json::Value>) -> (String, Arc<Mutex<usize>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let calls = Arc::new(Mutex::new(0usize));
        let calls_srv = calls.clone();

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut req_buf = vec![0u8; 65536];
                let _ = sock.read(&mut req_buf).await;
                let idx = {
                    let mut g = calls_srv.lock().unwrap();
                    let cur = *g;
                    *g += 1;
                    cur
                };
                let body_val = replies
                    .get(idx)
                    .or_else(|| replies.last())
                    .cloned()
                    .unwrap_or_else(|| json!({"choices":[{"message":{"content":"done"}}]}));
                let body = body_val.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        (format!("http://127.0.0.1:{}", addr.port()), calls)
    }

    #[test]
    fn non_git_subfolder_does_not_walk_up_to_parent_git() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();

        let outer = tmp.path().join("outer-repo");
        fs::create_dir_all(outer.join(".git")).unwrap();
        let inner = outer.join("art-assets");
        fs::create_dir_all(&inner).unwrap();

        let out = Registry::add_folder(&home, &inner, None, false).unwrap();
        assert!(!out.repo.is_git);
        assert_eq!(out.repo.storage, "local");
        assert_eq!(
            fs::canonicalize(&out.repo.path).unwrap(),
            fs::canonicalize(&inner).unwrap()
        );
        assert!(!inner.join(".contexta").exists());
    }

    #[test]
    fn blend_metadata_and_thumbnail_extraction() {
        let tmp = TempDir::new().unwrap();
        let blend = tmp.path().join("hero.blend");
        let thumb = tmp.path().join("hero_thumb.png");
        make_minimal_blend(&blend);

        let meta = parse_blend_metadata(&blend).unwrap();
        assert_eq!(meta.version, "3.6");
        assert_eq!(meta.compression, "none");
        assert!(meta.has_thumbnail);
        assert_eq!(meta.thumbnail_size, Some((2, 2)));
        assert_eq!(meta.objects, vec!["HeroCube"]);
        assert_eq!(meta.materials, vec!["Concrete"]);

        let dim = extract_blend_thumbnail(&blend, &thumb).unwrap();
        assert_eq!(dim, Some((2, 2)));
        assert!(thumb.exists());
    }

    #[test]
    fn sandbox_rejects_path_traversal() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("src-dir");
        fs::create_dir_all(&root).unwrap();
        fs::write(tmp.path().join("secret.txt"), "top secret").unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        let env = ToolEnv::new("r1".into(), root, home, None, None, String::new(), 2000);

        assert!(env.resolve_read_path("../secret.txt").is_err());
        assert!(env.resolve_read_path("/etc/passwd").is_err());
    }

    #[test]
    fn apply_explore_plan_protects_confirmed_docs() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let folder = tmp.path().join("docs");
        fs::create_dir_all(&folder).unwrap();

        let out = Registry::add_folder(&home, &folder, None, false).unwrap();
        let reg = Registry::load(&home).unwrap();
        let store = Store::new(&home, &reg);

        // User confirms overview.md
        let overview_uri = Uri::parse(&format!("ctxa://repo/{}/overview.md", out.repo.id)).unwrap();
        store
            .write(
                &overview_uri,
                WriteInput {
                    title: "Human Verified".into(),
                    content: "# Keep Me\n".into(),
                    status: Some("active".into()),
                    author: "human".into(),
                    ..Default::default()
                },
            )
            .unwrap();

        let plan = ExplorePlan {
            overview_summary: "test".into(),
            docs: vec![
                ExploreDocDraft {
                    filename: "overview.md".into(),
                    title: "Overwrite Attempt".into(),
                    kind: "overview".into(),
                    summary: "bad".into(),
                    code_refs: vec![],
                    content: "# Overwritten".into(),
                },
                ExploreDocDraft {
                    filename: "../escape/dynamic-topic.md".into(),
                    title: "Dynamic Topic".into(),
                    kind: "notes".into(),
                    summary: "ok".into(),
                    code_refs: vec![],
                    content: "# Topic Content\n".into(),
                },
            ],
        };

        let written = apply_explore_plan(&home, &reg, &out.repo.id, &plan, "explore").unwrap();
        assert_eq!(written.len(), 1);
        assert!(written[0].ends_with("/dynamic-topic.md"));
        let kept = store.read(&overview_uri).unwrap();
        assert_eq!(kept.meta.title, "Human Verified");
    }

    #[tokio::test]
    async fn embedded_runner_supports_native_tool_calling_and_codegraph() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();

        let repo_dir = tmp.path().join("cpp-demo");
        fs::create_dir_all(repo_dir.join(".git")).unwrap();
        fs::create_dir_all(repo_dir.join("src")).unwrap();
        fs::write(
            repo_dir.join("src/main.cpp"),
            "void runEngine();\nint main() { runEngine(); return 0; }\n",
        )
        .unwrap();
        fs::write(
            repo_dir.join("src/engine.cpp"),
            "void runEngine() { }\n",
        )
        .unwrap();

        let out = Registry::add_folder(&home, &repo_dir, None, false).unwrap();
        let reg = Registry::load(&home).unwrap();
        let idx = IndexHandle::open(&home, false, "app").unwrap();
        contexta_core::index::sync::reconcile_repo(&idx, &reg, &out.repo.id, |_| {}).unwrap();

        // Verify CodeGraph overview & outline directly
        let ov = idx.repo_code_overview(&out.repo.id, 10).unwrap();
        assert!(ov.file_count >= 2);
        let outline = idx.file_symbols(&out.repo.id, "src/engine.cpp").unwrap();
        assert!(outline.iter().any(|s| s.name == "runEngine"));

        // Mock OpenAI server: step 1 calls code_file_outline; step 2 returns summary; step 3 returns ExplorePlan JSON
        let replies = vec![
            json!({
                "choices": [{
                    "message": {
                        "content": null,
                        "tool_calls": [{
                            "id": "call_1",
                            "type": "function",
                            "function": {
                                "name": "code_file_outline",
                                "arguments": "{\"path\":\"src/engine.cpp\"}"
                            }
                        }]
                    }
                }]
            }),
            json!({
                "choices": [{
                    "message": {
                        "content": "已确认入口 main.cpp 调用 engine.cpp 的 runEngine。"
                    }
                }]
            }),
            json!({
                "choices": [{
                    "message": {
                        "content": "{\"overview_summary\":\"C++ demo\",\"docs\":[{\"filename\":\"repo.md\",\"title\":\"cpp-demo\",\"kind\":\"overview\",\"summary\":\"C++ 演示项目\",\"code_refs\":[\"src/main.cpp\"],\"content\":\"# cpp-demo\\n\\n包含 runEngine。\"}]}"
                    }
                }]
            }),
        ];
        let (url, calls) = spawn_mock_llm_server(replies).await;
        let client = LlmClient::new_remote(url, None, Some("mock-gpt".into())).unwrap();
        let profile = profile_folder(&repo_dir).unwrap();
        assert_eq!(profile.primary_kind, FolderKind::Code);

        let ctx = ExploreContext {
            home: &home,
            repo_id: &out.repo.id,
            root: &repo_dir,
            profile: &profile,
            index: Some(idx),
            llm: Some(&client),
            vision_client: None,
            blender_path: String::new(),
            doc_author: "cloud",
            opts: ExploreRunnerOptions::for_cloud(16384),
        };
        let backend = EmbeddedExploreBackend;
        let res = backend.explore(&ctx, &|_, _| {}).await.unwrap();
        assert!(!res.fallback_synthesis);
        assert_eq!(res.steps_taken, 2);
        assert_eq!(res.plan.docs.len(), 1);
        assert_eq!(res.plan.docs[0].filename, "repo.md");
        assert!(*calls.lock().unwrap() >= 3);
    }

    #[tokio::test]
    async fn embedded_runner_prompt_json_terminates_on_malformed_output() {
        let tmp = TempDir::new().unwrap();
        let home = Home::from_root(tmp.path().join("home"));
        home.ensure_layout().unwrap();
        let docs_dir = tmp.path().join("notes");
        fs::create_dir_all(&docs_dir).unwrap();
        fs::write(docs_dir.join("guide.md"), "# Guide\n\nHello world.\n").unwrap();

        let md_info = inspect_document(&docs_dir.join("guide.md"), "guide.md").unwrap();
        assert!(md_info.contains("# Guide"));

        // Mock local 2B returning bogus tool calls repeatedly then invalid synthesis JSON
        let replies = vec![
            json!({"choices":[{"message":{"content":"```tool_call\n{\"name\":\"nonexistent\",\"arguments\":{}}\n```"}}]}),
            json!({"choices":[{"message":{"content":"```tool_call\n{\"name\":\"nonexistent2\",\"arguments\":{}}\n```"}}]}),
            json!({"choices":[{"message":{"content":"not json at all"}}]}),
        ];
        let (url, _) = spawn_mock_llm_server(replies).await;
        let client = LlmClient::new(url).unwrap();
        let profile = profile_folder(&docs_dir).unwrap();

        let mut opts = ExploreRunnerOptions::for_local(8192);
        opts.tool_call_mode = ToolCallMode::PromptJson;

        let ctx = ExploreContext {
            home: &home,
            repo_id: "notes",
            root: &docs_dir,
            profile: &profile,
            index: None,
            llm: Some(&client),
            vision_client: None,
            blender_path: String::new(),
            doc_author: "minicpm",
            opts,
        };
        let res = EmbeddedExploreBackend.explore(&ctx, &|_, _| {}).await.unwrap();
        // Should cleanly exit loop after 2 invalid calls and fall back to deterministic docs
        assert_eq!(res.steps_taken, 2);
        assert!(res.fallback_synthesis);
        assert!(!res.plan.docs.is_empty());
        assert_eq!(res.plan.docs[0].filename, "overview.md");
    }
}
