use std::fs;
use std::io::Read;

use async_trait::async_trait;
use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde_json::{json, Value};

use crate::error::{CoreError, Result};
use crate::explore::profile::should_skip_dir_name;
use crate::explore::tools::{is_likely_binary_bytes, truncate_output, ExploreTool, ToolEnv};
use crate::llm::ToolDef;

const MAX_DIR_ENTRIES: usize = 100;
const MAX_GLOB_HITS: usize = 100;
const MAX_GREP_HITS: usize = 50;
const MAX_READ_LINES: usize = 200;
const MAX_LINE_CHARS: usize = 500;
const MAX_GREP_FILE_BYTES: u64 = 2 * 1024 * 1024;

pub fn tools() -> Vec<Box<dyn ExploreTool>> {
    vec![
        Box::new(ListDirTool),
        Box::new(GlobFilesTool),
        Box::new(GrepTextTool),
        Box::new(ReadFileTool),
    ]
}

struct ListDirTool;

#[async_trait]
impl ExploreTool for ListDirTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "list_dir".to_string(),
            description: "列出指定相对目录下的文件与子目录（最多 100 项，自动跳过构建产物与隐藏缓存）".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对目录路径，默认 '.'" }
                }
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let rel = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let dir = env.resolve_read_path(rel)?;
        if !dir.is_dir() {
            return Err(CoreError::InvalidArgument(format!("不是目录: {rel}")));
        }

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let entries = fs::read_dir(&dir)?;
        for entry in entries.flatten() {
            let fname = entry.file_name().to_string_lossy().to_string();
            let ftype = entry.file_type().ok();
            let is_dir = ftype.map(|t| t.is_dir()).unwrap_or(false);
            if is_dir && should_skip_dir_name(&fname) {
                continue;
            }
            if is_dir {
                let child_cnt = fs::read_dir(entry.path())
                    .map(|it| it.count())
                    .unwrap_or(0);
                dirs.push(format!("[DIR]  {fname}/ ({child_cnt} items)"));
            } else {
                let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                files.push(format!("[FILE] {fname} ({} bytes)", size));
            }
        }
        dirs.sort();
        files.sort();

        let total = dirs.len() + files.len();
        let mut lines: Vec<String> = dirs.into_iter().chain(files).take(MAX_DIR_ENTRIES).collect();
        if total > MAX_DIR_ENTRIES {
            lines.push(format!("…（共 {total} 项，仅显示前 {MAX_DIR_ENTRIES} 项）"));
        }
        if lines.is_empty() {
            return Ok(format!("目录 '{rel}' 为空。"));
        }
        Ok(truncate_output(
            &format!("目录 {} 内容（共 {total} 项）:\n{}", rel, lines.join("\n")),
            env.output_char_limit,
        ))
    }
}

struct GlobFilesTool;

#[async_trait]
impl ExploreTool for GlobFilesTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "glob_files".to_string(),
            description: "按通配符模式查找文件（例如 '*.cpp'、'**/*.blend'、'docs/*.pdf'），最多返回 100 条".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "pattern": { "type": "string", "description": "glob 模式，如 '**/*.md'" },
                    "subdir": { "type": "string", "description": "可选相对子目录，默认 '.'" }
                },
                "required": ["pattern"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let pattern = args
            .get("pattern")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 pattern 参数".to_string()))?;
        let subdir = args.get("subdir").and_then(|v| v.as_str()).unwrap_or(".");
        let base = env.resolve_read_path(subdir)?;
        if !base.is_dir() {
            return Err(CoreError::InvalidArgument(format!("不是目录: {subdir}")));
        }

        let pat_re = glob_to_regex(pattern)?;
        let walker = WalkBuilder::new(&base)
            .hidden(false)
            .git_ignore(true)
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    let n = e.file_name().to_string_lossy();
                    return !should_skip_dir_name(&n);
                }
                true
            })
            .build();

        let mut hits = Vec::new();
        let mut total = 0usize;
        for entry in walker.flatten() {
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let rel = env.to_rel_string(entry.path());
            let fname = entry.file_name().to_string_lossy();
            let matched = if pattern.contains('/') {
                pat_re.is_match(&rel)
            } else {
                pat_re.is_match(&fname) || pat_re.is_match(&rel)
            };
            if matched {
                total += 1;
                if hits.len() < MAX_GLOB_HITS {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    hits.push(format!("{rel} ({size} bytes)"));
                }
            }
        }

        if hits.is_empty() {
            return Ok(format!("未找到匹配 '{pattern}' 的文件。"));
        }
        let mut out = format!("匹配 '{pattern}' 的文件（共 {total} 条）:\n{}", hits.join("\n"));
        if total > MAX_GLOB_HITS {
            out.push_str(&format!("\n…（仅显示前 {MAX_GLOB_HITS} 条）"));
        }
        Ok(truncate_output(&out, env.output_char_limit))
    }
}

