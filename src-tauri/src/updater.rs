use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::{Update, UpdaterExt};
use tokio::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateKind {
    None,
    Patch,
    Minor,
    Major,
}

/// Compare two semver strings (`X.Y.Z`, ignoring optional leading `v` and prerelease/build tags).
pub fn classify_update(current: &str, latest: &str) -> UpdateKind {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let s = s.trim().trim_start_matches('v');
        let core = s.split(['-', '+']).next()?;
        let mut it = core.split('.');
        let major = it.next()?.parse().ok()?;
        let minor = it.next()?.parse().ok()?;
        let patch = it.next()?.parse().ok()?;
        Some((major, minor, patch))
    };

    let (Some(c), Some(l)) = (parse(current), parse(latest)) else {
        return UpdateKind::None;
    };
    if l <= c {
        return UpdateKind::None;
    }
    if l.0 > c.0 {
        UpdateKind::Major
    } else if l.1 > c.1 {
        UpdateKind::Minor
    } else {
        UpdateKind::Patch
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub state: String, // "idle" | "checking" | "downloading" | "ready" | "up_to_date" | "error"
    pub kind: UpdateKind,
    pub current_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Default for UpdateInfo {
    fn default() -> Self {
        Self {
            state: "idle".to_string(),
            kind: UpdateKind::None,
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            new_version: None,
            body: None,
            message: None,
        }
    }
}

struct StagedUpdate {
    update: Update,
    bytes: Vec<u8>,
    kind: UpdateKind,
}

#[derive(Clone)]
pub struct UpdaterState {
    app: AppHandle,
    info: Arc<Mutex<UpdateInfo>>,
    staged: Arc<Mutex<Option<StagedUpdate>>>,
}

impl UpdaterState {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            info: Arc::new(Mutex::new(UpdateInfo::default())),
            staged: Arc::new(Mutex::new(None)),
        }
    }

    pub async fn status(&self) -> UpdateInfo {
        self.info.lock().await.clone()
    }

    pub fn spawn_background_check(&self) {
        let me = self.clone();
        tauri::async_runtime::spawn(async move {
            // Give the main window a few seconds to render cleanly first
            tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            let _ = me.check_and_download(false).await;
        });
    }

    pub async fn check_and_download(&self, manual: bool) -> Result<UpdateInfo, String> {
        let current = env!("CARGO_PKG_VERSION").to_string();
        self.set_info(UpdateInfo {
            state: "checking".to_string(),
            kind: UpdateKind::None,
            current_version: current.clone(),
            ..Default::default()
        })
        .await;

        let updater = match self.app.updater() {
            Ok(u) => u,
            Err(e) => {
                let msg = format!("更新器未配置或不可用: {e}");
                if !manual {
                    tracing::info!("Background update check skipped: {msg}");
                }
                let info = UpdateInfo {
                    state: "error".to_string(),
                    current_version: current,
                    message: Some(msg.clone()),
                    ..Default::default()
                };
                self.set_info(info).await;
                return Err(msg);
            }
        };

        let update = match updater.check().await {
            Ok(Some(u)) => u,
            Ok(None) => {
                let info = UpdateInfo {
                    state: "up_to_date".to_string(),
                    kind: UpdateKind::None,
                    current_version: current,
                    ..Default::default()
                };
                self.set_info(info.clone()).await;
                return Ok(info);
            }
            Err(e) => {
                let msg = format!("检查更新失败: {e}");
                if !manual {
                    tracing::warn!("{msg}");
                }
                let info = UpdateInfo {
                    state: "error".to_string(),
                    current_version: current,
                    message: Some(msg.clone()),
                    ..Default::default()
                };
                self.set_info(info).await;
                return Err(msg);
            }
        };

        let latest = update.version.clone();
        let kind = classify_update(&current, &latest);
        if kind == UpdateKind::None {
            let info = UpdateInfo {
                state: "up_to_date".to_string(),
                kind: UpdateKind::None,
                current_version: current,
                ..Default::default()
            };
            self.set_info(info.clone()).await;
            return Ok(info);
        }

        let body = update.body.clone();
        self.set_info(UpdateInfo {
            state: "downloading".to_string(),
            kind: kind.clone(),
            current_version: current.clone(),
            new_version: Some(latest.clone()),
            body: body.clone(),
            message: None,
        })
        .await;

        tracing::info!("Downloading {kind:?} update {current} -> {latest} in background");
        let bytes = match update.download(|_, _| {}, || {}).await {
            Ok(b) => b,
            Err(e) => {
                let msg = format!("下载更新失败: {e}");
                tracing::warn!("{msg}");
                let info = UpdateInfo {
                    state: "error".to_string(),
                    kind,
                    current_version: current,
                    new_version: Some(latest),
                    body,
                    message: Some(msg.clone()),
                };
                self.set_info(info).await;
                return Err(msg);
            }
        };

        *self.staged.lock().await = Some(StagedUpdate {
            update,
            bytes,
            kind: kind.clone(),
        });

        let ready_info = UpdateInfo {
            state: "ready".to_string(),
            kind: kind.clone(),
            current_version: current,
            new_version: Some(latest),
            body,
            message: None,
        };
        self.set_info(ready_info.clone()).await;

        // Emit ready event so frontend shows the appropriate modal for minor/major
        let _ = self.app.emit("updater://ready", ready_info.clone());
        Ok(ready_info)
    }

    pub async fn install_and_restart(&self) -> Result<(), String> {
        let staged = self
            .staged
            .lock()
            .await
            .take()
            .ok_or_else(|| "没有已下载待安装的更新".to_string())?;
        staged
            .update
            .install(staged.bytes)
            .map_err(|e| format!("安装更新失败: {e}"))?;
        self.app.restart();
    }

    /// If a patch update was silently downloaded, install it when the app closes
    /// so the next launch starts the new version automatically.
    pub fn install_patch_on_exit_sync(&self) {
        if let Ok(mut guard) = self.staged.try_lock() {
            if let Some(staged) = guard.as_ref() {
                if staged.kind == UpdateKind::Patch {
                    if let Some(s) = guard.take() {
                        tracing::info!("Installing staged patch update {} on exit", s.update.version);
                        if let Err(e) = s.update.install(s.bytes) {
                            tracing::error!("Failed to install patch update on exit: {e}");
                        }
                    }
                }
            }
        }
    }

    async fn set_info(&self, info: UpdateInfo) {
        *self.info.lock().await = info.clone();
        let _ = self.app.emit("updater://status", info);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_classification() {
        assert_eq!(classify_update("1.1.0", "1.1.1"), UpdateKind::Patch);
        assert_eq!(classify_update("1.1.0", "1.2.0"), UpdateKind::Minor);
        assert_eq!(classify_update("1.1.0", "2.0.0"), UpdateKind::Major);
        assert_eq!(classify_update("v1.1.0", "v1.1.0"), UpdateKind::None);
        assert_eq!(classify_update("1.2.0", "1.1.9"), UpdateKind::None);
    }
}
