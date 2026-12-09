use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tiny_http::Server;
use tokio::sync::{watch, Mutex};

use crate::fs_safe::{ensure_dir_0700, write_json_atomic_0600};
use crate::models::{
    generate_device_key, mask_secret_preview, AuthorizedDeviceInfo, DeviceAuthRecord,
    DeviceCookieSession, WebServerConfig, WebServerStatus,
};

pub type AssetResolverFn = Arc<dyn Fn(&str) -> Option<(Vec<u8>, String)> + Send + Sync>;

pub(crate) const PAIRING_TTL: Duration = Duration::from_secs(120);
pub(crate) const SESSION_MAX_AGE: u64 = 90 * 24 * 60 * 60;
const DEVICES_FILE_VERSION: u32 = 2;
const MAX_PAIRINGS: usize = 128;
const MAX_DEVICES: usize = 128;
const MAX_SESSIONS_PER_DEVICE: usize = 8;
const FAILED_ATTEMPT_WINDOW: Duration = Duration::from_secs(60);
const MAX_ATTEMPT_ADDRESSES: usize = 1024;
const MAX_FAILED_ATTEMPTS: u8 = 10;

#[derive(Debug, Clone)]
pub struct AuthenticatedDevice {
    pub device_id: String,
    pub device_name: String,
}

struct Pairing {
    origin: String,
    device_id: String,
    source_session_hash: Option<String>,
    expires_at: Instant,
}

struct AuthAttempts {
    first: Instant,
    count: u8,
}

pub(crate) fn normalize_web_origin(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    Some(url.origin().ascii_serialization())
}

pub fn default_bind_host(allow_lan: bool) -> &'static str {
    if allow_lan {
        "0.0.0.0"
    } else {
        "127.0.0.1"
    }
}

pub fn parse_bind_ip(raw: &str) -> Option<IpAddr> {
    raw.trim().parse::<IpAddr>().ok()
}

pub fn format_socket_addr(ip: IpAddr, port: u16) -> String {
    SocketAddr::new(ip, port).to_string()
}

pub fn format_http_url(ip: IpAddr, port: u16) -> String {
    match ip {
        IpAddr::V4(v4) => format!("http://{v4}:{port}/"),
        IpAddr::V6(v6) => format!("http://[{v6}]:{port}/"),
    }
}

