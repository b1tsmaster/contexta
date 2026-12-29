use std::fs;
use std::path::{Path, PathBuf};

use contexta_core::doc::{auto_summary, now_rfc3339, Doc, DocMeta};
use contexta_core::fsutil::write_text_atomic;
use contexta_core::registry::Registry;
use contexta_core::search::{search_docs, SearchHit};
use contexta_core::store::{Scope, Store};
use contexta_core::uri::Uri;
use contexta_core::wall::invalidate_all_wall_caches;
use serde::Serialize;
use serde_json::json;
use tauri::{AppHandle, Emitter, State};

use super::registry::reveal_path;
use super::CmdError;
use crate::state::AppState;

#[derive(Serialize)]
pub struct ReadDocResponse {
    pub meta: DocMeta,
    pub raw: String,
    pub body: String,
}

#[tauri::command]
pub fn list_docs(
    state: State<'_, AppState>,
    scope: String,
    target: Option<String>,
) -> Result<Vec<DocMeta>, CmdError> {
    let reg = Registry::load(&state.home)?;
    let s = match scope.as_str() {
        "foundation" => Scope::Foundation,
        "project" => Scope::Project(
            target.ok_or_else(|| CmdError::internal("缺少 project slug"))?,
        ),
        "repo" => Scope::Repo(
            target.ok_or_else(|| CmdError::internal("缺少 repo id"))?,
        ),
        _ => return Err(CmdError::internal(format!("未知 scope: {scope}"))),
    };
    let store = Store::new(&state.home, &reg);
    store.list(s, true).map_err(CmdError::from)
}

#[tauri::command]
pub fn read_doc(state: State<'_, AppState>, uri: String) -> Result<ReadDocResponse, CmdError> {
    let reg = Registry::load(&state.home)?;
    let store = Store::new(&state.home, &reg);
    let parsed = Uri::parse(&uri)?;
    let (doc, raw) = store.read_raw(&parsed)?;
    Ok(ReadDocResponse {
        meta: doc.meta,
        raw,
        body: doc.body,
    })
}

#[tauri::command]
pub fn write_doc_raw(
    app: AppHandle,
    state: State<'_, AppState>,
    uri: String,
    raw: String,
) -> Result<DocMeta, CmdError> {
    let reg = Registry::load(&state.home)?;
    let store = Store::new(&state.home, &reg);
    let parsed = Uri::parse(&uri)?;
    let meta = store.write_raw(&parsed, &raw, "user")?;
    state.index.notify_docs_changed(vec![uri.clone()]);
    invalidate_all_wall_caches(&state.home, &reg);
    let _ = app.emit("kb://changed", json!({ "uris": [uri] }));
    Ok(meta)
}

