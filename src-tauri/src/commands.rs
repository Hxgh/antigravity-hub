use std::fs;
use std::io::Read;
use std::path::PathBuf;

use tauri::{ipc::Channel, AppHandle, Emitter, Manager, State};

use crate::adapters::MAX_IMPORT_BYTES;
use crate::http_bridge::{start_embedded_web_server, stop_embedded_web_server};
use crate::models::{
    BatchRefreshFrame, CreatedWebDeviceResult, DedupeStrategy, ExportFormat, ExportResult,
    ImportApplyResult, ImportPreviewResult, OfficialLoginCompleteResult, OfficialLoginStartResult,
    ProbeJobSnapshot, ProbeResult, PublicAccount, PublicAppSettings, QuotaJobScope,
    QuotaJobSnapshot, RtResolveResult, ShortcutCheckResult, SourceFormat, StartProbeBatchResult,
    StartQuotaRefreshResult, T3SyncResponse, T3ToggleResponse, ToggleShortcutStatus,
    WebServerConfig, WebServerStatus,
};
use crate::services::{
    AddManualAccountInput, AppService, BatchAccountActionResult, CancelOfficialLoginInput,
    CliSyncResponse, CompleteOfficialLoginInput, DashboardSnapshot, ResolveRtInput,
    StartOfficialLoginInput, SyncDefaultsFromT3Result, SyncT3Request, T3ApplyPlan, T3ApplyResult,
    UpdateAccountInput, UpdateSettingsInput,
};

pub fn fallback_static_dir() -> Option<PathBuf> {
    let candidate = PathBuf::from("dist/client");
    candidate.is_dir().then_some(candidate)
}

#[tauri::command]
pub async fn get_dashboard(state: State<'_, AppService>) -> Result<DashboardSnapshot, String> {
    state.get_dashboard().await
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppService>,
    input: UpdateSettingsInput,
) -> Result<PublicAppSettings, String> {
    let mut public = state.update_settings(input).await?;
    let (_, raw_settings, _) = state.load_state().await?;
    let status =
        crate::shortcuts::apply_toggle_shortcut_from_settings(&app, &state, &raw_settings).await?;
    if status.resolved_from_shortcut.is_some() {
        let (_, latest_settings, _) = state.load_state().await?;
        public = crate::store::to_public_settings(&latest_settings);
    }
    Ok(public)
}

#[tauri::command]
pub async fn get_toggle_shortcut_status(app: AppHandle) -> Result<ToggleShortcutStatus, String> {
    use tauri::Manager;
    Ok(app
        .state::<crate::shortcuts::ShortcutRuntimeState>()
        .snapshot())
}

#[tauri::command]
pub async fn check_toggle_shortcut(
    app: AppHandle,
    shortcut: String,
) -> Result<ShortcutCheckResult, String> {
    Ok(crate::shortcuts::check_toggle_shortcut(&app, &shortcut).await)
}

#[tauri::command]
pub async fn resolve_toggle_shortcut(
    app: AppHandle,
    preferred: Option<String>,
) -> Result<ShortcutCheckResult, String> {
    Ok(crate::shortcuts::resolve_toggle_shortcut_candidate(&app, preferred).await)
}

#[tauri::command]
pub async fn set_toggle_shortcut_paused(
    app: AppHandle,
    state: State<'_, AppService>,
    paused: bool,
) -> Result<ToggleShortcutStatus, String> {
    crate::shortcuts::set_toggle_shortcut_paused(&app, &state, paused).await
}

#[tauri::command]
pub async fn discover_oauth_defaults(
    state: State<'_, AppService>,
) -> Result<PublicAppSettings, String> {
    state.discover_oauth_defaults().await
}

#[tauri::command]
pub async fn sync_defaults_from_t3(
    state: State<'_, AppService>,
) -> Result<SyncDefaultsFromT3Result, String> {
    state.sync_defaults_from_t3().await
}

#[tauri::command]
pub async fn import_from_t3(state: State<'_, AppService>) -> Result<ImportApplyResult, String> {
    state.import_from_t3().await
}

