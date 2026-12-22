use std::sync::Arc;

use contexta_core::mcp_tools::handle_jsonrpc;
use contexta_core::paths::Home;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::RwLock;

pub const DEFAULT_MCP_HTTP_PORT: u16 = 47315;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    pub running: bool,
    pub url: Option<String>,
    pub message: Option<String>,
}

#[derive(Clone)]
pub struct EmbeddedMcpServer {
    status: Arc<RwLock<McpServerStatus>>,
}

impl EmbeddedMcpServer {
    pub fn start(home: Home) -> Self {
        let status = Arc::new(RwLock::new(McpServerStatus {
            running: false,
            url: None,
            message: None,
        }));
        let status_clone = status.clone();

        tauri::async_runtime::spawn(async move {
            let bind_addr = format!("127.0.0.1:{DEFAULT_MCP_HTTP_PORT}");
            let listener = match TcpListener::bind(&bind_addr).await {
                Ok(l) => l,
                Err(e) => {
                    tracing::warn!("Failed to bind MCP HTTP server on {bind_addr}: {e}");
                    let mut s = status_clone.write().await;
                    s.running = false;
                    s.message = Some(format!("端口 {DEFAULT_MCP_HTTP_PORT} 绑定失败: {e}"));
                    return;
                }
            };
            let url = format!("http://{bind_addr}/mcp");
            tracing::info!("Embedded MCP HTTP server listening at {url}");
            {
                let mut s = status_clone.write().await;
                s.running = true;
                s.url = Some(url);
                s.message = None;
            }

            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    continue;
                };
                let h = home.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = handle_conn(stream, h).await;
                });
            }
        });

        Self { status }
    }

    pub async fn status(&self) -> McpServerStatus {
        self.status.read().await.clone()
    }
}

async fn handle_conn(mut stream: TcpStream, home: Home) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];

    let header_end = loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_subslice(&buf, b"\r\n\r\n") {
            break pos + 4;
        }
        if buf.len() > 64 * 1024 {
            return Ok(());
        }
    };

    let headers_str = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = headers_str.lines();
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("/");

    let mut content_length = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse().unwrap_or(0);
            }
        }
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_length {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    body.truncate(content_length);

    if method == "OPTIONS" {
        return write_http(&mut stream, "204 No Content", "text/plain", b"").await;
    }

    if method == "GET" && path == "/health" {
        return write_http(&mut stream, "200 OK", "application/json", br#"{"ok":true}"#).await;
    }

    if method == "POST" && (path == "/mcp" || path == "/") {
        let req_val: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                let err = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                let bytes = serde_json::to_vec(&err).unwrap_or_default();
                return write_http(&mut stream, "400 Bad Request", "application/json", &bytes).await;
            }
        };

        let resp_opt = tokio::task::spawn_blocking(move || handle_jsonrpc(&home, &req_val))
            .await
            .ok()
            .flatten();

        return match resp_opt {
            Some(resp) => {
                let bytes = serde_json::to_vec(&resp).unwrap_or_default();
                write_http(&mut stream, "200 OK", "application/json", &bytes).await
            }
            None => write_http(&mut stream, "202 Accepted", "application/json", b"").await,
        };
    }

    write_http(&mut stream, "404 Not Found", "text/plain", b"Not Found").await
}

async fn write_http(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: content-type, mcp-session-id\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}