struct GrepTextTool;

#[async_trait]
impl ExploreTool for GrepTextTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "grep_text".to_string(),
            description: "在文本或源代码文件中搜索关键字/正则（跳过二进制，最多返回 50 条命中）".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "搜索关键字或正则表达式" },
                    "subdir": { "type": "string", "description": "可选相对子目录，默认 '.'" },
                    "regex": { "type": "boolean", "description": "是否按正则匹配，默认 false" },
                    "file_glob": { "type": "string", "description": "可选文件名过滤，如 '*.cpp'" }
                },
                "required": ["query"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 query 参数".to_string()))?;
        let subdir = args.get("subdir").and_then(|v| v.as_str()).unwrap_or(".");
        let is_regex = args.get("regex").and_then(|v| v.as_bool()).unwrap_or(false);
        let file_glob = args.get("file_glob").and_then(|v| v.as_str());
        let base = env.resolve_read_path(subdir)?;

        let pat = if is_regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        let re = RegexBuilder::new(&pat)
            .case_insensitive(true)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| CoreError::InvalidArgument(format!("无效搜索表达式: {e}")))?;

        let file_re = match file_glob.map(str::trim).filter(|s| !s.is_empty()) {
            Some(g) => Some(glob_to_regex(g)?),
            None => None,
        };

        let walker = WalkBuilder::new(&base)
            .hidden(false)
            .git_ignore(true)
            .filter_entry(|e| {
                if e.depth() == 0 {
                    return true;
                }
                if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                    let n = e.file_name().to_string_lossy();
                    return !should_skip_dir_name(&n);
                }
                true
            })
            .build();

        let mut hits = Vec::new();
        for entry in walker.flatten() {
            if hits.len() >= MAX_GREP_HITS {
                break;
            }
            if !entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
            if size == 0 || size > MAX_GREP_FILE_BYTES {
                continue;
            }
            let rel = env.to_rel_string(entry.path());
            if let Some(ref fre) = file_re {
                let fname = entry.file_name().to_string_lossy();
                if !fre.is_match(&fname) && !fre.is_match(&rel) {
                    continue;
                }
            }
            let Ok(mut f) = fs::File::open(entry.path()) else {
                continue;
            };
            let mut buf = Vec::new();
            if f.read_to_end(&mut buf).is_err() || is_likely_binary_bytes(&buf) {
                continue;
            }
            let text = String::from_utf8_lossy(&buf);
            for (idx, line) in text.lines().enumerate() {
                if re.is_match(line) {
                    let clipped: String = line.chars().take(240).collect();
                    hits.push(format!("{rel}:{}: {clipped}", idx + 1));
                    if hits.len() >= MAX_GREP_HITS {
                        break;
                    }
                }
            }
        }

        if hits.is_empty() {
            return Ok(format!("未找到 '{query}' 的文本匹配。"));
        }
        let header = if hits.len() >= MAX_GREP_HITS {
            format!("搜索 '{query}' 命中（已达上限 {MAX_GREP_HITS} 条）:")
        } else {
            format!("搜索 '{query}' 命中 {} 条:", hits.len())
        };
        Ok(truncate_output(
            &format!("{header}\n{}", hits.join("\n")),
            env.output_char_limit,
        ))
    }
}