#[tauri::command]
pub async fn batch_account_action(
    state: State<'_, AppService>,
    ids: Vec<String>,
    action: String,
    also_remove_from_t3: bool,
) -> Result<BatchAccountActionResult, String> {
    state
        .batch_account_action(ids, &action, also_remove_from_t3)
        .await
}

#[tauri::command]
pub async fn preview_import(
    state: State<'_, AppService>,
    raw_json: Option<String>,
    raw_json_files: Option<Vec<String>>,
    explicit_format: Option<SourceFormat>,
    strategy: Option<DedupeStrategy>,
) -> Result<ImportPreviewResult, String> {
    state
        .preview_import_payload(
            raw_json.as_deref(),
            raw_json_files.as_deref(),
            explicit_format,
            strategy.unwrap_or(DedupeStrategy::Merge),
        )
        .await
}

#[tauri::command]
pub async fn apply_import(
    state: State<'_, AppService>,
    raw_json: Option<String>,
    raw_json_files: Option<Vec<String>>,
    explicit_format: Option<SourceFormat>,
    strategy: DedupeStrategy,
) -> Result<ImportApplyResult, String> {
    state
        .apply_import_payload(
            raw_json.as_deref(),
            raw_json_files.as_deref(),
            explicit_format,
            strategy,
        )
        .await
}

#[tauri::command]
pub async fn read_local_import_file(path: String) -> Result<String, String> {
    let file_info = fs::metadata(&path).map_err(|_| "无法读取所选文件".to_string())?;
    if !file_info.is_file() {
        return Err("请选择普通 JSON 文件".to_string());
    }
    if file_info.len() > MAX_IMPORT_BYTES as u64 {
        return Err("单个文件超过 8 MiB".to_string());
    }
    let file = fs::File::open(&path).map_err(|_| "无法读取所选文件".to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_IMPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "无法读取所选文件".to_string())?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err("单个文件超过 8 MiB".to_string());
    }
    String::from_utf8(bytes).map_err(|_| "JSON 文件须使用 UTF-8".to_string())
}

#[tauri::command]
pub async fn export_pool(
    state: State<'_, AppService>,
    account_ids: Option<Vec<String>>,
    format: ExportFormat,
    include_secrets: bool,
    confirmed_secret_export: bool,
) -> Result<ExportResult, String> {
    state
        .export_pool(
            account_ids,
            format,
            include_secrets,
            confirmed_secret_export,
        )
        .await
}

#[tauri::command]
pub async fn write_local_export_file(path: String, content: String) -> Result<(), String> {
    crate::fs_safe::write_file_atomic_0600(std::path::Path::new(&path), content.as_bytes())
}

#[tauri::command]
pub async fn resolve_rt_account(
    state: State<'_, AppService>,
    input: ResolveRtInput,
) -> Result<RtResolveResult, String> {
    state.resolve_rt_account(input).await
}

#[tauri::command]
pub async fn start_official_login(
    state: State<'_, AppService>,
    input: StartOfficialLoginInput,
) -> Result<OfficialLoginStartResult, String> {
    state.start_official_login(input).await
}

#[tauri::command]
pub async fn complete_official_login(
    state: State<'_, AppService>,
    input: CompleteOfficialLoginInput,
) -> Result<OfficialLoginCompleteResult, String> {
    state.complete_official_login(input).await
}

#[tauri::command]
pub async fn cancel_official_login(
    state: State<'_, AppService>,
    input: CancelOfficialLoginInput,
) -> Result<bool, String> {
    state.cancel_official_login(&input.session_id).await
}

fn open_validated_url_in_browser(valid: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(valid)
            .spawn()
            .map_err(|e| format!("无法打开系统浏览器: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler"])
            .arg(valid)
            .spawn()
            .map_err(|e| format!("无法打开系统浏览器: {e}"))?;
        Ok(())
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let _ = valid;
        Err("仅支持在 macOS 桌面端打开系统浏览器".to_string())
    }
}

#[tauri::command]
pub async fn open_external_url(url: String) -> Result<(), String> {
    let valid = crate::agy_runner::validate_google_oauth_authorize_url(&url)?;
    open_validated_url_in_browser(&valid)
}

