use std::str::FromStr;
use std::sync::Mutex;
use std::time::Instant;

use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};
use tokio::sync::Mutex as TokioMutex;

use crate::kit::shortcuts as kit_shortcuts;
use crate::models::{
    AppSettings, ShortcutCheckResult, ToggleShortcutStatus, DEFAULT_TOGGLE_SHORTCUT,
    FALLBACK_TOGGLE_SHORTCUTS,
};
use crate::services::AppService;

const TOGGLE_DEBOUNCE_MS: u128 = 220;

#[derive(Debug, Default)]
struct ShortcutRuntimeInner {
    configured_shortcut: Option<String>,
    active_shortcut: Option<String>,
    enabled: bool,
    registered: bool,
    auto_resolve_conflict: bool,
    paused: bool,
    conflict: bool,
    conflict_source: Option<String>,
    conflict_reason: Option<String>,
    suggested_shortcut: Option<String>,
    resolved_from_shortcut: Option<String>,
    message: String,
}

pub struct ShortcutRuntimeState {
    inner: Mutex<ShortcutRuntimeInner>,
    last_triggered: Mutex<Option<Instant>>,
    op_lock: TokioMutex<()>,
}

impl Default for ShortcutRuntimeState {
    fn default() -> Self {
        Self {
            inner: Mutex::new(ShortcutRuntimeInner {
                message: "未配置全局唤起快捷键".to_string(),
                ..Default::default()
            }),
            last_triggered: Mutex::new(None),
            op_lock: TokioMutex::new(()),
        }
    }
}

impl ShortcutRuntimeState {
    pub fn should_trigger_now(&self) -> bool {
        let mut guard = self.last_triggered.lock().unwrap();
        let now = Instant::now();
        if let Some(prev) = *guard {
            if now.duration_since(prev).as_millis() < TOGGLE_DEBOUNCE_MS {
                return false;
            }
        }
        *guard = Some(now);
        true
    }

    pub fn snapshot(&self) -> ToggleShortcutStatus {
        let guard = self.inner.lock().unwrap();
        ToggleShortcutStatus {
            configured_shortcut: guard.configured_shortcut.clone(),
            active_shortcut: guard.active_shortcut.clone(),
            enabled: guard.enabled,
            registered: guard.registered,
            auto_resolve_conflict: guard.auto_resolve_conflict,
            paused: guard.paused,
            conflict: guard.conflict,
            conflict_source: guard.conflict_source.clone(),
            conflict_reason: guard.conflict_reason.clone(),
            suggested_shortcut: guard.suggested_shortcut.clone(),
            resolved_from_shortcut: guard.resolved_from_shortcut.clone(),
            message: guard.message.clone(),
        }
    }
}

pub fn format_code_canonical(code: Code) -> Result<&'static str, String> {
    let label = match code {
        Code::KeyA => "A",
        Code::KeyB => "B",
        Code::KeyC => "C",
        Code::KeyD => "D",
        Code::KeyE => "E",
        Code::KeyF => "F",
        Code::KeyG => "G",
        Code::KeyH => "H",
        Code::KeyI => "I",
        Code::KeyJ => "J",
        Code::KeyK => "K",
        Code::KeyL => "L",
        Code::KeyM => "M",
        Code::KeyN => "N",
        Code::KeyO => "O",
        Code::KeyP => "P",
        Code::KeyQ => "Q",
        Code::KeyR => "R",
        Code::KeyS => "S",
        Code::KeyT => "T",
        Code::KeyU => "U",
        Code::KeyV => "V",
        Code::KeyW => "W",
        Code::KeyX => "X",
        Code::KeyY => "Y",
        Code::KeyZ => "Z",
        Code::Digit0 => "0",
        Code::Digit1 => "1",
        Code::Digit2 => "2",
        Code::Digit3 => "3",
        Code::Digit4 => "4",
        Code::Digit5 => "5",
        Code::Digit6 => "6",
        Code::Digit7 => "7",
        Code::Digit8 => "8",
        Code::Digit9 => "9",
        Code::Space => "Space",
        Code::Minus => "-",
        Code::Equal => "=",
        Code::BracketLeft => "[",
        Code::BracketRight => "]",
        Code::Backslash => "\\",
        Code::Semicolon => ";",
        Code::Quote => "'",
        Code::Backquote => "`",
        Code::Comma => ",",
        Code::Period => ".",
        Code::Slash => "/",
        Code::Enter => "Enter",
        Code::Tab => "Tab",
        Code::Backspace => "Backspace",
        Code::Delete => "Delete",
        Code::Insert => "Insert",
        Code::Home => "Home",
        Code::End => "End",
        Code::PageUp => "PageUp",
        Code::PageDown => "PageDown",
        Code::ArrowUp => "ArrowUp",
        Code::ArrowDown => "ArrowDown",
        Code::ArrowLeft => "ArrowLeft",
        Code::ArrowRight => "ArrowRight",
        Code::F1 => "F1",
        Code::F2 => "F2",
        Code::F3 => "F3",
        Code::F4 => "F4",
        Code::F5 => "F5",
        Code::F6 => "F6",
        Code::F7 => "F7",
        Code::F8 => "F8",
        Code::F9 => "F9",
        Code::F10 => "F10",
        Code::F11 => "F11",
        Code::F12 => "F12",
        Code::F13 => "F13",
        Code::F14 => "F14",
        Code::F15 => "F15",
        Code::F16 => "F16",
        Code::F17 => "F17",
        Code::F18 => "F18",
        Code::F19 => "F19",
        Code::F20 => "F20",
        Code::F21 => "F21",
        Code::F22 => "F22",
        Code::F23 => "F23",
        Code::F24 => "F24",
        Code::Numpad0 => "Numpad0",
        Code::Numpad1 => "Numpad1",
        Code::Numpad2 => "Numpad2",
        Code::Numpad3 => "Numpad3",
        Code::Numpad4 => "Numpad4",
        Code::Numpad5 => "Numpad5",
        Code::Numpad6 => "Numpad6",
        Code::Numpad7 => "Numpad7",
        Code::Numpad8 => "Numpad8",
        Code::Numpad9 => "Numpad9",
        Code::NumpadAdd => "NumpadAdd",
        Code::NumpadSubtract => "NumpadSubtract",
        Code::NumpadMultiply => "NumpadMultiply",
        Code::NumpadDivide => "NumpadDivide",
        Code::NumpadDecimal => "NumpadDecimal",
        Code::NumpadEnter => "NumpadEnter",
        Code::NumpadEqual => "NumpadEqual",
        Code::NumLock => "NumLock",
        Code::PrintScreen => "PrintScreen",
        _ => {
            return Err(format!("暂不支持将该按键 ({}) 作为全局快捷键主键", code));
        }
    };
    Ok(label)
}

