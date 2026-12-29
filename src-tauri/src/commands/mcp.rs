use std::path::PathBuf;

use serde::Serialize;
use tauri::State;

use super::CmdError;
use crate::mcp_http::McpServerStatus;
use crate::state::AppState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSnippets {
    pub claude_code: String,
    pub codex: String,
    pub json: String,
    pub http_url: String,
    pub agent_rules: String,
}

pub fn find_mcp_path() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("contexta-mcp.exe");
            if candidate.exists() {
                return candidate.to_string_lossy().to_string();
            }
            // Dev fallback: target/debug/contexta-mcp.exe
            let dev_candidate = dir.join("contexta-mcp");
            if dev_candidate.exists() {
                return dev_candidate.to_string_lossy().to_string();
            }
        }
    }
    let fallback = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|r| r.join("target").join("debug").join("contexta-mcp.exe"))
        .unwrap_or_else(|| PathBuf::from("contexta-mcp.exe"));
    fallback.to_string_lossy().to_string()
}

const AGENT_RULES: &str = r#"## Contexta 知识库规则

你可以使用 `contexta` MCP 工具读写跨项目知识库。

1. **开始任务前**：调用 `get_context`（传入当前工作目录 cwd 和任务简述），阅读返回的基石层偏好、项目说明和仓库说明。需要细节时用 `search` / `read_doc`。
2. **仓库未注册时**：询问用户是否注册，同意后调用 `register_repo`。
3. **工作过程中**，出现以下情况时更新知识（用 `write_doc`）：
   - 引入或替换了技术 → 更新 `tech-stack.md`，写明原因。
   - 完成或新增了功能 → 更新 `features.md`。
   - 目录结构有明显变化 → 更新 `structure.md`。
   - 出现了项目特有的术语 → 更新 `glossary.md`。
   - 做了重要的技术决策 → 新建 `knowledge/<主题>.md`，kind 为 `decision`，写明备选方案和取舍理由。
   - 踩了坑并解决 → 新建 `knowledge/<主题>.md`，kind 为 `pitfall`。
   - 写文档时，如果内容针对具体代码，在 `code_refs` 中列出相关的文件、目录或符号（如 `src/store.rs#Store::write`），方便以后按代码找到这份知识。
   写入前先 `read_doc` 读取最新内容，在其基础上修改，不要整篇覆盖掉别人写的内容。
4. **判断通用性**：如果某条知识不依赖当前项目、在其他项目中也成立（例如某个库的通用用法或坑），在仓库/项目层写好后调用 `propose_foundation`，说明你的判断和依据。不要直接写入基石层，由用户确认。
5. 必须遵守 `ctxa://foundation/preferences/` 下的用户偏好。
6. **修改代码前**：可以调用 `get_related` 查看这个文件或符号关联的决策和踩坑记录，以及它的调用方。"#;

#[tauri::command]
pub async fn mcp_server_status(state: State<'_, AppState>) -> Result<McpServerStatus, CmdError> {
    Ok(state.mcp_http.status().await)
}

#[tauri::command]
pub async fn mcp_server_start(state: State<'_, AppState>) -> Result<(), CmdError> {
    state.mcp_http.start().await.map_err(CmdError::internal)
}

#[tauri::command]
pub async fn mcp_server_stop(state: State<'_, AppState>) -> Result<(), CmdError> {
    state.mcp_http.stop().await;
    Ok(())
}

#[tauri::command]
pub fn get_mcp_snippets(state: State<'_, AppState>) -> Result<McpSnippets, CmdError> {
    let mcp = find_mcp_path();
    let escaped = mcp.replace('\\', "\\\\");
    let port = contexta_core::config::Config::load(&state.home)
        .ok()
        .map(|c| c.mcp.http_port)
        .filter(|&p| p > 0)
        .unwrap_or(crate::mcp_http::DEFAULT_MCP_HTTP_PORT);
    let http_url = format!("http://127.0.0.1:{port}/mcp");
    let claude_code = format!("claude mcp add contexta -- \"{mcp}\"");
    let codex = format!(
        "[mcp_servers.contexta]\ncommand = \"{escaped}\"\nargs = []"
    );
    let json = format!(
        "{{\n  \"mcpServers\": {{\n    \"contexta\": {{\n      \"command\": \"{escaped}\",\n      \"args\": []\n    }}\n  }}\n}}"
    );
    Ok(McpSnippets {
        claude_code,
        codex,
        json,
        http_url,
        agent_rules: AGENT_RULES.to_string(),
    })
}
