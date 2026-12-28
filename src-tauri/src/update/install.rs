use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[cfg(unix)]
use std::os::unix::process::CommandExt;

use serde::Deserialize;

#[cfg(target_os = "macos")]
use super::resolve::app_bundle_for_exe;
use super::resolve::{inspect_bundle_codesign, parse_semver};
use super::{BundleKind, UpdateCandidate};

const EXPECTED_BUNDLE_ID: &str = "dev.antigravity.hub";
const APP_BUNDLE_NAME: &str = "Antigravity Hub.app";

#[derive(Debug, Deserialize)]
struct InfoPlistFields {
    #[serde(rename = "CFBundleIdentifier")]
    bundle_id: Option<String>,
    #[serde(rename = "CFBundleShortVersionString")]
    short_version: Option<String>,
}

pub struct PreparedInstall {
    pub staging_root: PathBuf,
    pub staged_app: PathBuf,
    pub target_app: PathBuf,
    #[cfg(target_os = "windows")]
    sha256: String,
}

#[cfg(target_os = "macos")]
pub fn current_install_target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("无法获取当前应用可执行文件路径: {e}"))?
        .canonicalize()
        .map_err(|e| format!("无法解析当前应用路径: {e}"))?;
    let exe_str = exe.to_string_lossy();
    if exe_str.contains("/target/") {
        return Err(
            "当前为开发调试构建，无法执行应用内替换，请手动前往 GitHub Releases 下载安装包"
                .to_string(),
        );
    }
    if exe_str.starts_with("/Volumes/") {
        return Err(
            "应用正在磁盘映像中运行，请先将 Antigravity Hub.app 拖入「应用程序」目录后再更新"
                .to_string(),
        );
    }
    if exe_str.contains("/AppTranslocation/") {
        return Err(
            "应用处于 macOS 安全隔离随机路径，请先将其移至「应用程序」目录后重试".to_string(),
        );
    }

    let app_path = app_bundle_for_exe(&exe)
        .ok_or_else(|| "无法定位当前 Antigravity Hub.app 安装目录".to_string())?;
    verify_dir_writable(
        app_path
            .parent()
            .ok_or_else(|| "当前应用所在目录无效".to_string())?,
    )?;
    Ok(app_path)
}

#[cfg(target_os = "windows")]
pub(crate) fn strip_windows_verbatim_prefix(path: PathBuf) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{unc}"))
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path
    }
}

#[cfg(target_os = "windows")]
pub fn current_install_target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe()
        .map_err(|e| format!("无法获取当前应用可执行文件路径: {e}"))?
        .canonicalize()
        .map_err(|e| format!("无法解析当前应用路径: {e}"))?;
    let exe = strip_windows_verbatim_prefix(exe);
    let normalized = exe
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if normalized.contains("/target/") {
        return Err(
            "当前为开发调试构建，无法执行应用内替换，请手动前往 GitHub Releases 下载安装包"
                .to_string(),
        );
    }
    if !exe.is_file() {
        return Err("无法定位当前 Antigravity Hub.exe 安装文件".to_string());
    }
    Ok(exe)
}

#[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
pub fn current_install_target() -> Result<PathBuf, String> {
    Err("当前平台暂不支持应用内自动安装更新，请前往 GitHub Releases 手动下载".to_string())
}

#[cfg(target_os = "macos")]
fn verify_dir_writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(format!(".ah-write-probe-{}", uuid::Uuid::new_v4()));
    match fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            Ok(())
        }
        Err(err) => Err(format!(
            "当前没有写入安装目录 {} 的权限（可能需要管理员移动或手动覆盖）: {err}",
            dir.display()
        )),
    }
}

pub(super) fn prepare_staged_bundle(
    archive_path: &Path,
    candidate: &UpdateCandidate,
    updates_dir: &Path,
    target_app: &Path,
) -> Result<PreparedInstall, String> {
    let staging_root = updates_dir.join(format!("staging-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&staging_root).map_err(|e| format!("创建更新临时目录失败: {e}"))?;

    let result = prepare_staged_inner(archive_path, candidate, &staging_root, target_app);
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging_root);
    }
    result
}

