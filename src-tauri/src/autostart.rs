use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::fs_safe::{ensure_dir_0700, write_file_atomic_0600};

pub const AUTOSTART_FLAG: &str = "--autostart";
pub const LAUNCH_AGENT_LABEL: &str = "dev.antigravity.hub";
#[cfg(target_os = "windows")]
const WINDOWS_RUN_VALUE: &str = "Antigravity Hub";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AutoStartStatus {
    pub supported: bool,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

pub fn launched_via_autostart() -> bool {
    std::env::args().any(|arg| arg == AUTOSTART_FLAG)
}

fn preference_path(data_dir: &Path) -> PathBuf {
    data_dir.join("autostart.pref")
}

pub fn read_preference(data_dir: &Path) -> bool {
    match fs::read_to_string(preference_path(data_dir)) {
        Ok(raw) => raw.trim().eq_ignore_ascii_case("true"),
        Err(_) => false,
    }
}

pub fn write_preference(data_dir: &Path, enabled: bool) -> Result<(), String> {
    ensure_dir_0700(data_dir)?;
    let value = if enabled { "true\n" } else { "false\n" };
    write_file_atomic_0600(&preference_path(data_dir), value.as_bytes())
}

#[cfg(any(target_os = "macos", test))]
pub fn is_valid_bundle_exe(exe: &Path) -> bool {
    let s = exe.to_string_lossy();
    if s.contains("/target/") || s.starts_with("/Volumes/") || s.contains("/AppTranslocation/") {
        return false;
    }
    let Some(macos_dir) = exe.parent() else {
        return false;
    };
    if macos_dir.file_name().and_then(|v| v.to_str()) != Some("MacOS") {
        return false;
    }
    let Some(contents_dir) = macos_dir.parent() else {
        return false;
    };
    if contents_dir.file_name().and_then(|v| v.to_str()) != Some("Contents") {
        return false;
    }
    let Some(app_dir) = contents_dir.parent() else {
        return false;
    };
    app_dir.extension().and_then(|v| v.to_str()) == Some("app")
}

#[cfg(target_os = "windows")]
fn windows_exe_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let exe = crate::update::install::strip_windows_verbatim_prefix(exe);
    let normalized = exe
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if normalized.contains("/target/") || !exe.is_file() {
        return None;
    }
    Some(exe)
}

#[cfg(target_os = "macos")]
fn bundle_exe_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    if is_valid_bundle_exe(&exe) {
        Some(exe)
    } else {
        None
    }
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
fn bundle_exe_path() -> Option<PathBuf> {
    None
}