#[tauri::command]
pub fn reveal_doc(state: State<'_, AppState>, uri: String) -> Result<(), CmdError> {
    let reg = Registry::load(&state.home)?;
    let parsed = Uri::parse(&uri)?;
    let path = parsed.to_path(&state.home, &reg)?;
    reveal_path(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn search(
    state: State<'_, AppState>,
    query: String,
    scopes: Vec<String>,
    cwd: Option<String>,
) -> Result<Vec<SearchHit>, CmdError> {
    let reg = Registry::load(&state.home)?;
    let cwd_path = cwd.as_deref().map(Path::new);
    if let Some(idx) = state.index.handle() {
        let scope = contexta_core::index::query::SearchScope::from_registry(&reg, &scopes, cwd_path);
        if let Ok(hits) = idx.search_docs(&query, &scope, 30) {
            return Ok(hits);
        }
    }
    search_docs(&state.home, &reg, &query, &scopes, cwd_path, 30).map_err(CmdError::from)
}

#[derive(Serialize)]
pub struct ImportFilesResult {
    pub imported: Vec<DocMeta>,
    pub skipped: Vec<String>,
}

const MAX_IMPORT_BYTES: u64 = 5 * 1024 * 1024;

#[tauri::command]
pub fn import_foundation_files(
    app: AppHandle,
    state: State<'_, AppState>,
    section: String,
    paths: Vec<String>,
) -> Result<ImportFilesResult, CmdError> {
    if section != "skills" && section != "knowledge" {
        return Err(CmdError::internal(format!("未知分类: {section}")));
    }

    let reg = Registry::load(&state.home)?;
    let base_dir = state.home.foundation_dir().join(&section);
    fs::create_dir_all(&base_dir).map_err(|e| CmdError::internal(e.to_string()))?;

    let default_kind = if section == "skills" {
        "skill"
    } else {
        "knowledge"
    };

    let mut imported = Vec::new();
    let mut skipped = Vec::new();
    let mut changed_uris = Vec::new();

    for raw_path in paths {
        let src = PathBuf::from(&raw_path);
        if !src.exists() {
            skipped.push(format!("{raw_path}（路径不存在）"));
            continue;
        }
        if src.is_dir() {
            let dir_name = src
                .file_name()
                .and_then(|s| s.to_str())
                .map(sanitize_segment)
                .unwrap_or_else(|| "imported".to_string());
            let mut stack = vec![src.clone()];
            while let Some(cur) = stack.pop() {
                let entries = match fs::read_dir(&cur) {
                    Ok(e) => e,
                    Err(_) => continue,
                };
                for entry in entries.flatten() {
                    let p = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with('.')
                        || name == "node_modules"
                        || name == "target"
                        || name == "dist"
                    {
                        continue;
                    }
                    if p.is_dir() {
                        stack.push(p);
                    } else if p.is_file() {
                        let rel_dir = p
                            .parent()
                            .and_then(|par| par.strip_prefix(&src).ok())
                            .map(|r| {
                                r.components()
                                    .map(|c| sanitize_segment(&c.as_os_str().to_string_lossy()))
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let mut target_dir = base_dir.join(&dir_name);
                        for seg in rel_dir {
                            target_dir.push(seg);
                        }
                        match import_single_file(
                            &p,
                            &target_dir,
                            &state.home.foundation_dir(),
                            default_kind,
                        ) {
                            Ok(meta) => {
                                changed_uris.push(meta.uri.clone());
                                imported.push(meta);
                            }
                            Err(reason) => {
                                skipped.push(format!("{}（{}）", p.display(), reason));
                            }
                        }
                    }
                }
            }
        } else if src.is_file() {
            match import_single_file(
                &src,
                &base_dir,
                &state.home.foundation_dir(),
                default_kind,
            ) {
                Ok(meta) => {
                    changed_uris.push(meta.uri.clone());
                    imported.push(meta);
                }
                Err(reason) => {
                    skipped.push(format!("{}（{}）", src.display(), reason));
                }
            }
        }
    }

    if !imported.is_empty() {
        state.index.notify_docs_changed(changed_uris.clone());
        invalidate_all_wall_caches(&state.home, &reg);
        let _ = app.emit("kb://changed", json!({ "uris": changed_uris }));
    }

    Ok(ImportFilesResult { imported, skipped })
}

fn sanitize_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        "imported".to_string()
    } else {
        trimmed.to_string()
    }
}

fn unique_md_path(target_dir: &Path, stem: &str) -> PathBuf {
    let safe_stem = sanitize_segment(stem);
    let candidate = target_dir.join(format!("{safe_stem}.md"));
    if !candidate.exists() {
        return candidate;
    }
    for i in 2..=999 {
        let next = target_dir.join(format!("{safe_stem}-{i}.md"));
        if !next.exists() {
            return next;
        }
    }
    target_dir.join(format!("{safe_stem}-{}.md", chrono::Local::now().timestamp()))
}

fn code_fence_lang(ext: &str) -> Option<&'static str> {
    match ext {
        "json" => Some("json"),
        "yaml" | "yml" => Some("yaml"),
        "toml" => Some("toml"),
        "xml" => Some("xml"),
        "html" | "htm" => Some("html"),
        "css" => Some("css"),
        "js" | "mjs" | "cjs" => Some("javascript"),
        "jsx" => Some("jsx"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("tsx"),
        "py" => Some("python"),
        "rs" => Some("rust"),
        "go" => Some("go"),
        "java" => Some("java"),
        "c" | "h" => Some("c"),
        "cpp" | "cc" | "hpp" => Some("cpp"),
        "sh" | "bash" | "zsh" => Some("bash"),
        "ps1" => Some("powershell"),
        "sql" => Some("sql"),
        "csv" => Some("csv"),
        "ini" | "conf" | "cfg" | "log" | "env" => Some("text"),
        _ => None,
    }
}

fn import_single_file(
    src: &Path,
    target_dir: &Path,
    foundation_root: &Path,
    default_kind: &str,
) -> Result<DocMeta, String> {
    let metadata = fs::metadata(src).map_err(|e| format!("无法读取文件信息: {e}"))?;
    if metadata.len() > MAX_IMPORT_BYTES {
        return Err("文件超过 5MB".to_string());
    }

    let ext = src
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    let is_markdown = ext == "md" || ext == "markdown";
    let is_plain_text = ext == "txt";
    let fence_lang = code_fence_lang(&ext);

    if !is_markdown && !is_plain_text && fence_lang.is_none() {
        return Err(if ext.is_empty() {
            "不支持的无扩展名文件".to_string()
        } else {
            format!("不支持的文件类型 .{ext}")
        });
    }

    let bytes = fs::read(src).map_err(|e| format!("读取失败: {e}"))?;
    if bytes.contains(&0) {
        return Err("二进制文件已跳过".to_string());
    }
    let text = String::from_utf8(bytes).map_err(|_| "非 UTF-8 文本文件已跳过".to_string())?;

    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("imported");
    let orig_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(stem);

    fs::create_dir_all(target_dir).map_err(|e| format!("创建目录失败: {e}"))?;
    let dest = unique_md_path(target_dir, stem);
    let now = now_rfc3339();

    let mut doc = if is_markdown {
        Doc::parse(&text, stem, "foundation")
    } else if is_plain_text {
        let mut d = Doc::parse("", stem, "foundation");
        d.body = text.replace("\r\n", "\n");
        d
    } else {
        let lang = fence_lang.unwrap_or("text");
        let mut d = Doc::parse("", orig_name, "foundation");
        d.meta.title = orig_name.to_string();
        d.body = format!("```{lang}\n{}\n```\n", text.replace("\r\n", "\n").trim_end());
        d
    };

    if doc.meta.kind.is_empty() || (!is_markdown) || (default_kind == "skill" && doc.meta.kind == "knowledge") {
        doc.meta.kind = default_kind.to_string();
    }
    if doc.meta.summary.as_deref().unwrap_or("").is_empty() {
        doc.meta.summary = auto_summary(&doc.body);
    }
    doc.meta.status = "active".to_string();
    doc.meta.generality = "foundation".to_string();
    doc.meta.author = Some("user".to_string());
    if doc.meta.created.is_none() {
        doc.meta.created = Some(now.clone());
    }
    doc.meta.updated = Some(now);

    write_text_atomic(&dest, &doc.to_string_formatted())
        .map_err(|e| format!("写入失败: {e}"))?;

    let rel = dest
        .strip_prefix(foundation_root)
        .map_err(|e| format!("计算路径失败: {e}"))?
        .to_string_lossy()
        .replace('\\', "/");
    doc.meta.uri = format!("ctxa://foundation/{rel}");
    doc.meta.path = dest.to_string_lossy().to_string();
    Ok(doc.meta)
}