#[tauri::command]
pub async fn open_url(url: String) -> Result<(), String> {
    let valid = crate::update::resolve::validate_release_url(&url)?;
    open_validated_url_in_browser(&valid)
}

#[tauri::command]
pub async fn add_manual_account(
    state: State<'_, AppService>,
    input: AddManualAccountInput,
) -> Result<PublicAccount, String> {
    state.add_manual_account(input).await
}

#[tauri::command]
pub async fn update_account(
    state: State<'_, AppService>,
    input: UpdateAccountInput,
) -> Result<PublicAccount, String> {
    state.update_account(input).await
}

#[tauri::command]
pub async fn delete_account(
    state: State<'_, AppService>,
    id: String,
    also_remove_from_t3: bool,
) -> Result<(), String> {
    state.delete_account(&id, also_remove_from_t3).await
}

#[tauri::command]
pub async fn refresh_single_quota(
    state: State<'_, AppService>,
    id: String,
) -> Result<PublicAccount, String> {
    state.refresh_single_quota(&id).await
}

#[tauri::command]
pub async fn start_quota_refresh(
    state: State<'_, AppService>,
    account_ids: Vec<String>,
    scope: QuotaJobScope,
) -> Result<StartQuotaRefreshResult, String> {
    state.start_quota_refresh(account_ids, scope).await
}

#[tauri::command]
pub async fn get_quota_refresh_status(
    state: State<'_, AppService>,
) -> Result<QuotaJobSnapshot, String> {
    Ok(state.current_quota_job())
}