fn prepare_staged_inner(
    archive_path: &Path,
    candidate: &UpdateCandidate,
    staging_root: &Path,
    target_app: &Path,
) -> Result<PreparedInstall, String> {
    let unpack_dir = staging_root.join("unpack");
    fs::create_dir_all(&unpack_dir).map_err(|e| format!("创建解压目录失败: {e}"))?;

    match candidate.kind {
        BundleKind::MacAppTarGz => {
            let status = Command::new("tar")
                .args(["-xzf"])
                .arg(archive_path)
                .arg("-C")
                .arg(&unpack_dir)
                .status()
                .map_err(|e| format!("启动 tar 解压更新包失败: {e}"))?;
            if !status.success() {
                return Err(format!(
                    "解压 .app.tar.gz 更新包失败（退出码 {:?}）",
                    status.code()
                ));
            }
        }
        BundleKind::MacDmg => {
            let mount_dir = staging_root.join("mnt");
            fs::create_dir_all(&mount_dir).map_err(|e| format!("创建 DMG 挂载目录失败: {e}"))?;
            let attach = Command::new("hdiutil")
                .args(["attach", "-nobrowse", "-readonly", "-mountpoint"])
                .arg(&mount_dir)
                .arg(archive_path)
                .output()
                .map_err(|e| format!("挂载 DMG 更新包失败: {e}"))?;
            if !attach.status.success() {
                let stderr = String::from_utf8_lossy(&attach.stderr);
                return Err(format!("无法挂载 DMG 镜像: {}", stderr.trim()));
            }

            let copy_res = (|| -> Result<(), String> {
                let mounted_app = find_app_bundle(&mount_dir)?;
                let dst_app = unpack_dir.join(
                    mounted_app
                        .file_name()
                        .unwrap_or_else(|| std::ffi::OsStr::new(APP_BUNDLE_NAME)),
                );
                let ditto_status = Command::new("ditto")
                    .arg(&mounted_app)
                    .arg(&dst_app)
                    .status()
                    .map_err(|e| format!("复制 DMG 内应用失败: {e}"))?;
                if !ditto_status.success() {
                    return Err(format!(
                        "复制 DMG 应用包失败（退出码 {:?}）",
                        ditto_status.code()
                    ));
                }
                Ok(())
            })();

            let _ = Command::new("hdiutil")
                .args(["detach"])
                .arg(&mount_dir)
                .args(["-force", "-quiet"])
                .status();

            copy_res?;
        }
        BundleKind::WindowsNsis | BundleKind::WindowsMsi => {
            let extension = match candidate.kind {
                BundleKind::WindowsNsis => "exe",
                BundleKind::WindowsMsi => "msi",
                _ => unreachable!(),
            };
            if archive_path.extension().and_then(|s| s.to_str()) != Some(extension) {
                return Err("Windows 更新包扩展名与清单不匹配".to_string());
            }
            let name = archive_path
                .file_name()
                .ok_or_else(|| "Windows 更新包文件名无效".to_string())?;
            let staged = unpack_dir.join(name);
            fs::copy(archive_path, &staged)
                .map_err(|e| format!("复制 Windows 更新安装程序失败: {e}"))?;
        }
    }

    let staged_app = match candidate.kind {
        BundleKind::WindowsNsis | BundleKind::WindowsMsi => {
            let expected = match candidate.kind {
                BundleKind::WindowsNsis => "exe",
                BundleKind::WindowsMsi => "msi",
                _ => unreachable!(),
            };
            let entries = fs::read_dir(&unpack_dir)
                .map_err(|e| format!("扫描 Windows 更新包目录失败: {e}"))?;
            let mut installers = entries.flatten().map(|entry| entry.path()).filter(|path| {
                path.is_file() && path.extension().and_then(|s| s.to_str()) == Some(expected)
            });
            let staged = installers
                .next()
                .ok_or_else(|| "更新包内未找到 Windows 安装程序".to_string())?;
            if installers.next().is_some() {
                return Err("更新包内包含多个 Windows 安装程序，已中止安装".to_string());
            }
            staged
        }
        BundleKind::MacAppTarGz | BundleKind::MacDmg => find_app_bundle(&unpack_dir)?,
    };
    verify_staged_app(&staged_app, candidate, target_app)?;
    // Only touch the extracted copy after archive, identity, version and code checks.
    if matches!(candidate.kind, BundleKind::MacAppTarGz | BundleKind::MacDmg) {
        let _ = Command::new("xattr")
            .args(["-dr", "com.apple.quarantine"])
            .arg(&staged_app)
            .output();
    }

    Ok(PreparedInstall {
        staging_root: staging_root.to_path_buf(),
        staged_app,
        target_app: target_app.to_path_buf(),
        #[cfg(target_os = "windows")]
        sha256: candidate.sha256.clone(),
    })
}

