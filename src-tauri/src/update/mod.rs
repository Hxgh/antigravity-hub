pub mod install;
pub mod resolve;
mod tests;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{watch, Mutex};

use resolve::{
    build_http_client, current_platform, current_version, parse_semver, platform_signed,
    resolve_candidate, EndpointConfig, ASSET_PREFIX,
};

pub const UPDATE_STATE_EVENT: &str = "update-state";
const HASH_CHUNK_BYTES: usize = 64 * 1024;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(120);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformKind {
    DarwinAarch64,
    WindowsX86_64,
    Unsupported,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleKind {
    MacAppTarGz,
    MacDmg,
    WindowsNsis,
    WindowsMsi,
}

#[derive(Debug, Clone)]
pub struct UpdateCandidate {
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub release_url: String,
    pub asset_name: String,
    pub download_url: String,
    pub sha256: String,
    pub total_bytes: u64,
    pub kind: BundleKind,
}

#[derive(Debug, Clone)]
pub struct CachedArtifact {
    pub candidate: UpdateCandidate,
    pub path: PathBuf,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorStage {
    Check,
    Download,
    Verify,
    Install,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateState {
    Idle,
    Checking,
    #[serde(rename_all = "camelCase")]
    UpToDate {
        current: String,
        checked_at: u64,
    },
    #[serde(rename_all = "camelCase")]
    Available {
        current: String,
        version: String,
        tag: String,
        notes: String,
        published_at: Option<String>,
        release_url: String,
        asset_name: String,
        total_bytes: u64,
    },
    #[serde(rename_all = "camelCase")]
    Downloading {
        current: String,
        version: String,
        tag: String,
        notes: String,
        published_at: Option<String>,
        release_url: String,
        asset_name: String,
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    #[serde(rename_all = "camelCase")]
    Paused {
        current: String,
        version: String,
        tag: String,
        notes: String,
        published_at: Option<String>,
        release_url: String,
        asset_name: String,
        downloaded_bytes: u64,
        total_bytes: u64,
    },
    #[serde(rename_all = "camelCase")]
    Ready {
        current: String,
        version: String,
        tag: String,
        notes: String,
        published_at: Option<String>,
        release_url: String,
        asset_name: String,
        total_bytes: u64,
    },
    #[serde(rename_all = "camelCase")]
    Installing {
        current: String,
        version: String,
        tag: String,
        notes: String,
        published_at: Option<String>,
        release_url: String,
        asset_name: String,
    },
    #[serde(rename_all = "camelCase")]
    Error {
        current: String,
        stage: ErrorStage,
        message: String,
        version: Option<String>,
        tag: Option<String>,
        notes: Option<String>,
        published_at: Option<String>,
        release_url: Option<String>,
        downloaded_bytes: Option<u64>,
        total_bytes: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopMode {
    Pause,
    Cancel,
}

#[derive(Debug, Serialize, Deserialize)]
struct PartMeta {
    sha256: String,
    etag: Option<String>,
}

struct Inner {
    state: UpdateState,
    candidate: Option<UpdateCandidate>,
    cached: Option<CachedArtifact>,
    cancel_tx: Option<watch::Sender<bool>>,
    stop_mode: Option<StopMode>,
    download_gen: u64,
}

#[derive(Clone)]
pub struct ManagerState {
    inner: Arc<Mutex<Inner>>,
    op_lock: Arc<Mutex<()>>,
}

impl Default for ManagerState {
    fn default() -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                state: UpdateState::Idle,
                candidate: None,
                cached: None,
                cancel_tx: None,
                stop_mode: None,
                download_gen: 0,
            })),
            op_lock: Arc::new(Mutex::new(())),
        }
    }
}

pub fn current_version_str() -> &'static str {
    option_env!("AH_APP_VERSION")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(env!("CARGO_PKG_VERSION"))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn emit_state<R: tauri::Runtime>(app: &AppHandle<R>, state: &UpdateState) {
    let _ = app.emit(UPDATE_STATE_EVENT, state);
}

pub fn updates_dir<R: tauri::Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let base = app
        .path()
        .app_local_data_dir()
        .unwrap_or_else(|_| crate::store::default_data_dir());
    let dir = base.join("updates");
    crate::fs_safe::ensure_dir_0700(&dir)?;
    Ok(dir)
}

