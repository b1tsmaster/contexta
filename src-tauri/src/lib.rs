// 上层接入与桌面宿主（Web IPC / 内置 HTTP MCP / 托盘 / 更新 / 文件监听 / 用例编排）
mod commands;
mod jobs;
mod mcp_http;
mod state;
mod tray;
mod updater;
mod watcher;

// 下层运行时基础设施（SQLite 索引队列 / 本地与云端 LLM 运行时）
mod index_worker;
mod llm;

use contexta_core::config::Config;
use contexta_core::paths::Home;
use tauri::{Manager, RunEvent, WindowEvent};

use crate::index_worker::IndexService;
use crate::jobs::JobQueue;
use crate::llm::download::DownloadManager;
use crate::llm::runtime::LlmRuntime;
use crate::mcp_http::EmbeddedMcpServer;
use crate::state::AppState;
use crate::updater::UpdaterState;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let home = Home::resolve(None).expect("无法解析 Contexta 数据目录");
    let _ = home.ensure_layout();
    let _ = Config::load(&home);

    let log_dir = home.logs_dir();
    let _ = std::fs::create_dir_all(&log_dir);
    let file_appender = tracing_appender::rolling::never(&log_dir, "app.log");
    let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);
    let _ = tracing_subscriber::fmt()
        .with_writer(non_blocking)
        .with_ansi(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let home_for_setup = home.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tray::show_main_window(app);
        }))
        .on_window_event(|window, event| match window.label() {
            "main" => {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
            tray::TRAY_WINDOW_LABEL => {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    tray::hide_tray_window(window.app_handle());
                }
            }
            _ => {}
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            tray::setup_tray(&handle)?;
            let index_svc = IndexService::start(home_for_setup.clone(), handle.clone());
            let llm_rt = LlmRuntime::new(home_for_setup.clone(), handle.clone());
            let downloads = DownloadManager::default();
            let mcp_http = EmbeddedMcpServer::new(
                home_for_setup.clone(),
                index_svc.handle(),
                handle.clone(),
            );
            let updater = UpdaterState::new(handle.clone());
            let explore_sessions = crate::jobs::explore::ExploreSessionStore::default();
            let job_q = JobQueue::spawn(
                home_for_setup.clone(),
                llm_rt.clone(),
                index_svc.clone(),
                explore_sessions.clone(),
                handle.clone(),
            );
            let watcher_handle = watcher::start_watcher(
                home_for_setup.clone(),
                index_svc.clone(),
                job_q.clone(),
                handle.clone(),
            );

            app.manage(AppState {
                home: home_for_setup.clone(),
                index: index_svc,
                llm: llm_rt.clone(),
                downloads: downloads.clone(),
                mcp_http: mcp_http.clone(),
                updater: updater.clone(),
                jobs: job_q,
                explore_sessions,
            });
            app.manage(watcher_handle);

            // Auto-start embedded HTTP MCP server
            let mcp_clone = mcp_http.clone();
            tauri::async_runtime::spawn(async move {
                let _ = mcp_clone.start().await;
            });

            // Check & download updates in the background
            updater.spawn_background_check();

            // Auto-start local LLM only in local mode when assets exist; in cloud mode just sync status.
            let assets = downloads.check_assets(&home_for_setup);
            if let Ok(cfg) = Config::load(&home_for_setup) {
                if cfg.llm.is_cloud() {
                    let rt_clone = llm_rt.clone();
                    let cfg_clone = cfg.clone();
                    tauri::async_runtime::spawn(async move {
                        rt_clone.sync_with_config(&cfg_clone).await;
                    });
                } else if cfg.llm.enabled && cfg.llm.auto_start && assets.ready {
                    let rt_clone = llm_rt.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = rt_clone.start().await {
                            tracing::warn!("Auto-start LLM failed: {e}");
                        }
                    });
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::app::get_app_info,
            commands::app::get_config,
            commands::app::save_config,
            commands::app::updater_status,
            commands::app::check_for_update,
            commands::app::apply_update_and_restart,
            commands::app::exit_app,
            commands::app::show_main_window,
            commands::app::hide_tray_window,
            commands::registry::list_projects,
            commands::registry::create_project,
            commands::registry::rename_project,
            commands::registry::delete_project,
            commands::registry::add_repo,
            commands::registry::get_explore_sessions,
            commands::registry::remove_repo,
            commands::registry::attach_repo,
            commands::registry::detach_repo,
            commands::registry::move_repo_storage,
            commands::registry::reveal_path,
            commands::docs::list_docs,
            commands::docs::read_doc,
            commands::docs::write_doc_raw,
            commands::docs::reveal_doc,
            commands::docs::search,
            commands::docs::import_foundation_files,
            commands::wall::get_wall,
            commands::wall::mark_wall_viewed,
            commands::inbox::list_todos,
            commands::inbox::resolve_todo,
            commands::llm::llm_status,
            commands::llm::llm_start,
            commands::llm::llm_stop,
            commands::llm::llm_test,
            commands::llm::check_local_assets,
            commands::llm::download_local_assets,
            commands::llm::cancel_download,
            commands::llm::import_model_file,
            commands::mcp::get_mcp_snippets,
            commands::mcp::mcp_server_status,
            commands::mcp::mcp_server_start,
            commands::mcp::mcp_server_stop,
            commands::index::index_status,
            commands::index::rebuild_index,
            commands::index::get_related,
            commands::index::open_contextaignore,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application");

    app.run(|app_handle, event| {
        if matches!(event, RunEvent::Exit | RunEvent::ExitRequested { .. }) {
            if let Some(state) = app_handle.try_state::<AppState>() {
                state.llm.force_kill_sync();
                state.index.optimize_sync();
                state.updater.install_patch_on_exit_sync();
            }
        }
    });
}
