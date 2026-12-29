use std::fs::{self, OpenOptions};
use std::io::Write;
use std::net::TcpListener;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use contexta_core::config::Config;
use contexta_core::doc::now_rfc3339;
use contexta_core::fsutil::write_text_atomic;
use contexta_core::llm::{ChatMessage, ChatOptions, LlmClient, RuntimeInfo, RuntimeLlm};
use contexta_core::paths::Home;
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmStatus {
    pub state: String, // "stopped" | "starting" | "ready" | "stopping" | "error"
    pub provider: String, // "local" | "cloud"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

impl Default for LlmStatus {
    fn default() -> Self {
        Self {
            state: "stopped".to_string(),
            provider: "local".to_string(),
            message: None,
            base_url: None,
            version: None,
        }
    }
}

struct Inner {
    status: LlmStatus,
    child: Option<Child>,
    base_url: Option<String>,
    stopping_intentionally: bool,
    restart_count: u32,
    #[cfg(windows)]
    job: Option<win_job::JobHandle>,
}

#[derive(Clone)]
pub struct LlmRuntime {
    home: Home,
    app: AppHandle,
    inner: Arc<Mutex<Inner>>,
}

impl LlmRuntime {
    pub fn new(home: Home, app: AppHandle) -> Self {
        Self {
            home,
            app,
            inner: Arc::new(Mutex::new(Inner {
                status: LlmStatus::default(),
                child: None,
                base_url: None,
                stopping_intentionally: false,
                restart_count: 0,
                #[cfg(windows)]
                job: win_job::JobHandle::new().ok(),
            })),
        }
    }

    pub async fn status(&self) -> LlmStatus {
        let cfg_opt = Config::load(&self.home).ok();
        let mut s = self.inner.lock().await.status.clone();
        if let Some(ref cfg) = cfg_opt {
            if cfg.llm.is_cloud() {
                let url = cfg.llm.remote_base_url.trim();
                let ready = cfg.llm.enabled && !url.is_empty();
                return LlmStatus {
                    state: if ready { "ready" } else { "stopped" }.to_string(),
                    provider: "cloud".to_string(),
                    message: if cfg.llm.enabled && url.is_empty() {
                        Some("请填写云端模型 Base URL".to_string())
                    } else {
                        None
                    },
                    base_url: (!url.is_empty()).then(|| url.to_string()),
                    version: None,
                };
            }
            s.provider = "local".to_string();
            if s.version.is_none() {
                s.version = probe_version(&cfg.llm.llama_server_path);
            }
        }
        s
    }

    pub async fn sync_with_config(&self, cfg: &Config) {
        if cfg.llm.is_cloud() {
            // Stop local child if user switched to cloud mode
            self.stop_inner(true).await;
            let url = cfg.llm.remote_base_url.trim();
            if cfg.llm.enabled && !url.is_empty() {
                self.set_status_with_provider(
                    "ready",
                    "cloud",
                    None,
                    Some(url.to_string()),
                    None,
                )
                .await;
            } else {
                let msg = if cfg.llm.enabled && url.is_empty() {
                    Some("请填写云端模型 Base URL".to_string())
                } else {
                    None
                };
                self.set_status_with_provider(
                    "stopped",
                    "cloud",
                    msg,
                    (!url.is_empty()).then(|| url.to_string()),
                    None,
                )
                .await;
            }
        } else {
            let has_child = { self.inner.lock().await.child.is_some() };
            if !has_child {
                self.set_status_with_provider("stopped", "local", None, None, None)
                    .await;
            }
        }
    }

    pub async fn client(&self) -> Option<LlmClient> {
        if let Ok(cfg) = Config::load(&self.home) {
            if cfg.llm.is_cloud() {
                return LlmClient::from_cloud_config(&cfg.llm).ok().flatten();
            }
        }
        let guard = self.inner.lock().await;
        if guard.status.state != "ready" {
            return None;
        }
        let url = guard.base_url.clone()?;
        LlmClient::new(url).ok()
    }

    pub async fn start(&self) -> Result<(), String> {
        let mut cfg = Config::load(&self.home).map_err(|e| e.to_string())?;
        if cfg.llm.is_cloud() {
            let url = cfg.llm.remote_base_url.trim().to_string();
            if url.is_empty() {
                let msg = "请先填写云端模型 Base URL".to_string();
                self.set_status_with_provider("error", "cloud", Some(msg.clone()), None, None)
                    .await;
                return Err(msg);
            }
            cfg.llm.enabled = true;
            cfg.save(&self.home).map_err(|e| e.to_string())?;
            self.sync_with_config(&cfg).await;
            return Ok(());
        }
        let install_llama = contexta_core::paths::install_llama_exe();
        let install_model = contexta_core::paths::install_default_model_path();

        let server_path = if install_llama.exists() {
            install_llama.to_string_lossy().to_string()
        } else {
            cfg.llm.llama_server_path.trim().to_string()
        };
        let model_path = if install_model.exists() {
            install_model.to_string_lossy().to_string()
        } else {
            cfg.llm.model_path.trim().to_string()
        };

        if server_path.is_empty() || !Path::new(&server_path).exists() {
            let msg = format!("尚未下载 llama-server.exe（安装目录: {}）", install_llama.display());
            self.set_status("error", Some(msg.clone()), None, None).await;
            return Err(msg);
        }
        if model_path.is_empty() || !Path::new(&model_path).exists() {
            let msg = format!("尚未下载模型文件（安装目录: {}）", install_model.display());
            self.set_status("error", Some(msg.clone()), None, None).await;
            return Err(msg);
        }

        // Stop any existing child first
        self.stop_inner(true).await;

        let version = probe_version(&server_path);
        let port = if cfg.llm.port == 0 {
            pick_free_port().map_err(|e| format!("无法分配空闲端口: {e}"))?
        } else {
            cfg.llm.port
        };
        let base_url = format!("http://127.0.0.1:{port}");

        self.set_status("starting", Some("正在启动 llama-server...".into()), Some(base_url.clone()), version.clone())
            .await;

        let log_path = self.home.logs_dir().join("llama.log");
        let _ = fs::create_dir_all(self.home.logs_dir());
        rotate_log_if_needed(&log_path, 10 * 1024 * 1024);

        let log_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("无法打开 llama.log: {e}"))?;
        let log_file_err = log_file
            .try_clone()
            .map_err(|e| format!("无法复制日志文件句柄: {e}"))?;

        let mut cmd = Command::new(&server_path);
        cmd.args([
            "-m",
            &model_path,
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "-c",
            &cfg.llm.ctx_size.to_string(),
            "-ngl",
            &cfg.llm.gpu_layers.to_string(),
            "--jinja",
        ]);
        if cfg.llm.threads > 0 {
            cmd.args(["-t", &cfg.llm.threads.to_string()]);
        }
        for arg in &cfg.llm.extra_args {
            if !arg.trim().is_empty() {
                cmd.arg(arg);
            }
        }
        cmd.stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_file_err))
            .stdin(Stdio::null());

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let msg = format!("启动 llama-server 失败: {e}");
                self.set_status("error", Some(msg.clone()), None, version).await;
                return Err(msg);
            }
        };
        let pid = child.id();

        #[cfg(windows)]
        {
            let guard = self.inner.lock().await;
            if let Some(ref job) = guard.job {
                let _ = job.assign(&child);
            }
        }

        {
            let mut guard = self.inner.lock().await;
            guard.child = Some(child);
            guard.base_url = Some(base_url.clone());
            guard.stopping_intentionally = false;
        }

        // Health poll up to 60s
        let client = LlmClient::new(base_url.clone()).map_err(|e| e.to_string())?;
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut ready = false;

        while Instant::now() < deadline {
            // Check if process exited early
            let exited = {
                let mut guard = self.inner.lock().await;
                if guard.stopping_intentionally {
                    return Ok(());
                }
                if let Some(ref mut c) = guard.child {
                    c.try_wait().ok().flatten().map(|s| s.to_string())
                } else {
                    Some("process missing".to_string())
                }
            };
            if let Some(exit_status) = exited {
                let msg = format!("llama-server 提前退出（{exit_status}），请查看 ~/.contexta/logs/llama.log");
                self.set_status("error", Some(msg.clone()), None, version).await;
                return Err(msg);
            }

            if client.health().await.unwrap_or(false) {
                ready = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        if !ready {
            self.stop_inner(true).await;
            let msg = "llama-server 启动超时（60 秒），请检查日志".to_string();
            self.set_status("error", Some(msg.clone()), None, version).await;
            return Err(msg);
        }

        {
            let guard = self.inner.lock().await;
            if guard.stopping_intentionally {
                return Ok(());
            }
        }

        let model_name = Path::new(&model_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("local")
            .to_string();
        write_runtime_json(&self.home, &base_url, &model_name, pid);

        {
            let mut guard = self.inner.lock().await;
            guard.restart_count = 0;
        }
        self.set_status("ready", None, Some(base_url), version).await;
        self.spawn_watchdog();
        Ok(())
    }

    pub async fn stop(&self) {
        if let Ok(mut cfg) = Config::load(&self.home) {
            if cfg.llm.is_cloud() {
                cfg.llm.enabled = false;
                let _ = cfg.save(&self.home);
                self.sync_with_config(&cfg).await;
                return;
            }
        }
        self.set_status("stopping", None, None, None).await;
        self.stop_inner(true).await;
        self.set_status("stopped", None, None, None).await;
    }

    pub async fn test_chat(&self, prompt: &str) -> Result<String, String> {
        let cfg = Config::load(&self.home).map_err(|e| e.to_string())?;
        let client = if cfg.llm.is_cloud() {
            let url = cfg.llm.remote_base_url.trim();
            if url.is_empty() {
                return Err("请先填写云端模型 Base URL".to_string());
            }
            LlmClient::new_remote(
                url,
                Some(cfg.llm.remote_api_key.clone()),
                Some(cfg.llm.remote_model.clone()),
            )
            .map_err(|e| e.to_string())?
        } else {
            self.client()
                .await
                .ok_or_else(|| "本地模型未就绪，请先启动".to_string())?
        };
        let msgs = vec![
            ChatMessage {
                role: "system".to_string(),
                content: "你是 Contexta 的助手，请用简洁的简体中文回答。".to_string(),
            },
            ChatMessage {
                role: "user".to_string(),
                content: prompt.to_string(),
            },
        ];
        client
            .chat(
                &msgs,
                &ChatOptions {
                    temperature: 0.3,
                    max_tokens: 512,
                    ctx_size: cfg.llm.ctx_size,
                    ..Default::default()
                },
            )
            .await
            .map_err(|e| e.to_string())
    }

    async fn stop_inner(&self, intentional: bool) {
        let child_opt = {
            let mut guard = self.inner.lock().await;
            guard.stopping_intentionally = intentional;
            guard.base_url = None;
            guard.child.take()
        };
        if let Some(mut c) = child_opt {
            let _ = c.kill();
            let _ = c.wait();
        }
        let rp = self.home.runtime_path();
        if rp.exists() {
            let _ = fs::remove_file(rp);
        }
    }

    fn spawn_watchdog(&self) {
        let rt = self.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(2)).await;
                let (crashed, restarts) = {
                    let mut guard = rt.inner.lock().await;
                    if guard.stopping_intentionally || guard.status.state != "ready" {
                        return;
                    }
                    let exited = guard
                        .child
                        .as_mut()
                        .and_then(|c| c.try_wait().ok().flatten())
                        .is_some();
                    if exited {
                        guard.child = None;
                        guard.restart_count += 1;
                        (true, guard.restart_count)
                    } else {
                        (false, guard.restart_count)
                    }
                };
                if crashed {
                    let rp = rt.home.runtime_path();
                    if rp.exists() {
                        let _ = fs::remove_file(rp);
                    }
                    if restarts <= 3 {
                        tracing::warn!("llama-server 异常退出，尝试第 {restarts}/3 次自动重启");
                        let _ = rt.start().await;
                    } else {
                        rt.set_status(
                            "error",
                            Some("llama-server 多次异常退出，已停止自动重启".to_string()),
                            None,
                            None,
                        )
                        .await;
                    }
                    return;
                }
            }
        });
    }

    async fn set_status(
        &self,
        state: &str,
        message: Option<String>,
        base_url: Option<String>,
        version: Option<String>,
    ) {
        self.set_status_with_provider(state, "local", message, base_url, version)
            .await;
    }

    async fn set_status_with_provider(
        &self,
        state: &str,
        provider: &str,
        message: Option<String>,
        base_url: Option<String>,
        version: Option<String>,
    ) {
        let status = {
            let mut guard = self.inner.lock().await;
            let ver = if provider == "local" {
                version.or_else(|| guard.status.version.clone())
            } else {
                None
            };
            let s = LlmStatus {
                state: state.to_string(),
                provider: provider.to_string(),
                message,
                base_url,
                version: ver,
            };
            guard.status = s.clone();
            s
        };
        let _ = self.app.emit("llm://status", status);
    }

    pub fn force_kill_sync(&self) {
        if let Ok(mut guard) = self.inner.try_lock() {
            guard.stopping_intentionally = true;
            if let Some(mut c) = guard.child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
        let rp = self.home.runtime_path();
        if rp.exists() {
            let _ = fs::remove_file(rp);
        }
    }
}

