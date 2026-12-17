use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, LogicalPosition, LogicalSize, Position, Size, WebviewWindow};

use crate::fs_safe::{ensure_dir_0700, write_file_atomic_0600, write_json_atomic_0600};

pub const DEFAULT_WINDOW_WIDTH: u32 = 1120;
pub const DEFAULT_WINDOW_HEIGHT: u32 = 740;
const MIN_WINDOW_SIZE: (u32, u32) = (420, 540);
const MAX_WINDOW_SIZE: (u32, u32) = (3840, 2400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LogicalRect {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WindowSizeInfo {
    pub width: u32,
    pub height: u32,
    pub default_width: u32,
    pub default_height: u32,
    pub maximized: bool,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    #[serde(default)]
    pub logical: Option<bool>,
}

fn state_path(data_dir: &Path) -> PathBuf {
    data_dir.join("window-state.json")
}

pub fn load_window_state(data_dir: &Path) -> Option<SavedWindowState> {
    let raw = fs::read_to_string(state_path(data_dir)).ok()?;
    let state: SavedWindowState = serde_json::from_str(&raw).ok()?;
    if state.width < 320 || state.height < 320 {
        return None;
    }
    Some(state)
}

pub fn save_window_state(data_dir: &Path, state: &SavedWindowState) {
    if state.width < 320 || state.height < 320 {
        return;
    }
    if ensure_dir_0700(data_dir).is_ok() {
        let _ = write_json_atomic_0600(&state_path(data_dir), state);
    }
}

fn monitor_to_work_rect(monitor: tauri::Monitor) -> LogicalRect {
    let scale = monitor.scale_factor().max(0.5);
    let wa = monitor.work_area();
    let pos = wa.position.to_logical::<i32>(scale);
    let size = wa.size.to_logical::<u32>(scale);
    LogicalRect {
        x: pos.x,
        y: pos.y,
        width: size.width.max(1),
        height: size.height.max(1),
    }
}

fn intersection_area(a: LogicalRect, b: LogicalRect) -> u64 {
    let a_r = i64::from(a.x) + i64::from(a.width);
    let b_r = i64::from(b.x) + i64::from(b.width);
    let a_b = i64::from(a.y) + i64::from(a.height);
    let b_b = i64::from(b.y) + i64::from(b.height);
    let left = i64::from(a.x).max(i64::from(b.x));
    let top = i64::from(a.y).max(i64::from(b.y));
    let w = (a_r.min(b_r) - left).max(0) as u64;
    let h = (a_b.min(b_b) - top).max(0) as u64;
    w * h
}

fn intersects_any(saved: LogicalRect, monitors: &[LogicalRect]) -> bool {
    let req_w = u64::from(saved.width.min(48));
    let req_h = u64::from(saved.height.min(48));
    monitors.iter().any(|&m| {
        let left = i64::from(saved.x).max(i64::from(m.x));
        let top = i64::from(saved.y).max(i64::from(m.y));
        let right =
            (i64::from(saved.x) + i64::from(saved.width)).min(i64::from(m.x) + i64::from(m.width));
        let bottom = (i64::from(saved.y) + i64::from(saved.height))
            .min(i64::from(m.y) + i64::from(m.height));
        let w = (right - left).max(0) as u64;
        let h = (bottom - top).max(0) as u64;
        w >= req_w && h >= req_h
    })
}

fn clamp_to_work(saved: LogicalRect, work: LogicalRect) -> LogicalRect {
    let min_w = MIN_WINDOW_SIZE.0.min(work.width);
    let min_h = MIN_WINDOW_SIZE.1.min(work.height);
    let width = saved.width.clamp(min_w, work.width);
    let height = saved.height.clamp(min_h, work.height);
    let max_x = work.x + work.width.saturating_sub(width) as i32;
    let max_y = work.y + work.height.saturating_sub(height) as i32;
    LogicalRect {
        x: saved.x.clamp(work.x, max_x),
        y: saved.y.clamp(work.y, max_y),
        width,
        height,
    }
}

fn center_in_work(size: (u32, u32), work: LogicalRect) -> LogicalRect {
    let width = size.0.clamp(MIN_WINDOW_SIZE.0.min(work.width), work.width);
    let height = size
        .1
        .clamp(MIN_WINDOW_SIZE.1.min(work.height), work.height);
    let x = work.x + (work.width.saturating_sub(width) / 2) as i32;
    let y = work.y + (work.height.saturating_sub(height) / 2) as i32;
    LogicalRect {
        x,
        y,
        width,
        height,
    }
}

pub fn restore_window_state(win: &WebviewWindow, data_dir: &Path) {
    let monitors: Vec<LogicalRect> = win
        .available_monitors()
        .unwrap_or_default()
        .into_iter()
        .map(monitor_to_work_rect)
        .collect();
    let fallback_work = win
        .primary_monitor()
        .ok()
        .flatten()
        .map(monitor_to_work_rect)
        .or_else(|| monitors.first().copied())
        .unwrap_or(LogicalRect {
            x: 0,
            y: 0,
            width: 1440,
            height: 900,
        });

    let Some(saved) = load_window_state(data_dir) else {
        let centered = center_in_work((DEFAULT_WINDOW_WIDTH, DEFAULT_WINDOW_HEIGHT), fallback_work);
        let _ = win.set_size(Size::Logical(LogicalSize::new(
            f64::from(centered.width),
            f64::from(centered.height),
        )));
        let _ = win.set_position(Position::Logical(LogicalPosition::new(
            f64::from(centered.x),
            f64::from(centered.y),
        )));
        return;
    };

    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let candidate = if saved.logical == Some(true) {
        LogicalRect {
            x: saved.x,
            y: saved.y,
            width: saved.width,
            height: saved.height,
        }
    } else {
        LogicalRect {
            x: (f64::from(saved.x) / scale).round() as i32,
            y: (f64::from(saved.y) / scale).round() as i32,
            width: ((f64::from(saved.width) / scale).round() as u32).max(1),
            height: ((f64::from(saved.height) / scale).round() as u32).max(1),
        }
    };

    let rect = if intersects_any(candidate, &monitors) {
        let work = monitors
            .iter()
            .copied()
            .max_by_key(|&m| intersection_area(candidate, m))
            .unwrap_or(fallback_work);
        clamp_to_work(candidate, work)
    } else {
        center_in_work(
            (
                candidate.width.clamp(MIN_WINDOW_SIZE.0, MAX_WINDOW_SIZE.0),
                candidate.height.clamp(MIN_WINDOW_SIZE.1, MAX_WINDOW_SIZE.1),
            ),
            fallback_work,
        )
    };

    let _ = win.set_size(Size::Logical(LogicalSize::new(
        f64::from(rect.width),
        f64::from(rect.height),
    )));
    let _ = win.set_position(Position::Logical(LogicalPosition::new(
        f64::from(rect.x),
        f64::from(rect.y),
    )));
    if saved.maximized {
        let _ = win.maximize();
    }
}

#[derive(Clone)]
pub struct WindowStateTracker {
    data_dir: PathBuf,
    last: Arc<Mutex<Option<SavedWindowState>>>,
}

impl WindowStateTracker {
    pub fn new(data_dir: PathBuf) -> Self {
        let initial = load_window_state(&data_dir);
        Self {
            data_dir,
            last: Arc::new(Mutex::new(initial)),
        }
    }

    pub fn capture(&self, win: &WebviewWindow, persist: bool) {
        if !win.is_visible().unwrap_or(false)
            || win.is_minimized().unwrap_or(false)
            || win.is_fullscreen().unwrap_or(false)
        {
            return;
        }
        let maximized = win.is_maximized().unwrap_or(false);
        let Ok(mut guard) = self.last.lock() else {
            return;
        };

        let next = if maximized {
            let prev = guard.clone().unwrap_or(SavedWindowState {
                x: 100,
                y: 100,
                width: DEFAULT_WINDOW_WIDTH,
                height: DEFAULT_WINDOW_HEIGHT,
                maximized: true,
                logical: Some(true),
            });
            SavedWindowState {
                maximized: true,
                logical: Some(true),
                ..prev
            }
        } else {
            let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
            let Ok(pos) = win.outer_position() else {
                return;
            };
            let Ok(size) = win.inner_size() else {
                return;
            };
            let lpos = pos.to_logical::<i32>(scale);
            let lsize = size.to_logical::<u32>(scale);
            if lsize.width < MIN_WINDOW_SIZE.0
                || lsize.height < MIN_WINDOW_SIZE.1
                || lsize.width > MAX_WINDOW_SIZE.0
                || lsize.height > MAX_WINDOW_SIZE.1
            {
                return;
            }
            SavedWindowState {
                x: lpos.x,
                y: lpos.y,
                width: lsize.width,
                height: lsize.height,
                maximized: false,
                logical: Some(true),
            }
        };

        *guard = Some(next.clone());
        if persist {
            save_window_state(&self.data_dir, &next);
        }
    }
}

pub fn build_window_size_info(width: u32, height: u32, maximized: bool) -> WindowSizeInfo {
    let is_default = !maximized
        && width.abs_diff(DEFAULT_WINDOW_WIDTH) <= 2
        && height.abs_diff(DEFAULT_WINDOW_HEIGHT) <= 2;
    WindowSizeInfo {
        width,
        height,
        default_width: DEFAULT_WINDOW_WIDTH,
        default_height: DEFAULT_WINDOW_HEIGHT,
        maximized,
        is_default,
    }
}

pub fn read_window_size_info(win: &WebviewWindow) -> Result<WindowSizeInfo, String> {
    let maximized = win.is_maximized().unwrap_or(false);
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let inner = win
        .inner_size()
        .map_err(|e| format!("无法获取窗口尺寸: {e}"))?;
    let logical = inner.to_logical::<u32>(scale);
    Ok(build_window_size_info(
        logical.width,
        logical.height,
        maximized,
    ))
}

pub fn reset_window_to_default(
    win: &WebviewWindow,
    tracker: &WindowStateTracker,
) -> Result<WindowSizeInfo, String> {
    if win.is_maximized().unwrap_or(false) {
        let _ = win.unmaximize();
    }
    win.set_size(Size::Logical(LogicalSize::new(
        f64::from(DEFAULT_WINDOW_WIDTH),
        f64::from(DEFAULT_WINDOW_HEIGHT),
    )))
    .map_err(|e| format!("重置窗口尺寸失败: {e}"))?;
    let _ = win.center();
    #[cfg(target_os = "macos")]
    crate::macos_window::refresh_window_chrome(win);
    tracker.capture(win, true);
    read_window_size_info(win)
}

const SINGLE_INSTANCE_MAGIC: &str = "FOCUS:dev.antigravity.hub";

fn instance_port_path(data_dir: &Path) -> PathBuf {
    data_dir.join("desktop-instance.port")
}

/// Ensures at most one desktop GUI window instance runs at a time on macOS.
/// Returns `Some(listener)` if this process is the primary instance, or `None` if an existing
/// instance was focused and the caller should exit cleanly without creating a second Dock icon.
pub fn acquire_single_desktop_instance(data_dir: &Path) -> Option<TcpListener> {
    let port_file = instance_port_path(data_dir);
    if let Ok(raw) = fs::read_to_string(&port_file) {
        if let Ok(port) = raw.trim().parse::<u16>() {
            let addr: SocketAddr = ([127, 0, 0, 1], port).into();
            if let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(300)));
                let _ = stream.write_all(SINGLE_INSTANCE_MAGIC.as_bytes());
                let _ = stream.flush();
                let mut reply = [0u8; 8];
                if let Ok(n) = stream.read(&mut reply) {
                    if &reply[..n] == b"OK" {
                        return None;
                    }
                }
            }
        }
    }

    let listener = TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = listener.local_addr().ok()?.port();
    let _ = ensure_dir_0700(data_dir);
    let _ = write_file_atomic_0600(&port_file, port.to_string().as_bytes());
    Some(listener)
}

pub fn spawn_single_instance_focus_loop(listener: TcpListener, app: AppHandle) {
    let _ = std::thread::Builder::new()
        .name("single-instance-focus".to_string())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let _ = stream.set_read_timeout(Some(Duration::from_millis(300)));
                let mut buf = [0u8; 64];
                if let Ok(n) = stream.read(&mut buf) {
                    if std::str::from_utf8(&buf[..n])
                        .is_ok_and(|s| s.trim() == SINGLE_INSTANCE_MAGIC)
                    {
                        let _ = stream.write_all(b"OK");
                        let _ = stream.flush();
                        crate::tray::open_or_focus_main_window(&app);
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_size_info_detects_default_bounds_and_maximized() {
        let exact = build_window_size_info(1120, 740, false);
        assert!(exact.is_default);
        assert_eq!(exact.default_width, 1120);
        assert_eq!(exact.default_height, 740);

        let within_rounding = build_window_size_info(1121, 739, false);
        assert!(within_rounding.is_default);

        let maxed = build_window_size_info(1120, 740, true);
        assert!(!maxed.is_default);

        let resized = build_window_size_info(1280, 860, false);
        assert!(!resized.is_default);
    }
}