pub fn find_app_bundle(dir: &Path) -> Result<PathBuf, String> {
    let preferred = dir.join(APP_BUNDLE_NAME);
    if preferred.is_dir() {
        return Ok(preferred);
    }
    let entries = fs::read_dir(dir).map_err(|e| format!("扫描更新包目录失败: {e}"))?;
    let mut apps = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() && path.extension().and_then(|s| s.to_str()) == Some("app") {
            apps.push(path);
        }
    }
    if apps.len() == 1 {
        return Ok(apps.remove(0));
    }
    if apps.is_empty() {
        Err("更新包内未找到 .app 应用包".to_string())
    } else {
        Err("更新包内包含多个 .app 目录，已中止安装".to_string())
    }
}

pub fn verify_staged_app(
    staged_app: &Path,
    candidate: &UpdateCandidate,
    target_app: &Path,
) -> Result<(), String> {
    if matches!(
        candidate.kind,
        BundleKind::WindowsNsis | BundleKind::WindowsMsi
    ) {
        if !staged_app.is_file() {
            return Err("Windows 更新安装程序不存在".to_string());
        }
        let expected = match candidate.kind {
            BundleKind::WindowsNsis => "exe",
            BundleKind::WindowsMsi => "msi",
            _ => unreachable!(),
        };
        if staged_app.extension().and_then(|s| s.to_str()) != Some(expected) {
            return Err("Windows 更新安装程序扩展名不匹配".to_string());
        }
        return Ok(());
    }

    let info_plist = staged_app.join("Contents").join("Info.plist");
    if !info_plist.is_file() {
        return Err("新版应用包缺少 Contents/Info.plist".to_string());
    }

    let plutil_out = Command::new("plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&info_plist)
        .output()
        .map_err(|e| format!("读取新版 Info.plist 失败: {e}"))?;
    if !plutil_out.status.success() {
        return Err("无法解析新版 Info.plist 元数据".to_string());
    }
    let plist: InfoPlistFields = serde_json::from_slice(&plutil_out.stdout)
        .map_err(|e| format!("解析新版 Info.plist JSON 失败: {e}"))?;

    if plist.bundle_id.as_deref() != Some(EXPECTED_BUNDLE_ID) {
        return Err(format!(
            "新版应用 Bundle ID 不匹配（预期 {EXPECTED_BUNDLE_ID}，实际 {:?}）",
            plist.bundle_id
        ));
    }

    let actual_ver = plist
        .short_version
        .as_deref()
        .ok_or_else(|| "新版 Info.plist 缺少 CFBundleShortVersionString".to_string())?;
    let actual_sem = parse_semver(actual_ver)?;
    let expected_sem = parse_semver(&candidate.version)?;
    if actual_sem != expected_sem {
        return Err(format!(
            "新版应用版本号不匹配（预期 {}，实际 {}）",
            expected_sem, actual_sem
        ));
    }

    let codesign_verify = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(staged_app)
        .output()
        .map_err(|e| format!("校验新版应用签名失败: {e}"))?;
    if !codesign_verify.status.success() {
        let stderr = String::from_utf8_lossy(&codesign_verify.stderr);
        return Err(format!("新版应用签名校验未通过: {}", stderr.trim()));
    }

    if let Some((true, current_team)) = inspect_bundle_codesign(target_app) {
        let (new_signed, new_team) = inspect_bundle_codesign(staged_app).unwrap_or((false, None));
        if !new_signed || new_team != current_team {
            return Err(
                "当前运行版本为已签名应用，禁止覆盖安装未签名或签名团队不一致的构建".to_string(),
            );
        }
    }

    Ok(())
}

pub fn spawn_swap_and_relaunch(prepared: &PreparedInstall) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let installer = &prepared.staged_app;
        let installer_kind = if installer.extension().and_then(|s| s.to_str()) == Some("msi") {
            "msi"
        } else {
            "nsis"
        };
        let script = r#"
$ErrorActionPreference = 'Stop'
$pidToWait = [int]$env:AH_UPDATE_PID
$installer = $env:AH_UPDATE_INSTALLER
$target = $env:AH_UPDATE_TARGET
$staging = $env:AH_UPDATE_STAGING
$installDir = [IO.Path]::GetDirectoryName($target)
$waited = 0
while (Get-Process -Id $pidToWait -ErrorAction SilentlyContinue) {
  if ($waited -ge 150) {
    exit 1
  }
  Start-Sleep -Milliseconds 200
  $waited++
}
Start-Sleep -Milliseconds 300
try {
  $hash = (Get-FileHash -LiteralPath $installer -Algorithm SHA256).Hash
  if (!$hash -or $hash -ne $env:AH_UPDATE_SHA256) { throw 'Installer hash mismatch' }
  if ($env:AH_UPDATE_KIND -eq 'msi') {
    $proc = Start-Process -FilePath "$env:SystemRoot\System32\msiexec.exe" -ArgumentList @('/i', "`"$installer`"", '/qn', '/norestart') -Wait -PassThru
  } else {
    $proc = Start-Process -FilePath $installer -ArgumentList @('/S', "/D=$installDir") -Wait -PassThru
  }
  if ($proc -and $proc.ExitCode -eq 0) {
    Start-Process -FilePath $target
  }
} finally {
  Remove-Item -LiteralPath $staging -Recurse -Force -ErrorAction SilentlyContinue
}
"#;
        Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                script,
            ])
            .env("AH_UPDATE_PID", std::process::id().to_string())
            .env("AH_UPDATE_INSTALLER", installer)
            .env("AH_UPDATE_TARGET", &prepared.target_app)
            .env("AH_UPDATE_STAGING", &prepared.staging_root)
            .env("AH_UPDATE_KIND", installer_kind)
            .env("AH_UPDATE_SHA256", &prepared.sha256)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("启动 Windows 更新安装程序失败: {e}"))?;
        Ok(())
    }

    #[cfg(not(target_os = "windows"))]
    {
        let parent = prepared
            .target_app
            .parent()
            .ok_or_else(|| "目标应用无父目录".to_string())?;
        let backup_app = parent.join(format!(".Antigravity Hub.app.bak-{}", std::process::id()));

        let script = r#"
pid="$1"
new_app="$2"
target_app="$3"
backup_app="$4"
staging_dir="$5"
n=0
while kill -0 "$pid" 2>/dev/null; do
  n=$((n + 1))
  if [ "$n" -ge 150 ]; then
    exit 1
  fi
  sleep 0.2
done
rm -rf "$backup_app"
if [ -e "$target_app" ]; then
  if ! mv "$target_app" "$backup_app"; then
    exit 1
  fi
fi
if ! mv "$new_app" "$target_app"; then
  if ! ditto "$new_app" "$target_app"; then
    rm -rf "$target_app"
    if [ -e "$backup_app" ]; then
      mv "$backup_app" "$target_app" || true
    fi
    exit 1
  fi
fi
rm -rf "$backup_app" "$staging_dir"
/usr/bin/open -n "$target_app" >/dev/null 2>&1 || true
"#;

        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", script, "ah-updater"])
            .arg(std::process::id().to_string())
            .arg(&prepared.staged_app)
            .arg(&prepared.target_app)
            .arg(&backup_app)
            .arg(&prepared.staging_root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        #[cfg(unix)]
        cmd.process_group(0);

        cmd.spawn()
            .map_err(|e| format!("启动更新替换与重启进程失败: {e}"))?;
        Ok(())
    }
}