fn pick_free_port() -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    drop(listener);
    Ok(port)
}

fn write_runtime_json(home: &Home, base_url: &str, model: &str, pid: u32) {
    let info = RuntimeInfo {
        llm: Some(RuntimeLlm {
            base_url: base_url.to_string(),
            model: model.to_string(),
            pid,
            app_pid: std::process::id(),
            started: now_rfc3339(),
        }),
    };
    if let Ok(json) = serde_json::to_string_pretty(&info) {
        let _ = write_text_atomic(&home.runtime_path(), &format!("{json}\n"));
    }
}

fn rotate_log_if_needed(path: &Path, max_bytes: u64) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > max_bytes {
            let backup = path.with_extension("log.old");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(path, backup);
            if let Ok(mut f) = fs::File::create(path) {
                let _ = writeln!(f, "--- log rotated at {} ---", now_rfc3339());
            }
        }
    }
}

fn probe_version(server_path: &str) -> Option<String> {
    if server_path.trim().is_empty() || !Path::new(server_path).exists() {
        return None;
    }
    let mut cmd = Command::new(server_path);
    cmd.arg("--version");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().ok()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let combined = format!("{stdout}\n{stderr}");
    combined
        .lines()
        .find(|l| !l.trim().is_empty())
        .map(|s| s.trim().to_string())
}

#[cfg(windows)]
mod win_job {
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    pub struct JobHandle(HANDLE);
    unsafe impl Send for JobHandle {}
    unsafe impl Sync for JobHandle {}

    impl JobHandle {
        pub fn new() -> Result<Self, String> {
            unsafe {
                let h = CreateJobObjectW(None, None).map_err(|e| e.to_string())?;
                let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    h,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
                .map_err(|e| e.to_string())?;
                Ok(Self(h))
            }
        }

        pub fn assign(&self, child: &Child) -> Result<(), String> {
            unsafe {
                let raw = HANDLE(child.as_raw_handle());
                AssignProcessToJobObject(self.0, raw).map_err(|e| e.to_string())
            }
        }
    }

    impl Drop for JobHandle {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}
