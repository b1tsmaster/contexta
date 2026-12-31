use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager};

pub const TRAY_WINDOW_LABEL: &str = "tray";

#[cfg(not(target_os = "macos"))]
const TRAY_WIN_WIDTH: f64 = 264.0;
#[cfg(not(target_os = "macos"))]
const TRAY_WIN_HEIGHT: f64 = 216.0;
#[cfg(not(target_os = "macos"))]
const HIDE_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(250);

#[cfg(not(target_os = "macos"))]
pub struct TrayState {
    visible: std::sync::atomic::AtomicBool,
    last_hidden_at: std::sync::Mutex<Option<std::time::Instant>>,
}

#[cfg(not(target_os = "macos"))]
impl TrayState {
    fn new() -> Self {
        Self {
            visible: std::sync::atomic::AtomicBool::new(false),
            last_hidden_at: std::sync::Mutex::new(None),
        }
    }

    fn is_visible(&self) -> bool {
        self.visible.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn mark_visible(&self) {
        self.visible.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    fn mark_hidden(&self) -> bool {
        let was_visible = self
            .visible
            .swap(false, std::sync::atomic::Ordering::SeqCst);
        if was_visible {
            if let Ok(mut g) = self.last_hidden_at.lock() {
                *g = Some(std::time::Instant::now());
            }
        }
        was_visible
    }

    fn recently_hidden(&self) -> bool {
        self.last_hidden_at
            .lock()
            .ok()
            .and_then(|g| *g)
            .is_some_and(|t| t.elapsed() < HIDE_DEBOUNCE)
    }
}

pub fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn hide_tray_window(app: &AppHandle) {
    #[cfg(not(target_os = "macos"))]
    {
        let was_visible = app
            .try_state::<TrayState>()
            .is_some_and(|state| state.mark_hidden());

        if let Some(window) = app.get_webview_window(TRAY_WINDOW_LABEL) {
            if was_visible || window.is_visible().unwrap_or(false) {
                #[cfg(windows)]
                win_tray::hide_no_activate(&window);
                #[cfg(not(windows))]
                let _ = window.hide();
            }
        }
    }
    #[cfg(target_os = "macos")]
    let _ = app;
}

#[cfg(not(target_os = "macos"))]
fn toggle_tray_window(
    app: &AppHandle,
    click_pos: tauri::PhysicalPosition<f64>,
    icon_rect: tauri::Rect,
) {
    use tauri::Emitter;

    let Some(window) = app.get_webview_window(TRAY_WINDOW_LABEL) else {
        return;
    };

    let Some(state) = app.try_state::<TrayState>() else {
        return;
    };

    if state.is_visible() {
        hide_tray_window(app);
        return;
    }

    if state.recently_hidden() {
        return;
    }

    let (x, y) = compute_tray_window_pos(&window, click_pos, icon_rect);
    state.mark_visible();

    #[cfg(windows)]
    win_tray::show_no_activate(&window, x, y);

    #[cfg(not(windows))]
    {
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
        let _ = window.show();
    }

    let _ = app.emit("tray://opened", ());

    #[cfg(windows)]
    spawn_outside_click_watcher(app.clone());
}

#[cfg(not(target_os = "macos"))]
fn compute_tray_window_pos(
    window: &tauri::WebviewWindow,
    click_pos: tauri::PhysicalPosition<f64>,
    icon_rect: tauri::Rect,
) -> (i32, i32) {
    let monitor = find_monitor(window, click_pos);
    let scale = monitor
        .as_ref()
        .map(|m| m.scale_factor())
        .or_else(|| window.scale_factor().ok())
        .unwrap_or(1.0);

    let win_w = TRAY_WIN_WIDTH * scale;
    let win_h = TRAY_WIN_HEIGHT * scale;
    let margin = 8.0 * scale;

    let rect_pos = icon_rect.position.to_physical::<f64>(scale);
    let rect_size = icon_rect.size.to_physical::<f64>(scale);
    let has_rect = rect_size.width > 0.0 && rect_size.height > 0.0;

    let (anchor_cx, anchor_top, anchor_bottom) = if has_rect {
        (
            rect_pos.x + rect_size.width / 2.0,
            rect_pos.y,
            rect_pos.y + rect_size.height,
        )
    } else {
        (click_pos.x, click_pos.y, click_pos.y)
    };

    let mut x = anchor_cx - win_w / 2.0;
    let mut y = anchor_top - win_h - margin;

    if let Some(m) = monitor {
        let mp = m.position();
        let ms = m.size();
        let left = mp.x as f64;
        let top = mp.y as f64;
        let right = left + ms.width as f64;
        let bottom = top + ms.height as f64;
        let mid_y = top + ms.height as f64 / 2.0;

        // If tray icon sits in the upper half (top taskbar), place popup below it.
        if anchor_top < mid_y {
            y = anchor_bottom + margin;
        }

        x = x.clamp(left + margin, (right - win_w - margin).max(left + margin));
        y = y.clamp(top + margin, (bottom - win_h - margin).max(top + margin));
    }

    (x.round() as i32, y.round() as i32)
}

#[cfg(not(target_os = "macos"))]
fn find_monitor(
    window: &tauri::WebviewWindow,
    pt: tauri::PhysicalPosition<f64>,
) -> Option<tauri::Monitor> {
    if let Ok(monitors) = window.available_monitors() {
        for m in monitors {
            let p = m.position();
            let s = m.size();
            let left = p.x as f64;
            let top = p.y as f64;
            if pt.x >= left
                && pt.x < left + s.width as f64
                && pt.y >= top
                && pt.y < top + s.height as f64
            {
                return Some(m);
            }
        }
    }
    window.primary_monitor().ok().flatten()
}

#[cfg(windows)]
fn spawn_outside_click_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut prev_mouse_down = win_tray::any_mouse_button_down();
        let mut prev_esc_down = win_tray::esc_key_down();

        loop {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;

            let still_visible = app
                .try_state::<TrayState>()
                .is_some_and(|s| s.is_visible());
            if !still_visible {
                return;
            }

            let esc_down = win_tray::esc_key_down();
            if esc_down && !prev_esc_down {
                hide_tray_window(&app);
                return;
            }
            prev_esc_down = esc_down;

            let mouse_down = win_tray::any_mouse_button_down();
            if mouse_down && !prev_mouse_down {
                if let Some(window) = app.get_webview_window(TRAY_WINDOW_LABEL) {
                    if !win_tray::cursor_inside_window(&window) {
                        hide_tray_window(&app);
                        return;
                    }
                }
            }
            prev_mouse_down = mouse_down;
        }
    });
}