pub fn format_shortcut_canonical(shortcut: &Shortcut) -> Result<String, String> {
    let mut parts: Vec<&'static str> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        if shortcut.mods.intersects(Modifiers::SUPER | Modifiers::META) {
            parts.push("CommandOrControl");
        }
        if shortcut.mods.contains(Modifiers::CONTROL) {
            parts.push("Control");
        }
        if shortcut.mods.contains(Modifiers::ALT) {
            parts.push("Option");
        }
        if shortcut.mods.contains(Modifiers::SHIFT) {
            parts.push("Shift");
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        if shortcut.mods.contains(Modifiers::CONTROL) {
            parts.push("CommandOrControl");
        }
        if shortcut.mods.contains(Modifiers::ALT) {
            parts.push("Alt");
        }
        if shortcut.mods.contains(Modifiers::SHIFT) {
            parts.push("Shift");
        }
        if shortcut.mods.intersects(Modifiers::SUPER | Modifiers::META) {
            parts.push("Super");
        }
    }
    parts.push(format_code_canonical(shortcut.key)?);
    Ok(parts.join("+"))
}

pub fn parse_and_validate_shortcut(raw: &str) -> Result<(Shortcut, String), String> {
    let trimmed = raw.trim();
    let kit_norm = match kit_shortcuts::normalize(trimmed, cfg!(target_os = "macos")) {
        Ok(norm) => norm,
        Err("empty") => return Err("快捷键不能为空".to_string()),
        Err("escape_reserved") => {
            return Err("Escape 键保留给弹窗取消操作，不能作为全局唤起快捷键".to_string());
        }
        Err(_) => {
            return Err(format!(
                "无法识别快捷键格式「{trimmed}」，请使用如 CommandOrControl+Option+A"
            ));
        }
    };
    let shortcut = Shortcut::from_str(&kit_norm).map_err(|_| {
        format!("无法识别快捷键格式「{trimmed}」，请使用如 CommandOrControl+Option+A")
    })?;

    if matches!(shortcut.key, Code::Escape) {
        return Err("Escape 键保留给弹窗取消操作，不能作为全局唤起快捷键".to_string());
    }

    #[cfg(target_os = "macos")]
    if macos_hotkeys::key_to_scancode(shortcut.key).is_none() {
        return Err(format!("当前系统不支持注册该按键: {}", shortcut.key));
    }

    let canonical = format_shortcut_canonical(&shortcut)?;
    // Verify canonical round-trip parses identically
    let roundtrip = Shortcut::from_str(&canonical)
        .map_err(|e| format!("快捷键序列化异常 ({canonical}): {e}"))?;
    if roundtrip.id() != shortcut.id() {
        return Err(format!("快捷键格式不兼容 ({canonical})"));
    }
    Ok((shortcut, canonical))
}

pub fn normalize_shortcut_string(raw: &str) -> Result<String, String> {
    parse_and_validate_shortcut(raw).map(|(_, canonical)| canonical)
}

fn shortcut_to_kit_canonical(shortcut: &Shortcut) -> Option<String> {
    let mods = shortcut.mods
        & (Modifiers::CONTROL
            | Modifiers::ALT
            | Modifiers::SHIFT
            | Modifiers::SUPER
            | Modifiers::META);
    let mut parts: Vec<&'static str> = Vec::with_capacity(5);
    if mods.contains(Modifiers::CONTROL) {
        parts.push("Ctrl");
    }
    if mods.contains(Modifiers::ALT) {
        parts.push("Alt");
    }
    if mods.contains(Modifiers::SHIFT) {
        parts.push("Shift");
    }
    if mods.intersects(Modifiers::SUPER | Modifiers::META) {
        parts.push("Super");
    }
    parts.push(format_code_canonical(shortcut.key).ok()?);
    Some(parts.join("+"))
}

