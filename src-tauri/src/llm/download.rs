use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use contexta_core::config::Config;
use contexta_core::paths::{
    app_install_dir, install_default_model_path, install_llama_dir, install_llama_exe,
    install_models_dir, Home,
};
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use tar::Archive;
use tauri::{AppHandle, Emitter};

pub const MANIFEST_URL: &str =
    "https://modelscope.cn/models/b1tsmaster/contexta/resolve/master/configuration.json";
pub const MODEL_FILENAME: &str = "MiniCPM5-2B-Q4_K_M.gguf";

static HOST_PROFILE_CACHE: OnceLock<HostProfile> = OnceLock::new();

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssetsManifest {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub defaults: ManifestDefaults,
    #[serde(default)]
    pub llama: Vec<LlamaPackage>,
    #[serde(default)]
    pub runtimes: Vec<RuntimePackage>,
    #[serde(default)]
    pub models: Vec<ModelPackage>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestDefaults {
    #[serde(default)]
    pub llama: String,
    #[serde(default)]
    pub llama_by_platform: HashMap<String, HashMap<String, String>>,
    #[serde(default)]
    pub model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LlamaPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub platform: String,
    #[serde(default)]
    pub gpu_vendor: String,
    pub backend: String,
    pub filename: String,
    #[serde(default = "default_zip")]
    pub archive_type: String,
    #[serde(default)]
    pub entrypoint: String,
    #[serde(default)]
    pub install_dir: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub requires_runtime: Option<String>,
    #[serde(default)]
    pub system_requirement: Option<String>,
    pub url: String,
    #[serde(default)]
    pub upstream_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePackage {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub llama_tag: String,
    pub platform: String,
    #[serde(default)]
    pub gpu_vendor: String,
    pub filename: String,
    #[serde(default = "default_zip")]
    pub archive_type: String,
    #[serde(default)]
    pub install_dir: String,
    #[serde(default)]
    pub size: u64,
    pub url: String,
    #[serde(default)]
    pub upstream_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPackage {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub quantization: String,
    #[serde(default)]
    pub format: String,
    pub filename: String,
    #[serde(default)]
    pub install_dir: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub sha256: Option<String>,
    pub url: String,
    #[serde(default)]
    pub upstream_url: Option<String>,
}

fn default_zip() -> String {
    "zip".to_string()
}

#[derive(Debug, Clone)]
pub struct HostProfile {
    pub platform: String,
    pub gpu_vendor: String, // "nvidia" | "amd" | "intel" | "apple" | "none"
    pub gpu_names: Vec<String>,
    pub cuda_version: Option<(u32, u32)>,
    pub has_nvcuda: bool,
    pub has_vulkan: bool,
    pub amd_rocm_capable: bool,
}

#[derive(Debug, Clone)]
pub struct DownloadPlan {
    pub llama: LlamaPackage,
    pub runtime: Option<RuntimePackage>,
    pub model: ModelPackage,
}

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
    pub detected_platform: String,
    pub detected_gpu: Option<String>,
    pub recommended_llama_label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub component: String, // "manifest" | "llama" | "cudart" | "model" | "extract" | "done" | "error" | "cancelled"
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

        let host = get_host_profile();
        let recommended_llama_label = describe_recommended_backend(host);
        let detected_gpu = if host.gpu_names.is_empty() {
            None
        } else {
            Some(host.gpu_names.join(" / "))
        };

        LocalAssetsStatus {
            install_dir: install_dir.to_string_lossy().to_string(),
            llama_installed,
            llama_path: llama_path.to_string_lossy().to_string(),
            model_installed,
            model_path: model_path.to_string_lossy().to_string(),
            model_found_elsewhere,
            ready: llama_installed && model_installed,
            detected_platform: host.platform.clone(),
            detected_gpu,
            recommended_llama_label,
        }
    }

    pub async fn download_missing(&self, home: &Home, app: &AppHandle) -> Result<(), String> {
        if self.is_running() || self.running.swap(true, Ordering::SeqCst) {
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
        fs::create_dir_all(&llama_dir)
            .map_err(|e| format!("创建目录失败 {}: {e}", llama_dir.display()))?;
        fs::create_dir_all(&models_dir)
            .map_err(|e| format!("创建目录失败 {}: {e}", models_dir.display()))?;

        emit_progress(
            app,
            "manifest",
            "正在获取本机适配的组件清单 (configuration.json)...",
            0,
            0,
            0,
            "downloading",
            None,
        );

        let manifest = fetch_manifest(&client).await?;
        let host = get_host_profile();
        let plan = select_download_plan(&manifest, host)?;

        tracing::info!(
            "Selected download plan for platform={}, gpu_vendor={}, cuda={:?}, vulkan={}: llama={}, runtime={}, model={}",
            host.platform,
            host.gpu_vendor,
            host.cuda_version,
            host.has_vulkan,
            plan.llama.id,
            plan.runtime.as_ref().map(|r| r.id.as_str()).unwrap_or("none"),
            plan.model.id,
        );

        // 1. Download llama.cpp (+ required runtime if any)
        if !status.llama_installed {
            let llama_archive = llama_dir.join(&plan.llama.filename);
            self.download_with_fallback(
                &client,
                &plan.llama.url,
                plan.llama.upstream_url.as_deref(),
                &llama_archive,
                "llama",
                &format!("下载 {}", plan.llama.name),
                app,
            )
            .await?;

            let mut runtime_archive_info: Option<(PathBuf, String)> = None;
            if let Some(ref rt) = plan.runtime {
                let rt_archive = llama_dir.join(&rt.filename);
                self.download_with_fallback(
                    &client,
                    &rt.url,
                    rt.upstream_url.as_deref(),
                    &rt_archive,
                    "cudart",
                    &format!("下载 {}", rt.name),
                    app,
                )
                .await?;
                runtime_archive_info = Some((rt_archive, rt.archive_type.clone()));
            }

            emit_progress(
                app,
                "extract",
                &format!("正在解压 {}...", plan.llama.name),
                0,
                0,
                100,
                "extracting",
                None,
            );

            let llama_dir_c = llama_dir.clone();
            let llama_archive_c = llama_archive.clone();
            let llama_archive_type = plan.llama.archive_type.clone();
            let llama_entrypoint = plan.llama.entrypoint.clone();

            tokio::task::spawn_blocking(move || -> Result<(), String> {
                extract_archive(&llama_archive_c, &llama_archive_type, &llama_dir_c)?;
                let _ = fs::remove_file(&llama_archive_c);

                if let Some((rt_path, rt_type)) = runtime_archive_info {
                    extract_archive(&rt_path, &rt_type, &llama_dir_c)?;
                    let _ = fs::remove_file(&rt_path);
                }

                ensure_executable(&llama_dir_c, &llama_entrypoint);
                Ok(())
            })
            .await
            .map_err(|e| format!("解压线程异常: {e}"))??;
        }

        // 2. Download model if missing
        if !status.model_installed {
            let model_dst = install_models_dir().join(&plan.model.filename);
            self.download_with_fallback(
                &client,
                &plan.model.url,
                plan.model.upstream_url.as_deref(),
                &model_dst,
                "model",
                &format!("下载 {} (ModelScope)", plan.model.name),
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

        emit_progress(
            app,
            "done",
            "下载完成，正在启动本地模型...",
            100,
            100,
            100,
            "done",
            None,
        );
        Ok(())
    }

    async fn download_with_fallback(
        &self,
        client: &reqwest::Client,
        primary_url: &str,
        fallback_url: Option<&str>,
        dst: &Path,
        component: &str,
        label: &str,
        app: &AppHandle,
    ) -> Result<(), String> {
        match self
            .download_file(client, primary_url, dst, component, label, app)
            .await
        {
            Ok(()) => Ok(()),
            Err(primary_err) => {
                if self.cancel.load(Ordering::SeqCst) {
                    return Err(primary_err);
                }
                if let Some(alt) = fallback_url.map(str::trim).filter(|s| !s.is_empty() && *s != primary_url) {
                    tracing::warn!(
                        "Primary download failed for {component} ({primary_url}): {primary_err}; retrying upstream {alt}"
                    );
                    self.download_file(client, alt, dst, component, label, app)
                        .await
                } else {
                    Err(primary_err)
                }
            }
        }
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

async fn fetch_manifest(client: &reqwest::Client) -> Result<AssetsManifest, String> {
    let remote = client
        .get(MANIFEST_URL)
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await;

    if let Ok(resp) = remote {
        if resp.status().is_success() {
            let text = resp
                .text()
                .await
                .map_err(|e| format!("读取远端 configuration.json 失败: {e}"))?;
            return serde_json::from_str::<AssetsManifest>(&text)
                .map_err(|e| format!("解析远端 configuration.json 失败: {e}"));
        }
    }

    // Fallback to local configuration.json beside executable if present
    let local_manifest = app_install_dir().join("configuration.json");
    if local_manifest.exists() {
        let text = fs::read_to_string(&local_manifest)
            .map_err(|e| format!("读取本地 configuration.json 失败: {e}"))?;
        return serde_json::from_str::<AssetsManifest>(&text)
            .map_err(|e| format!("解析本地 configuration.json 失败: {e}"));
    }

    Err(format!("无法获取依赖清单: {MANIFEST_URL}"))
}

pub fn get_host_profile() -> &'static HostProfile {
    HOST_PROFILE_CACHE.get_or_init(detect_host_profile)
}

fn current_platform() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-x86_64"
    }
    #[cfg(all(target_os = "windows", target_arch = "aarch64"))]
    {
        "windows-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "macos-aarch64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "macos-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-x86_64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-aarch64"
    }
    #[cfg(not(any(
        all(target_os = "windows", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
    )))]
    {
        "unknown"
    }
}

