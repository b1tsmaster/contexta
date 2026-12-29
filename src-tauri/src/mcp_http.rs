use std::sync::Arc;

use contexta_core::config::Config;
use contexta_core::index::IndexHandle;
use contexta_core::mcp_tools::{handle_jsonrpc, ToolCtx};
use contexta_core::paths::Home;
use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Mutex, RwLock};

pub const DEFAULT_MCP_HTTP_PORT: u16 = 47315;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    pub running: bool,
    pub url: Option<String>,
    pub message: Option<String>,
}

struct McpRuntime {
    shutdown_tx: Option<oneshot::Sender<()>>,
    task: Option<tauri::async_runtime::JoinHandle<()>>,
}

#[derive(Clone)]
pub struct EmbeddedMcpServer {
    home: Home,
    index: Option<Arc<IndexHandle>>,
    app: AppHandle,
    status: Arc<RwLock<McpServerStatus>>,
    runtime: Arc<Mutex<McpRuntime>>,
}

impl EmbeddedMcpServer {
    pub fn new(home: Home, index: Option<Arc<IndexHandle>>, app: AppHandle) -> Self {
        Self {
            home,
            index,
            app,
            status: Arc::new(RwLock::new(McpServerStatus {
                running: false,
                url: None,
                message: None,
            })),
            runtime: Arc::new(Mutex::new(McpRuntime {
                shutdown_tx: None,
                task: None,
            })),
        }
    }

    pub async fn start(&self) -> Result<(), String> {
        let mut rt = self.runtime.lock().await;
        if rt.task.is_some() && self.status.read().await.running {
            return Ok(());
        }
        // Clean up any stale handle from a previously stopped task.
        rt.shutdown_tx = None;
        rt.task = None;

        let port = Config::load(&self.home)
            .ok()
            .map(|c| c.mcp.http_port)
            .filter(|&p| p > 0)
            .unwrap_or(DEFAULT_MCP_HTTP_PORT);
        let bind_addr = format!("127.0.0.1:{port}");
        let listener = match TcpListener::bind(&bind_addr).await {
            Ok(l) => l,
            Err(e) => {
                let msg = format!("端口 {port} 绑定失败: {e}");
                tracing::warn!("Failed to bind MCP HTTP server on {bind_addr}: {e}");
                self.set_status(McpServerStatus {
                    running: false,
                    url: None,
                    message: Some(msg.clone()),
                })
                .await;
                return Err(msg);
            }
        };

        let url = format!("http://{bind_addr}/mcp");
        tracing::info!("Embedded MCP HTTP server listening at {url}");
        self.set_status(McpServerStatus {
            running: true,
            url: Some(url),
            message: None,
        })
        .await;

        let (tx, mut rx) = oneshot::channel::<()>();
        let home = self.home.clone();
        let index = self.index.clone();
        let me = self.clone();
        let task = tauri::async_runtime::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => {
                        tracing::info!("Embedded MCP HTTP server stopped");
                        break;
                    }
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else {
                            continue;
                        };
                        let h = home.clone();
                        let idx = index.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = handle_conn(stream, h, idx).await;
                        });
                    }
                }
            }
            drop(listener);
            me.set_status(McpServerStatus {
                running: false,
                url: None,
                message: None,
            })
            .await;
        });

        rt.shutdown_tx = Some(tx);
        rt.task = Some(task);
        Ok(())
    }

    pub async fn stop(&self) {
        let mut rt = self.runtime.lock().await;
        if let Some(tx) = rt.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(task) = rt.task.take() {
            let _ = task.await;
        }
        drop(rt);

        let still_running = self.status.read().await.running;
        if still_running {
            self.set_status(McpServerStatus {
                running: false,
                url: None,
                message: None,
            })
            .await;
        }
    }

    pub async fn status(&self) -> McpServerStatus {
        self.status.read().await.clone()
    }

    async fn set_status(&self, new_status: McpServerStatus) {
        *self.status.write().await = new_status.clone();
        let _ = self.app.emit("mcp://status", new_status);
    }
}

async fn handle_conn(
    mut stream: TcpStream,
    home: Home,
    index: Option<Arc<IndexHandle>>,
) -> std::io::Result<()> {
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

        let tool_ctx = ToolCtx::new(home, index);
        let resp_opt = tokio::task::spawn_blocking(move || handle_jsonrpc(&tool_ctx, &req_val))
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