fn part_paths(dir: &Path, asset_name: &str) -> (PathBuf, PathBuf, PathBuf) {
    let final_path = dir.join(asset_name);
    let part_path = dir.join(format!("{asset_name}.part"));
    let meta_path = dir.join(format!("{asset_name}.part.meta"));
    (final_path, part_path, meta_path)
}

fn remove_asset_files(dir: &Path, asset_name: &str) {
    let (final_path, part_path, meta_path) = part_paths(dir, asset_name);
    let _ = std::fs::remove_file(final_path);
    let _ = std::fs::remove_file(part_path);
    let _ = std::fs::remove_file(meta_path);
}

fn available_state(c: &UpdateCandidate) -> UpdateState {
    UpdateState::Available {
        current: current_version_str().to_owned(),
        version: c.version.clone(),
        tag: c.tag.clone(),
        notes: c.notes.clone(),
        published_at: c.published_at.clone(),
        release_url: c.release_url.clone(),
        asset_name: c.asset_name.clone(),
        total_bytes: c.total_bytes,
    }
}

fn downloading_state(c: &UpdateCandidate, downloaded_bytes: u64, total_bytes: u64) -> UpdateState {
    UpdateState::Downloading {
        current: current_version_str().to_owned(),
        version: c.version.clone(),
        tag: c.tag.clone(),
        notes: c.notes.clone(),
        published_at: c.published_at.clone(),
        release_url: c.release_url.clone(),
        asset_name: c.asset_name.clone(),
        downloaded_bytes,
        total_bytes,
    }
}

fn paused_state(c: &UpdateCandidate, downloaded_bytes: u64, total_bytes: u64) -> UpdateState {
    UpdateState::Paused {
        current: current_version_str().to_owned(),
        version: c.version.clone(),
        tag: c.tag.clone(),
        notes: c.notes.clone(),
        published_at: c.published_at.clone(),
        release_url: c.release_url.clone(),
        asset_name: c.asset_name.clone(),
        downloaded_bytes,
        total_bytes,
    }
}

fn ready_state(c: &UpdateCandidate, total_bytes: u64) -> UpdateState {
    UpdateState::Ready {
        current: current_version_str().to_owned(),
        version: c.version.clone(),
        tag: c.tag.clone(),
        notes: c.notes.clone(),
        published_at: c.published_at.clone(),
        release_url: c.release_url.clone(),
        asset_name: c.asset_name.clone(),
        total_bytes,
    }
}

fn installing_state(c: &UpdateCandidate) -> UpdateState {
    UpdateState::Installing {
        current: current_version_str().to_owned(),
        version: c.version.clone(),
        tag: c.tag.clone(),
        notes: c.notes.clone(),
        published_at: c.published_at.clone(),
        release_url: c.release_url.clone(),
        asset_name: c.asset_name.clone(),
    }
}

fn candidate_error_state(
    stage: ErrorStage,
    message: String,
    c: Option<&UpdateCandidate>,
    downloaded_bytes: Option<u64>,
) -> UpdateState {
    UpdateState::Error {
        current: current_version_str().to_owned(),
        stage,
        message,
        version: c.map(|v| v.version.clone()),
        tag: c.map(|v| v.tag.clone()),
        notes: c.map(|v| v.notes.clone()),
        published_at: c.and_then(|v| v.published_at.clone()),
        release_url: c.map(|v| v.release_url.clone()),
        downloaded_bytes,
        total_bytes: c.map(|v| v.total_bytes),
    }
}

