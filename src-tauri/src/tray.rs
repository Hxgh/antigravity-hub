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

    let icon = Image::from_bytes(include_bytes!("../icons/tray-template.png"))?;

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