#[tauri::command]
pub async fn refresh_batch_quota(
    state: State<'_, AppService>,
    account_ids: Vec<String>,
    on_enter: Option<bool>,
    progress: Channel<BatchRefreshFrame>,
) -> Result<(), String> {
    let on_progress = |event| {
        let _ = progress.send(BatchRefreshFrame::Progress(Box::new(event)));
    };
    let result = if on_enter.unwrap_or(false) {
        state.refresh_quota_on_enter(on_progress).await?
    } else {
        state.refresh_batch_quota(account_ids, on_progress).await?
    };
    // Deliver the result on the same ordered channel as the final account update.
    progress
        .send(BatchRefreshFrame::Result(result))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn probe_account_manual(
    state: State<'_, AppService>,
    id: String,
    model: Option<String>,
    prompt: Option<String>,
) -> Result<(PublicAccount, ProbeResult), String> {
    state.probe_account_manual(&id, model, prompt).await
}

#[tauri::command]
pub async fn start_probe_batch(
    state: State<'_, AppService>,
    account_ids: Vec<String>,
    model: Option<String>,
    prompt: Option<String>,
) -> Result<StartProbeBatchResult, String> {
    state.start_probe_batch(account_ids, model, prompt).await
}

#[tauri::command]
pub async fn get_probe_batch_status(
    state: State<'_, AppService>,
) -> Result<ProbeJobSnapshot, String> {
    Ok(state.current_probe_job())
}

#[tauri::command]
pub async fn sync_account_to_t3(
    state: State<'_, AppService>,
    req: SyncT3Request,
) -> Result<T3SyncResponse, String> {
    state.sync_account_to_t3(req).await
}

#[tauri::command]
pub async fn preview_t3_apply(state: State<'_, AppService>) -> Result<T3ApplyPlan, String> {
    state.preview_t3_apply().await
}

#[tauri::command]
pub async fn apply_t3_selection(
    state: State<'_, AppService>,
    expected: T3ApplyPlan,
) -> Result<T3ApplyResult, String> {
    state.apply_t3_selection(expected).await
}

#[tauri::command]
pub async fn toggle_t3_enabled(
    state: State<'_, AppService>,
    instance_id: String,
    enabled: bool,
) -> Result<T3ToggleResponse, String> {
    let (backup_path, enabled_count) = state.toggle_t3_enabled(&instance_id, enabled).await?;
    Ok(T3ToggleResponse::new(backup_path, enabled_count))
}

#[tauri::command]
pub async fn remove_from_t3(
    state: State<'_, AppService>,
    instance_id: String,
    remove_sandbox_files: bool,
) -> Result<T3ToggleResponse, String> {
    let (backup_path, enabled_count) = state
        .remove_from_t3(&instance_id, remove_sandbox_files)
        .await?;
    Ok(T3ToggleResponse::new(backup_path, enabled_count))
}

#[tauri::command]
pub async fn set_account_as_cli_default(
    state: State<'_, AppService>,
    id: String,
) -> Result<CliSyncResponse, String> {
    state.set_account_as_cli_default(&id, None).await
}

#[tauri::command]
pub async fn get_web_server_status(
    state: State<'_, AppService>,
) -> Result<WebServerStatus, String> {
    state.get_web_server_status(None).await
}

#[tauri::command]
pub async fn start_web_server(state: State<'_, AppService>) -> Result<WebServerStatus, String> {
    start_embedded_web_server(state.inner().clone(), fallback_static_dir()).await
}

#[tauri::command]
pub async fn stop_web_server(state: State<'_, AppService>) -> Result<WebServerStatus, String> {
    stop_embedded_web_server(state.inner()).await
}

#[tauri::command]
pub async fn update_web_server_config(
    state: State<'_, AppService>,
    config: WebServerConfig,
) -> Result<WebServerStatus, String> {
    let (_, settings, _) = state.load_state().await?;
    let previous = settings.web_server;
    let normalized = crate::web_server::validate_and_normalize_web_server_config(config)?;
    let binding_changed = normalized.port != previous.port
        || normalized.allow_lan != previous.allow_lan
        || normalized.bind_host != previous.bind_host;
    let status = state.update_web_server_config(normalized, None).await?;
    if !binding_changed || !status.running {
        return Ok(status);
    }

    match start_embedded_web_server(state.inner().clone(), fallback_static_dir()).await {
        Ok(status) => Ok(status),
        Err(error) => {
            state.update_web_server_config(previous, None).await?;
            if let Err(restore_error) =
                start_embedded_web_server(state.inner().clone(), fallback_static_dir()).await
            {
                return Err(format!("{error}。恢复原监听设置失败：{restore_error}"));
            }
            Err(format!("{error}。已恢复原监听设置。"))
        }
    }
}

#[tauri::command]
pub async fn create_web_device(
    state: State<'_, AppService>,
    device_name: Option<String>,
) -> Result<CreatedWebDeviceResult, String> {
    state.create_web_device(device_name).await
}

#[tauri::command]
pub async fn rotate_web_device_key(
    state: State<'_, AppService>,
    device_id: String,
) -> Result<CreatedWebDeviceResult, String> {
    state.rotate_web_device_key(&device_id).await
}

#[tauri::command]
pub async fn rename_web_device(
    state: State<'_, AppService>,
    device_id: String,
    device_name: String,
) -> Result<WebServerStatus, String> {
    state.rename_web_device(&device_id, &device_name).await
}

#[tauri::command]
pub async fn issue_web_pairing(
    state: State<'_, AppService>,
    device_id: String,
    target_origin: String,
) -> Result<crate::services::WebPairingResult, String> {
    state
        .issue_web_pairing(None, Some(&device_id), &target_origin)
        .await
        .map_err(String::from)
}

#[tauri::command]
pub async fn revoke_web_device(
    state: State<'_, AppService>,
    device_id: String,
) -> Result<WebServerStatus, String> {
    state.revoke_web_device(&device_id).await
}

#[tauri::command]
pub async fn revoke_all_web_devices(
    state: State<'_, AppService>,
) -> Result<WebServerStatus, String> {
    state.revoke_all_web_devices().await
}

#[tauri::command]
pub async fn get_app_version() -> Result<String, String> {
    Ok(crate::update::current_version_str().to_string())
}

#[tauri::command]
pub async fn update_state(
    mgr: State<'_, crate::update::ManagerState>,
) -> Result<crate::update::UpdateState, String> {
    Ok(mgr.snapshot().await)
}

#[tauri::command]
pub async fn check_update(
    app: AppHandle,
    mgr: State<'_, crate::update::ManagerState>,
    silent: Option<bool>,
) -> Result<crate::update::UpdateState, String> {
    Ok(crate::update::check_update(&app, &mgr, silent.unwrap_or(false)).await)
}

#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    mgr: State<'_, crate::update::ManagerState>,
) -> Result<crate::update::UpdateState, String> {
    crate::update::start_download(&app, &mgr).await
}