fn detect_host_profile() -> HostProfile {
    let platform = current_platform().to_string();

    #[cfg(windows)]
    {
        let sys32 = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("System32");

        let has_nvcuda = sys32.join("nvcuda.dll").exists();
        let has_vulkan = sys32.join("vulkan-1.dll").exists();
        let has_amdhip_sys = fs::read_dir(&sys32)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .starts_with("amdhip64")
            });

        let (nv_names, cuda_version) = probe_nvidia_smi();
        let mut gpu_names = query_windows_gpu_names();
        for n in nv_names {
            if !gpu_names.iter().any(|existing| existing.eq_ignore_ascii_case(&n)) {
                gpu_names.push(n);
            }
        }

        let gpu_vendor = classify_gpu_vendor(&gpu_names, has_nvcuda || cuda_version.is_some());
        let amd_rocm_capable = gpu_vendor == "amd" && (has_amdhip_sys || is_amd_rocm_gpu(&gpu_names));

        HostProfile {
            platform,
            gpu_vendor,
            gpu_names,
            cuda_version,
            has_nvcuda,
            has_vulkan,
            amd_rocm_capable,
        }
    }

    #[cfg(target_os = "macos")]
    {
        let is_arm = cfg!(target_arch = "aarch64") || macos_rosetta_translated();
        let cpu_brand = macos_sysctl_str("machdep.cpu.brand_string");
        let gpu_label = match cpu_brand {
            Some(brand) if is_arm => format!("{brand} (Metal)"),
            Some(brand) => brand,
            None if is_arm => "Apple Silicon (Metal)".to_string(),
            None => "Apple Intel".to_string(),
        };
        HostProfile {
            platform: if is_arm && cfg!(target_arch = "x86_64") {
                "macos-aarch64".to_string()
            } else {
                platform
            },
            gpu_vendor: if is_arm { "apple" } else { "none" }.to_string(),
            gpu_names: vec![gpu_label],
            cuda_version: None,
            has_nvcuda: false,
            has_vulkan: false,
            amd_rocm_capable: false,
        }
    }

    #[cfg(target_os = "linux")]
    {
        let (gpu_names, cuda_version) = probe_nvidia_smi();
        let has_nvcuda = cuda_version.is_some() || Path::new("/dev/nvidia0").exists();
        let has_vulkan = [
            "/usr/lib/x86_64-linux-gnu/libvulkan.so.1",
            "/usr/lib/aarch64-linux-gnu/libvulkan.so.1",
            "/usr/lib64/libvulkan.so.1",
            "/usr/lib/libvulkan.so.1",
        ]
        .iter()
        .any(|p| Path::new(p).exists());

        let drm_vendors = probe_linux_drm_vendors();
        let gpu_vendor = if has_nvcuda || drm_vendors.iter().any(|v| v == "nvidia") {
            "nvidia".to_string()
        } else if drm_vendors.iter().any(|v| v == "amd") {
            "amd".to_string()
        } else if drm_vendors.iter().any(|v| v == "intel") {
            "intel".to_string()
        } else {
            "none".to_string()
        };

        HostProfile {
            platform,
            gpu_vendor,
            gpu_names,
            cuda_version,
            has_nvcuda,
            has_vulkan,
            amd_rocm_capable: false,
        }
    }

    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        HostProfile {
            platform,
            gpu_vendor: "none".to_string(),
            gpu_names: Vec::new(),
            cuda_version: None,
            has_nvcuda: false,
            has_vulkan: false,
            amd_rocm_capable: false,
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_sysctl_str(key: &str) -> Option<String> {
    let out = Command::new("sysctl").args(["-n", key]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

#[cfg(target_os = "macos")]
fn macos_rosetta_translated() -> bool {
    macos_sysctl_str("sysctl.proc_translated").as_deref() == Some("1")
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn classify_gpu_vendor(gpu_names: &[String], nvidia_hint: bool) -> String {
    let joined = gpu_names
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" | ");

    // Prioritize discrete/compute vendor on hybrid laptops: NVIDIA > AMD > Intel
    if nvidia_hint || joined.contains("nvidia") || joined.contains("geforce") || joined.contains("quadro") || joined.contains("rtx") {
        "nvidia".to_string()
    } else if joined.contains("amd") || joined.contains("radeon") || joined.contains("ati ") {
        "amd".to_string()
    } else if joined.contains("intel") || joined.contains("arc") || joined.contains("uhd") || joined.contains("iris") {
        "intel".to_string()
    } else {
        "none".to_string()
    }
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn is_amd_rocm_gpu(gpu_names: &[String]) -> bool {
    gpu_names.iter().any(|name| {
        let lower = name.to_ascii_lowercase();
        if !(lower.contains("amd") || lower.contains("radeon")) {
            return false;
        }
        // RDNA3 / RDNA4 / Workstation discrete GPUs officially targeted by Windows HIP/ROCm
        [
            "rx 7", "rx 9", "7900", "7800", "7700", "7600", "9070", "9060", "w7900", "w7800",
            "w7700", "w7600", "w7500", "radeon pro", "radeon ai pro",
        ]
        .iter()
        .any(|pat| lower.contains(pat))
    })
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn probe_nvidia_smi() -> (Vec<String>, Option<(u32, u32)>) {
    let mut cmd = Command::new("nvidia-smi");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let Ok(out) = cmd.output() else {
        return (Vec::new(), None);
    };
    if !out.status.success() {
        return (Vec::new(), None);
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let cuda_version = parse_cuda_version(&stdout);

    let mut qcmd = Command::new("nvidia-smi");
    qcmd.args(["--query-gpu=name", "--format=csv,noheader"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        qcmd.creation_flags(0x08000000);
    }
    let names = qcmd
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();

    (names, cuda_version)
}

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn parse_cuda_version(smi_output: &str) -> Option<(u32, u32)> {
    let idx = smi_output.find("CUDA Version:")?;
    let rest = &smi_output[idx + "CUDA Version:".len()..];
    let token = rest.split_whitespace().next()?;
    let mut parts = token.split('.');
    let major = parts.next()?.parse::<u32>().ok()?;
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    Some((major, minor))
}

#[cfg(windows)]
fn query_windows_gpu_names() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "(Get-CimInstance Win32_VideoController).Name",
    ]);
    cmd.creation_flags(0x08000000);
    let Ok(out) = cmd.output() else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(target_os = "linux")]
fn probe_linux_drm_vendors() -> Vec<String> {
    let mut vendors = Vec::new();
    let Ok(entries) = fs::read_dir("/sys/class/drm") else {
        return vendors;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !name_str.starts_with("card") || name_str.contains('-') {
            continue;
        }
        let vendor_path = entry.path().join("device/vendor");
        if let Ok(raw) = fs::read_to_string(vendor_path) {
            match raw.trim().to_ascii_lowercase().as_str() {
                "0x10de" => vendors.push("nvidia".to_string()),
                "0x1002" => vendors.push("amd".to_string()),
                "0x8086" => vendors.push("intel".to_string()),
                _ => {}
            }
        }
    }
    vendors
}

fn describe_recommended_backend(host: &HostProfile) -> String {
    match (host.platform.as_str(), host.gpu_vendor.as_str()) {
        ("macos-aarch64", _) => "llama.cpp (Apple Metal)".to_string(),
        ("macos-x86_64", _) => "llama.cpp (Intel Mac 需手动配置)".to_string(),
        ("windows-x86_64", "nvidia") => match host.cuda_version {
            Some((maj, min)) if (maj, min) >= (13, 5) => "llama.cpp (CUDA 13.5)".to_string(),
            Some((maj, min)) if (maj, min) < (12, 4) && host.has_vulkan => "llama.cpp (Vulkan)".to_string(),
            _ => "llama.cpp (CUDA 12.4)".to_string(),
        },
        ("windows-x86_64", "amd") => {
            if host.amd_rocm_capable {
                "llama.cpp (AMD ROCm)".to_string()
            } else if host.has_vulkan {
                "llama.cpp (AMD Vulkan)".to_string()
            } else {
                "llama.cpp (CPU)".to_string()
            }
        }
        ("windows-x86_64", "intel") => {
            if host.has_vulkan {
                "llama.cpp (Intel Vulkan)".to_string()
            } else {
                "llama.cpp (CPU)".to_string()
            }
        }
        ("linux-x86_64", "nvidia") => match host.cuda_version {
            Some((maj, min)) if (maj, min) >= (13, 5) => "llama.cpp (Linux CUDA 13.5)".to_string(),
            Some((maj, min)) if (maj, min) < (12, 8) && host.has_vulkan => "llama.cpp (Linux Vulkan)".to_string(),
            _ => "llama.cpp (Linux CUDA 12.8)".to_string(),
        },
        ("linux-x86_64", "amd") | ("linux-x86_64", "intel") => {
            if host.has_vulkan {
                "llama.cpp (Linux Vulkan)".to_string()
            } else {
                "llama.cpp (Linux CPU)".to_string()
            }
        }
        (_, _) if host.has_vulkan => "llama.cpp (Vulkan)".to_string(),
        _ => "llama.cpp (CPU)".to_string(),
    }
}

pub fn select_download_plan(
    manifest: &AssetsManifest,
    host: &HostProfile,
) -> Result<DownloadPlan, String> {
    let model = if !manifest.defaults.model.is_empty() {
        manifest
            .models
            .iter()
            .find(|m| m.id == manifest.defaults.model)
            .or_else(|| manifest.models.first())
            .cloned()
    } else {
        manifest.models.first().cloned()
    }
    .ok_or_else(|| "configuration.json 中未配置可用模型".to_string())?;

    let platform_map = manifest.defaults.llama_by_platform.get(&host.platform);
    let mut candidate_ids: Vec<String> = Vec::new();
    let mut push_id = |opt: Option<&str>| {
        if let Some(id) = opt {
            if !id.is_empty() && !candidate_ids.iter().any(|x| x == id) {
                candidate_ids.push(id.to_string());
            }
        }
    };

    let map_get = |k: &str| platform_map.and_then(|m| m.get(k)).map(|s| s.as_str());

    match (host.platform.as_str(), host.gpu_vendor.as_str()) {
        ("windows-x86_64", "nvidia") => {
            match host.cuda_version {
                Some((maj, min)) if (maj, min) >= (13, 5) => {
                    push_id(Some("llama-win-cuda-13.5-x64"));
                    push_id(map_get("nvidia"));
                }
                Some((maj, min)) if (maj, min) < (12, 4) => {
                    // Driver too old for CUDA 12.4 runtime: use Vulkan/CPU instead
                    if host.has_vulkan {
                        push_id(map_get("fallback"));
                    }
                    push_id(map_get("cpu"));
                }
                None if !host.has_nvcuda => {
                    if host.has_vulkan {
                        push_id(map_get("fallback"));
                    }
                    push_id(map_get("cpu"));
                }
                _ => {
                    push_id(map_get("nvidia"));
                    push_id(Some("llama-win-cuda-12.4-x64"));
                }
            }
            if host.has_vulkan {
                push_id(map_get("fallback"));
            }
            push_id(map_get("cpu"));
        }
        ("linux-x86_64", "nvidia") => {
            match host.cuda_version {
                Some((maj, min)) if (maj, min) >= (13, 5) => {
                    push_id(Some("llama-ubuntu-cuda-13.5-x64"));
                    push_id(map_get("nvidia"));
                }
                Some((maj, min)) if (maj, min) < (12, 8) => {
                    if host.has_vulkan {
                        push_id(map_get("fallback"));
                    }
                    push_id(map_get("cpu"));
                }
                None if !host.has_nvcuda => {
                    if host.has_vulkan {
                        push_id(map_get("fallback"));
                    }
                    push_id(map_get("cpu"));
                }
                _ => {
                    push_id(map_get("nvidia"));
                    push_id(Some("llama-ubuntu-cuda-12.8-x64"));
                }
            }
            if host.has_vulkan {
                push_id(map_get("fallback"));
            }
            push_id(map_get("cpu"));
        }
        (_, "amd") => {
            if host.amd_rocm_capable {
                push_id(map_get("amd"));
            }
            if host.has_vulkan {
                push_id(map_get("fallback"));
            }
            push_id(map_get("amd"));
            push_id(map_get("cpu"));
        }
        (_, "intel") => {
            if host.has_vulkan {
                push_id(map_get("intel"));
                push_id(map_get("fallback"));
            }
            push_id(map_get("cpu"));
        }
        (_, "apple") => {
            push_id(map_get("apple"));
            push_id(map_get("fallback"));
        }
        _ => {
            if host.has_vulkan {
                push_id(map_get("fallback"));
            }
            push_id(map_get("cpu"));
            push_id(map_get("fallback"));
        }
    }

    let mut selected_llama: Option<LlamaPackage> = None;
    for cid in &candidate_ids {
        if let Some(pkg) = manifest
            .llama
            .iter()
            .find(|p| p.id == *cid && p.platform == host.platform)
        {
            selected_llama = Some(pkg.clone());
            break;
        }
    }

    // Fallback scan over manifest.llama by platform + backend if defaults map had no hit
    if selected_llama.is_none() {
        selected_llama = manifest
            .llama
            .iter()
            .find(|p| p.platform == host.platform && p.gpu_vendor == host.gpu_vendor)
            .or_else(|| {
                if host.has_vulkan {
                    manifest
                        .llama
                        .iter()
                        .find(|p| p.platform == host.platform && p.backend == "vulkan")
                } else {
                    None
                }
            })
            .or_else(|| {
                manifest
                    .llama
                    .iter()
                    .find(|p| p.platform == host.platform && p.backend == "cpu")
            })
            .cloned();
    }

    let llama = selected_llama.ok_or_else(|| {
        format!(
            "当前系统平台 ({}) 在 configuration.json 中暂无可用的预编译 llama.cpp 包，请在设置中手动指定本地 llama-server 路径",
            host.platform
        )
    })?;

    let runtime = match llama.requires_runtime.as_deref() {
        Some(rt_id) if !rt_id.is_empty() => {
            let rt = manifest
                .runtimes
                .iter()
                .find(|r| r.id == rt_id)
                .cloned()
                .ok_or_else(|| format!("configuration.json 缺少依赖运行库定义: {rt_id}"))?;
            Some(rt)
        }
        _ => None,
    };

    Ok(DownloadPlan {
        llama,
        runtime,
        model,
    })
}

fn extract_archive(archive_path: &Path, archive_type: &str, dst_dir: &Path) -> Result<(), String> {
    match archive_type.to_ascii_lowercase().as_str() {
        "zip" => extract_zip(archive_path, dst_dir),
        "tar.gz" | "tgz" => extract_tar_gz(archive_path, dst_dir),
        other => Err(format!("不支持的压缩包格式: {other}")),
    }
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

fn extract_tar_gz(tar_gz_path: &Path, dst_dir: &Path) -> Result<(), String> {
    // First pass: check if all entries share a single top-level directory (e.g., `llama-b13599/...`)
    let f_scan = File::open(tar_gz_path).map_err(|e| format!("打开压缩包失败: {e}"))?;
    let mut scan_archive = Archive::new(GzDecoder::new(f_scan));
    let mut top_dirs: Option<String> = None;
    let mut strip_first = true;

    for entry_res in scan_archive.entries().map_err(|e| format!("读取 tar 失败: {e}"))? {
        let entry = entry_res.map_err(|e| format!("解析 tar 条目失败: {e}"))?;
        let path = entry.path().map_err(|e| e.to_string())?;
        let mut comps = path.components().filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_string()),
            _ => None,
        });
        let Some(first) = comps.next() else {
            continue;
        };
        match &top_dirs {
            None => top_dirs = Some(first),
            Some(prev) if prev == &first => {}
            Some(_) => {
                strip_first = false;
                break;
            }
        }
    }
    if top_dirs.is_none() {
        strip_first = false;
    }

    let f = File::open(tar_gz_path).map_err(|e| format!("打开压缩包失败: {e}"))?;
    let mut archive = Archive::new(GzDecoder::new(f));

    for entry_res in archive.entries().map_err(|e| format!("读取 tar 失败: {e}"))? {
        let mut entry = entry_res.map_err(|e| format!("解析 tar 条目失败: {e}"))?;
        let rel_orig = entry.path().map_err(|e| e.to_string())?.into_owned();
        let mut rel = PathBuf::new();
        let mut skipped = !strip_first;
        for comp in rel_orig.components() {
            match comp {
                Component::Normal(s) => {
                    if !skipped {
                        skipped = true;
                        continue;
                    }
                    rel.push(s);
                }
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err("压缩包包含不安全路径".to_string());
                }
            }
        }
        if rel.as_os_str().is_empty() {
            continue;
        }
        let out_path = dst_dir.join(&rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // Remove stale file or symlink before unpacking so `.dylib` symlinks never fail with EEXIST.
        if !entry.header().entry_type().is_dir() && fs::symlink_metadata(&out_path).is_ok() {
            let _ = fs::remove_file(&out_path);
        }
        entry
            .unpack(&out_path)
            .map_err(|e| format!("解压 {} 失败: {e}", out_path.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn ensure_executable(llama_dir: &Path, entrypoint: &str) {
    use std::os::unix::fs::PermissionsExt;
    let name = if entrypoint.trim().is_empty() {
        "llama-server"
    } else {
        entrypoint
    };
    let exe_path = llama_dir.join(name);
    if let Ok(meta) = fs::metadata(&exe_path) {
        let mut perms = meta.permissions();
        perms.set_mode(perms.mode() | 0o755);
        let _ = fs::set_permissions(&exe_path, perms);
    }
}

#[cfg(not(unix))]
fn ensure_executable(_llama_dir: &Path, _entrypoint: &str) {}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_manifest() -> AssetsManifest {
        let mut win_map = HashMap::new();
        win_map.insert("nvidia".into(), "llama-win-cuda-12.4-x64".into());
        win_map.insert("amd".into(), "llama-win-rocm-10.0-x64".into());
        win_map.insert("intel".into(), "llama-win-vulkan-x64".into());
        win_map.insert("fallback".into(), "llama-win-vulkan-x64".into());
        win_map.insert("cpu".into(), "llama-win-cpu-x64".into());

        let mut win_arm_map = HashMap::new();
        win_arm_map.insert("fallback".into(), "llama-win-vulkan-arm64".into());
        win_arm_map.insert("cpu".into(), "llama-win-cpu-arm64".into());

        let mut mac_map = HashMap::new();
        mac_map.insert("apple".into(), "llama-macos-arm64".into());
        mac_map.insert("fallback".into(), "llama-macos-arm64".into());

        let mut linux_map = HashMap::new();
        linux_map.insert("nvidia".into(), "llama-ubuntu-cuda-12.8-x64".into());
        linux_map.insert("amd".into(), "llama-ubuntu-vulkan-x64".into());
        linux_map.insert("intel".into(), "llama-ubuntu-vulkan-x64".into());
        linux_map.insert("fallback".into(), "llama-ubuntu-vulkan-x64".into());
        linux_map.insert("cpu".into(), "llama-ubuntu-cpu-x64".into());

        let mut by_plat = HashMap::new();
        by_plat.insert("windows-x86_64".into(), win_map);
        by_plat.insert("windows-aarch64".into(), win_arm_map);
        by_plat.insert("macos-aarch64".into(), mac_map);
        by_plat.insert("linux-x86_64".into(), linux_map);

        let mk_llama = |id: &str, plat: &str, vendor: &str, backend: &str, rt: Option<&str>| LlamaPackage {
            id: id.into(),
            name: id.into(),
            version: "b13599".into(),
            platform: plat.into(),
            gpu_vendor: vendor.into(),
            backend: backend.into(),
            filename: format!("{id}.zip"),
            archive_type: if plat.starts_with("windows") { "zip" } else { "tar.gz" }.into(),
            entrypoint: if plat.starts_with("windows") { "llama-server.exe" } else { "llama-server" }.into(),
            install_dir: "bin/llama".into(),
            size: 100,
            requires_runtime: rt.map(|s| s.into()),
            system_requirement: None,
            url: format!("https://example.com/{id}"),
            upstream_url: None,
        };

        let mk_rt = |id: &str, plat: &str| RuntimePackage {
            id: id.into(),
            name: id.into(),
            version: "12".into(),
            llama_tag: "b13599".into(),
            platform: plat.into(),
            gpu_vendor: "nvidia".into(),
            filename: format!("{id}.zip"),
            archive_type: "zip".into(),
            install_dir: "bin/llama".into(),
            size: 100,
            url: format!("https://example.com/{id}"),
            upstream_url: None,
        };

        AssetsManifest {
            schema_version: 1,
            defaults: ManifestDefaults {
                llama: "llama-win-cuda-12.4-x64".into(),
                llama_by_platform: by_plat,
                model: "minicpm5-2b-q4_k_m".into(),
            },
            llama: vec![
                mk_llama("llama-win-cuda-12.4-x64", "windows-x86_64", "nvidia", "cuda-12.4", Some("cudart-win-cuda-12.4-x64")),
                mk_llama("llama-win-cuda-13.5-x64", "windows-x86_64", "nvidia", "cuda-13.5", Some("cudart-win-cuda-13.5-x64")),
                mk_llama("llama-win-rocm-10.0-x64", "windows-x86_64", "amd", "rocm-10.0", None),
                mk_llama("llama-win-vulkan-x64", "windows-x86_64", "any", "vulkan", None),
                mk_llama("llama-win-cpu-x64", "windows-x86_64", "none", "cpu", None),
                mk_llama("llama-win-vulkan-arm64", "windows-aarch64", "any", "vulkan", None),
                mk_llama("llama-win-cpu-arm64", "windows-aarch64", "none", "cpu", None),
                mk_llama("llama-macos-arm64", "macos-aarch64", "apple", "metal", None),
                mk_llama("llama-ubuntu-cuda-12.8-x64", "linux-x86_64", "nvidia", "cuda-12.8", Some("cudart-ubuntu-cuda-12.8-x64")),
                mk_llama("llama-ubuntu-cuda-13.5-x64", "linux-x86_64", "nvidia", "cuda-13.5", Some("cudart-ubuntu-cuda-13.5-x64")),
                mk_llama("llama-ubuntu-vulkan-x64", "linux-x86_64", "any", "vulkan", None),
                mk_llama("llama-ubuntu-cpu-x64", "linux-x86_64", "none", "cpu", None),
            ],
            runtimes: vec![
                mk_rt("cudart-win-cuda-12.4-x64", "windows-x86_64"),
                mk_rt("cudart-win-cuda-13.5-x64", "windows-x86_64"),
                mk_rt("cudart-ubuntu-cuda-12.8-x64", "linux-x86_64"),
                mk_rt("cudart-ubuntu-cuda-13.5-x64", "linux-x86_64"),
            ],
            models: vec![ModelPackage {
                id: "minicpm5-2b-q4_k_m".into(),
                name: "MiniCPM5-2B".into(),
                version: "Q4_K_M".into(),
                quantization: "Q4_K_M".into(),
                format: "gguf".into(),
                filename: MODEL_FILENAME.into(),
                install_dir: "models".into(),
                size: 1561318368,
                sha256: None,
                url: "https://modelscope.cn/models/b1tsmaster/contexta/resolve/master/MiniCPM5-2B-Q4_K_M.gguf".into(),
                upstream_url: None,
            }],
        }
    }

    #[test]
    fn selects_windows_nvidia_cuda_versions() {
        let m = sample_manifest();
        let host_12 = HostProfile {
            platform: "windows-x86_64".into(),
            gpu_vendor: "nvidia".into(),
            gpu_names: vec!["NVIDIA GeForce RTX 4070".into()],
            cuda_version: Some((12, 6)),
            has_nvcuda: true,
            has_vulkan: true,
            amd_rocm_capable: false,
        };
        let p12 = select_download_plan(&m, &host_12).unwrap();
        assert_eq!(p12.llama.id, "llama-win-cuda-12.4-x64");
        assert_eq!(p12.runtime.unwrap().id, "cudart-win-cuda-12.4-x64");

        let host_135 = HostProfile {
            cuda_version: Some((13, 5)),
            ..host_12.clone()
        };
        let p135 = select_download_plan(&m, &host_135).unwrap();
        assert_eq!(p135.llama.id, "llama-win-cuda-13.5-x64");
        assert_eq!(p135.runtime.unwrap().id, "cudart-win-cuda-13.5-x64");

        let host_old = HostProfile {
            cuda_version: Some((11, 8)),
            ..host_12
        };
        let p_old = select_download_plan(&m, &host_old).unwrap();
        assert_eq!(p_old.llama.id, "llama-win-vulkan-x64");
        assert!(p_old.runtime.is_none());
    }

    #[test]
    fn selects_amd_rocm_vs_vulkan_and_intel_and_cpu() {
        let m = sample_manifest();
        let amd_rocm = HostProfile {
            platform: "windows-x86_64".into(),
            gpu_vendor: "amd".into(),
            gpu_names: vec!["AMD Radeon RX 7800 XT".into()],
            cuda_version: None,
            has_nvcuda: false,
            has_vulkan: true,
            amd_rocm_capable: true,
        };
        let p_rocm = select_download_plan(&m, &amd_rocm).unwrap();
        assert_eq!(p_rocm.llama.id, "llama-win-rocm-10.0-x64");
        assert!(p_rocm.runtime.is_none());

        let amd_igpu = HostProfile {
            gpu_names: vec!["AMD Radeon(TM) Graphics".into()],
            amd_rocm_capable: false,
            ..amd_rocm
        };
        assert_eq!(select_download_plan(&m, &amd_igpu).unwrap().llama.id, "llama-win-vulkan-x64");

        let intel = HostProfile {
            platform: "windows-x86_64".into(),
            gpu_vendor: "intel".into(),
            gpu_names: vec!["Intel(R) UHD Graphics".into()],
            cuda_version: None,
            has_nvcuda: false,
            has_vulkan: true,
            amd_rocm_capable: false,
        };
        assert_eq!(select_download_plan(&m, &intel).unwrap().llama.id, "llama-win-vulkan-x64");

        let cpu_only = HostProfile {
            gpu_vendor: "none".into(),
            gpu_names: vec![],
            has_vulkan: false,
            ..intel
        };
        assert_eq!(select_download_plan(&m, &cpu_only).unwrap().llama.id, "llama-win-cpu-x64");
    }

    #[test]
    fn selects_macos_and_linux_and_hybrid_gpu() {
        let m = sample_manifest();
        let mac = HostProfile {
            platform: "macos-aarch64".into(),
            gpu_vendor: "apple".into(),
            gpu_names: vec!["Apple Silicon (Metal)".into()],
            cuda_version: None,
            has_nvcuda: false,
            has_vulkan: false,
            amd_rocm_capable: false,
        };
        let p_mac = select_download_plan(&m, &mac).unwrap();
        assert_eq!(p_mac.llama.id, "llama-macos-arm64");
        assert!(p_mac.runtime.is_none());

        let linux_nv = HostProfile {
            platform: "linux-x86_64".into(),
            gpu_vendor: "nvidia".into(),
            gpu_names: vec!["NVIDIA RTX 4090".into()],
            cuda_version: Some((12, 8)),
            has_nvcuda: true,
            has_vulkan: true,
            amd_rocm_capable: false,
        };
        let p_lnx = select_download_plan(&m, &linux_nv).unwrap();
        assert_eq!(p_lnx.llama.id, "llama-ubuntu-cuda-12.8-x64");
        assert_eq!(p_lnx.runtime.unwrap().id, "cudart-ubuntu-cuda-12.8-x64");

        assert_eq!(
            classify_gpu_vendor(
                &["Intel(R) UHD Graphics".into(), "NVIDIA GeForce RTX 4060 Laptop GPU".into()],
                false
            ),
            "nvidia"
        );
        assert_eq!(parse_cuda_version("| NVIDIA-SMI 560.94   Driver Version: 560.94   CUDA Version: 12.6     |"), Some((12, 6)));
    }
}
