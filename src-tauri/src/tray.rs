use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

use crate::window_state::{
    restore_window_state, WindowStateTracker, DEFAULT_WINDOW_HEIGHT, DEFAULT_WINDOW_WIDTH,
};

pub const MAIN_TRAY_ID: &str = "main-tray";

struct TrayItems {
    show: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

pub struct DesktopRuntimeState {
    pub close_to_tray: AtomicBool,
    pub explicit_quit: AtomicBool,
    pub compact_header: AtomicBool,
    pub data_dir: PathBuf,
    pub tracker: WindowStateTracker,
    tray_items: Mutex<Option<TrayItems>>,
}

impl DesktopRuntimeState {
    pub fn new(close_to_tray: bool, data_dir: PathBuf, tracker: WindowStateTracker) -> Self {
        Self {
            close_to_tray: AtomicBool::new(close_to_tray),
            explicit_quit: AtomicBool::new(false),
            compact_header: AtomicBool::new(false),
            data_dir,
            tracker,
            tray_items: Mutex::new(None),
        }
    }
}

pub fn localized_tray_labels(language: &str) -> (&'static str, &'static str) {
    if language.trim().to_ascii_lowercase().starts_with("zh") {
        ("打开 Antigravity Hub", "退出 Antigravity Hub")
    } else {
        ("Open Antigravity Hub", "Quit Antigravity Hub")
    }
}

pub fn setup_tray(app: &AppHandle, initial_visible: bool) -> tauri::Result<()> {
    let show_item =
        MenuItem::with_id(app, "tray_show", "打开 Antigravity Hub", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item =
        MenuItem::with_id(app, "tray_quit", "退出 Antigravity Hub", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show_item, &sep, &quit_item])?;

    if let Some(runtime) = app.try_state::<DesktopRuntimeState>() {
        if let Ok(mut guard) = runtime.tray_items.lock() {
            *guard = Some(TrayItems {
                show: show_item,
                quit: quit_item,
            });
        }
    }

    let raw_icon = Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;
    #[cfg(windows)]
    let icon = {
        let size = windows_tray_icon_size();
        let tinted = tint_tray_template(
            raw_icon.rgba(),
            raw_icon.width(),
            raw_icon.height(),
            windows_taskbar_is_light(),
            size,
        );
        Image::new_owned(tinted, size as u32, size as u32)
    };
    #[cfg(not(windows))]
    let icon = raw_icon;

    let builder = TrayIconBuilder::with_id(MAIN_TRAY_ID)
        .icon(icon)
        .tooltip("Antigravity Hub")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "tray_show" => open_or_focus_main_window(app),
            "tray_quit" => request_explicit_quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                open_or_focus_main_window(tray.app_handle());
            }
        });

    #[cfg(target_os = "macos")]
    let builder = builder.icon_as_template(true);

    let tray = builder.build(app)?;
    let _ = tray.set_visible(initial_visible);

    #[cfg(windows)]
    {
        let handle = app.clone();
        watch_windows_taskbar_theme(move || {
            let h = handle.clone();
            let _ = handle.run_on_main_thread(move || {
                if let (Ok(raw), Some(tray)) = (
                    Image::from_bytes(include_bytes!("../icons/tray-template.png")),
                    h.tray_by_id(MAIN_TRAY_ID),
                ) {
                    let size = windows_tray_icon_size();
                    let tinted = tint_tray_template(
                        raw.rgba(),
                        raw.width(),
                        raw.height(),
                        windows_taskbar_is_light(),
                        size,
                    );
                    let _ = tray.set_icon(Some(Image::new_owned(
                        tinted,
                        size as u32,
                        size as u32,
                    )));
                }
            });
        });
    }
    Ok(())
}

pub fn sync_tray_preference(app: &AppHandle, close_to_tray: bool) {
    if let Some(runtime) = app.try_state::<DesktopRuntimeState>() {
        runtime.close_to_tray.store(close_to_tray, Ordering::SeqCst);
    }
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id(MAIN_TRAY_ID) {
            let _ = tray.set_visible(close_to_tray);
        }
    });
}

pub fn set_tray_language(app: &AppHandle, language: &str) {
    let (show_label, quit_label) = localized_tray_labels(language);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(runtime) = handle.try_state::<DesktopRuntimeState>() {
            if let Ok(guard) = runtime.tray_items.lock() {
                if let Some(items) = guard.as_ref() {
                    let _ = items.show.set_text(show_label);
                    let _ = items.quit.set_text(quit_label);
                }
            }
        }
    });
}

pub fn mark_explicit_quit<R: tauri::Runtime>(app: &AppHandle<R>) {
    if let Some(runtime) = app.try_state::<DesktopRuntimeState>() {
        runtime.explicit_quit.store(true, Ordering::SeqCst);
    }
}

