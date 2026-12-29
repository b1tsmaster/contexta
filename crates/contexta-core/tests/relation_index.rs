use std::collections::HashMap;
use std::fs;
use std::sync::{Arc, Barrier};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use contexta_core::doc::Doc;
use contexta_core::inbox::{propose_foundation, resolve as resolve_todo};
use contexta_core::index::code::lang::Lang;
use contexta_core::index::code::parse::parse_source;
use contexta_core::index::code::{index_repo, on_code_changed};
use contexta_core::index::db::{open_with_options, IndexDb, SCHEMA_VERSION};
use contexta_core::index::docs::{extract_doc, on_doc_changed, reindex_all_docs};
use contexta_core::index::lease::{try_acquire_lease, try_acquire_lease_for_pid};
use contexta_core::index::query::{Direction, NeighborQuery, SearchScope, Target};
use contexta_core::index::tokenize::{reload_dict, Tokenizer};
use contexta_core::index::IndexHandle;
use contexta_core::mcp_tools::{call_tool, ToolCtx};
use contexta_core::registry::Registry;
use contexta_core::search::search_docs as legacy_search_docs;
use contexta_core::store::{Store, WriteInput};
use contexta_core::{Home, Uri};
use serde_json::json;
use tempfile::TempDir;

fn setup_home_and_repo(name: &str) -> (TempDir, Home, std::path::PathBuf) {
    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    home.ensure_layout().unwrap();
    let repo_dir = tmp.path().join(name);
    fs::create_dir_all(repo_dir.join(".git")).unwrap();
    Registry::add_repo(&home, &repo_dir, None).unwrap();
    (tmp, home, repo_dir)
}

#[test]
fn t1_open_migrate_and_corrupt_recovery() {
    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    home.ensure_layout().unwrap();

    // Create fresh DB
    let out = open_with_options(&home, true).unwrap();
    assert!(out.needs_full_build);
    assert!(!out.readonly);
    assert_eq!(
        out.db.get_meta("schema_version").unwrap().as_deref(),
        Some(SCHEMA_VERSION.to_string().as_str())
    );
    drop(out);

    // Lower schema version -> rebuild
    {
        let db = IndexDb::open(&home).unwrap();
        db.set_meta("schema_version", "0").unwrap();
    }
    let out2 = open_with_options(&home, true).unwrap();
    assert!(out2.needs_full_build);
    assert!(!out2.readonly);
    assert_eq!(
        out2.db.get_meta("schema_version").unwrap().as_deref(),
        Some(SCHEMA_VERSION.to_string().as_str())
    );
    drop(out2);

    // Higher schema version -> readonly degrade
    {
        let db = IndexDb::open(&home).unwrap();
        db.set_meta("schema_version", "999").unwrap();
    }
    let out3 = open_with_options(&home, true).unwrap();
    assert!(out3.readonly);
    assert!(!out3.needs_full_build);
    drop(out3);

    // Corrupt file -> rename & rebuild
    let db_path = home.index_db_path();
    fs::write(&db_path, b"not a valid sqlite database file at all").unwrap();
    let out4 = open_with_options(&home, true).unwrap();
    assert!(out4.needs_full_build);
    assert!(!out4.readonly);
    let has_backup = fs::read_dir(&home.root)
        .unwrap()
        .flatten()
        .any(|e| e.file_name().to_string_lossy().starts_with("index.db.corrupt-"));
    assert!(has_backup, "expected corrupt backup file");
}