fn map_static_conflict(reason: &'static str) -> (&'static str, String) {
    match reason {
        "Quit application" => (
            "app_reserved",
            "与 macOS 退出应用系统快捷键 (⌘Q) 冲突".to_string(),
        ),
        "Close window" if cfg!(target_os = "macos") => {
            ("app_reserved", "与关闭窗口系统快捷键 (⌘W) 冲突".to_string())
        }
        "Close window" => (
            "system_reserved",
            "与系统关闭窗口快捷键 (Alt+F4) 冲突".to_string(),
        ),
        "Hide window" => (
            "app_reserved",
            "与 macOS 隐藏窗口系统快捷键 (⌘H) 冲突".to_string(),
        ),
        "Minimize window" => (
            "app_reserved",
            "与 macOS 最小化窗口快捷键 (⌘M) 冲突".to_string(),
        ),
        "App switcher" => (
            "system_reserved",
            "与 macOS 切换应用快捷键 (⌘Tab) 冲突".to_string(),
        ),
        "Window switcher" => (
            "system_reserved",
            "与 macOS 切换同应用窗口快捷键 (⌘`) 冲突".to_string(),
        ),
        "macOS Lock Screen" => (
            "system_reserved",
            "与 macOS 锁定屏幕快捷键 (⌃⌘Q) 冲突".to_string(),
        ),
        "macOS Log Out" => (
            "system_reserved",
            "与 macOS 退出登录快捷键 (⌃⇧⌘Q) 冲突".to_string(),
        ),
        "macOS Force Quit" => (
            "system_reserved",
            "与 macOS 强制退出窗口快捷键 (⌘⌥Esc) 冲突".to_string(),
        ),
        "Spotlight" => (
            "system_symbolic",
            "与 macOS 聚光灯搜索 (Spotlight ⌘Space) 冲突".to_string(),
        ),
        "Finder Search" => (
            "system_symbolic",
            "与 macOS Finder 搜索窗口快捷键 (⌘⌥Space) 冲突".to_string(),
        ),
        "macOS Screenshot" => (
            "system_symbolic",
            "与 macOS 系统截屏/录屏快捷键冲突".to_string(),
        ),
        "Task switcher" => (
            "system_reserved",
            "与系统切换窗口快捷键 (Alt+Tab) 冲突".to_string(),
        ),
        "Windows Security / Task Manager" => (
            "system_reserved",
            "与系统安全快捷键 (Ctrl+Alt+Delete) 冲突".to_string(),
        ),
        "Windows Lock Screen" => (
            "system_reserved",
            "与 Windows 锁定屏幕快捷键 (Win+L) 冲突".to_string(),
        ),
        "Show Desktop" => (
            "system_reserved",
            "与 Windows 显示桌面快捷键 (Win+D) 冲突".to_string(),
        ),
        "File Explorer" => (
            "system_reserved",
            "与 Windows 文件资源管理器快捷键 (Win+E) 冲突".to_string(),
        ),
        "Run Dialog" => (
            "system_reserved",
            "与 Windows 运行对话框快捷键 (Win+R) 冲突".to_string(),
        ),
        "Windows Settings" => (
            "system_reserved",
            "与 Windows 设置快捷键 (Win+I) 冲突".to_string(),
        ),
        "Clipboard History" => (
            "system_reserved",
            "与 Windows 剪贴板历史快捷键 (Win+V) 冲突".to_string(),
        ),
        other => ("system_reserved", format!("与系统快捷键 ({other}) 冲突")),
    }
}

pub fn detect_static_and_system_conflict(shortcut: &Shortcut) -> Option<(&'static str, String)> {
    if let Some(kit_canon) = shortcut_to_kit_canonical(shortcut) {
        if let Some(reason) =
            kit_shortcuts::static_system_conflict(&kit_canon, cfg!(target_os = "macos"))
        {
            return Some(map_static_conflict(reason));
        }
    }

    #[cfg(target_os = "macos")]
    if let Some(reason) = macos_hotkeys::find_symbolic_hotkey_conflict(shortcut) {
        return Some(("system_symbolic", reason));
    }

    None
}

#[cfg(target_os = "macos")]
mod macos_hotkeys {
    use std::ffi::{c_void, CString};
    use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

    type CFTypeRef = *const c_void;
    type CFArrayRef = *const c_void;
    type CFDictionaryRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFAllocatorRef = *const c_void;
    type CFIndex = isize;
    type OSStatus = i32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT64_TYPE: isize = 4;

    const CMD_KEY: u32 = 1 << 8; // 256
    const SHIFT_KEY: u32 = 1 << 9; // 512
    const OPTION_KEY: u32 = 1 << 11; // 2048
    const CONTROL_KEY: u32 = 1 << 12; // 4096
                                      // Bit 17 is Carbon's Fn modifier in CopySymbolicHotKeys: preserve it for letter/digit
                                      // keys so Fn+A/C/Q do not false-conflict with bare A/C/Q, and mask it out for F-keys and
                                      // navigation keys where macOS always attaches bit 17 (e.g. Ctrl+F8, F11).
    const FN_KEY: u32 = 1 << 17;
    const STD_MOD_MASK: u32 = CMD_KEY | SHIFT_KEY | OPTION_KEY | CONTROL_KEY;
    const RELEVANT_MOD_MASK: u32 = STD_MOD_MASK | FN_KEY;
    const K_EVENT_HOT_KEY_EXCLUSIVE: u32 = 1 << 0;
    const EVENT_HOT_KEY_EXISTS_ERR: OSStatus = -9878;

