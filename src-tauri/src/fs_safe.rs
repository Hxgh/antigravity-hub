use std::fs::{self, OpenOptions};
use std::io;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::Local;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

pub fn ensure_dir_0700(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create directory {}: {e}", dir.display()))?;
    }
    #[cfg(unix)]
    {
        let perms = fs::Permissions::from_mode(0o700);
        fs::set_permissions(dir, perms)
            .map_err(|e| format!("Failed to chmod 0700 directory {}: {e}", dir.display()))?;
    }
    Ok(())
}

pub fn ensure_dir_0755(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Failed to create directory {}: {e}", dir.display()))?;
    }
    Ok(())
}

pub fn write_file_atomic_with_mode(path: &Path, content: &[u8], mode: u32) -> Result<(), String> {
    #[cfg(not(unix))]
    let _ = mode;

    let parent = path
        .parent()
        .ok_or_else(|| format!("Path has no parent directory: {}", path.display()))?;
    if !parent.exists() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create parent {}: {e}", parent.display()))?;
    }

    let tmp_name = format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file"),
        std::process::id(),
        uuid::Uuid::new_v4()
    );
    let tmp_path = parent.join(tmp_name);

    let write_res: Result<(), String> = (|| {
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        opts.mode(mode);

        let mut file = opts
            .open(&tmp_path)
            .map_err(|e| format!("Failed to open temp file {}: {e}", tmp_path.display()))?;
        file.write_all(content)
            .map_err(|e| format!("Failed to write temp file {}: {e}", tmp_path.display()))?;
        file.sync_all()
            .map_err(|e| format!("Failed to sync temp file {}: {e}", tmp_path.display()))?;

        #[cfg(unix)]
        {
            fs::set_permissions(&tmp_path, fs::Permissions::from_mode(mode))
                .map_err(|e| format!("Failed to set permissions on {}: {e}", tmp_path.display()))?;
        }

        drop(file);
        replace_file_atomically(&tmp_path, path).map_err(|e| {
            format!(
                "Failed to rename {} -> {}: {e}",
                tmp_path.display(),
                path.display()
            )
        })?;
        Ok(())
    })();

    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }

    write_res
}

#[cfg(not(windows))]
fn replace_file_atomically(tmp_path: &Path, path: &Path) -> io::Result<()> {
    fs::rename(tmp_path, path)
}

#[cfg(windows)]
fn replace_file_atomically(tmp_path: &Path, path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{
        MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
    };

    let from: Vec<u16> = tmp_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let to: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let result = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

pub fn write_file_atomic_0600(path: &Path, content: &[u8]) -> Result<(), String> {
    write_file_atomic_with_mode(path, content, 0o600)
}

pub fn write_json_atomic_0600<T: serde::Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(value)
        .map_err(|e| format!("Failed to serialize JSON for {}: {e}", path.display()))?;
    let mut bytes = json;
    bytes.push(b'\n');
    write_file_atomic_0600(path, &bytes)
}

pub fn create_timestamped_backup_0600(target_file: &Path) -> Result<Option<PathBuf>, String> {
    if !target_file.exists() {
        return Ok(None);
    }
    let bytes = fs::read(target_file)
        .map_err(|e| format!("Failed to read {} for backup: {e}", target_file.display()))?;

    let parent = target_file
        .parent()
        .ok_or_else(|| format!("Target file has no parent: {}", target_file.display()))?;
    let base_name = target_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("settings.json");

    let stamp = Local::now().format("%Y%m%d-%H%M%S-%3f").to_string();
    let backup_path = parent.join(format!("{base_name}.bak-{stamp}"));
    write_file_atomic_0600(&backup_path, &bytes)?;
    Ok(Some(backup_path))
}
