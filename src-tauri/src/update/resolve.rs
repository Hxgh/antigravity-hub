use std::collections::{BTreeMap, HashMap};
use std::path::Path;
#[cfg(target_os = "macos")]
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::Deserialize;
use url::Url;

use super::{current_version_str, BundleKind, PlatformKind, UpdateCandidate};
use crate::kit::{
    update_verify::{self, VerifyMetaErr, MAX_SIGNATURE_BYTES},
    updater as kit_updater,
};

pub const DEFAULT_RELEASE_BASE: &str = "https://github.com/Hxgh/antigravity-hub";
pub const DEFAULT_API_BASE: &str = "https://api.github.com/repos/Hxgh/antigravity-hub";
pub const REPO_SLUG: &str = "Hxgh/antigravity-hub";
pub const ASSET_PREFIX: &str = "antigravity-hub_";

#[derive(Debug, Clone)]
pub struct EndpointConfig {
    pub release_base: String,
    pub api_base: String,
    pub allow_insecure_localhost: bool,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            release_base: DEFAULT_RELEASE_BASE.to_string(),
            api_base: DEFAULT_API_BASE.to_string(),
            allow_insecure_localhost: false,
        }
    }
}

pub fn current_platform() -> PlatformKind {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        PlatformKind::DarwinAarch64
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        PlatformKind::WindowsX86_64
    }
    #[cfg(not(any(
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "windows", target_arch = "x86_64")
    )))]
    {
        PlatformKind::Unsupported
    }
}

pub fn app_bundle_for_exe(exe: &Path) -> Option<std::path::PathBuf> {
    let mut cur = exe.parent()?;
    // Typical bundle layout: Foo.app/Contents/MacOS/executable
    if cur.file_name().and_then(|s| s.to_str()) == Some("MacOS") {
        let contents = cur.parent()?;
        if contents.file_name().and_then(|s| s.to_str()) == Some("Contents") {
            let app = contents.parent()?;
            if app.extension().and_then(|s| s.to_str()) == Some("app") {
                return Some(app.to_path_buf());
            }
        }
    }
    while let Some(parent) = cur.parent() {
        if cur.extension().and_then(|s| s.to_str()) == Some("app") {
            return Some(cur.to_path_buf());
        }
        cur = parent;
    }
    None
}

#[cfg(target_os = "macos")]
pub fn inspect_bundle_codesign(app_path: &Path) -> Option<(bool, Option<String>)> {
    let output = Command::new("codesign")
        .args(["-dvv"])
        .arg(app_path)
        .output()
        .ok()?;
    if !output.status.success() {
        return Some((false, None));
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let mut is_adhoc = false;
    let mut team_id: Option<String> = None;
    let mut has_developer_id = false;
    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(sig) = trimmed.strip_prefix("Signature=") {
            if sig.trim().eq_ignore_ascii_case("adhoc") {
                is_adhoc = true;
            }
        } else if let Some(team) = trimmed.strip_prefix("TeamIdentifier=") {
            let val = team.trim();
            if !val.is_empty() && !val.eq_ignore_ascii_case("not set") {
                team_id = Some(val.to_string());
            }
        } else if let Some(auth) = trimmed.strip_prefix("Authority=") {
            if auth.contains("Developer ID Application") {
                has_developer_id = true;
            }
        }
    }
    let signed = !is_adhoc && team_id.is_some() && has_developer_id;
    Some((signed, team_id))
}

#[cfg(not(target_os = "macos"))]
pub fn inspect_bundle_codesign(_app_path: &Path) -> Option<(bool, Option<String>)> {
    None
}