pub async fn file_sha256(path: &Path) -> Result<(String, u64), String> {
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|e| format!("打开更新文件失败: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; HASH_CHUNK_BYTES];
    let mut total: u64 = 0;

    loop {
        let n = file
            .read(&mut buf)
            .await
            .map_err(|e| format!("读取更新文件计算校验和失败: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }

    Ok((hex::encode(hasher.finalize()), total))
}

fn extract_asset_version(file_name: &str) -> Option<semver::Version> {
    let stripped = file_name
        .strip_prefix(ASSET_PREFIX)?
        .split('_')
        .next()?;
    parse_semver(stripped).ok()
}

pub fn cleanup_stale_cache_in_dir(dir: &Path, current: &semver::Version) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.is_dir() && name.starts_with("staging-") {
            let _ = std::fs::remove_dir_all(&path);
            continue;
        }
        if name.starts_with(".Antigravity") {
            let _ = std::fs::remove_dir_all(&path);
            continue;
        }
        if name.ends_with(".part") || name.ends_with(".part.meta") {
            let base = name
                .trim_end_matches(".meta")
                .trim_end_matches(".part");
            if let Some(ver) = extract_asset_version(base) {
                if ver <= *current {
                    let _ = std::fs::remove_file(&path);
                }
            }
            continue;
        }
        if name.ends_with(".app.tar.gz")
            || name.ends_with(".dmg")
            || name.ends_with(".exe")
            || name.ends_with(".msi")
        {
            if let Some(ver) = extract_asset_version(name) {
                if ver <= *current {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
    }
}

pub fn spawn_startup_cache_cleanup<R: tauri::Runtime>(app: AppHandle<R>) {
    tauri::async_runtime::spawn(async move {
        let Ok(current) = current_version() else {
            return;
        };
        let Ok(dir) = updates_dir(&app) else {
            return;
        };
        let _ = tokio::task::spawn_blocking(move || cleanup_stale_cache_in_dir(&dir, &current)).await;
    });
}

impl ManagerState {
    pub async fn snapshot(&self) -> UpdateState {
        self.inner.lock().await.state.clone()
    }

    pub async fn pause_download(&self) -> UpdateState {
        let mut guard = self.inner.lock().await;
        if matches!(guard.state, UpdateState::Downloading { .. }) {
            guard.stop_mode = Some(StopMode::Pause);
            if let Some(tx) = guard.cancel_tx.take() {
                let _ = tx.send(true);
            }
        }
        guard.state.clone()
    }

    pub async fn cancel_download(&self, cache_dir: Option<&Path>) -> UpdateState {
        let (candidate, was_downloading) = {
            let mut guard = self.inner.lock().await;
            let was_downloading = matches!(guard.state, UpdateState::Downloading { .. });
            guard.stop_mode = Some(StopMode::Cancel);
            if let Some(tx) = guard.cancel_tx.take() {
                let _ = tx.send(true);
            }
            if !was_downloading {
                guard.download_gen = guard.download_gen.wrapping_add(1);
                guard.cached = None;
                let next = match &guard.candidate {
                    Some(c) => available_state(c),
                    None => UpdateState::Idle,
                };
                guard.state = next;
            }
            (guard.candidate.clone(), was_downloading)
        };

        if !was_downloading {
            if let Some(dir) = cache_dir {
                if let Some(c) = &candidate {
                    remove_asset_files(dir, &c.asset_name);
                }
            }
        }

        self.inner.lock().await.state.clone()
    }
}

pub type StateSink = Arc<dyn Fn(&UpdateState) + Send + Sync>;

pub fn tauri_state_sink<R: tauri::Runtime>(app: &AppHandle<R>) -> StateSink {
    let app = app.clone();
    Arc::new(move |state: &UpdateState| {
        emit_state(&app, state);
    })
}

pub async fn check_for_update<R: tauri::Runtime>(
    app: &AppHandle<R>,
    mgr: &ManagerState,
    silent: bool,
) -> UpdateState {
    let cache_dir = updates_dir(app).ok();
    check_with_sink(
        mgr,
        &EndpointConfig::default(),
        cache_dir.as_deref(),
        silent,
        tauri_state_sink(app),
    )
    .await
}

pub async fn check_with_sink(
    mgr: &ManagerState,
    endpoints: &EndpointConfig,
    cache_dir: Option<&Path>,
    silent: bool,
    sink: StateSink,
) -> UpdateState {
    check_with_options(
        mgr,
        endpoints,
        cache_dir,
        silent,
        current_version_str(),
        current_platform(),
        platform_signed(),
        sink,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn check_with_options(
    mgr: &ManagerState,
    endpoints: &EndpointConfig,
    cache_dir: Option<&Path>,
    silent: bool,
    current_ver_str: &str,
    kind: PlatformKind,
    mac_signed: bool,
    sink: StateSink,
) -> UpdateState {
    {
        let mut guard = mgr.inner.lock().await;
        match &guard.state {
            UpdateState::Checking
            | UpdateState::Downloading { .. }
            | UpdateState::Paused { .. }
            | UpdateState::Installing { .. }
            | UpdateState::Ready { .. } => return guard.state.clone(),
            _ => {}
        }
        if !silent {
            guard.state = UpdateState::Checking;
            sink(&guard.state);
        }
    }

    let _op = mgr.op_lock.lock().await;
    {
        let guard = mgr.inner.lock().await;
        if matches!(
            guard.state,
            UpdateState::Downloading { .. }
                | UpdateState::Paused { .. }
                | UpdateState::Ready { .. }
                | UpdateState::Installing { .. }
        ) {
            return guard.state.clone();
        }
    }

    let current = match parse_semver(current_ver_str) {
        Ok(v) => v,
        Err(msg) => return set_check_error_with_sink(mgr, silent, msg, &sink).await,
    };
    if matches!(kind, PlatformKind::Unsupported) {
        let state = UpdateState::UpToDate {
            current: current_ver_str.to_owned(),
            checked_at: now_unix_secs(),
        };
        let mut guard = mgr.inner.lock().await;
        guard.state = state.clone();
        sink(&state);
        return state;
    }

    let client = match build_http_client(endpoints) {
        Ok(c) => c,
        Err(msg) => return set_check_error_with_sink(mgr, silent, msg, &sink).await,
    };

    let candidate = match resolve_candidate(
        &client,
        endpoints,
        &current,
        kind,
        mac_signed,
        cfg!(debug_assertions),
    )
    .await
    {
        Ok(Some(c)) => c,
        Ok(None) => {
            let state = UpdateState::UpToDate {
                current: current_ver_str.to_owned(),
                checked_at: now_unix_secs(),
            };
            let mut guard = mgr.inner.lock().await;
            guard.candidate = None;
            guard.cached = None;
            guard.state = state.clone();
            sink(&state);
            return state;
        }
        Err(msg) => return set_check_error_with_sink(mgr, silent, msg, &sink).await,
    };

    if let Some(dir) = cache_dir {
        let cached_path = dir.join(&candidate.asset_name);
        if let Ok((actual_hash, actual_size)) = file_sha256(&cached_path).await {
            if actual_hash == candidate.sha256 {
                let ready = ready_state(&candidate, actual_size);
                let mut guard = mgr.inner.lock().await;
                guard.candidate = Some(candidate.clone());
                guard.cached = Some(CachedArtifact {
                    candidate,
                    path: cached_path,
                    size: actual_size,
                });
                guard.state = ready.clone();
                sink(&ready);
                return ready;
            }
        }
    }

    let avail = available_state(&candidate);
    let mut guard = mgr.inner.lock().await;
    guard.candidate = Some(candidate);
    guard.cached = None;
    guard.state = avail.clone();
    sink(&avail);
    avail
}

async fn set_check_error_with_sink(
    mgr: &ManagerState,
    silent: bool,
    message: String,
    sink: &StateSink,
) -> UpdateState {
    let mut guard = mgr.inner.lock().await;
    if silent {
        if matches!(guard.state, UpdateState::Checking) {
            guard.state = UpdateState::Idle;
        }
        return guard.state.clone();
    }
    let state = candidate_error_state(ErrorStage::Check, message, None, None);
    guard.state = state.clone();
    sink(&state);
    state
}

pub async fn start_download<R: tauri::Runtime>(
    app: &AppHandle<R>,
    mgr: &ManagerState,
) -> Result<UpdateState, String> {
    let dir = updates_dir(app)?;
    start_download_with_sink(mgr, EndpointConfig::default(), dir, tauri_state_sink(app)).await
}

pub async fn start_download_with_sink(
    mgr: &ManagerState,
    endpoints: EndpointConfig,
    dir: PathBuf,
    sink: StateSink,
) -> Result<UpdateState, String> {
    let (candidate, cancel_rx, initial_downloaded, download_gen) = {
        let mut guard = mgr.inner.lock().await;
        match &guard.state {
            UpdateState::Downloading { .. }
            | UpdateState::Ready { .. }
            | UpdateState::Installing { .. }
            | UpdateState::Checking => return Ok(guard.state.clone()),
            _ => {}
        }
        let candidate = guard
            .candidate
            .clone()
            .ok_or_else(|| "当前没有可下载的更新包，请先检查更新".to_string())?;

        let (_, part_path, meta_path) = part_paths(&dir, &candidate.asset_name);
        let existing_len = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let valid_meta = read_part_meta(&meta_path)
            .map(|m| m.sha256 == candidate.sha256)
            .unwrap_or(false);
        let initial_len = if valid_meta { existing_len } else { 0 };
        if !valid_meta {
            let _ = tokio::fs::remove_file(&part_path).await;
            let _ = tokio::fs::remove_file(&meta_path).await;
        }

        let (tx, rx) = watch::channel(false);
        guard.download_gen = guard.download_gen.wrapping_add(1);
        let my_gen = guard.download_gen;
        guard.cancel_tx = Some(tx);
        guard.stop_mode = None;
        guard.cached = None;
        let state = downloading_state(&candidate, initial_len, candidate.total_bytes);
        guard.state = state;
        sink(&guard.state);

        (candidate, rx, initial_len, my_gen)
    };

    let mgr_clone = mgr.clone();
    tokio::spawn(async move {
        run_download_worker(
            sink,
            mgr_clone,
            endpoints,
            dir,
            candidate,
            cancel_rx,
            initial_downloaded,
            download_gen,
        )
        .await;
    });

    Ok(mgr.snapshot().await)
}

fn read_part_meta(meta_path: &Path) -> Option<PartMeta> {
    let bytes = std::fs::read(meta_path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn save_part_meta(meta_path: &Path, meta: &PartMeta) {
    let _ = crate::fs_safe::write_json_atomic_0600(meta_path, meta);
}

fn parse_content_range_total(header_val: Option<&str>) -> Option<u64> {
    let raw = header_val?;
    let slash_idx = raw.rfind('/')?;
    let total_str = raw[slash_idx + 1..].trim();
    if total_str == "*" {
        return None;
    }
    total_str.parse::<u64>().ok()
}

#[allow(clippy::too_many_arguments)]
async fn run_download_worker(
    sink: StateSink,
    mgr: ManagerState,
    endpoints: EndpointConfig,
    dir: PathBuf,
    mut candidate: UpdateCandidate,
    mut cancel_rx: watch::Receiver<bool>,
    mut existing_len: u64,
    my_gen: u64,
) {
    let (final_path, part_path, meta_path) = part_paths(&dir, &candidate.asset_name);

    let client = match build_http_client(&endpoints) {
        Ok(c) => c,
        Err(msg) => {
            finish_download_error(&sink, &mgr, my_gen, ErrorStage::Download, msg, &candidate, existing_len).await;
            return;
        }
    };

    let mut stored_meta = read_part_meta(&meta_path);
    if stored_meta
        .as_ref()
        .is_some_and(|m| m.sha256 != candidate.sha256)
    {
        existing_len = 0;
        stored_meta = None;
        let _ = tokio::fs::remove_file(&part_path).await;
        let _ = tokio::fs::remove_file(&meta_path).await;
    }

    let mut attempt = 0u8;
    let mut resp = loop {
        attempt += 1;
        let mut req = client.get(&candidate.download_url);
        if existing_len > 0 {
            req = req.header(reqwest::header::RANGE, format!("bytes={existing_len}-"));
            if let Some(etag) = stored_meta.as_ref().and_then(|m| m.etag.as_deref()) {
                req = req.header(reqwest::header::IF_RANGE, etag);
            }
        }
        match req.send().await {
            Ok(r) if r.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE && attempt == 1 => {
                existing_len = 0;
                let _ = tokio::fs::remove_file(&part_path).await;
                let _ = tokio::fs::remove_file(&meta_path).await;
                continue;
            }
            Ok(r) => break r,
            Err(e) => {
                finish_download_error(
                    &sink,
                    &mgr,
                    my_gen,
                    ErrorStage::Download,
                    format!("下载更新包失败: {e}"),
                    &candidate,
                    existing_len,
                )
                .await;
                return;
            }
        }
    };

    let status = resp.status();
    if !status.is_success() && status != reqwest::StatusCode::PARTIAL_CONTENT {
        finish_download_error(
            &sink,
            &mgr,
            my_gen,
            ErrorStage::Download,
            format!("下载更新包返回 HTTP {status}"),
            &candidate,
            existing_len,
        )
        .await;
        return;
    }

    let etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let is_partial = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let mut downloaded_bytes = if is_partial { existing_len } else { 0 };
    if is_partial {
        if let Some(total) = parse_content_range_total(
            resp.headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
        ) {
            candidate.total_bytes = total;
        }
    } else if let Some(len) = resp.content_length() {
        candidate.total_bytes = len;
    }

    save_part_meta(
        &meta_path,
        &PartMeta {
            sha256: candidate.sha256.clone(),
            etag,
        },
    );

    let mut open_opts = tokio::fs::OpenOptions::new();
    open_opts.create(true).write(true);
    if is_partial {
        open_opts.append(true);
    } else {
        open_opts.truncate(true);
    }
    let mut file = match open_opts.open(&part_path).await {
        Ok(f) => f,
        Err(e) => {
            finish_download_error(
                &sink,
                &mgr,
                my_gen,
                ErrorStage::Download,
                format!("打开下载缓存文件失败: {e}"),
                &candidate,
                downloaded_bytes,
            )
            .await;
            return;
        }
    };

    {
        let mut guard = mgr.inner.lock().await;
        if guard.download_gen != my_gen {
            return;
        }
        guard.candidate = Some(candidate.clone());
        let st = downloading_state(&candidate, downloaded_bytes, candidate.total_bytes);
        guard.state = st.clone();
        sink(&st);
    }

    let mut last_emit = Instant::now();

    loop {
        tokio::select! {
            changed = cancel_rx.changed() => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    let _ = file.flush().await;
                    drop(file);
                    handle_download_stopped(&sink, &mgr, my_gen, &dir, &candidate, downloaded_bytes).await;
                    return;
                }
            }
            next_chunk = resp.chunk() => {
                match next_chunk {
                    Ok(Some(chunk)) => {
                        if let Err(e) = file.write_all(&chunk).await {
                            finish_download_error(
                                &sink,
                                &mgr,
                                my_gen,
                                ErrorStage::Download,
                                format!("写入更新包缓存失败: {e}"),
                                &candidate,
                                downloaded_bytes,
                            ).await;
                            return;
                        }
                        downloaded_bytes += chunk.len() as u64;
                        if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                            last_emit = Instant::now();
                            let mut guard = mgr.inner.lock().await;
                            if guard.download_gen != my_gen {
                                return;
                            }
                            if matches!(guard.state, UpdateState::Downloading { .. }) {
                                let st = downloading_state(&candidate, downloaded_bytes, candidate.total_bytes);
                                guard.state = st.clone();
                                sink(&st);
                            }
                        }
                    }
                    Err(e) => {
                        let _ = file.flush().await;
                        finish_download_error(
                            &sink,
                            &mgr,
                            my_gen,
                            ErrorStage::Download,
                            format!("下载更新流中断: {e}"),
                            &candidate,
                            downloaded_bytes,
                        ).await;
                        return;
                    }
                    Ok(None) => break,
                }
            }
        }
    }

    if let Err(e) = file.flush().await {
        finish_download_error(
            &sink,
            &mgr,
            my_gen,
            ErrorStage::Download,
            format!("刷新更新包缓存失败: {e}"),
            &candidate,
            downloaded_bytes,
        )
        .await;
        return;
    }
    drop(file);

    // Check if stop was requested right around EOF before finalizing.
    if *cancel_rx.borrow() {
        handle_download_stopped(&sink, &mgr, my_gen, &dir, &candidate, downloaded_bytes).await;
        return;
    }

    let (actual_hash, actual_size) = match file_sha256(&part_path).await {
        Ok(res) => res,
        Err(msg) => {
            remove_asset_files(&dir, &candidate.asset_name);
            finish_download_error(&sink, &mgr, my_gen, ErrorStage::Verify, msg, &candidate, 0).await;
            return;
        }
    };

    if actual_hash != candidate.sha256 {
        remove_asset_files(&dir, &candidate.asset_name);
        finish_download_error(
            &sink,
            &mgr,
            my_gen,
            ErrorStage::Verify,
            format!(
                "安装包 SHA-256 校验失败（预期 {}...，实际 {}...），已清理损坏文件",
                &candidate.sha256[..8.min(candidate.sha256.len())],
                &actual_hash[..8.min(actual_hash.len())]
            ),
            &candidate,
            0,
        )
        .await;
        return;
    }

    if let Err(e) = tokio::fs::rename(&part_path, &final_path).await {
        finish_download_error(
            &sink,
            &mgr,
            my_gen,
            ErrorStage::Verify,
            format!("完成更新包落盘失败: {e}"),
            &candidate,
            actual_size,
        )
        .await;
        return;
    }
    let _ = tokio::fs::remove_file(&meta_path).await;

    candidate.total_bytes = actual_size;
    let ready = ready_state(&candidate, actual_size);
    let mut guard = mgr.inner.lock().await;
    if guard.download_gen != my_gen {
        return;
    }
    guard.cancel_tx = None;
    guard.stop_mode = None;
    guard.candidate = Some(candidate.clone());
    guard.cached = Some(CachedArtifact {
        candidate,
        path: final_path,
        size: actual_size,
    });
    guard.state = ready.clone();
    sink(&ready);
}

async fn handle_download_stopped(
    sink: &StateSink,
    mgr: &ManagerState,
    my_gen: u64,
    dir: &Path,
    candidate: &UpdateCandidate,
    downloaded_bytes: u64,
) {
    let mode = {
        let mut guard = mgr.inner.lock().await;
        if guard.download_gen != my_gen {
            return;
        }
        guard.cancel_tx = None;
        guard.stop_mode.take().unwrap_or(StopMode::Pause)
    };

    match mode {
        StopMode::Pause => {
            let mut guard = mgr.inner.lock().await;
            if guard.download_gen != my_gen {
                return;
            }
            let st = paused_state(candidate, downloaded_bytes, candidate.total_bytes);
            guard.state = st.clone();
            sink(&st);
        }
        StopMode::Cancel => {
            remove_asset_files(dir, &candidate.asset_name);
            let mut guard = mgr.inner.lock().await;
            if guard.download_gen != my_gen {
                return;
            }
            guard.cached = None;
            let st = available_state(candidate);
            guard.state = st.clone();
            sink(&st);
        }
    }
}

async fn finish_download_error(
    sink: &StateSink,
    mgr: &ManagerState,
    my_gen: u64,
    stage: ErrorStage,
    message: String,
    candidate: &UpdateCandidate,
    downloaded_bytes: u64,
) {
    let mut guard = mgr.inner.lock().await;
    if guard.download_gen != my_gen {
        return;
    }
    guard.cancel_tx = None;
    guard.stop_mode = None;
    let st = candidate_error_state(stage, message, Some(candidate), Some(downloaded_bytes));
    guard.state = st.clone();
    sink(&st);
}

pub async fn install_ready_update<R: tauri::Runtime>(
    app: &AppHandle<R>,
    mgr: &ManagerState,
) -> Result<UpdateState, String> {
    let _op = mgr.op_lock.lock().await;

    let cached = {
        let mut guard = mgr.inner.lock().await;
        if matches!(guard.state, UpdateState::Installing { .. }) {
            return Ok(guard.state.clone());
        }
        let Some(cached) = guard.cached.clone() else {
            return Err("更新安装包尚未下载完成".to_string());
        };
        let st = installing_state(&cached.candidate);
        guard.state = st;
        emit_state(app, &guard.state);
        cached
    };

    let (actual_hash, _) = match file_sha256(&cached.path).await {
        Ok(res) => res,
        Err(msg) => {
            return set_install_error(app, mgr, ErrorStage::Verify, msg, &cached.candidate).await;
        }
    };
    if actual_hash != cached.candidate.sha256 {
        if let Ok(dir) = updates_dir(app) {
            remove_asset_files(&dir, &cached.candidate.asset_name);
        }
        return set_install_error(
            app,
            mgr,
            ErrorStage::Verify,
            "安装前 SHA-256 校验失败，请重新下载更新".to_string(),
            &cached.candidate,
        )
        .await;
    }

    let dir = match updates_dir(app) {
        Ok(d) => d,
        Err(msg) => {
            return set_install_error(app, mgr, ErrorStage::Install, msg, &cached.candidate).await;
        }
    };

    let candidate_clone = cached.candidate.clone();
    let archive_path = cached.path.clone();
    let prep_result = tokio::task::spawn_blocking(move || -> Result<install::PreparedInstall, String> {
        let target_app = install::current_install_target()?;
        install::prepare_staged_bundle(&archive_path, &candidate_clone, &dir, &target_app)
    })
    .await
    .map_err(|e| format!("安装准备任务异常: {e}"))
    .and_then(|r| r);

    let prepared = match prep_result {
        Ok(p) => p,
        Err(msg) => {
            return set_install_error(app, mgr, ErrorStage::Install, msg, &cached.candidate).await;
        }
    };

    // Release Web server bind port (default 2520) and allow clean exit before spawning relauncher.
    app.state::<crate::services::AppService>()
        .web_manager
        .stop()
        .await;
    crate::tray::mark_explicit_quit(app);

    if let Err(msg) = install::spawn_swap_and_relaunch(&prepared) {
        let _ = std::fs::remove_dir_all(&prepared.staging_root);
        return set_install_error(app, mgr, ErrorStage::Install, msg, &cached.candidate).await;
    }

    let current = mgr.snapshot().await;
    app.exit(0);
    Ok(current)
}

async fn set_install_error<R: tauri::Runtime>(
    app: &AppHandle<R>,
    mgr: &ManagerState,
    stage: ErrorStage,
    message: String,
    candidate: &UpdateCandidate,
) -> Result<UpdateState, String> {
    let mut guard = mgr.inner.lock().await;
    let st = candidate_error_state(stage, message.clone(), Some(candidate), Some(candidate.total_bytes));
    guard.state = st;
    emit_state(app, &guard.state);
    Err(message)
}