#[tauri::command]
pub async fn pause_update(
    mgr: State<'_, crate::update::ManagerState>,
) -> Result<crate::update::UpdateState, String> {
    Ok(mgr.pause_download().await)
}

#[tauri::command]
pub async fn cancel_update(
    app: AppHandle,
    mgr: State<'_, crate::update::ManagerState>,
) -> Result<crate::update::UpdateState, String> {
    let dir = crate::update::updates_dir(&app).ok();
    Ok(mgr.cancel_download(dir.as_deref()).await)
}

#[tauri::command]
pub async fn install_update(
    app: AppHandle,
    mgr: State<'_, crate::update::ManagerState>,
) -> Result<crate::update::UpdateState, String> {
    crate::update::install_ready_update(&app, &mgr).await
}

#[tauri::command]
pub async fn get_autostart_status(
    runtime: State<'_, crate::tray::DesktopRuntimeState>,
) -> Result<crate::autostart::AutoStartStatus, String> {
    Ok(crate::autostart::get_status(&runtime.data_dir))
}

#[tauri::command]
pub async fn set_autostart_enabled(
    runtime: State<'_, crate::tray::DesktopRuntimeState>,
    enabled: bool,
) -> Result<crate::autostart::AutoStartStatus, String> {
    crate::autostart::set_enabled(&runtime.data_dir, enabled)
}

async fn run_on_main_window<F>(
    app: &AppHandle,
    f: F,
) -> Result<crate::window_state::WindowSizeInfo, String>
where
    F: FnOnce(
            tauri::WebviewWindow,
            AppHandle,
        ) -> Result<crate::window_state::WindowSizeInfo, String>
        + Send
        + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    let handle = app.clone();
    app.run_on_main_thread(move || {
        let res = match handle.get_webview_window("main") {
            Some(win) => f(win, handle),
            None => Err("主窗口当前未打开".to_string()),
        };
        let _ = tx.send(res);
    })
    .map_err(|e| format!("调度主线程窗口操作失败: {e}"))?;
    rx.await.map_err(|_| "主线程窗口操作已取消".to_string())?
}

#[tauri::command]
pub async fn get_window_size_info(
    app: AppHandle,
) -> Result<crate::window_state::WindowSizeInfo, String> {
    run_on_main_window(&app, |win, _| {
        crate::window_state::read_window_size_info(&win)
    })
    .await
}

#[tauri::command]
pub async fn reset_window_size(
    app: AppHandle,
    runtime: State<'_, crate::tray::DesktopRuntimeState>,
) -> Result<crate::window_state::WindowSizeInfo, String> {
    let tracker = runtime.tracker.clone();
    let info = run_on_main_window(&app, move |win, _| {
        crate::window_state::reset_window_to_default(&win, &tracker)
    })
    .await?;
    let _ = app.emit("window-size-changed", &info);
    Ok(info)
}

#[tauri::command]
pub async fn set_tray_language(app: AppHandle, language: String) -> Result<(), String> {
    crate::tray::set_tray_language(&app, &language);
    Ok(())
}

#[tauri::command]
pub async fn set_header_style(
    app: AppHandle,
    runtime: State<'_, crate::tray::DesktopRuntimeState>,
    style: String,
) -> Result<String, String> {
    let normalized = if style == "compact" {
        "compact"
    } else {
        "standard"
    };
    let compact = normalized == "compact";
    runtime
        .compact_header
        .store(compact, std::sync::atomic::Ordering::SeqCst);
    #[cfg(target_os = "macos")]
    {
        let handle = app.clone();
        let _ = app.run_on_main_thread(move || {
            if let Some(win) = handle.get_webview_window("main") {
                crate::macos_window::set_compact_header(&win, compact);
            }
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
    Ok(normalized.to_string())
}