    #[repr(C, packed(2))]
    #[derive(Copy, Clone)]
    struct EventHotKeyID {
        signature: u32,
        id: u32,
    }

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn CopySymbolicHotKeys(out_hot_keys: *mut CFArrayRef) -> OSStatus;
        fn GetEventDispatcherTarget() -> *mut c_void;
        fn RegisterEventHotKey(
            in_hot_key_code: u32,
            in_hot_key_modifiers: u32,
            in_hot_key_id: EventHotKeyID,
            in_target: *mut c_void,
            in_options: u32,
            out_ref: *mut *mut c_void,
        ) -> OSStatus;
        fn UnregisterEventHotKey(in_hot_key: *mut c_void) -> OSStatus;
    }

    fn is_fn_implicit_scancode(code: u32) -> bool {
        matches!(
            code,
            0x40 | 0x46
                | 0x47
                | 0x4f
                | 0x50
                | 0x5a
                | 0x60..=0x65
                | 0x67
                | 0x69..=0x6b
                | 0x6d
                | 0x6f
                | 0x71..=0x7e
        )
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
        fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> *const c_void;
        fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: CFAllocatorRef,
            c_str: *const i8,
            encoding: u32,
        ) -> CFStringRef;
        fn CFBooleanGetTypeID() -> usize;
        fn CFGetTypeID(cf: CFTypeRef) -> usize;
        fn CFBooleanGetValue(boolean: CFTypeRef) -> u8;
        fn CFNumberGetTypeID() -> usize;
        fn CFNumberGetValue(number: CFTypeRef, the_type: isize, value_ptr: *mut i64) -> u8;
        fn CFRelease(cf: CFTypeRef);
    }

    struct CfOwned(CFTypeRef);

    impl Drop for CfOwned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    pub fn key_to_scancode(code: Code) -> Option<u32> {
        match code {
            Code::KeyA => Some(0x00),
            Code::KeyS => Some(0x01),
            Code::KeyD => Some(0x02),
            Code::KeyF => Some(0x03),
            Code::KeyH => Some(0x04),
            Code::KeyG => Some(0x05),
            Code::KeyZ => Some(0x06),
            Code::KeyX => Some(0x07),
            Code::KeyC => Some(0x08),
            Code::KeyV => Some(0x09),
            Code::KeyB => Some(0x0b),
            Code::KeyQ => Some(0x0c),
            Code::KeyW => Some(0x0d),
            Code::KeyE => Some(0x0e),
            Code::KeyR => Some(0x0f),
            Code::KeyY => Some(0x10),
            Code::KeyT => Some(0x11),
            Code::Digit1 => Some(0x12),
            Code::Digit2 => Some(0x13),
            Code::Digit3 => Some(0x14),
            Code::Digit4 => Some(0x15),
            Code::Digit6 => Some(0x16),
            Code::Digit5 => Some(0x17),
            Code::Equal => Some(0x18),
            Code::Digit9 => Some(0x19),
            Code::Digit7 => Some(0x1a),
            Code::Minus => Some(0x1b),
            Code::Digit8 => Some(0x1c),
            Code::Digit0 => Some(0x1d),
            Code::BracketRight => Some(0x1e),
            Code::KeyO => Some(0x1f),
            Code::KeyU => Some(0x20),
            Code::BracketLeft => Some(0x21),
            Code::KeyI => Some(0x22),
            Code::KeyP => Some(0x23),
            Code::Enter => Some(0x24),
            Code::KeyL => Some(0x25),
            Code::KeyJ => Some(0x26),
            Code::Quote => Some(0x27),
            Code::KeyK => Some(0x28),
            Code::Semicolon => Some(0x29),
            Code::Backslash => Some(0x2a),
            Code::Comma => Some(0x2b),
            Code::Slash => Some(0x2c),
            Code::KeyN => Some(0x2d),
            Code::KeyM => Some(0x2e),
            Code::Period => Some(0x2f),
            Code::Tab => Some(0x30),
            Code::Space => Some(0x31),
            Code::Backquote => Some(0x32),
            Code::Backspace => Some(0x33),
            Code::Escape => Some(0x35),
            Code::F17 => Some(0x40),
            Code::NumpadDecimal => Some(0x41),
            Code::NumpadMultiply => Some(0x43),
            Code::NumpadAdd => Some(0x45),
            Code::PrintScreen => Some(0x46),
            Code::NumLock => Some(0x47),
            Code::NumpadDivide => Some(0x4b),
            Code::NumpadEnter => Some(0x4c),
            Code::NumpadSubtract => Some(0x4e),
            Code::F18 => Some(0x4f),
            Code::F19 => Some(0x50),
            Code::NumpadEqual => Some(0x51),
            Code::Numpad0 => Some(0x52),
            Code::Numpad1 => Some(0x53),
            Code::Numpad2 => Some(0x54),
            Code::Numpad3 => Some(0x55),
            Code::Numpad4 => Some(0x56),
            Code::Numpad5 => Some(0x57),
            Code::Numpad6 => Some(0x58),
            Code::Numpad7 => Some(0x59),
            Code::F20 => Some(0x5a),
            Code::Numpad8 => Some(0x5b),
            Code::Numpad9 => Some(0x5c),
            Code::F5 => Some(0x60),
            Code::F6 => Some(0x61),
            Code::F7 => Some(0x62),
            Code::F3 => Some(0x63),
            Code::F8 => Some(0x64),
            Code::F9 => Some(0x65),
            Code::F11 => Some(0x67),
            Code::F13 => Some(0x69),
            Code::F16 => Some(0x6a),
            Code::F14 => Some(0x6b),
            Code::F10 => Some(0x6d),
            Code::F12 => Some(0x6f),
            Code::F15 => Some(0x71),
            Code::Insert => Some(0x72),
            Code::Home => Some(0x73),
            Code::PageUp => Some(0x74),
            Code::Delete => Some(0x75),
            Code::F4 => Some(0x76),
            Code::End => Some(0x77),
            Code::F2 => Some(0x78),
            Code::PageDown => Some(0x79),
            Code::F1 => Some(0x7a),
            Code::ArrowLeft => Some(0x7b),
            Code::ArrowRight => Some(0x7c),
            Code::ArrowDown => Some(0x7d),
            Code::ArrowUp => Some(0x7e),
            _ => None,
        }
    }

    fn carbon_mods_for_shortcut(shortcut: &Shortcut) -> u32 {
        let mut mods = 0u32;
        if shortcut.mods.contains(Modifiers::SHIFT) {
            mods |= SHIFT_KEY;
        }
        if shortcut.mods.intersects(Modifiers::SUPER | Modifiers::META) {
            mods |= CMD_KEY;
        }
        if shortcut.mods.contains(Modifiers::ALT) {
            mods |= OPTION_KEY;
        }
        if shortcut.mods.contains(Modifiers::CONTROL) {
            mods |= CONTROL_KEY;
        }
        mods
    }

    unsafe fn cf_string(name: &str) -> Option<CfOwned> {
        let c = CString::new(name).ok()?;
        let ptr =
            CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), K_CF_STRING_ENCODING_UTF8);
        if ptr.is_null() {
            None
        } else {
            Some(CfOwned(ptr))
        }
    }

    unsafe fn cf_bool(val: CFTypeRef) -> bool {
        if val.is_null() {
            return false;
        }
        let ty = CFGetTypeID(val);
        if ty == CFBooleanGetTypeID() {
            return CFBooleanGetValue(val) != 0;
        }
        if ty == CFNumberGetTypeID() {
            let mut n = 0i64;
            if CFNumberGetValue(val, K_CF_NUMBER_SINT64_TYPE, &mut n) != 0 {
                return n != 0;
            }
        }
        false
    }

    unsafe fn cf_i64(val: CFTypeRef) -> Option<i64> {
        if val.is_null() || CFGetTypeID(val) != CFNumberGetTypeID() {
            return None;
        }
        let mut n = 0i64;
        if CFNumberGetValue(val, K_CF_NUMBER_SINT64_TYPE, &mut n) != 0 {
            Some(n)
        } else {
            None
        }
    }

    pub fn find_symbolic_hotkey_conflict(shortcut: &Shortcut) -> Option<String> {
        let target_code = key_to_scancode(shortcut.key)? as i64;
        let target_mods = carbon_mods_for_shortcut(shortcut);

        unsafe {
            let mut arr: CFArrayRef = std::ptr::null();
            if CopySymbolicHotKeys(&mut arr) != 0 || arr.is_null() {
                return None;
            }
            let _arr_owned = CfOwned(arr);
            let k_enabled = cf_string("kHISymbolicHotKeyEnabled")?;
            let k_code = cf_string("kHISymbolicHotKeyCode")?;
            let k_mods = cf_string("kHISymbolicHotKeyModifiers")?;

            let count = CFArrayGetCount(arr);
            for idx in 0..count {
                let dict = CFArrayGetValueAtIndex(arr, idx);
                if dict.is_null() {
                    continue;
                }
                let enabled_val = CFDictionaryGetValue(dict, k_enabled.0);
                if !cf_bool(enabled_val) {
                    continue;
                }
                let Some(code) = cf_i64(CFDictionaryGetValue(dict, k_code.0)) else {
                    continue;
                };
                if !(0..=127).contains(&code) || code != target_code {
                    continue;
                }
                let Some(mods) = cf_i64(CFDictionaryGetValue(dict, k_mods.0)) else {
                    continue;
                };
                let mask = if is_fn_implicit_scancode(target_code as u32) {
                    STD_MOD_MASK
                } else {
                    RELEVANT_MOD_MASK
                };
                if ((mods as u32) & mask) == (target_mods & mask) {
                    if target_code == 49 && target_mods == CMD_KEY {
                        return Some("与 macOS 聚光灯搜索 (Spotlight) 系统快捷键冲突".to_string());
                    }
                    if target_code == 49 && target_mods == (CMD_KEY | OPTION_KEY) {
                        return Some("与 macOS Finder 搜索系统快捷键冲突".to_string());
                    }
                    if target_code == 49
                        && (target_mods == CONTROL_KEY
                            || target_mods == (CONTROL_KEY | OPTION_KEY)
                            || target_mods == (CONTROL_KEY | CMD_KEY))
                    {
                        return Some("与当前开启的 macOS 系统输入法或聚焦快捷键冲突".to_string());
                    }
                    return Some(format!(
                        "与已启用的 macOS 系统快捷键 (Symbolic HotKey #{idx}) 冲突"
                    ));
                }
            }
        }
        None
    }

    pub fn probe_exclusive_hotkey_conflict(shortcut: &Shortcut) -> Option<String> {
        let code = key_to_scancode(shortcut.key)?;
        let mods = carbon_mods_for_shortcut(shortcut);
        let mut hk_ref: *mut c_void = std::ptr::null_mut();
        let rc = unsafe {
            RegisterEventHotKey(
                code,
                mods,
                EventHotKeyID {
                    signature: 0x4147_4842,
                    id: 0x7072_6F62,
                },
                GetEventDispatcherTarget(),
                K_EVENT_HOT_KEY_EXCLUSIVE,
                &mut hk_ref,
            )
        };
        if rc == 0 {
            if !hk_ref.is_null() {
                unsafe {
                    let _ = UnregisterEventHotKey(hk_ref);
                }
            }
            return None;
        }
        if rc == EVENT_HOT_KEY_EXISTS_ERR {
            return Some("已被 macOS 系统功能或其他应用独占注册".to_string());
        }
        None
    }
}