fn devices_file_version() -> u32 {
    DEVICES_FILE_VERSION
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyDeviceSessionRecord {
    session_id: String,
    session_token: String,
    device_name: String,
    remote_ip: String,
    user_agent: String,
    created_at: String,
    last_seen_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct DevicesFile {
    #[serde(default = "devices_file_version")]
    version: u32,
    #[serde(default)]
    devices: Vec<DeviceAuthRecord>,
    #[serde(default, skip_serializing)]
    sessions: Vec<LegacyDeviceSessionRecord>,
}

pub fn detect_lan_ipv4() -> Option<String> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    // UDP connect to a non-transmitted documentation address lets the OS pick the primary outbound interface IP.
    socket.connect("192.0.2.1:80").ok()?;
    let addr = socket.local_addr().ok()?;
    let ip = addr.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip.to_string())
    }
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    if a_bytes.len() != b_bytes.len() || a_bytes.is_empty() {
        return false;
    }
    let mut diff: u8 = 0;
    for (x, y) in a_bytes.iter().zip(b_bytes.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub(crate) fn is_device_session_token(token: &str) -> bool {
    token.strip_prefix("st_").is_some_and(|raw| {
        raw.len() == 32 && raw.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

pub fn summarize_user_agent(ua: &str) -> String {
    let lower = ua.to_ascii_lowercase();
    let os = if lower.contains("iphone") {
        "iPhone"
    } else if lower.contains("ipad") {
        "iPad"
    } else if lower.contains("android") {
        "Android"
    } else if lower.contains("mac os") || lower.contains("macintosh") {
        "macOS"
    } else if lower.contains("windows") {
        "Windows"
    } else if lower.contains("linux") {
        "Linux"
    } else if lower.contains("curl") {
        "CLI / curl"
    } else {
        "Web Client"
    };

    let browser = if lower.contains("edg") {
        "Edge"
    } else if lower.contains("chrome") || lower.contains("crios") {
        "Chrome"
    } else if lower.contains("firefox") || lower.contains("fxios") {
        "Firefox"
    } else if lower.contains("safari") {
        "Safari"
    } else {
        ""
    };

    if browser.is_empty() {
        os.to_string()
    } else {
        format!("{os} · {browser}")
    }
}

fn sanitize_device_name(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|name| name.chars().filter(|c| !c.is_control()).take(80).collect::<String>())
        .filter(|name| !name.trim().is_empty())
}

fn sanitize_user_agent(ua: &str) -> String {
    ua.chars().filter(|c| !c.is_control()).take(512).collect()
}

pub struct SessionStore {
    devices: Mutex<Vec<DeviceAuthRecord>>,
    data_dir: Mutex<PathBuf>,
    pairings: Mutex<HashMap<String, Pairing>>,
    attempts: Mutex<HashMap<(String, bool), AuthAttempts>>,
}

impl SessionStore {
    pub fn new(initial_data_dir: PathBuf) -> Self {
        let loaded = load_devices_from_disk(&initial_data_dir);
        Self {
            devices: Mutex::new(loaded),
            data_dir: Mutex::new(initial_data_dir),
            pairings: Mutex::new(HashMap::new()),
            attempts: Mutex::new(HashMap::new()),
        }
    }

    pub async fn switch_data_dir(&self, new_dir: PathBuf) {
        let mut devices = self.devices.lock().await;
        let mut dir_guard = self.data_dir.lock().await;
        if *dir_guard != new_dir {
            *devices = load_devices_from_disk(&new_dir);
            *dir_guard = new_dir.clone();
            self.pairings.lock().await.clear();
            self.attempts.lock().await.clear();
        }
    }

    pub async fn device_count(&self) -> usize {
        self.devices.lock().await.len()
    }

    pub async fn create_device(
        &self,
        custom_name: Option<String>,
    ) -> Result<(AuthorizedDeviceInfo, String), String> {
        let mut devices = self.devices.lock().await;
        if devices.len() >= MAX_DEVICES {
            return Err("已达到授权设备数量上限，请先吊销不再使用的设备".to_string());
        }

        let cleaned = sanitize_device_name(custom_name.as_deref());
        let auto_named = cleaned.is_none();
        let device_name = cleaned.unwrap_or_else(|| next_auto_device_name(&devices));
        let raw_key = generate_device_key();
        let now = Utc::now().to_rfc3339();
        let record = DeviceAuthRecord {
            device_id: format!("dev_{}", uuid::Uuid::new_v4().simple()),
            device_name,
            auto_named,
            key_hash: token_fingerprint(&raw_key),
            key_preview: mask_secret_preview(&raw_key),
            sessions: Vec::new(),
            remote_ip: String::new(),
            user_agent: String::new(),
            created_at: now,
            last_seen_at: None,
        };

        let mut next = devices.clone();
        next.push(record.clone());
        self.persist(&next).await?;
        *devices = next;
        Ok((to_device_info(&record, false), raw_key))
    }

    pub async fn rotate_device_key(
        &self,
        device_id: &str,
    ) -> Result<(AuthorizedDeviceInfo, String), String> {
        let mut devices = self.devices.lock().await;
        let Some(pos) = devices.iter().position(|d| d.device_id == device_id) else {
            return Err("未找到该授权设备".to_string());
        };
        let raw_key = generate_device_key();
        let mut next = devices.clone();
        next[pos].key_hash = token_fingerprint(&raw_key);
        next[pos].key_preview = mask_secret_preview(&raw_key);
        next[pos].sessions.clear();
        let updated = next[pos].clone();
        self.persist(&next).await?;
        self.pairings.lock().await.retain(|_, entry| entry.device_id != device_id);
        *devices = next;
        Ok((to_device_info(&updated, false), raw_key))
    }

    pub async fn rename_device(
        &self,
        device_id: &str,
        new_name: &str,
    ) -> Result<bool, String> {
        let Some(cleaned) = sanitize_device_name(Some(new_name)) else {
            return Err("设备名称不能为空".to_string());
        };
        let mut devices = self.devices.lock().await;
        let Some(pos) = devices.iter().position(|d| d.device_id == device_id) else {
            return Ok(false);
        };
        let mut next = devices.clone();
        next[pos].device_name = cleaned;
        next[pos].auto_named = false;
        self.persist(&next).await?;
        *devices = next;
        Ok(true)
    }

    pub async fn authenticate_device_key(
        &self,
        candidate_key: &str,
        remote_ip: String,
        user_agent: String,
        create_session: bool,
    ) -> Result<Option<(AuthenticatedDevice, Option<String>)>, String> {
        let trimmed = candidate_key.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let candidate_hash = token_fingerprint(trimmed);
        let mut devices = self.devices.lock().await;

        let mut matched_idx = None;
        for (idx, device) in devices.iter().enumerate() {
            if !device.key_hash.is_empty() && constant_time_eq(&device.key_hash, &candidate_hash) {
                matched_idx = Some(idx);
            }
        }
        let Some(pos) = matched_idx else {
            return Ok(None);
        };

        let now = Utc::now().to_rfc3339();
        let clean_ua = sanitize_user_agent(&user_agent);
        let mut next = devices.clone();
        let device = &mut next[pos];
        device.sessions.retain(cookie_session_is_active);
        if device.auto_named && !clean_ua.trim().is_empty() {
            device.device_name = summarize_user_agent(&clean_ua);
            device.auto_named = false;
        }
        if !remote_ip.is_empty() {
            device.remote_ip = remote_ip.clone();
        }
        if !clean_ua.is_empty() {
            device.user_agent = clean_ua.clone();
        }
        device.last_seen_at = Some(now.clone());

        let raw_session = if create_session {
            let token = format!("st_{}", uuid::Uuid::new_v4().simple());
            attach_session(
                &mut device.sessions,
                DeviceCookieSession {
                    token_hash: token_fingerprint(&token),
                    created_at: now.clone(),
                    last_seen_at: now,
                    remote_ip,
                    user_agent: clean_ua,
                },
            );
            Some(token)
        } else {
            None
        };

        let auth = AuthenticatedDevice {
            device_id: device.device_id.clone(),
            device_name: device.device_name.clone(),
        };
        if create_session {
            self.persist(&next).await?;
        } else {
            let dir = self.data_dir.lock().await.clone();
            let _ = save_devices_to_disk(&dir, &next);
        }
        *devices = next;
        Ok(Some((auth, raw_session)))
    }

    pub(crate) async fn issue_pairing(
        &self,
        source_token: Option<&str>,
        desktop_device_id: Option<&str>,
        target_origin: String,
    ) -> Result<String, (u16, String)> {
        let devices = self.devices.lock().await;
        let (device_id, source_session_hash) = if let Some(token) = source_token {
            find_active_session(&devices, token)
                .map(|(dev, sess_hash)| (dev.device_id.clone(), Some(sess_hash)))
                .ok_or_else(|| (401, "请先登录此浏览器，再连接另一个地址".to_string()))?
        } else if let Some(dev_id) = desktop_device_id {
            let exists = devices.iter().any(|d| d.device_id == dev_id);
            if !exists {
                return Err((404, "未找到该授权设备".to_string()));
            }
            (dev_id.to_string(), None)
        } else {
            return Err((400, "请先指定要配对的授权设备".to_string()));
        };

        let mut pairings = self.pairings.lock().await;
        let now = Instant::now();
        pairings.retain(|_, entry| entry.expires_at > now);
        if pairings.len() >= MAX_PAIRINGS {
            return Err((429, "当前配对请求较多，请稍后重试".to_string()));
        }
        let ticket = format!("pair_{}", uuid::Uuid::new_v4().simple());
        pairings.insert(
            token_fingerprint(&ticket),
            Pairing {
                origin: target_origin,
                device_id,
                source_session_hash,
                expires_at: now + PAIRING_TTL,
            },
        );
        Ok(ticket)
    }

    pub(crate) async fn redeem_pairing(
        &self,
        ticket: &str,
        origin: &str,
        remote_ip: String,
        user_agent: String,
    ) -> Result<(AuthenticatedDevice, String), (u16, String)> {
        let mut devices = self.devices.lock().await;
        let digest = token_fingerprint(ticket);
        let device_id = {
            let mut pairings = self.pairings.lock().await;
            let now = Instant::now();
            pairings.retain(|_, entry| entry.expires_at > now);
            let matched_device_id = pairings.get(&digest).and_then(|entry| {
                if entry.origin != origin {
                    return None;
                }
                let device = devices.iter().find(|d| d.device_id == entry.device_id)?;
                let source_valid = entry.source_session_hash.as_ref().is_none_or(|hash| {
                    device
                        .sessions
                        .iter()
                        .any(|s| cookie_session_is_active(s) && constant_time_eq(&s.token_hash, hash))
                });
                source_valid.then(|| entry.device_id.clone())
            });
            let Some(device_id) = matched_device_id else {
                return Err((401, "配对链接已失效或与此地址不匹配".to_string()));
            };
            pairings.remove(&digest);
            device_id
        };

        let Some(pos) = devices.iter().position(|d| d.device_id == device_id) else {
            return Err((401, "配对链接已失效或与此地址不匹配".to_string()));
        };

        let now = Utc::now().to_rfc3339();
        let clean_ua = sanitize_user_agent(&user_agent);
        let raw_token = format!("st_{}", uuid::Uuid::new_v4().simple());
        let mut next = devices.clone();
        let device = &mut next[pos];
        device.sessions.retain(cookie_session_is_active);
        if device.auto_named && !clean_ua.trim().is_empty() {
            device.device_name = summarize_user_agent(&clean_ua);
            device.auto_named = false;
        }
        if !remote_ip.is_empty() {
            device.remote_ip = remote_ip.clone();
        }
        if !clean_ua.is_empty() {
            device.user_agent = clean_ua.clone();
        }
        device.last_seen_at = Some(now.clone());
        attach_session(
            &mut device.sessions,
            DeviceCookieSession {
                token_hash: token_fingerprint(&raw_token),
                created_at: now.clone(),
                last_seen_at: now,
                remote_ip,
                user_agent: clean_ua,
            },
        );
        let auth = AuthenticatedDevice {
            device_id: device.device_id.clone(),
            device_name: device.device_name.clone(),
        };
        self.persist(&next).await.map_err(|error| (500, error))?;
        *devices = next;
        Ok((auth, raw_token))
    }

    pub(crate) async fn ensure_auth_budget(
        &self,
        remote_ip: &str,
        pairing: bool,
    ) -> Result<(), (u16, String)> {
        let mut attempts = self.attempts.lock().await;
        let key = (remote_ip.to_string(), pairing);
        attempts.retain(|_, entry| entry.first.elapsed() < FAILED_ATTEMPT_WINDOW);
        if attempts
            .get(&key)
            .is_some_and(|entry| entry.count >= MAX_FAILED_ATTEMPTS)
            || (attempts.len() >= MAX_ATTEMPT_ADDRESSES && !attempts.contains_key(&key))
        {
            return Err((429, "认证尝试过多，请稍后重试".to_string()));
        }
        Ok(())
    }

    pub(crate) async fn record_auth_attempt(&self, remote_ip: &str, pairing: bool, success: bool) {
        let mut attempts = self.attempts.lock().await;
        let key = (remote_ip.to_string(), pairing);
        if success {
            attempts.remove(&key);
        } else {
            attempts
                .entry(key)
                .or_insert_with(|| AuthAttempts {
                    first: Instant::now(),
                    count: 0,
                })
                .count += 1;
        }
    }

    pub(crate) async fn invalidate_pairings(&self) {
        self.pairings.lock().await.clear();
    }

    pub(crate) async fn has_session(&self, token: &str) -> bool {
        let devices = self.devices.lock().await;
        find_active_session(&devices, token).is_some()
    }

    pub async fn validate_session_token(
        &self,
        token: &str,
        remote_ip: &str,
        user_agent: &str,
    ) -> Option<AuthenticatedDevice> {
        let mut devices = self.devices.lock().await;
        let (dev_idx, sess_idx) = find_active_session_indices(&devices, token)?;
        let now = Utc::now().to_rfc3339();
        let clean_ua = sanitize_user_agent(user_agent);
        let device = &mut devices[dev_idx];
        let sess = &mut device.sessions[sess_idx];
        if !sess.token_hash.starts_with("sha256:") {
            sess.token_hash = token_fingerprint(token);
        }
        sess.last_seen_at = now.clone();
        if !remote_ip.is_empty() {
            sess.remote_ip = remote_ip.to_string();
            device.remote_ip = remote_ip.to_string();
        }
        if !clean_ua.is_empty() {
            sess.user_agent = clean_ua.clone();
            device.user_agent = clean_ua;
        }
        device.last_seen_at = Some(now);
        let auth = AuthenticatedDevice {
            device_id: device.device_id.clone(),
            device_name: device.device_name.clone(),
        };
        let dir = self.data_dir.lock().await.clone();
        let _ = save_devices_to_disk(&dir, &devices);
        Some(auth)
    }

    pub async fn list_devices(&self, current_token: Option<&str>) -> Vec<AuthorizedDeviceInfo> {
        let devices = self.devices.lock().await;
        let current_device_id = current_token.and_then(|tok| {
            find_active_session(&devices, tok)
                .map(|(d, _)| d.device_id.clone())
                .or_else(|| {
                    let digest = token_fingerprint(tok);
                    devices
                        .iter()
                        .find(|d| !d.key_hash.is_empty() && constant_time_eq(&d.key_hash, &digest))
                        .map(|d| d.device_id.clone())
                })
        });
        devices
            .iter()
            .rev()
            .map(|d| to_device_info(d, current_device_id.as_deref() == Some(d.device_id.as_str())))
            .collect()
    }

    pub async fn revoke_device(&self, device_id: &str) -> Result<bool, String> {
        let mut devices = self.devices.lock().await;
        let mut next = devices.clone();
        next.retain(|device| device.device_id != device_id);
        if next.len() == devices.len() {
            return Ok(false);
        }
        self.persist(&next).await?;
        self.pairings
            .lock()
            .await
            .retain(|_, entry| entry.device_id != device_id);
        *devices = next;
        Ok(true)
    }

    pub async fn logout_by_token(&self, token: &str) -> Result<bool, String> {
        let mut devices = self.devices.lock().await;
        let Some((dev_idx, sess_idx)) = find_active_session_indices(&devices, token) else {
            return Ok(false);
        };
        let mut next = devices.clone();
        let removed_hash = next[dev_idx].sessions.remove(sess_idx).token_hash;
        let normalized_hash = if removed_hash.starts_with("sha256:") {
            removed_hash
        } else {
            token_fingerprint(token)
        };
        // Legacy session-only devices without a device key have no way to log back in once signed out.
        if next[dev_idx].key_hash.is_empty() && next[dev_idx].sessions.is_empty() {
            let removed_id = next.remove(dev_idx).device_id;
            self.persist(&next).await?;
            self.pairings
                .lock()
                .await
                .retain(|_, entry| entry.device_id != removed_id);
        } else {
            self.persist(&next).await?;
            self.pairings.lock().await.retain(|_, entry| {
                entry
                    .source_session_hash
                    .as_deref()
                    .is_none_or(|hash| !constant_time_eq(hash, &normalized_hash))
            });
        }
        *devices = next;
        Ok(true)
    }

    pub async fn clear_all(&self) -> Result<(), String> {
        let mut devices = self.devices.lock().await;
        self.persist(&[]).await?;
        devices.clear();
        self.pairings.lock().await.clear();
        Ok(())
    }

    async fn persist(&self, devices: &[DeviceAuthRecord]) -> Result<(), String> {
        let dir = self.data_dir.lock().await;
        save_devices_to_disk(&dir, devices).map_err(|_| "无法保存 Web 设备授权记录".to_string())
    }
}

fn next_auto_device_name(devices: &[DeviceAuthRecord]) -> String {
    let mut n = devices.len() + 1;
    loop {
        let candidate = format!("Web 设备 {n}");
        if !devices.iter().any(|d| d.device_name == candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn attach_session(sessions: &mut Vec<DeviceCookieSession>, session: DeviceCookieSession) {
    sessions.retain(cookie_session_is_active);
    while sessions.len() >= MAX_SESSIONS_PER_DEVICE {
        if let Some((oldest_idx, _)) = sessions
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.last_seen_at.cmp(&b.last_seen_at))
        {
            sessions.remove(oldest_idx);
        } else {
            break;
        }
    }
    sessions.push(session);
}

fn to_device_info(record: &DeviceAuthRecord, is_current: bool) -> AuthorizedDeviceInfo {
    let active_sessions = record
        .sessions
        .iter()
        .filter(|s| cookie_session_is_active(s))
        .count();
    AuthorizedDeviceInfo {
        device_id: record.device_id.clone(),
        device_name: record.device_name.clone(),
        key_preview: record.key_preview.clone(),
        has_key: !record.key_hash.is_empty(),
        active_sessions,
        remote_ip: record.remote_ip.clone(),
        user_agent: record.user_agent.clone(),
        created_at: record.created_at.clone(),
        last_seen_at: record.last_seen_at.clone(),
        is_current,
    }
}

fn token_fingerprint(token: &str) -> String {
    format!("sha256:{}", hex::encode(Sha256::digest(token.as_bytes())))
}

fn cookie_session_matches(session: &DeviceCookieSession, token: &str) -> bool {
    if session.token_hash.starts_with("sha256:") {
        constant_time_eq(&session.token_hash, &token_fingerprint(token))
    } else {
        constant_time_eq(&session.token_hash, token)
    }
}

fn cookie_session_is_active(session: &DeviceCookieSession) -> bool {
    chrono::DateTime::parse_from_rfc3339(&session.created_at).is_ok_and(|created| {
        Utc::now().signed_duration_since(created).num_seconds() < SESSION_MAX_AGE as i64
    })
}

fn find_active_session_indices(devices: &[DeviceAuthRecord], token: &str) -> Option<(usize, usize)> {
    for (dev_idx, device) in devices.iter().enumerate() {
        for (sess_idx, sess) in device.sessions.iter().enumerate() {
            if cookie_session_is_active(sess) && cookie_session_matches(sess, token) {
                return Some((dev_idx, sess_idx));
            }
        }
    }
    None
}

fn find_active_session<'a>(
    devices: &'a [DeviceAuthRecord],
    token: &str,
) -> Option<(&'a DeviceAuthRecord, String)> {
    let (dev_idx, sess_idx) = find_active_session_indices(devices, token)?;
    let device = &devices[dev_idx];
    let sess = &device.sessions[sess_idx];
    let hash = if sess.token_hash.starts_with("sha256:") {
        sess.token_hash.clone()
    } else {
        token_fingerprint(token)
    };
    Some((device, hash))
}

fn sessions_path(data_dir: &Path) -> PathBuf {
    data_dir.join("sessions.json")
}

fn load_devices_from_disk(data_dir: &Path) -> Vec<DeviceAuthRecord> {
    let path = sessions_path(data_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_str::<DevicesFile>(&raw) else {
        return Vec::new();
    };
    if !file.devices.is_empty() || file.sessions.is_empty() {
        return file.devices;
    }
    // Seamless v1 -> v2 migration: preserve existing active browser sessions as devices.
    file.sessions
        .into_iter()
        .filter_map(|legacy| {
            let token_hash = if legacy.session_token.starts_with("sha256:") {
                legacy.session_token
            } else {
                token_fingerprint(&legacy.session_token)
            };
            let sess = DeviceCookieSession {
                token_hash,
                created_at: legacy.created_at.clone(),
                last_seen_at: legacy.last_seen_at.clone(),
                remote_ip: legacy.remote_ip.clone(),
                user_agent: legacy.user_agent.clone(),
            };
            if !cookie_session_is_active(&sess) {
                return None;
            }
            Some(DeviceAuthRecord {
                device_id: legacy.session_id,
                device_name: legacy.device_name,
                auto_named: false,
                key_hash: String::new(),
                key_preview: String::new(),
                sessions: vec![sess],
                remote_ip: legacy.remote_ip,
                user_agent: legacy.user_agent,
                created_at: legacy.created_at,
                last_seen_at: Some(legacy.last_seen_at),
            })
        })
        .collect()
}

fn save_devices_to_disk(data_dir: &Path, devices: &[DeviceAuthRecord]) -> Result<(), String> {
    ensure_dir_0700(data_dir)?;
    write_json_atomic_0600(
        &sessions_path(data_dir),
        &DevicesFile {
            version: DEVICES_FILE_VERSION,
            devices: devices.to_vec(),
            sessions: Vec::new(),
        },
    )
}

struct RunningHandle {
    server: Arc<Server>,
    bind_host: String,
    port: u16,
    join_handle: Option<std::thread::JoinHandle<()>>,
}

pub struct WebServerManager {
    running: Mutex<Option<RunningHandle>>,
    last_error: Mutex<Option<String>>,
    asset_resolver: Mutex<Option<AssetResolverFn>>,
    shutdown_tx: watch::Sender<u64>,
}

impl Default for WebServerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl WebServerManager {
    pub fn new() -> Self {
        let (shutdown_tx, _) = watch::channel(0u64);
        Self {
            running: Mutex::new(None),
            last_error: Mutex::new(None),
            asset_resolver: Mutex::new(None),
            shutdown_tx,
        }
    }

    pub fn subscribe_shutdown(&self) -> watch::Receiver<u64> {
        self.shutdown_tx.subscribe()
    }

    pub async fn set_asset_resolver(&self, resolver: AssetResolverFn) {
        *self.asset_resolver.lock().await = Some(resolver);
    }

    pub async fn get_asset_resolver(&self) -> Option<AssetResolverFn> {
        self.asset_resolver.lock().await.clone()
    }

    pub async fn start_with_server(
        &self,
        bind_host: String,
        port: u16,
        server: Arc<Server>,
        join_handle: std::thread::JoinHandle<()>,
    ) {
        self.stop().await;
        *self.last_error.lock().await = None;
        *self.running.lock().await = Some(RunningHandle {
            server,
            bind_host,
            port,
            join_handle: Some(join_handle),
        });
    }

    pub async fn set_error(&self, err: Option<String>) {
        *self.last_error.lock().await = err;
    }

    pub async fn stop(&self) {
        let next_gen = self.shutdown_tx.borrow().wrapping_add(1);
        let _ = self.shutdown_tx.send(next_gen);
        let existing = self.running.lock().await.take();
        if let Some(mut handle) = existing {
            handle.server.unblock();
            if let Some(jh) = handle.join_handle.take() {
                let _ = tokio::task::spawn_blocking(move || jh.join()).await;
            }
        }
    }

    pub async fn build_status(
        &self,
        cfg: &WebServerConfig,
        sessions: &SessionStore,
        current_token: Option<&str>,
    ) -> WebServerStatus {
        let normalized_cfg = normalize_web_server_config_lossy(cfg.clone());
        let guard = self.running.lock().await;
        let (is_running, active_host, active_port) = match guard.as_ref() {
            Some(h) => (true, h.bind_host.clone(), h.port),
            None => (false, normalized_cfg.bind_host.clone(), normalized_cfg.port),
        };
        drop(guard);

        let lan_ip = detect_lan_ipv4();
        let (local_url, lan_url) = if is_running {
            match parse_bind_ip(&active_host) {
                Some(ip) if ip.is_unspecified() => {
                    let local = match ip {
                        IpAddr::V4(_) => format!("http://127.0.0.1:{active_port}/"),
                        IpAddr::V6(_) => format!("http://[::1]:{active_port}/"),
                    };
                    let lan = lan_ip
                        .as_ref()
                        .map(|lan| format!("http://{lan}:{active_port}/"));
                    (Some(local), lan)
                }
                Some(ip) if ip.is_loopback() => (Some(format_http_url(ip, active_port)), None),
                Some(ip) => (None, Some(format_http_url(ip, active_port))),
                None => (Some(format!("http://127.0.0.1:{active_port}/")), None),
            }
        } else {
            (None, None)
        };

        WebServerStatus {
            running: is_running,
            auto_start: normalized_cfg.auto_start,
            allow_lan: normalized_cfg.allow_lan,
            bind_host: active_host,
            port: active_port,
            require_auth: true,
            lan_ip,
            local_url,
            lan_url,
            devices: sessions.list_devices(current_token).await,
            last_error: self.last_error.lock().await.clone(),
        }
    }
}

pub fn normalize_web_server_config_lossy(mut cfg: WebServerConfig) -> WebServerConfig {
    let resolved_ip = parse_bind_ip(&cfg.bind_host).filter(|ip| {
        if cfg.allow_lan {
            !ip.is_loopback()
        } else {
            ip.is_loopback()
        }
    });
    cfg.bind_host = resolved_ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(|| default_bind_host(cfg.allow_lan).to_string());
    cfg.require_auth = true;
    cfg
}

pub fn validate_and_normalize_web_server_config(
    mut cfg: WebServerConfig,
) -> Result<WebServerConfig, String> {
    if cfg.port == 0 {
        return Err("服务端口必须在 1 到 65535 之间".to_string());
    }
    let raw_host = cfg.bind_host.trim();
    let ip = if raw_host.is_empty() {
        default_bind_host(cfg.allow_lan)
            .parse::<IpAddr>()
            .expect("default bind host is valid ip")
    } else {
        parse_bind_ip(raw_host).ok_or_else(|| {
            "监听地址必须为有效的 IPv4 或 IPv6 地址（例如 127.0.0.1、0.0.0.0 或本机局域网 IP）"
                .to_string()
        })?
    };

    if !cfg.allow_lan && !ip.is_loopback() {
        return Err(
            "未开启局域网访问时，监听地址必须为本机回环地址（如 127.0.0.1 或 ::1）".to_string(),
        );
    }
    if cfg.allow_lan && ip.is_loopback() {
        return Err(
            "开启局域网访问时，监听地址不能为本机回环地址（可使用 0.0.0.0 或具体局域网 IP）"
                .to_string(),
        );
    }

    cfg.bind_host = ip.to_string();
    cfg.require_auth = true;
    Ok(cfg)
}