pub fn platform_signed() -> bool {
    #[cfg(target_os = "macos")]
    {
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let Ok(canon) = exe.canonicalize() else {
            return false;
        };
        let Some(app_path) = app_bundle_for_exe(&canon) else {
            return false;
        };
        inspect_bundle_codesign(&app_path)
            .map(|(signed, _)| signed)
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

pub fn current_version() -> Result<semver::Version, String> {
    parse_semver(current_version_str())
}

pub fn parse_semver(raw: &str) -> Result<semver::Version, String> {
    let normalized = raw.trim().trim_start_matches(['v', 'V']);
    semver::Version::parse(normalized).map_err(|e| format!("版本号解析失败 ({raw}): {e}"))
}

pub fn validate_release_url(raw: &str) -> Result<String, String> {
    let parsed = Url::parse(raw.trim()).map_err(|_| "更新页面链接格式无效".to_string())?;
    if parsed.scheme() != "https" {
        return Err("仅允许使用 HTTPS 的 GitHub 发布页面链接".to_string());
    }
    let Some(host) = parsed.host_str() else {
        return Err("更新页面链接缺少主机名".to_string());
    };
    if !host.eq_ignore_ascii_case("github.com")
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || parsed.port().is_some()
    {
        return Err("仅允许打开 github.com 的发布页面".to_string());
    }
    let path = parsed.path().to_ascii_lowercase();
    let expected_prefix = format!("/{}/releases", REPO_SLUG.to_ascii_lowercase());
    if path != expected_prefix && !path.starts_with(&format!("{expected_prefix}/")) {
        return Err("仅允许打开官方仓库 Releases 页面".to_string());
    }
    Ok(parsed.into())
}

pub fn is_allowed_update_url(raw: &str, allow_insecure_localhost: bool) -> bool {
    let trimmed = raw.trim();
    if kit_updater::is_allowed_github_url(trimmed) {
        return true;
    }
    let Ok(url) = Url::parse(trimmed) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let host_lower = host.to_ascii_lowercase();
    cfg!(test)
        && allow_insecure_localhost
        && url.scheme() == "http"
        && (host_lower == "127.0.0.1" || host_lower == "localhost")
}

#[allow(deprecated)]
fn rustls_client_config() -> Result<rustls::ClientConfig, String> {
    // Keep ring provider to avoid native C/CMake build deps (aws-lc-sys) in macOS CI,
    // and cache system root certs across requests so Keychain isn't re-scanned every time.
    static CACHED_CONFIG: OnceLock<Result<rustls::ClientConfig, String>> = OnceLock::new();
    CACHED_CONFIG
        .get_or_init(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
            let mut root_store = rustls::RootCertStore::empty();
            let native = rustls_native_certs::load_native_certs();
            for cert in native.certs {
                let _ = root_store.add(cert);
            }
            if root_store.is_empty() {
                root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            }
            if root_store.is_empty() {
                return Err("无法加载系统 TLS 根证书".to_string());
            }
            Ok(rustls::ClientConfig::builder()
                .with_root_certificates(Arc::new(root_store))
                .with_no_client_auth())
        })
        .clone()
}

pub fn build_http_client(endpoints: &EndpointConfig) -> Result<reqwest::Client, String> {
    let allow_local = endpoints.allow_insecure_localhost;
    let tls = rustls_client_config()?;
    let redirect_policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 8 {
            return attempt.error("更新请求重定向次数过多");
        }
        let target = attempt.url().as_str();
        if is_allowed_update_url(target, allow_local) {
            attempt.follow()
        } else {
            attempt.error("更新请求被重定向至非受信域名")
        }
    });

    reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .https_only(!allow_local)
        .redirect(redirect_policy)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(45))
        .user_agent(format!("antigravity-hub-updater/{}", current_version_str()))
        .build()
        .map_err(|e| format!("初始化更新 HTTP 客户端失败: {e}"))
}

pub fn clean_release_notes(raw: &str) -> String {
    kit_updater::clean_release_notes(raw)
}

pub fn is_valid_sha256(raw: &str) -> bool {
    kit_updater::is_valid_sha256_hex(raw)
}

pub fn parse_sha256_sums(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.splitn(2, |c: char| c.is_ascii_whitespace());
        let Some(hash) = parts.next() else {
            continue;
        };
        let Some(rest) = parts.next() else {
            continue;
        };
        let filename = rest.trim().trim_start_matches('*');
        let base_name = filename.rsplit('/').next().unwrap_or(filename).trim();
        if is_valid_sha256(hash) && !base_name.is_empty() {
            map.insert(base_name.to_string(), hash.to_ascii_lowercase());
        }
    }
    map
}

#[derive(Debug, Deserialize)]
struct LatestManifest {
    version: String,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    pub_date: Option<String>,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    platforms: HashMap<String, LatestPlatform>,
}

