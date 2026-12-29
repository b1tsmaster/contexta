use std::collections::HashMap;
use std::fs;
use std::path::Path;

use contexta_core::config::Config;
use contexta_core::doc::now_rfc3339;
use contexta_core::fsutil::write_text_atomic;
use contexta_core::inbox::{create_todo, TodoScope};
use contexta_core::llm::{ChatMessage, ChatOptions, LlmClient};
use contexta_core::paths::Home;
use contexta_core::registry::Registry;
use contexta_core::scan::{scan_repo, RepoFacts};
use contexta_core::store::{Store, WriteInput};
use contexta_core::uri::Uri;
use serde_json::json;

const SYS_PROMPT: &str = include_str!("prompts/system.txt");
const REPO_PROMPT: &str = include_str!("prompts/repo.txt");
const STRUCTURE_PROMPT: &str = include_str!("prompts/structure.txt");
const TECH_PROMPT: &str = include_str!("prompts/tech_stack.txt");
const FEATURES_PROMPT: &str = include_str!("prompts/features.txt");

pub async fn run_repo_init<F>(
    home: &Home,
    repo_id: &str,
    client: Option<&LlmClient>,
    progress: F,
) -> Result<(), String>
where
    F: Fn(&str, &str),
{
    let reg = Registry::load(home).map_err(|e| e.to_string())?;
    let repo = reg
        .repo(repo_id)
        .ok_or_else(|| format!("仓库不存在: {repo_id}"))?
        .clone();

    let repo_path = Path::new(&repo.path);
    if !repo_path.exists() {
        return Err(format!("仓库路径不存在: {}", repo.path));
    }

    // 1. Deterministic scan
    progress("scanning", "扫描目录结构与依赖清单...");
    let facts = scan_repo(repo_path).map_err(|e| e.to_string())?;
    let facts_json = serde_json::to_string_pretty(&facts).map_err(|e| e.to_string())?;
    write_text_atomic(&home.repo_facts_cache(repo_id), &format!("{facts_json}\n"))
        .map_err(|e| e.to_string())?;

    let cfg = Config::load(home).ok();
    let ctx_size = cfg.as_ref().map(|c| c.llm.ctx_size).unwrap_or(8192);
    let is_cloud = cfg.as_ref().map(|c| c.llm.is_cloud()).unwrap_or(false);
    let doc_author = if is_cloud { "cloud" } else { "minicpm" };
    let llm_used = client.is_some();
    let store = Store::new(home, &reg);

    let langs_str = facts
        .languages
        .iter()
        .map(|(l, n)| format!("{l} ({n})"))
        .collect::<Vec<_>>()
        .join(", ");
    let manifests_str = facts
        .manifests
        .iter()
        .map(|m| match &m.name {
            Some(n) => format!("{} ({}, {})", m.file, m.kind, n),
            None => format!("{} ({})", m.file, m.kind),
        })
        .collect::<Vec<_>>()
        .join("\n");
    let tree_full = facts.tree.join("\n");
    let tree_60 = facts
        .tree
        .iter()
        .take(60)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    let readme_2000: String = facts
        .readme_excerpt
        .as_deref()
        .unwrap_or("（无 README）")
        .chars()
        .take(2000)
        .collect();

    let mut written_uris = Vec::new();

    // Helper: only overwrite docs that are still draft + (user or minicpm or cloud)
    let can_overwrite = |uri: &Uri| -> bool {
        match store.read(uri) {
            Ok(doc) => {
                doc.meta.status == "draft"
                    && matches!(
                        doc.meta.author.as_deref(),
                        Some("user") | Some("minicpm") | Some("cloud") | None
                    )
            }
            Err(_) => true,
        }
    };

    // 2a. structure.md
    let structure_uri = Uri::parse(&format!("ctxa://repo/{repo_id}/structure.md")).map_err(|e| e.to_string())?;
    if can_overwrite(&structure_uri) {
        progress("generating", "生成 structure.md...");
        let desc = if let Some(c) = client {
            let user = STRUCTURE_PROMPT
                .replace("{name}", &facts.name)
                .replace("{tree}", &tree_60);
            ask(c, &user, ctx_size)
                .await
                .unwrap_or_else(|| "待补充（本地模型调用失败）".to_string())
        } else {
            "待补充（本地模型不可用）".to_string()
        };
        let body = format!(
            "# 目录结构\n\n## 目录树\n\n```text\n{tree_full}\n```\n\n## 关键目录说明\n\n{desc}\n"
        );
        store
            .write(
                &structure_uri,
                WriteInput {
                    title: "目录结构".to_string(),
                    content: body,
                    kind: Some("structure".to_string()),
                    summary: Some(format!("{} 目录结构说明", facts.name)),
                    status: Some("draft".to_string()),
                    author: doc_author.to_string(),
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
        written_uris.push(structure_uri.to_string());
    }

    // 2b. tech-stack.md
    let tech_uri = Uri::parse(&format!("ctxa://repo/{repo_id}/tech-stack.md")).map_err(|e| e.to_string())?;
    if can_overwrite(&tech_uri) {
        progress("generating", "生成 tech-stack.md...");
        let tech_names = collect_tech_names(&facts);
        let mut usage_map: HashMap<String, String> = HashMap::new();
        if let Some(c) = client {
            if !tech_names.is_empty() {
                let tech_list = tech_names
                    .iter()
                    .map(|t| format!("- {t}"))
                    .collect::<Vec<_>>()
                    .join("\n");
                let manifests_deps = facts
                    .manifests
                    .iter()
                    .map(|m| format!("{}: {}", m.file, m.deps.join(", ")))
                    .collect::<Vec<_>>()
                    .join("\n");
                let user = TECH_PROMPT
                    .replace("{name}", &facts.name)
                    .replace("{languages}", &langs_str)
                    .replace("{manifests}", &manifests_deps)
                    .replace("{tech_list}", &tech_list);
                if let Some(reply) = ask(c, &user, ctx_size).await {
                    for line in reply.lines() {
                        let cleaned = line.trim().trim_start_matches(['-', '*', ' ']);
                        if let Some((k, v)) = cleaned.split_once(':').or_else(|| cleaned.split_once('：')) {
                            usage_map.insert(k.trim().to_lowercase(), v.trim().to_string());
                        }
                    }
                }
            }
        }
        let mut table = String::from("| 技术 | 版本 | 用途 | 选择原因 |\n|---|---|---|---|\n");
        for t in &tech_names {
            let purpose = usage_map
                .get(&t.to_lowercase())
                .map(|s| s.as_str())
                .unwrap_or(if llm_used { "待补充" } else { "待补充（本地模型不可用）" });
            table.push_str(&format!("| {t} | - | {purpose} | 待补充 |\n"));
        }
        let body = format!("# 技术栈\n\n{table}");
        store
            .write(
                &tech_uri,
                WriteInput {
                    title: "技术栈".to_string(),
                    content: body,
                    kind: Some("tech-stack".to_string()),
                    summary: Some(format!("{} 技术栈", facts.name)),
                    status: Some("draft".to_string()),
                    author: doc_author.to_string(),
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
        written_uris.push(tech_uri.to_string());
    }

    // 2c. repo.md
    let repo_uri = Uri::parse(&format!("ctxa://repo/{repo_id}/repo.md")).map_err(|e| e.to_string())?;
    if can_overwrite(&repo_uri) {
        progress("generating", "生成 repo.md...");
        let positioning = if let Some(c) = client {
            let user = REPO_PROMPT
                .replace("{name}", &facts.name)
                .replace("{remote}", facts.remote.as_deref().unwrap_or("无"))
                .replace("{languages}", &langs_str)
                .replace("{manifests}", &manifests_str)
                .replace("{tree}", &tree_60)
                .replace("{readme}", &readme_2000);
            ask(c, &user, ctx_size)
                .await
                .unwrap_or_else(|| "待补充（本地模型调用失败）".to_string())
        } else {
            "待补充（本地模型不可用）".to_string()
        };
        let remote_line = facts
            .remote
            .as_deref()
            .map(|r| format!("- 远程地址：`{r}`\n"))
            .unwrap_or_default();
        let branch_line = facts
            .branch
            .as_deref()
            .map(|b| format!("- 当前分支：`{b}`\n"))
            .unwrap_or_default();
        let body = format!(
            "# {}\n\n## 定位\n\n{positioning}\n\n## 基本信息\n\n{remote_line}{branch_line}- 主要语言：{langs_str}\n\n## 与其他仓库的关系\n\n待补充\n\n## 入口与运行方式\n\n待补充\n",
            facts.name
        );
        store
            .write(
                &repo_uri,
                WriteInput {
                    title: facts.name.clone(),
                    content: body,
                    kind: Some("overview".to_string()),
                    summary: Some(positioning.chars().take(80).collect()),
                    status: Some("draft".to_string()),
                    author: doc_author.to_string(),
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
        written_uris.push(repo_uri.to_string());
    }

    // 2d. features.md
    let feat_uri = Uri::parse(&format!("ctxa://repo/{repo_id}/features.md")).map_err(|e| e.to_string())?;
    if can_overwrite(&feat_uri) {
        progress("generating", "生成 features.md...");
        let done_list = if let Some(c) = client {
            let user = FEATURES_PROMPT
                .replace("{name}", &facts.name)
                .replace("{readme}", &readme_2000);
            ask(c, &user, ctx_size)
                .await
                .unwrap_or_else(|| "- 待 AI 补充".to_string())
        } else {
            "- 待补充（本地模型不可用）".to_string()
        };
        let body = format!("# 功能\n\n## 已实现\n\n{done_list}\n\n## 进行中\n\n## 计划中\n");
        store
            .write(
                &feat_uri,
                WriteInput {
                    title: "功能".to_string(),
                    content: body,
                    kind: Some("features".to_string()),
                    summary: Some(format!("{} 功能清单", facts.name)),
                    status: Some("draft".to_string()),
                    author: doc_author.to_string(),
                    ..Default::default()
                },
            )
            .map_err(|e| e.to_string())?;
        written_uris.push(feat_uri.to_string());
    }

    // Remove needs_init marker
    let marker = home.repo_needs_init_marker(repo_id);
    if marker.exists() {
        let _ = fs::remove_file(marker);
    }

    // Create review todo
    let note = if llm_used {
        if is_cloud {
            "云端大模型已根据仓库扫描结果生成以下草稿文档，请抽查确认："
        } else {
            "本地小模型已根据仓库扫描结果生成以下草稿文档，请抽查确认："
        }
    } else {
        "模型当前未启动/不可用，已先生成确定性部分（目录树与技术栈表格），待模型就绪后可点击「重新生成」："
    };
    let list_md = written_uris
        .iter()
        .map(|u| format!("- [{u}]({u})"))
        .collect::<Vec<_>>()
        .join("\n");
    let body = format!("{note}\n\n{list_md}\n\n（生成时间：{}）", now_rfc3339());

    create_todo(
        home,
        "repo_init_review",
        TodoScope {
            kind: "repo".to_string(),
            id: Some(repo_id.to_string()),
            slug: None,
        },
        &format!("请确认仓库「{}」的初始化文档", repo.name),
        &body,
        json!({
            "repo_id": repo_id,
            "docs": written_uris,
            "llm_used": llm_used,
        }),
        doc_author,
    )
    .map_err(|e| e.to_string())?;

    Ok(())
}

fn collect_tech_names(facts: &RepoFacts) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |s: &str| {
        let trimmed = s.trim();
        if !trimmed.is_empty()
            && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(trimmed))
            && out.len() < 20
        {
            out.push(trimmed.to_string());
        }
    };
    for (lang, _) in &facts.languages {
        push_unique(lang);
    }
    for m in &facts.manifests {
        for dep in m.deps.iter().take(10) {
            push_unique(dep);
        }
    }
    out
}

async fn ask(client: &LlmClient, user: &str, ctx_size: u32) -> Option<String> {
    let msgs = vec![
        ChatMessage {
            role: "system".to_string(),
            content: SYS_PROMPT.to_string(),
        },
        ChatMessage {
            role: "user".to_string(),
            content: user.to_string(),
        },
    ];
    match client
        .chat(
            &msgs,
            &ChatOptions {
                temperature: 0.2,
                max_tokens: 768,
                ctx_size,
                timeout_secs: 120,
                ..Default::default()
            },
        )
        .await
    {
        Ok(s) if !s.trim().is_empty() => Some(s),
        Ok(_) => None,
        Err(e) => {
            tracing::warn!("RepoInit LLM call failed: {e}");
            None
        }
    }
}