#[cfg(windows)]
mod win_tray {
    use tauri::WebviewWindow;
    use windows::Win32::Foundation::{HWND, POINT, RECT};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetWindowLongPtrW, GetWindowRect, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, GWL_EXSTYLE, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    };

    fn to_hwnd(window: &WebviewWindow) -> Option<HWND> {
        let raw = window.hwnd().ok()?;
        Some(HWND(raw.0 as *mut _))
    }

    pub fn apply_no_activate(window: &WebviewWindow) {
        let Some(hwnd) = to_hwnd(window) else {
            return;
        };
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            let target = ex | (WS_EX_NOACTIVATE.0 as isize) | (WS_EX_TOOLWINDOW.0 as isize);
            if target != ex {
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, target);
            }
        }
    }

    pub fn show_no_activate(window: &WebviewWindow, x: i32, y: i32) {
        let Some(hwnd) = to_hwnd(window) else {
            return;
        };
        apply_no_activate(window);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }

    pub fn hide_no_activate(window: &WebviewWindow) {
        let Some(hwnd) = to_hwnd(window) else {
            return;
        };
        unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }

    pub fn any_mouse_button_down() -> bool {
        unsafe {
            (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(VK_MBUTTON.0 as i32) as u16 & 0x8000) != 0
        }
    }

    pub fn esc_key_down() -> bool {
        unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 }
    }

    pub fn cursor_inside_window(window: &WebviewWindow) -> bool {
        let Some(hwnd) = to_hwnd(window) else {
            return false;
        };
        unsafe {
            let mut pt = POINT::default();
            let mut rect = RECT::default();
            if GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rect).is_err() {
                return false;
            }
            pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
        }
    }
}

#[cfg(target_os = "macos")]
mod mac_tray {
    use contexta_core::config::Config;
    use contexta_core::paths::Home;
    use tauri::menu::{CheckMenuItem, Menu, MenuBuilder, MenuItem, PredefinedMenuItem};
    use tauri::{AppHandle, Listener, Manager, Wry};