#[test]
fn t2_concurrent_writers_and_lock_wait() {
    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    home.ensure_layout().unwrap();
    let _ = IndexDb::open(&home).unwrap();

    // Two independent connections concurrently writing 1000 rows total
    let barrier = Arc::new(Barrier::new(2));
    let mut handles = Vec::new();
    for worker in 0..2 {
        let h = home.clone();
        let b = barrier.clone();
        handles.push(thread::spawn(move || {
            let db = IndexDb::open(&h).unwrap();
            b.wait();
            for i in 0..500 {
                let key = format!("doc://w{worker}/{i}");
                db.execute_immediate(|conn| {
                    conn.execute(
                        "INSERT INTO node(key, kind, name) VALUES(?1, 'doc', ?2)",
                        rusqlite::params![key, format!("n{i}")],
                    )?;
                    Ok(())
                })
                .unwrap();
            }
        }));
    }
    for jh in handles {
        jh.join().unwrap();
    }

    let db = IndexDb::open(&home).unwrap();
    let count: i64 = {
        let idx = IndexHandle::open(&home, false, "app").unwrap();
        idx.with_reader(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM node", [], |r| r.get(0))?)
        })
        .unwrap()
    };
    assert_eq!(count, 1000);

    // One connection holds write lock for 1s, the other waits and succeeds
    let db_holder = IndexDb::open(&home).unwrap();
    let b2 = Arc::new(Barrier::new(2));
    let b2_c = b2.clone();
    let h_c = home.clone();
    let waiter = thread::spawn(move || {
        let db2 = IndexDb::open(&h_c).unwrap();
        b2_c.wait();
        db2.execute_immediate(|conn| {
            conn.execute(
                "INSERT INTO node(key, kind, name) VALUES('doc://after-lock', 'doc', 'after')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    });
    db_holder
        .execute_immediate(|conn| {
            conn.execute(
                "INSERT INTO node(key, kind, name) VALUES('doc://during-lock', 'doc', 'during')",
                [],
            )?;
            b2.wait();
            thread::sleep(Duration::from_millis(800));
            Ok(())
        })
        .unwrap();
    waiter.join().unwrap();
    let has_after: i64 = db
        .execute_immediate(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM node WHERE key = 'doc://after-lock'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(has_after, 1);
}

#[test]
fn t3_lease_acquisition_stale_and_dead_pid() {
    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    home.ensure_layout().unwrap();
    let db = IndexDb::open(&home).unwrap();

    // Acquire lease for current PID
    let g = try_acquire_lease(&db, "full:demo", "app").unwrap();
    assert!(g.is_some());

    // Another alive PID cannot acquire while fresh
    let rival_pid = if std::process::id() == 1 { 2 } else { 1 };
    // Simulate another alive owner by writing our own PID, then checking from fake rival PID
    assert!(!try_acquire_lease_for_pid(&db, "full:demo", "mcp", rival_pid).unwrap());
    drop(g);

    // Dead PID can be preempted immediately
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    db.execute_immediate(|conn| {
        conn.execute(
            "INSERT INTO lease(name, owner_pid, owner_kind, heartbeat) VALUES('full:stale', 99999999, 'mcp', ?1)",
            rusqlite::params![now],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(try_acquire_lease(&db, "full:stale", "app").unwrap().is_some());

    // Stale heartbeat (>30s) can be preempted even if PID matches current (alive) process
    db.execute_immediate(|conn| {
        conn.execute(
            "INSERT INTO lease(name, owner_pid, owner_kind, heartbeat) VALUES('full:old', ?1, 'mcp', ?2)",
            rusqlite::params![rival_pid as i64, now - 60],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(try_acquire_lease(&db, "full:old", "app").unwrap().is_some());
}

#[test]
fn t4_tokenizer_cjk_dict_identifiers_fullwidth() {
    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    fs::create_dir_all(&home.root).unwrap();

    let tok = Tokenizer::new();
    let q = tok.query_tokens("索引");
    assert!(q.iter().any(|t| t.text == "索引"));

    let id_text = tok.index_text("resolveCtxUri snake_case_fn ＡＢＣ");
    for expect in ["resolvectxuri", "resolve", "ctx", "uri", "snake", "case", "fn", "abc"] {
        assert!(id_text.contains(expect), "missing {expect} in {id_text}");
    }

    reload_dict(&home, &["知识墙".to_string()]);
    let wall_tok = tok.index_text("渲染知识墙界面");
    assert!(wall_tok.contains("知识墙"), "expected 知识墙 in {wall_tok}");
}

#[test]
fn t5_fts5_search_ranking_or_fallback_prefix_deprecated_and_special_chars() {
    let (_tmp, home, _repo) = setup_home_and_repo("demo");
    let reg = Registry::load(&home).unwrap();
    let store = Store::new(&home, &reg);

    store
        .write(
            &Uri::parse("ctxa://repo/demo/knowledge/body.md").unwrap(),
            WriteInput {
                title: "普通文档".into(),
                content: "正文中包含关系索引与查询引擎。".into(),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .write(
            &Uri::parse("ctxa://repo/demo/knowledge/title.md").unwrap(),
            WriteInput {
                title: "关系索引架构设计".into(),
                content: "简要说明。".into(),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();
    store
        .write(
            &Uri::parse("ctxa://repo/demo/knowledge/old.md").unwrap(),
            WriteInput {
                title: "关系索引旧版".into(),
                content: "关系索引历史说明。".into(),
                status: Some("deprecated".into()),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();

    let idx = IndexHandle::open(&home, true, "app").unwrap();
    reindex_all_docs(&idx, &home, &reg).unwrap();

    // Title ranks above body; deprecated is filtered (OR fallback may include seeded docs matching a sub-token)
    let hits = idx.search_docs("关系索引", &SearchScope::all(), 10).unwrap();
    assert!(hits.len() >= 2);
    assert_eq!(hits[0].uri, "ctxa://repo/demo/knowledge/title.md");
    assert!(hits
        .iter()
        .any(|h| h.uri == "ctxa://repo/demo/knowledge/body.md"));
    assert!(!hits
        .iter()
        .any(|h| h.uri == "ctxa://repo/demo/knowledge/old.md"));

    // AND no match -> OR fallback
    let or_hits = idx
        .search_docs("架构设计 不存在的词xyz", &SearchScope::all(), 10)
        .unwrap();
    assert!(!or_hits.is_empty());

    // Prefix matching for ASCII
    let prefix_doc = Uri::parse("ctxa://repo/demo/knowledge/prefix.md").unwrap();
    store
        .write(
            &prefix_doc,
            WriteInput {
                title: "Tokenizer".into(),
                content: "resolveCtxUri implementation".into(),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();
    on_doc_changed(&idx, &home, &reg, &[prefix_doc]).unwrap();
    let pref_hits = idx.search_docs("resolv", &SearchScope::all(), 10).unwrap();
    assert!(pref_hits.iter().any(|h| h.title == "Tokenizer"));

    // Special FTS operators must not error
    for weird in ["\"unclosed", "AND OR NEAR * :", "foo:bar\"baz*"] {
        assert!(idx.search_docs(weird, &SearchScope::all(), 5).is_ok());
    }
}

#[test]
fn t6_and_t7_doc_extraction_incremental_forward_link_and_foundation_move() {
    let (_tmp, home, _repo) = setup_home_and_repo("app");
    let reg = Registry::load(&home).unwrap();
    let store = Store::new(&home, &reg);

    let raw = r#"---
title: 目录结构
kind: structure
terms:
  - 知识墙
related:
  - ctxa://repo/app/knowledge/b.md
code_refs:
  - src/main.rs
  - src/index/
  - src/store.rs#Store::write
  - other-repo:lib/foo.ts
---

参考 `ctxa://repo/app/knowledge/b.md` 与 `src/utils.rs:12` 和 `IndexHandle` 及 `on_doc_changed`。

```text
├── src/
│   └── main.rs
```
"#;
    let doc = Doc::parse(raw, "structure", "project");
    let ext = extract_doc(&doc, &Tokenizer::new());
    assert!(ext.mentions.iter().any(|m| m.rel == "related"));
    assert!(ext.mentions.iter().any(|m| m.rel == "links_to"));
    assert!(ext.mentions.iter().any(|m| m.rel == "code_ref" && m.target == "src/main.rs"));
    assert!(ext.mentions.iter().any(|m| m.rel == "code_ref" && m.target == "src/index/"));
    assert!(ext
        .mentions
        .iter()
        .any(|m| m.rel == "code_ref" && m.target == "src/store.rs#Store::write"));
    assert!(ext
        .mentions
        .iter()
        .any(|m| m.rel == "code_ref" && m.repo_hint.as_deref() == Some("other-repo")));
    assert!(ext.mentions.iter().any(|m| m.rel == "mentions" && m.target == "src/utils.rs"));
    assert!(ext.mentions.iter().any(|m| m.rel == "mentions" && m.target == "IndexHandle"));
    assert!(ext.mentions.iter().any(|m| m.rel == "mentions" && m.target == "on_doc_changed"));
    assert!(ext.mentions.iter().any(|m| m.rel == "describes" && m.target == "src/"));
    assert!(ext.terms.iter().any(|t| t.label == "知识墙"));

    // Forward link A -> B (B created later)
    let a_uri = Uri::parse("ctxa://repo/app/knowledge/a.md").unwrap();
    let b_uri = Uri::parse("ctxa://repo/app/knowledge/b.md").unwrap();
    store
        .write(
            &a_uri,
            WriteInput {
                title: "Doc A".into(),
                content: "链接到 ctxa://repo/app/knowledge/b.md".into(),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();

    let idx = IndexHandle::open(&home, true, "app").unwrap();
    on_doc_changed(&idx, &home, &reg, &[a_uri.clone()]).unwrap();
    let before = idx
        .neighbors(&NeighborQuery {
            target: Target::Doc(a_uri.clone()),
            direction: Direction::Out,
            depth: 1,
            ..Default::default()
        })
        .unwrap();
    assert!(before.is_empty());

    store
        .write(
            &b_uri,
            WriteInput {
                title: "Doc B".into(),
                content: "通用经验内容".into(),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();
    on_doc_changed(&idx, &home, &reg, &[b_uri.clone()]).unwrap();
    let after = idx
        .neighbors(&NeighborQuery {
            target: Target::Doc(a_uri.clone()),
            direction: Direction::Out,
            depth: 1,
            ..Default::default()
        })
        .unwrap();
    assert!(after.iter().any(|n| n.uri.as_deref() == Some("ctxa://repo/app/knowledge/b.md")));

    // Foundation accept moves B -> foundation and rewrites A's edge
    let todo = propose_foundation(
        &home,
        &b_uri.to_string(),
        "通用",
        None,
        Some("knowledge/moved-b.md"),
        "test",
    )
    .unwrap();
    let outcome = resolve_todo(&home, &todo.id, "accept", &HashMap::new()).unwrap();
    let changed: Vec<Uri> = outcome
        .changed_uris
        .iter()
        .filter_map(|s| Uri::parse(s).ok())
        .collect();
    on_doc_changed(&idx, &home, &reg, &changed).unwrap();
    let after_move = idx
        .neighbors(&NeighborQuery {
            target: Target::Doc(a_uri),
            direction: Direction::Out,
            depth: 1,
            ..Default::default()
        })
        .unwrap();
    assert!(after_move
        .iter()
        .any(|n| n.uri.as_deref() == Some("ctxa://foundation/knowledge/moved-b.md")));
    assert!(!after_move
        .iter()
        .any(|n| n.uri.as_deref() == Some("ctxa://repo/app/knowledge/b.md")));
}

#[test]
fn t8_code_parsing_all_languages() {
    let cases: &[(Lang, &str, &str, &str)] = &[
        (
            Lang::Rust,
            "src/store.rs",
            "/// Doc\npub struct Store {}\nimpl Store {\n  pub fn write(&self) { self.helper(); }\n  fn helper(&self) {}\n}\n",
            "write",
        ),
        (
            Lang::Ts,
            "src/api.ts",
            "import { foo } from './util';\nexport class Client {\n  getData(): string { return foo(); }\n}\n",
            "Client",
        ),
        (
            Lang::Tsx,
            "src/App.tsx",
            "import React from 'react';\nexport function App() { return <div />; }\n",
            "App",
        ),
        (
            Lang::Js,
            "src/index.js",
            "import { run } from './run';\nexport function startApp() { run(); }\n",
            "startApp",
        ),
        (
            Lang::Python,
            "pkg/service.py",
            "import os\nclass Service:\n    \"\"\"doc\"\"\"\n    def handle_request(self):\n        return os.getcwd()\n",
            "handle_request",
        ),
        (
            Lang::Go,
            "pkg/srv.go",
            "package pkg\nimport \"fmt\"\ntype Server struct{}\nfunc (s *Server) Start() { fmt.Println(\"hi\") }\n",
            "Start",
        ),
        (
            Lang::Java,
            "src/main/java/com/acme/App.java",
            "package com.acme;\nimport java.util.List;\npublic class App {\n  public void runApp() {}\n}\n",
            "runApp",
        ),
        (
            Lang::C,
            "src/util.c",
            "#include \"util.h\"\nint compute_sum(int a, int b) { return a + b; }\n",
            "compute_sum",
        ),
        (
            Lang::Cpp,
            "src/engine.hpp",
            "#include <string>\nnamespace core {\nclass Engine {\npublic:\n  void boot();\n};\n}\n",
            "Engine",
        ),
    ];

    for (lang, rel, code, expected_sym) in cases {
        let parsed = parse_source(*lang, rel, code);
        assert!(
            parsed.symbols.iter().any(|s| s.name == *expected_sym),
            "lang {:?} failed to extract symbol `{}` (got {:?})",
            lang,
            expected_sym,
            parsed.symbols.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
    }
}

#[test]
fn t9_and_t10_relation_resolution_move_and_graph_cycles() {
    let (_tmp, home, repo_dir) = setup_home_and_repo("myrepo");
    fs::create_dir_all(repo_dir.join("src")).unwrap();
    fs::write(
        repo_dir.join("src/a.rs"),
        "pub fn special_worker() {}\npub fn caller_fn() { special_worker(); }\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/b.rs"),
        "use crate::a::special_worker;\npub fn remote_caller() { special_worker(); }\n",
    )
    .unwrap();

    let reg = Registry::load(&home).unwrap();
    let store = Store::new(&home, &reg);
    let doc_uri = Uri::parse("ctxa://repo/myrepo/knowledge/worker.md").unwrap();
    store
        .write(
            &doc_uri,
            WriteInput {
                title: "Worker".into(),
                content: "关键函数 `special_worker` 负责处理核心逻辑。".into(),
                code_refs: Some(vec!["src/a.rs#special_worker".into()]),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();

    let idx = IndexHandle::open(&home, true, "app").unwrap();
    reindex_all_docs(&idx, &home, &reg).unwrap();
    index_repo(&idx, &reg, "myrepo", &repo_dir, None, &mut |_| {}).unwrap();

    // Symbol node id stability check
    let id_before: i64 = idx
        .with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM node WHERE key = 'code://myrepo/src/a.rs#special_worker'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    // Touch a.rs with harmless comment edit
    fs::write(
        repo_dir.join("src/a.rs"),
        "// updated comment\npub fn special_worker() {}\npub fn caller_fn() { special_worker(); }\n",
    )
    .unwrap();
    on_code_changed(&idx, &reg, "myrepo", &repo_dir, &["src/a.rs".to_string()]).unwrap();
    let id_after: i64 = idx
        .with_reader(|conn| {
            Ok(conn.query_row(
                "SELECT id FROM node WHERE key = 'code://myrepo/src/a.rs#special_worker'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(id_before, id_after, "symbol node id must remain stable");

    // File start node expands contained symbols -> finds worker.md
    let docs = idx
        .docs_for_code(
            &Target::Code {
                repo_id: "myrepo".into(),
                path: "src/a.rs".into(),
                symbol: None,
            },
            20,
        )
        .unwrap();
    assert!(docs.iter().any(|d| d.uri.as_deref() == Some("ctxa://repo/myrepo/knowledge/worker.md")));

    // Callers of special_worker include caller_fn and remote_caller
    let callers = idx
        .callers(
            &Target::Code {
                repo_id: "myrepo".into(),
                path: "src/a.rs".into(),
                symbol: Some("special_worker".into()),
            },
            2,
            20,
        )
        .unwrap();
    assert!(callers.iter().any(|c| c.name == "caller_fn"));
    assert!(callers.iter().any(|c| c.name == "remote_caller"));

    // Move special_worker from a.rs to b.rs -> callers & heuristic mention re-resolve
    fs::write(
        repo_dir.join("src/a.rs"),
        "pub fn caller_fn() { special_worker(); }\n",
    )
    .unwrap();
    fs::write(
        repo_dir.join("src/b.rs"),
        "pub fn special_worker() {}\npub fn remote_caller() { special_worker(); }\n",
    )
    .unwrap();
    on_code_changed(
        &idx,
        &reg,
        "myrepo",
        &repo_dir,
        &["src/a.rs".to_string(), "src/b.rs".to_string()],
    )
    .unwrap();
    let docs_b = idx
        .docs_for_code(
            &Target::Code {
                repo_id: "myrepo".into(),
                path: "src/b.rs".into(),
                symbol: Some("special_worker".into()),
            },
            10,
        )
        .unwrap();
    assert!(docs_b
        .iter()
        .any(|d| d.uri.as_deref() == Some("ctxa://repo/myrepo/knowledge/worker.md")));
}

#[test]
fn t11_fallback_when_index_unavailable() {
    let (_tmp, home, _repo) = setup_home_and_repo("fb");
    let reg = Registry::load(&home).unwrap();
    let store = Store::new(&home, &reg);
    store
        .write(
            &Uri::parse("ctxa://repo/fb/knowledge/note.md").unwrap(),
            WriteInput {
                title: "降级测试".into(),
                content: "确认索引不可用时仍可检索。".into(),
                author: "test".into(),
                ..Default::default()
            },
        )
        .unwrap();

    let ctx = ToolCtx::without_index(home.clone());
    let (text, is_err) = call_tool(
        &ctx,
        "search",
        &json!({ "query": "降级测试", "scopes": ["all"] }),
    );
    assert!(!is_err);
    assert!(text.contains("索引不可用，已使用慢速检索"));
    let legacy = legacy_search_docs(&home, &reg, "降级测试", &["all".into()], None, 10).unwrap();
    assert!(!legacy.is_empty());
    assert!(text.contains(&legacy[0].uri));

    let (err_txt, is_err2) = call_tool(&ctx, "get_related", &json!({ "target": "ctxa://repo/fb/knowledge/note.md" }));
    assert!(is_err2);
    assert!(err_txt.contains("索引不可用"));
}

#[test]
fn t10_graph_cycles_and_min_confidence() {
    let (_tmp, home, repo_dir) = setup_home_and_repo("cyc");
    fs::create_dir_all(repo_dir.join("src")).unwrap();
    // Mutual recursion cycle: ping <-> pong -> leaf
    fs::write(
        repo_dir.join("src/cycle.rs"),
        "pub fn ping() { pong(); }\npub fn pong() { ping(); leaf(); }\npub fn leaf() {}\n",
    )
    .unwrap();
    let reg = Registry::load(&home).unwrap();
    let idx = IndexHandle::open(&home, true, "app").unwrap();
    index_repo(&idx, &reg, "cyc", &repo_dir, None, &mut |_| {}).unwrap();

    let n = idx
        .neighbors(&NeighborQuery {
            target: Target::Code {
                repo_id: "cyc".into(),
                path: "src/cycle.rs".into(),
                symbol: Some("ping".into()),
            },
            direction: Direction::Out,
            depth: 3,
            min_confidence: 0.4,
            limit: 50,
            ..Default::default()
        })
        .unwrap();
    assert!(n.iter().any(|x| x.name == "pong"));
    assert!(n.iter().any(|x| x.name == "leaf"));
    // High min_confidence filters out weaker edges cleanly
    let strict = idx
        .neighbors(&NeighborQuery {
            target: Target::Code {
                repo_id: "cyc".into(),
                path: "src/cycle.rs".into(),
                symbol: Some("ping".into()),
            },
            direction: Direction::Out,
            depth: 2,
            min_confidence: 0.99,
            limit: 50,
            ..Default::default()
        })
        .unwrap();
    assert!(strict.is_empty());
}

#[test]
fn t12_smoke_index_this_repo_and_mcp_tools() {
    let repo_root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();

    let tmp = TempDir::new().unwrap();
    let home = Home::from_root(tmp.path().join("home"));
    home.ensure_layout().unwrap();
    Registry::add_repo(&home, &repo_root, None).unwrap();
    let reg = Registry::load(&home).unwrap();
    let repo_id = reg.repos[0].id.clone();

    let idx = IndexHandle::open(&home, true, "app").unwrap();
    let started = std::time::Instant::now();
    index_repo(&idx, &reg, &repo_id, &repo_root, None, &mut |_| {}).unwrap();
    let elapsed = started.elapsed();
    assert!(elapsed < Duration::from_secs(10), "indexing contexta took {:?}", elapsed);

    let ctx = ToolCtx::new(home.clone(), Some(idx.clone()));
    let (related_txt, is_err) = call_tool(
        &ctx,
        "get_related",
        &json!({
            "target": "crates/contexta-core/src/store.rs",
            "cwd": repo_root.to_string_lossy(),
            "depth": 1
        }),
    );
    assert!(!is_err, "get_related failed: {related_txt}");
    assert!(
        related_txt.contains("mcp_tools.rs"),
        "expected mcp_tools.rs in get_related(store.rs), got:\n{related_txt}"
    );

    let (sym_txt, is_err2) = call_tool(
        &ctx,
        "find_symbol",
        &json!({ "query": "IndexHandle", "repo": repo_id }),
    );
    assert!(!is_err2, "find_symbol failed: {sym_txt}");
    assert!(sym_txt.contains("IndexHandle"));

    let (ctx_txt, is_err3) = call_tool(
        &ctx,
        "get_context",
        &json!({
            "cwd": repo_root.to_string_lossy(),
            "task": "IndexHandle relation index"
        }),
    );
    assert!(!is_err3, "get_context failed: {ctx_txt}");
    assert!(ctx_txt.contains("## 4.5 与本次任务可能相关的内容"));
}