pub fn request_explicit_quit(app: &AppHandle) {
    mark_explicit_quit(app);
    app.exit(0);
}

/// Focus the existing main window, or recreate a fresh WebView window if it was
/// previously torn down on close-to-tray to reclaim WebView memory.
pub fn open_or_focus_main_window(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        open_or_focus_main_window_on_main_thread(&handle);
    });
}

/// Toggle main window visibility/focus from a global shortcut:
/// if currently visible, unminimized, and focused, hide/close it cleanly;
/// otherwise summon, show, and focus it.
pub fn toggle_main_window(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let is_active_visible = handle.get_webview_window("main").is_some_and(|win| {
            win.is_visible().unwrap_or(false)
                && !win.is_minimized().unwrap_or(false)
                && win.is_focused().unwrap_or(false)
        });

        if is_active_visible {
            if let Some(win) = handle.get_webview_window("main") {
                let runtime = handle.try_state::<DesktopRuntimeState>();
                if let Some(ref rt) = runtime {
                    rt.tracker.capture(&win, true);
                }
                let close_to_tray = runtime
                    .as_ref()
                    .map(|rt| rt.close_to_tray.load(Ordering::SeqCst))
                    .unwrap_or(false);
                if close_to_tray {
                    let _ = win.close();
                } else {
                    let _ = win.minimize();
                }
            }
        } else {
            open_or_focus_main_window_on_main_thread(&handle);
        }
    });
}

fn open_or_focus_main_window_on_main_thread(handle: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let _ = handle.set_activation_policy(tauri::ActivationPolicy::Regular);
        let _ = handle.show();
    }

    if let Some(win) = handle.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }

    let builder = WebviewWindowBuilder::new(handle, "main", WebviewUrl::App("index.html".into()))
        .title("")
        .inner_size(
            f64::from(DEFAULT_WINDOW_WIDTH),
            f64::from(DEFAULT_WINDOW_HEIGHT),
        )
        .min_inner_size(420.0, 540.0)
        .resizable(true)
        .visible(false);

    #[cfg(target_os = "macos")]
    let builder = builder
        .title_bar_style(tauri::TitleBarStyle::Overlay)
        .hidden_title(true);

    if let Ok(win) = builder.build() {
        #[cfg(target_os = "macos")]
        {
            let compact_header = handle
                .try_state::<DesktopRuntimeState>()
                .map(|rt| rt.compact_header.load(Ordering::SeqCst))
                .unwrap_or(false);
            crate::macos_window::configure_window_with_compact(&win, compact_header);
        }

        if let Some(runtime) = handle.try_state::<DesktopRuntimeState>() {
            restore_window_state(&win, &runtime.data_dir);
        }
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[cfg(any(windows, test))]
fn tint_tray_template(
    rgba: &[u8],
    width: u32,
    height: u32,
    light_taskbar: bool,
    target_size: usize,
) -> Vec<u8> {
    let sz = target_size.clamp(16, 64);
    let mut out = vec![0u8; sz * sz * 4];
    if width == 0 || height == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return out;
    }
    let rgb = if light_taskbar {
        [17u8, 19u8, 21u8]
    } else {
        [248u8, 250u8, 252u8]
    };
    let sw = width as f32;
    let sh = height as f32;
    let scale_x = sw / sz as f32;
    let scale_y = sh / sz as f32;
    let cell_area = scale_x * scale_y;
    for dy in 0..sz {
        let sy0 = dy as f32 * scale_y;
        let sy1 = sy0 + scale_y;
        let iy0 = sy0.floor() as usize;
        let iy1 = (sy1.ceil() as usize).min(height as usize);
        for dx in 0..sz {
            let sx0 = dx as f32 * scale_x;
            let sx1 = sx0 + scale_x;
            let ix0 = sx0.floor() as usize;
            let ix1 = (sx1.ceil() as usize).min(width as usize);
            let mut sum = 0.0f32;
            for sy in iy0..iy1 {
                let oy = (sy1.min((sy + 1) as f32) - sy0.max(sy as f32)).max(0.0);
                let row_off = sy * width as usize;
                for sx in ix0..ix1 {
                    let ox = (sx1.min((sx + 1) as f32) - sx0.max(sx as f32)).max(0.0);
                    let a = rgba[(row_off + sx) * 4 + 3] as f32;
                    sum += a * ox * oy;
                }
            }
            let a = (sum / cell_area).round().clamp(0.0, 255.0) as u8;
            if a == 0 {
                continue;
            }
            let i = (dy * sz + dx) * 4;
            out[i] = rgb[0];
            out[i + 1] = rgb[1];
            out[i + 2] = rgb[2];
            out[i + 3] = a;
        }
    }
    out
}