/// Evaluates whether a shortcut string is valid and conflict-free on this machine.
/// Must NOT be called while holding `ShortcutRuntimeState::op_lock` indirectly on the main thread.
fn probe_candidate_live(
    app: &AppHandle,
    raw: &str,
    held_shortcut: Option<&str>,
) -> ShortcutCheckResult {
    let (shortcut, canonical) = match parse_and_validate_shortcut(raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            return ShortcutCheckResult {
                input: raw.to_string(),
                normalized: None,
                valid: false,
                available: false,
                conflict: false,
                conflict_source: Some("invalid".to_string()),
                conflict_reason: Some(err.clone()),
                suggested_shortcut: None,
                message: err,
            };
        }
    };

    if let Some((source, reason)) = detect_static_and_system_conflict(&shortcut) {
        return ShortcutCheckResult {
            input: raw.to_string(),
            normalized: Some(canonical),
            valid: true,
            available: false,
            conflict: true,
            conflict_source: Some(source.to_string()),
            conflict_reason: Some(reason.clone()),
            suggested_shortcut: None,
            message: reason,
        };
    }

    if held_shortcut.is_some_and(|held| held == canonical)
        && app.global_shortcut().is_registered(shortcut)
    {
        return ShortcutCheckResult {
            input: raw.to_string(),
            normalized: Some(canonical.clone()),
            valid: true,
            available: true,
            conflict: false,
            conflict_source: None,
            conflict_reason: None,
            suggested_shortcut: None,
            message: format!("快捷键「{canonical}」当前已启用且无冲突"),
        };
    }

    #[cfg(target_os = "macos")]
    if let Some(reason) = macos_hotkeys::probe_exclusive_hotkey_conflict(&shortcut) {
        let msg = format!("快捷键「{canonical}」{reason}");
        return ShortcutCheckResult {
            input: raw.to_string(),
            normalized: Some(canonical),
            valid: true,
            available: false,
            conflict: true,
            conflict_source: Some("system_symbolic".to_string()),
            conflict_reason: Some(msg.clone()),
            suggested_shortcut: None,
            message: msg,
        };
    }

    match app.global_shortcut().register(shortcut) {
        Ok(()) => {
            let _ = app.global_shortcut().unregister(shortcut);
            ShortcutCheckResult {
                input: raw.to_string(),
                normalized: Some(canonical.clone()),
                valid: true,
                available: true,
                conflict: false,
                conflict_source: None,
                conflict_reason: None,
                suggested_shortcut: None,
                message: format!("快捷键「{canonical}」可用，无冲突"),
            }
        }
        Err(err) => {
            let reason = format!("快捷键「{canonical}」已被其他应用或系统占用 ({err})");
            ShortcutCheckResult {
                input: raw.to_string(),
                normalized: Some(canonical),
                valid: true,
                available: false,
                conflict: true,
                conflict_source: Some("os_or_app".to_string()),
                conflict_reason: Some(reason.clone()),
                suggested_shortcut: None,
                message: reason,
            }
        }
    }
}

