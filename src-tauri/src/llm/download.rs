use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use contexta_core::config::Config;
use contexta_core::paths::{
    app_install_dir, install_default_model_path, install_llama_dir, install_llama_exe,
    install_models_dir, Home,
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

pub const MODEL_URL: &str =
    "https://modelscope.cn/models/OpenBMB/MiniCPM5-2B-gguf/resolve/master/MiniCPM5-2B-Q4_K_M.gguf";
pub const MODEL_FILENAME: &str = "MiniCPM5-2B-Q4_K_M.gguf";

// Fallback verified release tag if GitHub API is rate-limited
const FALLBACK_LLAMA_TAG: &str = "b13599";
const FALLBACK_LLAMA_ZIP: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13599/llama-b13599-bin-win-cuda-12.4-x64.zip";
const FALLBACK_CUDART_ZIP: &str =
    "https://github.com/ggml-org/llama.cpp/releases/download/b13599/cudart-llama-bin-win-cuda-12.4-x64.zip";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAssetsStatus {
    pub install_dir: String,
    pub llama_installed: bool,
    pub llama_path: String,
    pub model_installed: bool,
    pub model_path: String,
    pub model_found_elsewhere: Option<String>,
    pub ready: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub component: String, // "llama" | "cudart" | "model" | "extract" | "done" | "error" | "cancelled"
    pub label: String,
    pub received: u64,
    pub total: u64,
    pub percent: u8,
    pub status: String, // "downloading" | "extracting" | "done" | "error" | "cancelled"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Default)]
pub struct DownloadManager {
    cancel: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

impl DownloadManager {
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn check_assets(&self, home: &Home) -> LocalAssetsStatus {
        let cfg = Config::load(home).unwrap_or_default();
        let install_dir = app_install_dir();

        let default_llama = install_llama_exe();
        let cfg_llama = PathBuf::from(&cfg.llm.llama_server_path);
        let (llama_installed, llama_path) = if default_llama.exists() {
            (true, default_llama)
        } else if !cfg.llm.llama_server_path.trim().is_empty() && cfg_llama.exists() {
            (true, cfg_llama)
        } else {
            (false, default_llama)
        };

        let default_model = install_default_model_path();
        let cfg_model = PathBuf::from(&cfg.llm.model_path);
        let (model_installed, model_path) = if default_model.exists() {
            (true, default_model)
        } else if !cfg.llm.model_path.trim().is_empty() && cfg_model.exists() {
            (true, cfg_model)
        } else {
            (false, default_model)
        };

        let model_found_elsewhere = if !model_installed {
            detect_model_in_workspace()
        } else {
            None
        };

        LocalAssetsStatus {
            install_dir: install_dir.to_string_lossy().to_string(),
            llama_installed,
            llama_path: llama_path.to_string_lossy().to_string(),
            model_installed,
            model_path: model_path.to_string_lossy().to_string(),
            model_found_elsewhere,
            ready: llama_installed && model_installed,
        }
    }

    pub async fn download_missing(&self, home: &Home, app: &AppHandle) -> Result<(), String> {
        if self.running.swap(true, Ordering::SeqCst) {
            return Err("已有下载任务正在进行".to_string());
        }
        self.cancel.store(false, Ordering::SeqCst);

        let result = self.download_inner(home, app).await;
        self.running.store(false, Ordering::SeqCst);

        if let Err(ref e) = result {
            let status = if self.cancel.load(Ordering::SeqCst) {
                "cancelled"
            } else {
                "error"
            };
            let _ = app.emit(
                "download://progress",
                DownloadProgress {
                    component: status.to_string(),
                    label: if status == "cancelled" {
                        "下载已取消".to_string()
                    } else {
                        "下载失败".to_string()
                    },
                    received: 0,
                    total: 0,
                    percent: 0,
                    status: status.to_string(),
                    message: Some(e.clone()),
                },
            );
        }
        result
    }

    async fn download_inner(&self, home: &Home, app: &AppHandle) -> Result<(), String> {
        let status = self.check_assets(home);
        let client = reqwest::Client::builder()
            .user_agent("contexta/0.1")
            .build()
            .map_err(|e| format!("创建下载客户端失败: {e}"))?;

        let llama_dir = install_llama_dir();
        let models_dir = install_models_dir();
        fs::create_dir_all(&llama_dir).map_err(|e| format!("创建目录失败 {}: {e}", llama_dir.display()))?;
        fs::create_dir_all(&models_dir).map_err(|e| format!("创建目录失败 {}: {e}", models_dir.display()))?;

        // 1. Download llama.cpp CUDA + cudart if missing
        if !status.llama_installed {
            let (tag, llama_url, cudart_url) = resolve_llama_cuda_urls(&client).await;
            tracing::info!("Downloading llama.cpp CUDA {tag}: {llama_url}");

            let llama_zip = llama_dir.join("llama-cuda.zip");
            let cudart_zip = llama_dir.join("cudart-cuda.zip");

            self.download_file(
                &client,
                &llama_url,
                &llama_zip,
                "llama",
                &format!("下载 llama.cpp ({tag} · CUDA 12.4)"),
                app,
            )
            .await?;

            self.download_file(
                &client,
                &cudart_url,
                &cudart_zip,
                "cudart",
                "下载 NVIDIA CUDA 运行库",
                app,
            )
            .await?;

            emit_progress(
                app,
                "extract",
                "正在解压 llama.cpp 与 CUDA 运行库...",
                0,
                0,
                100,
                "extracting",
                None,
            );

            let llama_dir_c1 = llama_dir.clone();
            let llama_zip_c = llama_zip.clone();
            let cudart_zip_c = cudart_zip.clone();
            tokio::task::spawn_blocking(move || -> Result<(), String> {
                extract_zip(&llama_zip_c, &llama_dir_c1)?;
                extract_zip(&cudart_zip_c, &llama_dir_c1)?;
                let _ = fs::remove_file(&llama_zip_c);
                let _ = fs::remove_file(&cudart_zip_c);
                Ok(())
            })
            .await
            .map_err(|e| format!("解压线程异常: {e}"))??;
        }

        // 2. Download MiniCPM5-2B-Q4_K_M.gguf from ModelScope if missing
        if !status.model_installed {
            let model_dst = install_default_model_path();
            self.download_file(
                &client,
                MODEL_URL,
                &model_dst,
                "model",
                "下载 MiniCPM5-2B 模型 (ModelScope)",
                app,
            )
            .await?;
        }

        // 3. Ensure LLM is enabled & auto-start; keep path overrides empty when using install dir
        let mut cfg = Config::load(home).map_err(|e| e.to_string())?;
        if install_llama_exe().exists() {
            cfg.llm.llama_server_path = String::new();
        }
        if install_default_model_path().exists() {
            cfg.llm.model_path = String::new();
        }
        cfg.llm.enabled = true;
        cfg.llm.auto_start = true;
        cfg.save(home).map_err(|e| e.to_string())?;

        emit_progress(app, "done", "下载完成，正在启动本地模型...", 100, 100, 100, "done", None);
        Ok(())
    }

    async fn download_file(
        &self,
        client: &reqwest::Client,
        url: &str,
        dst: &Path,
        component: &str,
        label: &str,
        app: &AppHandle,
    ) -> Result<(), String> {
        let part = dst.with_extension(format!(
            "{}.part",
            dst.extension().and_then(|s| s.to_str()).unwrap_or("bin")
        ));

        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("{label} 请求失败: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("{label} 返回 HTTP {}", resp.status()));
        }

        let total = resp.content_length().unwrap_or(0);
        let mut file = File::create(&part).map_err(|e| format!("创建临时文件失败: {e}"))?;
        let mut stream = resp.bytes_stream();
        let mut received: u64 = 0;
        let mut last_emit: u64 = 0;

        emit_progress(app, component, label, 0, total, 0, "downloading", None);

        while let Some(chunk) = stream.next().await {
            if self.cancel.load(Ordering::SeqCst) {
                drop(file);
                let _ = fs::remove_file(&part);
                return Err("用户已取消下载".to_string());
            }
            let bytes = chunk.map_err(|e| format!("{label} 读取数据失败: {e}"))?;
            file.write_all(&bytes)
                .map_err(|e| format!("写入文件失败: {e}"))?;
            received += bytes.len() as u64;

            // Emit at most every ~512KB
            if received.saturating_sub(last_emit) >= 512 * 1024 || (total > 0 && received == total) {
                last_emit = received;
                let pct = if total > 0 {
                    ((received as f64 / total as f64) * 100.0).min(100.0) as u8
                } else {
                    0
                };
                emit_progress(app, component, label, received, total, pct, "downloading", None);
            }
        }

        file.sync_all().map_err(|e| format!("刷盘失败: {e}"))?;
        drop(file);

        if dst.exists() {
            let _ = fs::remove_file(dst);
        }
        fs::rename(&part, dst).map_err(|e| format!("移动文件失败 {}: {e}", dst.display()))?;
        Ok(())
    }
}

pub fn import_existing_model(home: &Home, src: &Path) -> Result<String, String> {
    if !src.exists() {
        return Err(format!("文件不存在: {}", src.display()));
    }
    let models_dir = install_models_dir();
    fs::create_dir_all(&models_dir).map_err(|e| e.to_string())?;
    let fname = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(MODEL_FILENAME);
    let dst = models_dir.join(fname);
    if fs::rename(src, &dst).is_err() {
        fs::copy(src, &dst).map_err(|e| format!("复制模型失败: {e}"))?;
        let _ = fs::remove_file(src);
    }
    let mut cfg = Config::load(home).map_err(|e| e.to_string())?;
    cfg.llm.model_path = String::new();
    cfg.save(home).map_err(|e| e.to_string())?;
    Ok(dst.to_string_lossy().to_string())
}

fn detect_model_in_workspace() -> Option<String> {
    let mut candidates = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(MODEL_FILENAME));
        if let Some(parent) = cwd.parent() {
            candidates.push(parent.join(MODEL_FILENAME));
        }
    }
    candidates
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().to_string())
}