    use crate::mcp_http::McpServerStatus;
    use crate::state::AppState;

    const ID_MCP: &str = "tray-mcp";
    const ID_LLM: &str = "tray-llm";
    const ID_SHOW: &str = "tray-show";
    const ID_QUIT: &str = "tray-quit";

    pub struct MacTrayMenu {
        mcp_item: CheckMenuItem<Wry>,
        llm_item: CheckMenuItem<Wry>,
    }

    fn format_mcp_text(running: bool, url: Option<&str>, message: Option<&str>) -> String {
        if running {
            let port = url
                .and_then(|u| u.rsplit(':').next())
                .and_then(|rest| rest.split('/').next())
                .unwrap_or("47315");
            format!("MCP 服务 · 运行中 (:{port})")
        } else if message.is_some() {
            "MCP 服务 · 启动失败".to_string()
        } else {
            "MCP 服务 · 已停止".to_string()
        }
    }

    fn format_llm_text(state: &str, provider: &str) -> String {
        let title = if provider == "cloud" {
            "云端模型"
        } else {
            "本地模型"
        };
        let sub = match state {
            "ready" => {
                if provider == "cloud" {
                    "已启用"
                } else {
                    "运行中"
                }
            }
            "starting" => "启动中…",
            "stopping" => "停止中…",
            "error" => "异常，已停止",
            _ => "已停止",
        };
        format!("{title} · {sub}")
    }

    fn apply_mcp_state(item: &CheckMenuItem<Wry>, status: &McpServerStatus) {
        let _ = item.set_checked(status.running);
        let _ = item.set_text(format_mcp_text(
            status.running,
            status.url.as_deref(),
            status.message.as_deref(),
        ));
    }

    fn apply_llm_state(item: &CheckMenuItem<Wry>, state: &str, provider: &str) {
        let checked = state == "ready";
        let _ = item.set_checked(checked);
        let _ = item.set_enabled(state != "stopping");
        let _ = item.set_text(format_llm_text(state, provider));
    }

    pub fn build_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
        let initial_provider = Home::resolve(None)
            .ok()
            .and_then(|h| Config::load(&h).ok())
            .filter(|c| c.llm.is_cloud())
            .map(|_| "cloud")
            .unwrap_or("local");

        let mcp_item = CheckMenuItem::with_id(
            app,
            ID_MCP,
            format_mcp_text(false, None, None),
            true,
            false,
            None::<&str>,
        )?;
        let llm_item = CheckMenuItem::with_id(
            app,
            ID_LLM,
            format_llm_text("stopped", initial_provider),
            true,
            false,
            None::<&str>,
        )?;
        let show_item = MenuItem::with_id(app, ID_SHOW, "显示主窗口", true, None::<&str>)?;
        let quit_item = MenuItem::with_id(app, ID_QUIT, "退出", true, None::<&str>)?;

        let menu = MenuBuilder::new(app)
            .item(&mcp_item)
            .item(&llm_item)
            .item(&PredefinedMenuItem::separator(app)?)
            .item(&show_item)
            .item(&PredefinedMenuItem::separator(app)?)
            .item(&quit_item)
            .build()?;

        app.manage(MacTrayMenu {
            mcp_item: mcp_item.clone(),
            llm_item: llm_item.clone(),
        });

        let mcp_for_ev = mcp_item.clone();
        app.listen("mcp://status", move |event| {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(event.payload()) {
                let running = v.get("running").and_then(|x| x.as_bool()).unwrap_or(false);
                let url = v.get("url").and_then(|x| x.as_str()).map(str::to_string);
                let message = v
                    .get("message")
                    .and_then(|x| x.as_str())
                    .map(str::to_string);
                let _ = mcp_for_ev.set_checked(running);
                let _ = mcp_for_ev.set_text(format_mcp_text(
                    running,
                    url.as_deref(),
                    message.as_deref(),
                ));
            }
        });

        let llm_for_ev = llm_item.clone();
        app.listen("llm://status", move |event| {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(event.payload()) {
                let state = v
                    .get("state")
                    .and_then(|x| x.as_str())
                    .unwrap_or("stopped");
                let provider = v
                    .get("provider")
                    .and_then(|x| x.as_str())
                    .unwrap_or("local");
                apply_llm_state(&llm_for_ev, state, provider);
            }
        });