struct ReadFileTool;

#[async_trait]
impl ExploreTool for ReadFileTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "read_file".to_string(),
            description: "按行号范围读取只读文本文件内容（单次最多 200 行，单行超 500 字符自动截断）".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对文件路径" },
                    "start_line": { "type": "integer", "description": "起始行号（从 1 开始，默认 1）" },
                    "end_line": { "type": "integer", "description": "结束行号（含，默认 start_line + 199）" }
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let rel = args
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 path 参数".to_string()))?;
        let path = env.resolve_read_path(rel)?;
        if !path.is_file() {
            return Err(CoreError::InvalidArgument(format!("不是文件: {rel}")));
        }
        let start = args
            .get("start_line")
            .and_then(|v| v.as_u64())
            .unwrap_or(1)
            .max(1) as usize;
        let requested_end = args
            .get("end_line")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or(start + MAX_READ_LINES - 1);
        let end = requested_end.min(start + MAX_READ_LINES - 1);

        let mut f = fs::File::open(&path)?;
        let mut head = vec![0u8; 4096];
        let n = f.read(&mut head)?;
        if is_likely_binary_bytes(&head[..n]) {
            return Err(CoreError::InvalidArgument(format!(
                "'{rel}' 是二进制文件；如果是 PDF/DOCX 请使用 doc_inspect，如果是 .blend/.glb 请使用 inspect_3d_asset，如果是图片请使用 describe_visual。"
            )));
        }

        let bytes = fs::read(&path)?;
        let content = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = content.lines().collect();
        let total = lines.len();
        if total == 0 {
            return Ok(format!("文件 {rel} 为空。"));
        }
        if start > total {
            return Ok(format!("文件 {rel} 共 {total} 行，起始行 {start} 超出范围。"));
        }
        let actual_end = end.min(total);
        let mut out = format!("=== {rel} (lines {start}-{actual_end} of {total}) ===\n");
        for i in start..=actual_end {
            let line = lines[i - 1];
            if line.chars().count() > MAX_LINE_CHARS {
                let clipped: String = line.chars().take(MAX_LINE_CHARS).collect();
                out.push_str(&format!("{i:>4}| {clipped}…\n"));
            } else {
                out.push_str(&format!("{i:>4}| {line}\n"));
            }
        }
        Ok(truncate_output(&out, env.output_char_limit))
    }
}

fn glob_to_regex(glob: &str) -> Result<regex::Regex> {
    let g = glob.trim().replace('\\', "/");
    let mut re = String::from("^");
    let chars: Vec<char> = g.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        match chars[i] {
            '*' => {
                if i + 1 < chars.len() && chars[i + 1] == '*' {
                    if i + 2 < chars.len() && chars[i + 2] == '/' {
                        re.push_str("(?:.*/)?");
                        i += 3;
                    } else {
                        re.push_str(".*");
                        i += 2;
                    }
                } else {
                    re.push_str("[^/]*");
                    i += 1;
                }
            }
            '?' => {
                re.push_str("[^/]");
                i += 1;
            }
            '.' | '+' | '(' | ')' | '|' | '^' | '$' | '{' | '}' | '[' | ']' | '\\' => {
                re.push('\\');
                re.push(chars[i]);
                i += 1;
            }
            c => {
                re.push(c);
                i += 1;
            }
        }
    }
    re.push('$');
    RegexBuilder::new(&re)
        .case_insensitive(cfg!(windows))
        .build()
        .map_err(|e| CoreError::InvalidArgument(format!("无效 glob 模式 '{glob}': {e}")))
}