#[derive(Debug, Deserialize)]
struct LatestPlatform {
    signature: Option<String>,
    url: String,
    sha256: String,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

fn select_platform_entries(mac_signed: bool) -> Vec<(&'static str, BundleKind)> {
    if mac_signed {
        vec![
            ("darwin-aarch64", BundleKind::MacAppTarGz),
            ("darwin-aarch64-dmg", BundleKind::MacDmg),
        ]
    } else {
        vec![
            ("darwin-aarch64-unsigned", BundleKind::MacAppTarGz),
            ("darwin-aarch64", BundleKind::MacAppTarGz),
            ("darwin-aarch64-unsigned-dmg", BundleKind::MacDmg),
            ("darwin-aarch64-dmg", BundleKind::MacDmg),
        ]
    }
}

fn select_platform_entries_for(
    kind: PlatformKind,
    mac_signed: bool,
) -> Vec<(&'static str, BundleKind)> {
    match kind {
        PlatformKind::DarwinAarch64 => select_platform_entries(mac_signed),
        PlatformKind::WindowsX86_64 => vec![
            ("windows-x86_64", BundleKind::WindowsNsis),
            ("windows-x86_64-nsis", BundleKind::WindowsNsis),
            ("windows-x86_64-msi", BundleKind::WindowsMsi),
        ],
        PlatformKind::Unsupported => Vec::new(),
    }
}

fn expected_asset_extension(kind: BundleKind) -> &'static str {
    match kind {
        BundleKind::MacAppTarGz => ".app.tar.gz",
        BundleKind::MacDmg => ".dmg",
        BundleKind::WindowsNsis => ".exe",
        BundleKind::WindowsMsi => ".msi",
    }
}

fn infer_asset_name(url: &str, expected_ext: &str) -> Option<String> {
    let parsed = Url::parse(url).ok()?;
    let seg = parsed.path_segments()?.next_back()?.trim();
    if seg.is_empty() || !seg.ends_with(expected_ext) {
        return None;
    }
    Some(seg.to_string())
}

fn merge_notes_from_releases(
    releases: &[GhRelease],
    current: &semver::Version,
    target: &semver::Version,
    allow_prerelease: bool,
) -> Option<String> {
    let mut entries: Vec<(semver::Version, String, String)> = Vec::new();
    for rel in releases {
        if rel.draft || (rel.prerelease && !allow_prerelease) {
            continue;
        }
        let Ok(ver) = parse_semver(&rel.tag_name) else {
            continue;
        };
        if ver <= *current || ver > *target {
            continue;
        }
        entries.push((
            ver,
            rel.tag_name.clone(),
            rel.body.as_deref().unwrap_or("").to_string(),
        ));
    }
    if entries.is_empty() {
        return None;
    }
    entries.sort_by(|a, b| b.0.cmp(&a.0));
    let pairs: Vec<(String, String)> = entries
        .into_iter()
        .map(|(_, tag, body)| (tag, body))
        .collect();
    let merged = kit_updater::merge_release_notes(&pairs);
    (!merged.is_empty()).then_some(merged)
}