#[cfg(target_os = "macos")]
fn launch_agent_path() -> Option<PathBuf> {
    Some(
        dirs::home_dir()?
            .join("Library")
            .join("LaunchAgents")
            .join(format!("{LAUNCH_AGENT_LABEL}.plist")),
    )
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
fn launch_agent_path() -> Option<PathBuf> {
    None
}

#[cfg(any(target_os = "macos", test))]
fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[cfg(any(target_os = "macos", test))]
fn unescape_xml(input: &str) -> String {
    input
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

#[cfg(any(target_os = "macos", test))]
pub fn plist_is_enabled(raw: &str) -> bool {
    let Some(run_at_load) = raw.find("<key>RunAtLoad</key>") else {
        return false;
    };
    let after_run = &raw[run_at_load..];
    let run_true = match (after_run.find("<true/>"), after_run.find("<false/>")) {
        (Some(t), Some(f)) => t < f,
        (Some(_), None) => true,
        _ => false,
    };
    if !run_true {
        return false;
    }
    let Some(pa) = raw.find("<key>ProgramArguments</key>") else {
        return false;
    };
    let after_pa = &raw[pa..];
    let Some(s_start) = after_pa.find("<string>") else {
        return false;
    };
    let rest = &after_pa[s_start + 8..];
    let Some(s_end) = rest.find("</string>") else {
        return false;
    };
    let exe = unescape_xml(&rest[..s_end]);
    !exe.is_empty() && Path::new(&exe).exists()
}

#[cfg(any(target_os = "macos", test))]
pub fn render_launch_agent_plist(exe_path: &Path) -> String {
    let escaped_exe = escape_xml(&exe_path.to_string_lossy());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>{LAUNCH_AGENT_LABEL}</string>
  <key>ProgramArguments</key>
  <array>
    <string>{escaped_exe}</string>
    <string>{AUTOSTART_FLAG}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
</dict>
</plist>
"#
    )
}

pub fn get_status(data_dir: &Path) -> AutoStartStatus {
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = data_dir;
        AutoStartStatus {
            supported: false,
            enabled: false,
            reason: Some("仅支持 macOS 桌面应用开机自启动".to_string()),
        }
    }

    #[cfg(target_os = "macos")]
    {
        let pref = read_preference(data_dir);
        let Some(_exe) = bundle_exe_path() else {
            return AutoStartStatus {
                supported: false,
                enabled: pref,
                reason: Some(
                    "仅打包后的 Antigravity Hub.app（非开发构建/磁盘映像）支持配置开机自启动"
                        .to_string(),
                ),
            };
        };
        let plist_active = launch_agent_path()
            .and_then(|p| fs::read_to_string(&p).ok())
            .is_some_and(|raw| plist_is_enabled(&raw));
        AutoStartStatus {
            supported: true,
            enabled: pref && plist_active,
            reason: None,
        }
    }

    #[cfg(target_os = "windows")]
    {
        let pref = read_preference(data_dir);
        let registry_valid = windows_run_command()
            .and_then(|cmd| extract_windows_exe(&cmd))
            .is_some_and(|exe| {
                let clean = strip_windows_verbatim_raw(&exe);
                !clean.is_empty() && Path::new(clean).exists()
            });
        AutoStartStatus {
            supported: windows_exe_path().is_some(),
            enabled: pref && registry_valid,
            reason: windows_exe_path().is_none().then_some(
                "仅打包后的 Antigravity Hub.exe（非开发构建）支持配置开机自启动".to_string(),
            ),
        }
    }
}

pub fn set_enabled(data_dir: &Path, enabled: bool) -> Result<AutoStartStatus, String> {
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = (data_dir, enabled);
        Err("当前平台不支持开机自启动".to_string())
    }

    #[cfg(target_os = "macos")]
    {
        let plist_path =
            launch_agent_path().ok_or_else(|| "无法定位用户 LaunchAgents 目录".to_string())?;

        if enabled {
            let exe = bundle_exe_path().ok_or_else(|| {
                "请先将 Antigravity Hub.app 安装到「应用程序」目录后再开启开机自启动".to_string()
            })?;
            let content = render_launch_agent_plist(&exe);
            write_file_atomic_0600(&plist_path, content.as_bytes())?;
            write_preference(data_dir, true)?;
        } else {
            if plist_path.exists() {
                fs::remove_file(&plist_path).map_err(|e| format!("移除 LaunchAgent 失败: {e}"))?;
            }
            write_preference(data_dir, false)?;
        }

        Ok(get_status(data_dir))
    }

    #[cfg(target_os = "windows")]
    {
        let key = windows_run_key()?;
        if enabled {
            let exe = windows_exe_path().ok_or_else(|| {
                "请先安装打包后的 Antigravity Hub.exe，再开启开机自启动".to_string()
            })?;
            let command = format!("\"{}\" {}", exe.display(), AUTOSTART_FLAG);
            key.set_value(WINDOWS_RUN_VALUE, &command)
                .map_err(|e| format!("写入 Windows 开机启动项失败: {e}"))?;
            write_preference(data_dir, true)?;
        } else {
            let _ = key.delete_value(WINDOWS_RUN_VALUE);
            write_preference(data_dir, false)?;
        }
        Ok(get_status(data_dir))
    }
}

