use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use anyhow::Result;
use contexta_core::index::IndexHandle;
use contexta_core::mcp_tools::{handle_jsonrpc, ToolCtx};
use contexta_core::Home;
use serde_json::{json, Value};

fn parse_home_arg() -> Option<PathBuf> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--home" {
            return args.next().map(PathBuf::from);
        } else if let Some(rest) = arg.strip_prefix("--home=") {
            return Some(PathBuf::from(rest));
        }
    }
    None
}

fn main() -> Result<()> {
    let home_override = parse_home_arg();
    let home = Home::resolve(home_override.as_deref())?;
    let _ = home.ensure_layout();

    let log_dir = home.logs_dir();
    let _ = std::fs::create_dir_all(&log_dir);
    let file_appender = tracing_appender::rolling::never(&log_dir, "mcp.log");
    let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);
    tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    tracing::info!("contexta-mcp started, home={}", home.root.display());

    // Open relation index without quick_check (fast startup; app handles corruption recovery)
    let index = match IndexHandle::open(&home, false, "mcp") {
        Ok(h) => Some(h),
        Err(e) => {
            tracing::warn!("Relation index unavailable in MCP process, running degraded: {e}");
            contexta_core::index::db::mark_corrupt_for_app(&home);
            None
        }
    };
    let tool_ctx = ToolCtx::new(home.clone(), index);

    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());

    for line in stdin.lock().lines() {
        let line = match line {
            Ok(l) => l,
            Err(e) => {
                tracing::error!("stdin read error: {e}");
                break;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                write_json_line(&mut out, &err_resp)?;
                continue;
            }
        };

        if let Some(resp) = handle_jsonrpc(&tool_ctx, &req) {
            write_json_line(&mut out, &resp)?;
        }
    }

    Ok(())
}

fn write_json_line(out: &mut impl Write, val: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, val)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}