async fn read_limited(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > limit {
            return Err("更新元数据超过大小上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn read_metadata(response: reqwest::Response) -> Result<String, String> {
    let bytes = read_limited(response, 4 * 1024 * 1024).await?;
    String::from_utf8(bytes).map_err(|_| "更新元数据编码无效".into())
}

async fn fetch_signature(client: &reqwest::Client, url: &str) -> Result<String, String> {
    let resp = client
        .get(format!("{url}.sig"))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| format!("获取 Minisign 签名失败: {e}"))?;
    String::from_utf8(read_limited(resp, MAX_SIGNATURE_BYTES).await?)
        .map_err(|_| "Minisign 签名编码无效".to_owned())
}

pub(super) fn validate_candidate(c: UpdateCandidate) -> Result<UpdateCandidate, String> {
    if !c.asset_name.starts_with(ASSET_PREFIX)
        || !c
            .asset_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
    {
        return Err("更新包文件名无效".into());
    }
    if c.signature.len() > MAX_SIGNATURE_BYTES {
        return Err("Minisign 签名超过大小上限".into());
    }
    update_verify::verify_signature_metadata(
        Some(super::update_public_key()),
        Some(&c.signature),
        &c.version,
        &c.asset_name,
    )
    .map_err(|e| match e {
        VerifyMetaErr::MissingSignature(msg) | VerifyMetaErr::InvalidSignature(msg) => msg,
    })?;
    Ok(c)
}

pub async fn resolve_candidate(
    client: &reqwest::Client,
    endpoints: &EndpointConfig,
    current: &semver::Version,
    kind: PlatformKind,
    mac_signed: bool,
    allow_prerelease: bool,
) -> Result<Option<UpdateCandidate>, String> {
    if matches!(kind, PlatformKind::Unsupported) {
        return Ok(None);
    }

    let release_base = endpoints.release_base.trim_end_matches('/');
    let api_base = endpoints.api_base.trim_end_matches('/');

    if ![release_base, api_base]
        .iter()
        .all(|url| is_allowed_update_url(url, endpoints.allow_insecure_localhost))
    {
        return Err("更新来源不受信任".into());
    }

    // Layer 1: latest.json
    let manifest_url = format!("{release_base}/releases/latest/download/latest.json");
    let result = match try_resolve_latest_json(
        client,
        &manifest_url,
        release_base,
        api_base,
        current,
        kind,
        mac_signed,
        allow_prerelease,
        endpoints.allow_insecure_localhost,
    )
    .await
    {
        Ok(Some(candidate)) => Ok(Some(candidate)),
        Ok(None) => Ok(None),
        Err(layer1_err) => {
            // Layer 2: GitHub Releases REST API + SHA256SUMS.txt
            match try_resolve_github_api(
                client,
                api_base,
                current,
                kind,
                mac_signed,
                allow_prerelease,
                endpoints.allow_insecure_localhost,
            )
            .await
            {
                Ok(Some(candidate)) => Ok(Some(candidate)),
                Ok(None) => Ok(None),
                Err(layer2_err) => {
                    // Layer 3: GitHub HTML releases/latest redirect + expanded_assets + SHA256SUMS.txt
                    match try_resolve_github_html(
                        client,
                        release_base,
                        current,
                        kind,
                        mac_signed,
                        endpoints.allow_insecure_localhost,
                    )
                    .await
                    {
                        Ok(result) => Ok(result),
                        Err(layer3_err) => Err(format!(
                            "检查更新失败（manifest: {layer1_err}; api: {layer2_err}; html: {layer3_err}）"
                        )),
                    }
                }
            }
        }
    }?;
    // Validate outside the transport fallback chain: a bad signature is terminal.
    result.map(validate_candidate).transpose()
}

#[allow(clippy::too_many_arguments)]
async fn try_resolve_latest_json(
    client: &reqwest::Client,
    manifest_url: &str,
    release_base: &str,
    api_base: &str,
    current: &semver::Version,
    kind: PlatformKind,
    mac_signed: bool,
    allow_prerelease: bool,
    allow_insecure_localhost: bool,
) -> Result<Option<UpdateCandidate>, String> {
    let resp = client
        .get(manifest_url)
        .send()
        .await
        .map_err(|e| format!("请求 latest.json 失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("latest.json 返回 HTTP {}", resp.status()));
    }
    let manifest: LatestManifest = serde_json::from_slice(&read_limited(resp, 1024 * 1024).await?)
        .map_err(|e| format!("解析 latest.json 失败: {e}"))?;

    let target_ver = parse_semver(&manifest.version)?;
    if target_ver <= *current {
        return Ok(None);
    }
    if !target_ver.pre.is_empty() && !allow_prerelease {
        return Ok(None);
    }

    let mut chosen: Option<(BundleKind, &LatestPlatform, String)> = None;
    for (key, bundle_kind) in select_platform_entries_for(kind, mac_signed) {
        if let Some(entry) = manifest.platforms.get(key) {
            let expected_ext = expected_asset_extension(bundle_kind);
            if is_allowed_update_url(&entry.url, allow_insecure_localhost)
                && is_valid_sha256(&entry.sha256)
            {
                if let Some(name) = infer_asset_name(&entry.url, expected_ext) {
                    if mac_signed && kit_updater::is_unsigned_asset_name(&name) {
                        continue;
                    }
                    chosen = Some((bundle_kind, entry, name));
                    break;
                }
            }
        }
    }

    let Some((bundle_kind, entry, asset_name)) = chosen else {
        return Err("latest.json 中缺少匹配的当前平台安装包元数据".to_string());
    };

    if entry.size == Some(0) {
        return Err("更新包大小无效".into());
    }
    let tag = manifest
        .tag
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| format!("v{target_ver}"));
    let release_url = manifest
        .url
        .filter(|u| is_allowed_update_url(u, allow_insecure_localhost))
        .unwrap_or_else(|| format!("{release_base}/releases/tag/{tag}"));

    let mut notes = clean_release_notes(manifest.notes.as_deref().unwrap_or(""));
    // Best-effort multi-version changelog merge when skipping releases.
    let api_releases_url = format!("{api_base}/releases?per_page=10");
    if let Ok(api_resp) = client
        .get(&api_releases_url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
    {
        if api_resp.status().is_success() {
            if let Ok(releases) = read_metadata(api_resp).await.and_then(|text| {
                serde_json::from_str::<Vec<GhRelease>>(&text).map_err(|e| e.to_string())
            }) {
                if let Some(merged) =
                    merge_notes_from_releases(&releases, current, &target_ver, allow_prerelease)
                {
                    notes = merged;
                }
            }
        }
    }

    Ok(Some(UpdateCandidate {
        version: target_ver.to_string(),
        tag,
        notes,
        pub_date: manifest.pub_date,
        signature: entry.signature.clone().unwrap_or_default(),
        release_url,
        asset_name,
        download_url: entry.url.clone(),
        sha256: entry.sha256.to_ascii_lowercase(),
        total: entry.size.unwrap_or(0),
        kind: bundle_kind,
    }))
}

fn match_asset_preference(
    name: &str,
    ver_str: &str,
    kind: PlatformKind,
    mac_signed: bool,
) -> Option<(u8, BundleKind)> {
    if matches!(kind, PlatformKind::WindowsX86_64) {
        let lower = name.to_ascii_lowercase();
        if !lower.contains(&ver_str.to_ascii_lowercase()) {
            return None;
        }
        let asset_kind = kit_updater::classify_asset_name(name)?;
        kit_updater::arch_match_score(name, "x86_64")?;
        if asset_kind == kit_updater::AssetKind::WindowsNsis
            && (lower.ends_with("_x64-setup.exe") || lower.ends_with("_x86_64-setup.exe"))
        {
            return Some((0, BundleKind::WindowsNsis));
        }
        if asset_kind == kit_updater::AssetKind::WindowsMsi
            && (lower.ends_with("_x64_en-us.msi")
                || lower.ends_with("_x64_en_us.msi")
                || lower.ends_with("_x86_64_en-us.msi")
                || lower.ends_with("_x86_64_en_us.msi"))
        {
            return Some((1, BundleKind::WindowsMsi));
        }
        return None;
    }
    if matches!(kind, PlatformKind::Unsupported) {
        return None;
    }
    let asset_kind = kit_updater::classify_asset_name(name)?;
    kit_updater::arch_match_score(name, "aarch64")?;
    let signed_tar = format!("{ASSET_PREFIX}{ver_str}_macos-arm64.app.tar.gz");
    let unsigned_tar = format!("{ASSET_PREFIX}{ver_str}_macos-arm64-unsigned.app.tar.gz");
    let signed_dmg = format!("{ASSET_PREFIX}{ver_str}_macos-arm64.dmg");
    let unsigned_dmg = format!("{ASSET_PREFIX}{ver_str}_macos-arm64-unsigned.dmg");
    let is_unsigned = kit_updater::is_unsigned_asset_name(name);

    if mac_signed {
        if is_unsigned {
            return None;
        }
        if name == signed_tar {
            return Some((0, BundleKind::MacAppTarGz));
        }
        if name == signed_dmg {
            return Some((1, BundleKind::MacDmg));
        }
        return match asset_kind {
            kit_updater::AssetKind::MacAppTarGz => Some((2, BundleKind::MacAppTarGz)),
            kit_updater::AssetKind::MacDmg => Some((3, BundleKind::MacDmg)),
            _ => None,
        };
    }

    if name == unsigned_tar {
        return Some((0, BundleKind::MacAppTarGz));
    }
    if name == signed_tar {
        return Some((1, BundleKind::MacAppTarGz));
    }
    if name == unsigned_dmg {
        return Some((2, BundleKind::MacDmg));
    }
    if name == signed_dmg {
        return Some((3, BundleKind::MacDmg));
    }
    match asset_kind {
        kit_updater::AssetKind::MacAppTarGz => Some((4, BundleKind::MacAppTarGz)),
        kit_updater::AssetKind::MacDmg => Some((5, BundleKind::MacDmg)),
        _ => None,
    }
}

async fn try_resolve_github_api(
    client: &reqwest::Client,
    api_base: &str,
    current: &semver::Version,
    kind: PlatformKind,
    mac_signed: bool,
    allow_prerelease: bool,
    allow_insecure_localhost: bool,
) -> Result<Option<UpdateCandidate>, String> {
    let url = format!("{api_base}/releases?per_page=15");
    let resp = client
        .get(&url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("请求 GitHub API 失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API 返回 HTTP {}", resp.status()));
    }
    let releases: Vec<GhRelease> = serde_json::from_str(&read_metadata(resp).await?)
        .map_err(|e| format!("解析 GitHub API 响应失败: {e}"))?;

    let mut sorted: Vec<(&GhRelease, semver::Version)> = releases
        .iter()
        .filter(|r| !r.draft && (allow_prerelease || !r.prerelease))
        .filter_map(|r| parse_semver(&r.tag_name).ok().map(|v| (r, v)))
        .collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1));

    let Some((latest_rel, target_ver)) = sorted.first().cloned() else {
        return Ok(None);
    };
    if target_ver <= *current {
        return Ok(None);
    }

    let sums = if let Some(sums_asset) = latest_rel
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.txt")
    {
        if !is_allowed_update_url(&sums_asset.browser_download_url, allow_insecure_localhost) {
            return Err("SHA256SUMS.txt 下载地址不受信任".to_string());
        }
        let sums_resp = client
            .get(&sums_asset.browser_download_url)
            .send()
            .await
            .map_err(|e| format!("获取 SHA256SUMS.txt 失败: {e}"))?
            .error_for_status()
            .map_err(|e| format!("读取 SHA256SUMS.txt 状态异常: {e}"))?;
        Some(parse_sha256_sums(&read_metadata(sums_resp).await?))
    } else {
        None
    };

    let ver_str = target_ver.to_string();
    let mut ranked: BTreeMap<u8, (BundleKind, &GhAsset, String)> = BTreeMap::new();
    for asset in &latest_rel.assets {
        let Some((rank, kind)) = match_asset_preference(&asset.name, &ver_str, kind, mac_signed)
        else {
            continue;
        };
        if !is_allowed_update_url(&asset.browser_download_url, allow_insecure_localhost) {
            continue;
        }
        let sha = asset
            .digest
            .as_deref()
            .and_then(kit_updater::parse_sha256_digest)
            .or_else(|| sums.as_ref().and_then(|map| map.get(&asset.name).cloned()));
        if let Some(sha) = sha {
            ranked.entry(rank).or_insert((kind, asset, sha));
        }
    }

    let Some((_, (kind, asset, sha256))) = ranked.into_iter().next() else {
        if sums.is_none() {
            return Err("Release 缺少 SHA256SUMS.txt".to_string());
        }
        return Err("Release 缺少匹配的带校验当前平台安装包".to_string());
    };

    let notes = merge_notes_from_releases(&releases, current, &target_ver, allow_prerelease)
        .unwrap_or_else(|| clean_release_notes(latest_rel.body.as_deref().unwrap_or("")));
    let release_url = latest_rel
        .html_url
        .clone()
        .filter(|u| is_allowed_update_url(u, allow_insecure_localhost))
        .unwrap_or_else(|| {
            format!(
                "{DEFAULT_RELEASE_BASE}/releases/tag/{}",
                latest_rel.tag_name
            )
        });

    Ok(Some(UpdateCandidate {
        version: ver_str,
        tag: latest_rel.tag_name.clone(),
        notes,
        pub_date: latest_rel.published_at.clone(),
        signature: fetch_signature(client, &asset.browser_download_url).await?,
        release_url,
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        sha256,
        total: asset.size,
        kind,
    }))
}