        Ok(menu)
    }

    pub fn handle_menu_event(app: &AppHandle, id: &str) {
        match id {
            ID_SHOW => super::show_main_window(app),
            ID_QUIT => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.llm.force_kill_sync();
                }
                app.exit(0);
            }
            ID_MCP => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    let menu_state = app.try_state::<MacTrayMenu>();
                    let current = state.mcp_http.status().await;

                    if current.running {
                        if let Some(ref m) = menu_state {
                            let _ = m.mcp_item.set_enabled(false);
                            let _ = m.mcp_item.set_text("MCP 服务 · 停止中…");
                        }
                        state.mcp_http.stop().await;
                    } else {
                        if let Some(ref m) = menu_state {
                            let _ = m.mcp_item.set_enabled(false);
                            let _ = m.mcp_item.set_text("MCP 服务 · 启动中…");
                        }
                        if let Err(err) = state.mcp_http.start().await {
                            tracing::warn!("Tray start MCP failed: {err}");
                        }
                    }

                    let latest = state.mcp_http.status().await;
                    if let Some(ref m) = menu_state {
                        let _ = m.mcp_item.set_enabled(true);
                        apply_mcp_state(&m.mcp_item, &latest);
                    }
                });
            }
            ID_LLM => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    let menu_state = app.try_state::<MacTrayMenu>();
                    let current = state.llm.status().await;
                    if current.state == "stopping" {
                        return;
                    }
                    if current.state == "ready" || current.state == "starting" {
                        state.llm.stop().await;
                    } else {
                        let assets = state.downloads.check_assets(&state.home);
                        let is_cloud = contexta_core::config::Config::load(&state.home)
                            .ok()
                            .is_some_and(|c| c.llm.is_cloud());
                        if !is_cloud && !assets.ready {
                            if let Some(ref m) = menu_state {
                                let _ = m.llm_item.set_enabled(false);
                                let _ = m.llm_item.set_text("本地模型 · 正在下载…");
                            }
                            if let Err(err) = state.downloads.download_missing(&state.home, &app).await {
                                tracing::warn!("Tray download local assets failed: {err}");
                                if let Some(ref m) = menu_state {
                                    let _ = m.llm_item.set_enabled(true);
                                    let _ = m.llm_item.set_text("本地模型 · 下载失败");
                                }
                                return;
                            }
                            if let Some(ref m) = menu_state {
                                let _ = m.llm_item.set_enabled(true);
                            }
                        }
                        if let Err(err) = state.llm.start().await {
                            tracing::warn!("Tray start LLM failed: {err}");
                        }
                    }

                    let latest = state.llm.status().await;
                    if let Some(ref m) = menu_state {
                        apply_llm_state(&m.llm_item, &latest.state, &latest.provider);
                    }
                });
            }
            _ => {}
        }
    }
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    #[cfg(not(target_os = "macos"))]
    {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        use tauri::{WebviewUrl, WebviewWindowBuilder};

        app.manage(TrayState::new());

        let _tray_window = WebviewWindowBuilder::new(
            app,
            TRAY_WINDOW_LABEL,
            WebviewUrl::App("index.html".into()),
        )
        .title("Contexta Tray")
        .inner_size(TRAY_WIN_WIDTH, TRAY_WIN_HEIGHT)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .focused(false)
        .initialization_script("window.__CONTEXTA_TRAY__ = true;")
        .build()?;

        #[cfg(windows)]
        win_tray::apply_no_activate(&_tray_window);

        let mut builder = TrayIconBuilder::with_id("main-tray")
            .tooltip("Contexta")
            .on_tray_icon_event(|tray, event| match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
                | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => {
                    let app = tray.app_handle();
                    hide_tray_window(app);
                    show_main_window(app);
                }
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    position,
                    rect,
                    ..
                } => {
                    toggle_tray_window(tray.app_handle(), position, rect);
                }
                _ => {}
            });

        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(icon.clone());
        }

        builder.build(app)?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let menu = mac_tray::build_menu(app)?;
        let builder = TrayIconBuilder::with_id("main-tray")
            .tooltip("Contexta")
            .icon_templated(tauri::include_image!("icons/tray-logo.png"))
            .menu(&menu)
            .show_menu_on_left_click(true)
            .on_menu_event(|app, event| {
                mac_tray::handle_menu_event(app, event.id().as_ref());
            });

        builder.build(app)?;
        Ok(())
    }
}