fn find_first_available_fallback(
    app: &AppHandle,
    exclude_canonical: Option<&str>,
    held_shortcut: Option<&str>,
) -> Option<String> {
    for candidate in FALLBACK_TOGGLE_SHORTCUTS {
        let Ok((_, canon)) = parse_and_validate_shortcut(candidate) else {
            continue;
        };
        if exclude_canonical.is_some_and(|ex| ex == canon) {
            continue;
        }
        let check = probe_candidate_live(app, candidate, held_shortcut);
        if check.available {
            return check.normalized;
        }
    }
    None
}

pub async fn check_toggle_shortcut(app: &AppHandle, raw: &str) -> ShortcutCheckResult {
    let runtime = app.state::<ShortcutRuntimeState>();
    let _op = runtime.op_lock.lock().await;
    let held = runtime.inner.lock().unwrap().active_shortcut.clone();
    let mut result = probe_candidate_live(app, raw, held.as_deref());
    if !result.available {
        result.suggested_shortcut =
            find_first_available_fallback(app, result.normalized.as_deref(), held.as_deref());
    }
    result
}

pub async fn resolve_toggle_shortcut_candidate(
    app: &AppHandle,
    preferred: Option<String>,
) -> ShortcutCheckResult {
    let runtime = app.state::<ShortcutRuntimeState>();
    let _op = runtime.op_lock.lock().await;
    let held = runtime.inner.lock().unwrap().active_shortcut.clone();

    if let Some(ref raw) = preferred {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let check = probe_candidate_live(app, trimmed, held.as_deref());
            if check.available {
                return check;
            }
        }
    }

    let exclude = preferred
        .as_deref()
        .and_then(|s| normalize_shortcut_string(s).ok());
    if let Some(best) = find_first_available_fallback(app, exclude.as_deref(), held.as_deref()) {
        let message = match preferred
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(prev) => {
                format!("检测到快捷键「{prev}」存在冲突，已自动选用无冲突快捷键「{best}」")
            }
            None => format!("已自动选用无冲突快捷键「{best}」"),
        };
        return ShortcutCheckResult {
            input: preferred.unwrap_or_else(|| DEFAULT_TOGGLE_SHORTCUT.to_string()),
            normalized: Some(best.clone()),
            valid: true,
            available: true,
            conflict: false,
            conflict_source: None,
            conflict_reason: None,
            suggested_shortcut: Some(best),
            message,
        };
    }

    ShortcutCheckResult {
        input: preferred.unwrap_or_default(),
        normalized: None,
        valid: false,
        available: false,
        conflict: true,
        conflict_source: Some("exhausted".to_string()),
        conflict_reason: Some("预设无冲突快捷键均被占用，请手动录入组合键".to_string()),
        suggested_shortcut: None,
        message: "预设无冲突快捷键均被占用，请手动录入组合键".to_string(),
    }
}

