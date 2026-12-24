use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, Monitor, PhysicalPosition, Rect, WebviewUrl, WebviewWindowBuilder,
};

pub const TRAY_WINDOW_LABEL: &str = "tray";
const TRAY_WIN_WIDTH: f64 = 264.0;
const TRAY_WIN_HEIGHT: f64 = 216.0;
const HIDE_DEBOUNCE: Duration = Duration::from_millis(250);

pub struct TrayState {
    visible: AtomicBool,
    last_hidden_at: Mutex<Option<Instant>>,
}

impl TrayState {
    fn new() -> Self {
        Self {
            visible: AtomicBool::new(false),
            last_hidden_at: Mutex::new(None),
        }
    }

    fn is_visible(&self) -> bool {
        self.visible.load(Ordering::SeqCst)
    }

    fn mark_visible(&self) {
        self.visible.store(true, Ordering::SeqCst);
    }

    fn mark_hidden(&self) -> bool {
        let was_visible = self.visible.swap(false, Ordering::SeqCst);
        if was_visible {
            if let Ok(mut g) = self.last_hidden_at.lock() {
                *g = Some(Instant::now());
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

fn toggle_tray_window(app: &AppHandle, click_pos: PhysicalPosition<f64>, icon_rect: Rect) {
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
        let _ = window.set_position(PhysicalPosition::new(x, y));
        let _ = window.show();
    }

    let _ = app.emit("tray://opened", ());

    #[cfg(windows)]
    spawn_outside_click_watcher(app.clone());
}

fn compute_tray_window_pos(
    window: &tauri::WebviewWindow,
    click_pos: PhysicalPosition<f64>,
    icon_rect: Rect,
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

fn find_monitor(window: &tauri::WebviewWindow, pt: PhysicalPosition<f64>) -> Option<Monitor> {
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
            tokio::time::sleep(Duration::from_millis(25)).await;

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

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    app.manage(TrayState::new());

    let tray_window = WebviewWindowBuilder::new(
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
    win_tray::apply_no_activate(&tray_window);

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
