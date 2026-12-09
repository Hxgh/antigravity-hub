use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, PhysicalPosition, PhysicalSize, Position, Size, WebviewWindow};

use crate::fs_safe::{ensure_dir_0700, write_file_atomic_0600, write_json_atomic_0600};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedWindowState {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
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

fn intersects_any_monitor(win: &WebviewWindow, state: &SavedWindowState) -> bool {
    let Ok(monitors) = win.available_monitors() else {
        return true;
    };
    if monitors.is_empty() {
        return true;
    }
    let sx1 = state.x;
    let sy1 = state.y;
    let sx2 = state.x.saturating_add(state.width as i32);
    let sy2 = state.y.saturating_add(state.height as i32);

    monitors.into_iter().any(|m| {
        let pos = m.position();
        let size = m.size();
        let mx1 = pos.x;
        let my1 = pos.y;
        let mx2 = mx1.saturating_add(size.width as i32);
        let my2 = my1.saturating_add(size.height as i32);
        // Require at least 80px horizontal and 40px vertical overlap so titlebar stays reachable.
        let overlap_w = sx2.min(mx2) - sx1.max(mx1);
        let overlap_h = sy2.min(my2) - sy1.max(my1);
        overlap_w >= 80 && overlap_h >= 40
    })
}

pub fn restore_window_state(win: &WebviewWindow, data_dir: &Path) {
    let Some(saved) = load_window_state(data_dir) else {
        return;
    };
    if intersects_any_monitor(win, &saved) {
        let _ = win.set_size(Size::Physical(PhysicalSize::new(saved.width, saved.height)));
        let _ = win.set_position(Position::Physical(PhysicalPosition::new(saved.x, saved.y)));
    }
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
        if win.is_minimized().unwrap_or(false) || win.is_fullscreen().unwrap_or(false) {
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
                width: 1200,
                height: 780,
                maximized: true,
            });
            SavedWindowState {
                maximized: true,
                ..prev
            }
        } else {
            let Ok(pos) = win.outer_position() else {
                return;
            };
            let Ok(size) = win.inner_size() else {
                return;
            };
            if size.width < 400 || size.height < 400 {
                return;
            }
            SavedWindowState {
                x: pos.x,
                y: pos.y,
                width: size.width,
                height: size.height,
                maximized: false,
            }
        };

        *guard = Some(next.clone());
        if persist {
            save_window_state(&self.data_dir, &next);
        }
    }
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