/// Keeps the LaunchAgent plist synchronized when auto-start was previously enabled
/// (e.g., after an in-app bundle swap or relocation), while strictly leaving default OFF untouched.
pub fn reconcile_if_enabled(data_dir: &Path) {
    #[cfg(target_os = "macos")]
    {
        if !read_preference(data_dir) {
            return;
        }
        let Some(exe) = bundle_exe_path() else {
            return;
        };
        let Some(plist_path) = launch_agent_path() else {
            return;
        };
        let desired = render_launch_agent_plist(&exe);
        let matches = fs::read_to_string(&plist_path)
            .map(|existing| existing == desired)
            .unwrap_or(false);
        if !matches {
            let _ = write_file_atomic_0600(&plist_path, desired.as_bytes());
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        #[cfg(target_os = "windows")]
        {
            if !read_preference(data_dir) {
                return;
            }
            let Some(exe) = windows_exe_path() else {
                return;
            };
            if let Ok(key) = windows_run_key() {
                let desired = format!("\"{}\" {}", exe.display(), AUTOSTART_FLAG);
                let current = key
                    .get_value::<String, _>(WINDOWS_RUN_VALUE)
                    .unwrap_or_default();
                if current != desired {
                    let _ = key.set_value(WINDOWS_RUN_VALUE, &desired);
                }
            }
        }
        #[cfg(not(target_os = "windows"))]
        let _ = data_dir;
    }
}

#[cfg(target_os = "windows")]
fn windows_run_key() -> Result<winreg::RegKey, String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .map(|(key, _)| key)
        .map_err(|e| format!("打开 Windows 开机启动注册表失败: {e}"))
}

#[cfg(any(target_os = "windows", test))]
fn strip_windows_verbatim_raw(raw: &str) -> &str {
    if raw.starts_with(r"\\?\UNC\") {
        return &raw[r"\\?\UNC".len()..];
    }
    raw.strip_prefix(r"\\?\").unwrap_or(raw)
}

#[cfg(any(target_os = "windows", test))]
fn extract_windows_exe(cmd: &str) -> Option<String> {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix('"') {
        return rest
            .split('"')
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(idx) = lower.find(".exe") {
        return Some(trimmed[..idx + 4].trim().to_owned());
    }
    trimmed.split_whitespace().next().map(str::to_owned)
}

#[cfg(target_os = "windows")]
fn windows_run_command() -> Option<String> {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")
        .ok()?;
    key.get_value(WINDOWS_RUN_VALUE).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn autostart_defaults_to_off_and_persists_with_0600() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!read_preference(dir.path()));

        write_preference(dir.path(), true).unwrap();
        assert!(read_preference(dir.path()));

        #[cfg(unix)]
        {
            let mode = fs::metadata(preference_path(dir.path()))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        write_preference(dir.path(), false).unwrap();
        assert!(!read_preference(dir.path()));
    }

    #[test]
    fn validates_bundle_paths_and_renders_escaped_plist() {
        assert!(is_valid_bundle_exe(Path::new(
            "/Applications/Antigravity Hub.app/Contents/MacOS/Antigravity Hub"
        )));
        assert!(!is_valid_bundle_exe(Path::new(
            "/workspace/project/target/debug/Antigravity Hub"
        )));
        assert!(!is_valid_bundle_exe(Path::new(
            "/Volumes/Antigravity Hub/Antigravity Hub.app/Contents/MacOS/Antigravity Hub"
        )));
        assert!(!is_valid_bundle_exe(Path::new(
            "/private/var/folders/AppTranslocation/abc/Antigravity Hub.app/Contents/MacOS/Antigravity Hub"
        )));

        let plist = render_launch_agent_plist(Path::new(
            "/Applications/A&B <App>.app/Contents/MacOS/Antigravity Hub",
        ));
        assert!(plist.contains("<string>dev.antigravity.hub</string>"));
        assert!(plist.contains("<string>--autostart</string>"));
        assert!(plist.contains("A&amp;B &lt;App&gt;.app"));
        assert!(plist.contains("<key>RunAtLoad</key>\n  <true/>"));
        assert!(!plist_is_enabled(&plist));

        let dir = tempfile::tempdir().unwrap();
        let fake_exe = dir.path().join("Antigravity Hub");
        fs::write(&fake_exe, b"").unwrap();
        let active_plist = render_launch_agent_plist(&fake_exe);
        assert!(plist_is_enabled(&active_plist));
        assert!(!plist_is_enabled(
            &active_plist.replace("<true/>", "<false/>")
        ));

        assert_eq!(
            extract_windows_exe(r#""\\?\C:\Program Files\Hub\hub.exe" --autostart"#).as_deref(),
            Some(r"\\?\C:\Program Files\Hub\hub.exe")
        );
        assert_eq!(
            strip_windows_verbatim_raw(r"\\?\C:\Program Files\Hub\hub.exe"),
            r"C:\Program Files\Hub\hub.exe"
        );
    }
}