pub async fn set_toggle_shortcut_paused(
    app: &AppHandle,
    service: &AppService,
    paused: bool,
) -> Result<ToggleShortcutStatus, String> {
    {
        let runtime = app.state::<ShortcutRuntimeState>();
        let mut guard = runtime.inner.lock().unwrap();
        guard.paused = paused;
    }
    let (_, settings, _) = service.load_state().await?;
    apply_toggle_shortcut_from_settings(app, service, &settings).await
}

pub async fn apply_toggle_shortcut_from_settings(
    app: &AppHandle,
    service: &AppService,
    settings: &AppSettings,
) -> Result<ToggleShortcutStatus, String> {
    let runtime = app.state::<ShortcutRuntimeState>();
    let _op = runtime.op_lock.lock().await;

    let paused = runtime.inner.lock().unwrap().paused;
    let configured = settings
        .toggle_shortcut
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // Always clear previous registration before re-evaluating to avoid self-conflict.
    let _ = app.global_shortcut().unregister_all();

    if paused {
        let mut guard = runtime.inner.lock().unwrap();
        guard.configured_shortcut = configured.clone();
        guard.active_shortcut = None;
        guard.enabled = configured.is_some();
        guard.registered = false;
        guard.auto_resolve_conflict = settings.auto_resolve_shortcut_conflict;
        guard.conflict = false;
        guard.conflict_source = None;
        guard.conflict_reason = None;
        guard.suggested_shortcut = None;
        guard.resolved_from_shortcut = None;
        guard.message = "快捷键录入期间已临时暂停全局监听".to_string();
        return Ok(guard_to_status(&guard));
    }

    let Some(raw_target) = configured else {
        let mut guard = runtime.inner.lock().unwrap();
        guard.configured_shortcut = None;
        guard.active_shortcut = None;
        guard.enabled = false;
        guard.registered = false;
        guard.auto_resolve_conflict = settings.auto_resolve_shortcut_conflict;
        guard.conflict = false;
        guard.conflict_source = None;
        guard.conflict_reason = None;
        guard.suggested_shortcut = None;
        guard.resolved_from_shortcut = None;
        guard.message = "已禁用全局唤起快捷键".to_string();
        return Ok(guard_to_status(&guard));
    };

    let check = probe_candidate_live(app, &raw_target, None);
    if check.available {
        if let Some(ref canonical) = check.normalized {
            if let Ok(hotkey) = Shortcut::from_str(canonical) {
                if let Err(err) = app.global_shortcut().register(hotkey) {
                    let reason = format!("全局快捷键「{canonical}」注册失败 ({err})");
                    return finish_with_conflict(
                        app,
                        service,
                        settings,
                        raw_target,
                        Some(canonical.clone()),
                        "os_or_app",
                        reason,
                    )
                    .await;
                }
                let mut guard = runtime.inner.lock().unwrap();
                guard.configured_shortcut = Some(canonical.clone());
                guard.active_shortcut = Some(canonical.clone());
                guard.enabled = true;
                guard.registered = true;
                guard.auto_resolve_conflict = settings.auto_resolve_shortcut_conflict;
                guard.conflict = false;
                guard.conflict_source = None;
                guard.conflict_reason = None;
                guard.suggested_shortcut = None;
                guard.resolved_from_shortcut = None;
                guard.message = format!("已生效：{canonical}");
                return Ok(guard_to_status(&guard));
            }
        }
    }

    let source = check.conflict_source.as_deref().unwrap_or("conflict");
    let reason = check
        .conflict_reason
        .unwrap_or_else(|| check.message.clone());
    finish_with_conflict(
        app,
        service,
        settings,
        raw_target,
        check.normalized,
        source,
        reason,
    )
    .await
}