#[cfg(windows)]
fn windows_taskbar_is_light() -> bool {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RegGetValueW, RRF_RT_REG_DWORD};

    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "SystemUsesLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let err = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast(),
            &mut size,
        )
    };
    err == 0 && data != 0
}

#[cfg(windows)]
fn windows_tray_icon_size() -> usize {
    use windows_sys::Win32::UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        WindowsAndMessaging::{FindWindowW, GetSystemMetrics, SM_CXSMICON},
    };

    let class: Vec<u16> = "Shell_TrayWnd\0".encode_utf16().collect();
    let raw = unsafe {
        let tray = FindWindowW(class.as_ptr(), std::ptr::null());
        let dpi = if tray.is_null() {
            0
        } else {
            GetDpiForWindow(tray)
        };
        if dpi > 0 {
            GetSystemMetricsForDpi(SM_CXSMICON, dpi)
        } else {
            GetSystemMetrics(SM_CXSMICON)
        }
    };
    if raw <= 0 {
        32
    } else {
        (raw as usize).clamp(16, 64)
    }
}

#[cfg(windows)]
fn watch_windows_taskbar_theme<F: Fn() + Send + 'static>(on_change: F) {
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        TranslateMessage, MSG, WM_DISPLAYCHANGE, WM_SETTINGCHANGE, WNDCLASSW, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_POPUP,
    };

    type Callback = Box<dyn Fn() + Send>;
    struct WatchState {
        last: (bool, usize),
        callbacks: Vec<Callback>,
    }

    fn state() -> &'static Mutex<WatchState> {
        static STATE: OnceLock<Mutex<WatchState>> = OnceLock::new();
        STATE.get_or_init(|| {
            Mutex::new(WatchState {
                last: (windows_taskbar_is_light(), windows_tray_icon_size()),
                callbacks: Vec::new(),
            })
        })
    }

    fn is_immersive_color_change(lparam: LPARAM) -> bool {
        if lparam == 0 {
            return true;
        }
        let target: &[u8] = b"immersivecolorset";
        let ptr = lparam as *const u16;
        for (i, &expected) in target.iter().enumerate() {
            let ch = unsafe { *ptr.add(i) };
            if ch == 0 || ch > 0x7f || (ch as u8).to_ascii_lowercase() != expected {
                return false;
            }
        }
        unsafe { *ptr.add(target.len()) == 0 }
    }

    fn notify_if_changed() {
        let current = (windows_taskbar_is_light(), windows_tray_icon_size());
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.last == current {
            return;
        }
        guard.last = current;
        for cb in &guard.callbacks {
            cb();
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_SETTINGCHANGE if is_immersive_color_change(lparam) => {
                notify_if_changed();
            }
            WM_DISPLAYCHANGE => {
                notify_if_changed();
            }
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    static STARTED: OnceLock<()> = OnceLock::new();
    if let Ok(mut guard) = state().lock() {
        guard.callbacks.push(Box::new(on_change));
    }
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("hub-tray-theme".to_owned())
            .spawn(|| {
                let class_name: Vec<u16> = "HubTrayThemeWatcher\0".encode_utf16().collect();
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(wnd_proc),
                    hInstance: std::ptr::null_mut(),
                    lpszClassName: class_name.as_ptr(),
                    ..WNDCLASSW::default()
                };
                unsafe {
                    let _ = RegisterClassW(&wc);
                    let hwnd = CreateWindowExW(
                        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        WS_POPUP,
                        0,
                        0,
                        0,
                        0,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                        std::ptr::null(),
                    );
                    if hwnd.is_null() {
                        return;
                    }
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::tint_tray_template;

    #[test]
    fn tray_template_tints_for_light_and_dark_taskbars() {
        let mut src = vec![0u8; 36 * 36 * 4];
        for y in 6..30 {
            for x in 6..30 {
                src[(y * 36 + x) * 4 + 3] = 255;
            }
        }
        let light = tint_tray_template(&src, 36, 36, true, 20);
        assert_eq!(light.len(), 20 * 20 * 4);
        assert_eq!(
            &light[(10 * 20 + 10) * 4..(10 * 20 + 10) * 4 + 4],
            &[17, 19, 21, 255]
        );
        assert_eq!(light[3], 0);

        let dark = tint_tray_template(&src, 36, 36, false, 16);
        assert_eq!(dark.len(), 16 * 16 * 4);
        assert_eq!(
            &dark[(8 * 16 + 8) * 4..(8 * 16 + 8) * 4 + 4],
            &[248, 250, 252, 255]
        );
    }
}