async fn resolve_llama_cuda_urls(client: &reqwest::Client) -> (String, String, String) {
    #[derive(Deserialize)]
    struct GhRelease {
        tag_name: String,
        assets: Vec<GhAsset>,
    }
    #[derive(Deserialize)]
    struct GhAsset {
        name: String,
        browser_download_url: String,
    }

    let resp = client
        .get("https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await;

    if let Ok(r) = resp {
        if let Ok(releases) = r.json::<Vec<GhRelease>>().await {
            for rel in releases {
                let llama_asset = rel
                    .assets
                    .iter()
                    .find(|a| a.name.contains("win-cuda-12") && a.name.ends_with("-x64.zip") && !a.name.starts_with("cudart-"));
                let cudart_asset = rel
                    .assets
                    .iter()
                    .find(|a| a.name.starts_with("cudart-llama-bin-win-cuda-12") && a.name.ends_with("-x64.zip"));
                if let (Some(l), Some(c)) = (llama_asset, cudart_asset) {
                    return (
                        rel.tag_name,
                        l.browser_download_url.clone(),
                        c.browser_download_url.clone(),
                    );
                }
            }
        }
    }

    (
        FALLBACK_LLAMA_TAG.to_string(),
        FALLBACK_LLAMA_ZIP.to_string(),
        FALLBACK_CUDART_ZIP.to_string(),
    )
}

fn extract_zip(zip_path: &Path, dst_dir: &Path) -> Result<(), String> {
    let f = File::open(zip_path).map_err(|e| format!("打开压缩包失败: {e}"))?;
    let mut archive = zip::ZipArchive::new(f).map_err(|e| format!("解析压缩包失败: {e}"))?;

    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dst_dir.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut outfile = File::create(&out_path).map_err(|e| e.to_string())?;
            io::copy(&mut entry, &mut outfile).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn emit_progress(
    app: &AppHandle,
    component: &str,
    label: &str,
    received: u64,
    total: u64,
    percent: u8,
    status: &str,
    message: Option<String>,
) {
    let _ = app.emit(
        "download://progress",
        DownloadProgress {
            component: component.to_string(),
            label: label.to_string(),
            received,
            total,
            percent,
            status: status.to_string(),
            message,
        },
    );
}