async fn finish_with_conflict(
    app: &AppHandle,
    service: &AppService,
    settings: &AppSettings,
    original_raw: String,
    normalized_original: Option<String>,
    source: &str,
    reason: String,
) -> Result<ToggleShortcutStatus, String> {
    let runtime = app.state::<ShortcutRuntimeState>();
    let suggested = find_first_available_fallback(app, normalized_original.as_deref(), None);

    if settings.auto_resolve_shortcut_conflict {
        if let Some(ref resolved) = suggested {
            if let Ok(hotkey) = Shortcut::from_str(resolved) {
                if app.global_shortcut().register(hotkey).is_ok() {
                    let _ = service
                        .apply_auto_resolved_toggle_shortcut(Some(resolved.clone()))
                        .await;
                    let mut guard = runtime.inner.lock().unwrap();
                    guard.configured_shortcut = Some(resolved.clone());
                    guard.active_shortcut = Some(resolved.clone());
                    guard.enabled = true;
                    guard.registered = true;
                    guard.auto_resolve_conflict = true;
                    guard.conflict = false;
                    guard.conflict_source = None;
                    guard.conflict_reason = None;
                    guard.suggested_shortcut = None;
                    guard.resolved_from_shortcut = Some(original_raw.clone());
                    guard.message = format!(
                        "原快捷键「{original_raw}」冲突（{reason}），已自动切换为「{resolved}」"
                    );
                    return Ok(guard_to_status(&guard));
                }
            }
        }
    }

    let mut guard = runtime.inner.lock().unwrap();
    guard.configured_shortcut = Some(normalized_original.unwrap_or(original_raw));
    guard.active_shortcut = None;
    guard.enabled = true;
    guard.registered = false;
    guard.auto_resolve_conflict = settings.auto_resolve_shortcut_conflict;
    guard.conflict = true;
    guard.conflict_source = Some(source.to_string());
    guard.conflict_reason = Some(reason.clone());
    guard.suggested_shortcut = suggested;
    guard.resolved_from_shortcut = None;
    guard.message = reason;
    Ok(guard_to_status(&guard))
}

fn guard_to_status(guard: &ShortcutRuntimeInner) -> ToggleShortcutStatus {
    ToggleShortcutStatus {
        configured_shortcut: guard.configured_shortcut.clone(),
        active_shortcut: guard.active_shortcut.clone(),
        enabled: guard.enabled,
        registered: guard.registered,
        auto_resolve_conflict: guard.auto_resolve_conflict,
        paused: guard.paused,
        conflict: guard.conflict,
        conflict_source: guard.conflict_source.clone(),
        conflict_reason: guard.conflict_reason.clone(),
        suggested_shortcut: guard.suggested_shortcut.clone(),
        resolved_from_shortcut: guard.resolved_from_shortcut.clone(),
        message: guard.message.clone(),
    }
}

/// Helper for unit tests / fallback checks outside AppHandle.
pub fn pick_non_conflicting_fallback_offline(exclude: Option<&str>) -> Option<String> {
    let excluded = exclude.and_then(|s| normalize_shortcut_string(s).ok());
    for candidate in FALLBACK_TOGGLE_SHORTCUTS {
        let Ok((shortcut, canon)) = parse_and_validate_shortcut(candidate) else {
            continue;
        };
        if excluded.as_deref() == Some(canon.as_str()) {
            continue;
        }
        if detect_static_and_system_conflict(&shortcut).is_none() {
            return Some(canon);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_valid_shortcuts_and_rejects_bare_keys_or_escape() {
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                normalize_shortcut_string("cmd+alt+KeyA").unwrap(),
                "CommandOrControl+Option+A"
            );
            assert_eq!(
                normalize_shortcut_string("ctrl+shift+space").unwrap(),
                "Control+Shift+Space"
            );
        }
        #[cfg(not(target_os = "macos"))]
        {
            assert_eq!(
                normalize_shortcut_string("ctrl+alt+KeyA").unwrap(),
                "CommandOrControl+Alt+A"
            );
        }

        assert!(normalize_shortcut_string("").is_err());
        assert_eq!(normalize_shortcut_string("KeyA").unwrap(), "A");
        assert_eq!(normalize_shortcut_string("Shift+A").unwrap(), "Shift+A");
        assert_eq!(normalize_shortcut_string("Numpad0").unwrap(), "Numpad0");
        assert_eq!(normalize_shortcut_string("NumpadAdd").unwrap(), "NumpadAdd");
        assert_eq!(normalize_shortcut_string("Minus").unwrap(), "-");
        assert!(normalize_shortcut_string("CommandOrControl+Escape").is_err());
        assert!(normalize_shortcut_string("F12").is_ok());

        #[cfg(target_os = "macos")]
        assert_eq!(
            normalize_shortcut_string("⌘+⌥+A").unwrap(),
            "CommandOrControl+Option+A"
        );
    }

    #[test]
    fn detects_reserved_system_shortcuts_and_picks_clean_fallback() {
        #[cfg(target_os = "macos")]
        {
            let (spotlight, _) = parse_and_validate_shortcut("Cmd+Space").unwrap();
            let conflict = detect_static_and_system_conflict(&spotlight);
            assert!(conflict.is_some());

            let (quit, _) = parse_and_validate_shortcut("Cmd+Q").unwrap();
            assert!(detect_static_and_system_conflict(&quit).is_some());

            let (lock, _) = parse_and_validate_shortcut("Ctrl+Cmd+Q").unwrap();
            assert!(detect_static_and_system_conflict(&lock).is_some());

            for safe in ["A", "C", "Q", "Shift+J", "F8"] {
                let (sc, _) = parse_and_validate_shortcut(safe).unwrap();
                assert!(
                    detect_static_and_system_conflict(&sc).is_none(),
                    "{safe} should not false-conflict with macOS Fn hotkeys"
                );
            }
        }

        let fallback = pick_non_conflicting_fallback_offline(Some(DEFAULT_TOGGLE_SHORTCUT));
        assert!(fallback.is_some());
        assert_ne!(fallback.as_deref(), Some(DEFAULT_TOGGLE_SHORTCUT));
    }
}