async fn try_resolve_github_html(
    client: &reqwest::Client,
    release_base: &str,
    current: &semver::Version,
    kind: PlatformKind,
    mac_signed: bool,
    allow_insecure_localhost: bool,
) -> Result<Option<UpdateCandidate>, String> {
    let latest_url = format!("{release_base}/releases/latest");
    let resp = client
        .get(&latest_url)
        .send()
        .await
        .map_err(|e| format!("请求 releases/latest 失败: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("releases/latest 返回 HTTP {}", resp.status()));
    }

    let final_url = resp.url().clone();
    let tag = extract_tag_from_url(&final_url)
        .ok_or_else(|| "无法从 GitHub Release 页面 URL 提取版本号".to_string())?;
    let target_ver = parse_semver(&tag)?;
    if target_ver <= *current {
        return Ok(None);
    }
    let notes = read_metadata(resp)
        .await
        .ok()
        .map(|html| kit_updater::extract_notes_from_release_html(&html))
        .unwrap_or_default();

    let sums_url = format!("{release_base}/releases/download/{tag}/SHA256SUMS.txt");
    let sums_resp = client
        .get(&sums_url)
        .send()
        .await
        .map_err(|e| format!("获取 HTML 回退 SHA256SUMS.txt 失败: {e}"))?;
    if !sums_resp.status().is_success() {
        return Err(format!("SHA256SUMS.txt 返回 HTTP {}", sums_resp.status()));
    }
    let sums = parse_sha256_sums(&read_metadata(sums_resp).await?);

    // Fetch expanded assets HTML fragment to verify downloadable filenames present on this release.
    let expanded_url = format!("{release_base}/releases/expanded_assets/{tag}");
    let expanded_html = match client.get(&expanded_url).send().await {
        Ok(r) if r.status().is_success() => read_metadata(r).await.unwrap_or_default(),
        _ => String::new(),
    };

    let ver_str = target_ver.to_string();
    let mut ranked: BTreeMap<u8, (BundleKind, String, String)> = BTreeMap::new();
    for (name, sha) in &sums {
        let Some((rank, kind)) = match_asset_preference(name, &ver_str, kind, mac_signed) else {
            continue;
        };
        if !expanded_html.is_empty() && !expanded_html.contains(name) {
            continue;
        }
        ranked
            .entry(rank)
            .or_insert((kind, name.clone(), sha.clone()));
    }

    let Some((_, (kind, asset_name, sha256))) = ranked.into_iter().next() else {
        return Err("HTML 回退未找到匹配的当前平台安装包".to_string());
    };

    let download_url = format!("{release_base}/releases/download/{tag}/{asset_name}");
    if !is_allowed_update_url(&download_url, allow_insecure_localhost) {
        return Err("拼接的更新下载地址不受信任".to_string());
    }
    let release_url = format!("{release_base}/releases/tag/{tag}");

    Ok(Some(UpdateCandidate {
        version: ver_str,
        tag,
        notes,
        pub_date: None,
        signature: fetch_signature(client, &download_url).await?,
        release_url,
        asset_name,
        download_url,
        sha256,
        total: 0,
        kind,
    }))
}

fn extract_tag_from_url(url: &Url) -> Option<String> {
    let segments: Vec<&str> = url.path_segments()?.collect();
    let tag_idx = segments.iter().position(|s| *s == "tag")?;
    let raw = segments.get(tag_idx + 1)?.trim();
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_release_assets_prefer_nsis_then_msi() {
        assert_eq!(
            match_asset_preference(
                "antigravity-hub_0.2.0_x64-setup.exe",
                "0.2.0",
                PlatformKind::WindowsX86_64,
                false,
            ),
            Some((0, BundleKind::WindowsNsis))
        );
        assert_eq!(
            match_asset_preference(
                "antigravity-hub_0.2.0_x64_en-US.msi",
                "0.2.0",
                PlatformKind::WindowsX86_64,
                false,
            ),
            Some((1, BundleKind::WindowsMsi))
        );
        assert_eq!(
            match_asset_preference(
                "antigravity-hub_0.2.0_macos-arm64.dmg",
                "0.2.0",
                PlatformKind::WindowsX86_64,
                false,
            ),
            None
        );
    }
}
