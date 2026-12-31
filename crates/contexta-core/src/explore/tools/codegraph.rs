use async_trait::async_trait;
use serde_json::{json, Value};

use crate::error::{CoreError, Result};
use crate::explore::tools::{truncate_output, ExploreTool, ToolEnv};
use crate::index::query::{Direction, NeighborQuery, Target};
use crate::llm::ToolDef;

pub fn tools() -> Vec<Box<dyn ExploreTool>> {
    vec![
        Box::new(CodeOverviewTool),
        Box::new(CodeFindSymbolTool),
        Box::new(CodeFileOutlineTool),
        Box::new(CodeRelationsTool),
    ]
}

struct CodeOverviewTool;

#[async_trait]
impl ExploreTool for CodeOverviewTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "code_overview".to_string(),
            description: "从持久化 CodeGraph 获取当前仓库的代码总览（语言、顶层目录文件数、入口文件、高频被引用核心符号）".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "top_n": { "type": "integer", "description": "返回核心符号数量上限，默认 15" }
                }
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let Some(ref idx) = env.index else {
            return Ok("CodeGraph 索引当前不可用，请改用 list_dir / glob_files / read_file 探索。".to_string());
        };
        let top_n = args.get("top_n").and_then(|v| v.as_u64()).unwrap_or(15) as usize;
        let ov = idx.repo_code_overview(&env.repo_id, top_n)?;
        if ov.file_count == 0 {
            return Ok("当前仓库尚未建立代码符号索引，请使用 list_dir / grep_text / read_file 探索。".to_string());
        }

        let mut out = format!(
            "CodeGraph 总览 ({}): {} 个代码文件, {} 个符号\n",
            ov.repo_id, ov.file_count, ov.symbol_count
        );
        if !ov.languages.is_empty() {
            let langs = ov
                .languages
                .iter()
                .map(|(l, n)| format!("{l}:{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!("语言分布: {langs}\n"));
        }
        if !ov.top_dirs.is_empty() {
            let dirs = ov
                .top_dirs
                .iter()
                .take(15)
                .map(|(d, n)| format!("{d}({n})"))
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!("顶层目录: {dirs}\n"));
        }
        if !ov.entry_files.is_empty() {
            out.push_str(&format!("疑似入口文件: {}\n", ov.entry_files.join(", ")));
        }
        if !ov.core_symbols.is_empty() {
            out.push_str("核心符号（按被引用入度排序）:\n");
            for s in ov.core_symbols {
                let sig = s.signature.as_deref().unwrap_or("");
                out.push_str(&format!(
                    "- [{}] {} ({}:{}, in={}) {}\n",
                    s.kind, s.qualname, s.path, s.line, s.in_degree, sig
                ));
            }
        }
        Ok(truncate_output(&out, env.output_char_limit))
    }
}

struct CodeFindSymbolTool;

#[async_trait]
impl ExploreTool for CodeFindSymbolTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "code_find_symbol".to_string(),
            description: "在 CodeGraph 中按名称/前缀/类型搜索函数、类、结构体、接口等符号位置".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "符号名或子串" },
                    "kinds": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "可选符号类型过滤，如 ['class', 'struct', 'function']"
                    },
                    "limit": { "type": "integer", "description": "返回上限，默认 20" }
                },
                "required": ["query"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let Some(ref idx) = env.index else {
            return Ok("CodeGraph 索引不可用，请改用 grep_text。".to_string());
        };
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 query 参数".to_string()))?;
        let kinds: Option<Vec<String>> = args
            .get("kinds")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty());
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;

        let hits = idx.find_symbols(query, &[env.repo_id.clone()], kinds.as_deref(), limit)?;
        if hits.is_empty() {
            return Ok(format!("未找到符号 '{query}'。"));
        }
        let mut out = format!("符号 '{query}' 命中 {} 条:\n", hits.len());
        for h in hits {
            let sig = h.signature.as_deref().unwrap_or("");
            out.push_str(&format!(
                "- [{}] {} ({}:{}) {}\n",
                h.kind, h.qualname, h.path, h.line, sig
            ));
        }
        Ok(truncate_output(&out, env.output_char_limit))
    }
}

struct CodeFileOutlineTool;

#[async_trait]
impl ExploreTool for CodeFileOutlineTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "code_file_outline".to_string(),
            description: "获取单个源码文件的符号大纲（类/函数/方法签名与行号区间），无需加载全文".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对文件路径，如 'src/engine.cpp'" }
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let Some(ref idx) = env.index else {
            return Ok("CodeGraph 索引不可用，请改用 read_file。".to_string());
        };
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 path 参数".to_string()))?;
        let syms = idx.file_symbols(&env.repo_id, path)?;
        if syms.is_empty() {
            return Ok(format!("文件 '{path}' 暂无索引符号，可直接用 read_file 查看。"));
        }
        let mut out = format!("=== {path} 符号大纲 ({} 个) ===\n", syms.len());
        for s in syms {
            let vis = if s.exported { "pub " } else { "" };
            let sig = s.signature.as_deref().unwrap_or("");
            out.push_str(&format!(
                "- L{}-L{} {vis}[{}] {} {}\n",
                s.start_line, s.end_line, s.kind, s.qualname, sig
            ));
        }
        Ok(truncate_output(&out, env.output_char_limit))
    }
}

struct CodeRelationsTool;

#[async_trait]
impl ExploreTool for CodeRelationsTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "code_relations".to_string(),
            description: "查询文件或符号在 CodeGraph 中的调用方、被调用方、导入、继承与文档关联（1-2 跳）".to_string(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "相对文件路径，如 'src/store.rs'" },
                    "symbol": { "type": "string", "description": "可选符号名" },
                    "direction": { "type": "string", "description": "out | in | both，默认 both" },
                    "depth": { "type": "integer", "description": "跳数 1 或 2，默认 1" },
                    "limit": { "type": "integer", "description": "返回上限，默认 25" }
                },
                "required": ["path"]
            }),
        }
    }

    async fn execute(&self, env: &ToolEnv, args: Value) -> Result<String> {
        let Some(ref idx) = env.index else {
            return Ok("CodeGraph 索引不可用。".to_string());
        };
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| CoreError::InvalidArgument("缺少 path 参数".to_string()))?;
        let symbol = args
            .get("symbol")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let dir = args
            .get("direction")
            .and_then(|v| v.as_str())
            .map(Direction::parse)
            .unwrap_or(Direction::Both);
        let depth = args.get("depth").and_then(|v| v.as_u64()).unwrap_or(1).clamp(1, 2) as u8;
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(25) as usize;

        let target = Target::Code {
            repo_id: env.repo_id.clone(),
            path: path.to_string(),
            symbol,
        };
        let nodes = idx.neighbors(&NeighborQuery {
            target,
            direction: dir,
            rels: None,
            depth,
            min_confidence: 0.4,
            limit,
        })?;
        if nodes.is_empty() {
            return Ok(format!("未找到 '{path}' 的关联关系。"));
        }
        let mut out = format!("'{path}' 的关系图邻居 ({} 条):\n", nodes.len());
        for n in nodes {
            let loc = match (n.path.as_deref(), n.line) {
                (Some(p), Some(l)) => format!("{p}:{l}"),
                (Some(p), None) => p.to_string(),
                _ => n.uri.clone().unwrap_or_else(|| n.key.clone()),
            };
            out.push_str(&format!(
                "- [{}] {} ({}) via=[{}] conf={:.2}\n",
                n.kind,
                n.name,
                loc,
                n.via.join("->"),
                n.confidence
            ));
        }
        Ok(truncate_output(&out, env.output_char_limit))
    }
}
