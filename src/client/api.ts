import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import type {
  AccountProxyConfig,
  AccountTier,
  AuthLoginResult,
  AuthStatusResult,
  AutoStartStatus,
  BatchAccountActionResult,
  CliSyncResponse,
  CreatedWebDeviceResult,
  DashboardSnapshot,
  DedupeStrategy,
  ExportFormat,
  ExportResult,
  GlobalProxySettings,
  HubEvent,
  ImportApplyResult,
  ImportPreviewResult,
  OfficialLoginCompleteResult,
  OfficialLoginStartResult,
  ProbeJobSnapshot,
  ProbeResult,
  PublicAccount,
  PublicAppSettings,
  QuotaJobScope,
  QuotaJobSnapshot,
  RtResolveResult,
  ShortcutCheckResult,
  SourceFormat,
  StartProbeBatchResult,
  StartQuotaRefreshResult,
  SyncDefaultsFromT3Result,
  T3ApplyPlan,
  T3ApplyResult,
  T3ApplySettings,
  T3SyncResponse,
  T3ToggleResponse,
  ToggleShortcutStatus,
  UpdateState,
  WebPairingResult,
  WebServerConfig,
  WebServerStatus,
  WindowSizeInfo,
} from "@shared/types";

const WEB_SESSION_STORAGE_KEY = "ah.web.sessionToken";
export const WEB_UNAUTHORIZED_EVENT = "ah-web-unauthorized";
let pendingPairingTicket: string | null = null;

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export function getStoredWebSessionToken(): string | null {
  try {
    return window.localStorage.getItem(WEB_SESSION_STORAGE_KEY);
  } catch {
    return null;
  }
}

export function setStoredWebSessionToken(token: string | null): void {
  try {
    if (token) {
      window.localStorage.setItem(WEB_SESSION_STORAGE_KEY, token);
    } else {
      window.localStorage.removeItem(WEB_SESSION_STORAGE_KEY);
    }
  } catch {
    // ignore storage restriction
  }
}

export function clearLegacyWebAccessToken(): void {
  try {
    const url = new URL(window.location.href);
    if (!url.searchParams.has("token")) return;
    url.searchParams.delete("token");
    const nextSearch = url.searchParams.toString();
    const cleaned = `${url.pathname}${nextSearch ? `?${nextSearch}` : ""}${url.hash}`;
    window.history.replaceState({}, "", cleaned);
  } catch {
    // Login still requires an explicit Access Key when history cannot be changed.
  }
}

export function captureWebPairingTicket(): void {
  const hash = window.location.hash;
  if (!hash.startsWith("#pair=")) return;
  const ticket = hash.slice(6);
  try {
    window.history.replaceState(
      window.history.state,
      "",
      window.location.pathname + window.location.search
    );
  } catch {
    return;
  }
  if (/^[A-Za-z0-9_-]{24,128}$/.test(ticket)) pendingPairingTicket = ticket;
}

export function getWebPairingTicket(): string | null {
  return pendingPairingTicket;
}

export function clearWebPairingTicket(): void {
  pendingPairingTicket = null;
}

async function httpFetch(
  path: string,
  method: "GET" | "POST",
  body?: unknown,
  accept = "application/json"
): Promise<Response> {
  const headers: Record<string, string> = { Accept: accept };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  const token = getStoredWebSessionToken();
  if (token) headers.Authorization = `Bearer ${token}`;
  const res = await fetch(path, {
    method,
    headers,
    credentials: "same-origin",
    cache: "no-store",
    referrerPolicy: "same-origin",
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });
  if (res.ok) return res;

  const data = await res.json().catch(() => ({}));
  if (
    res.status === 401 &&
    !["/api/auth/login", "/api/auth/pair/redeem", "/api/auth/session"].includes(path)
  ) {
    if (token === getStoredWebSessionToken()) setStoredWebSessionToken(null);
    if (typeof window !== "undefined") {
      window.dispatchEvent(new CustomEvent(WEB_UNAUTHORIZED_EVENT));
    }
    throw new Error(typeof data?.error === "string" ? data.error : "Unauthorized");
  }
  throw new Error(typeof data?.error === "string" ? data.error : `HTTP ${res.status}`);
}

async function httpRequest<T>(
  path: string,
  method: "GET" | "POST" = "GET",
  body?: unknown
): Promise<T> {
  const response = await httpFetch(path, method, body);
  return response.json().catch(() => ({})) as Promise<T>;
}

interface HubCallOptions {
  method?: "GET" | "POST";
  tauriArgs?: Record<string, unknown>;
  httpBody?: unknown;
}

function callHub<T>(command: string, path: string, options: HubCallOptions = {}): Promise<T> {
  if (isTauriRuntime()) {
    return options.tauriArgs !== undefined
      ? invoke<T>(command, options.tauriArgs)
      : invoke<T>(command);
  }
  const method = options.method ?? (options.httpBody !== undefined ? "POST" : "GET");
  return httpRequest<T>(path, method, options.httpBody);
}

function callHubPost<T>(
  command: string,
  path: string,
  payload?: Record<string, unknown>
): Promise<T> {
  return callHub<T>(command, path, {
    method: "POST",
    tauriArgs: payload,
    httpBody: payload ?? {},
  });
}

function callHubInput<T>(command: string, path: string, input: unknown): Promise<T> {
  return callHub<T>(command, path, {
    method: "POST",
    tauriArgs: { input },
    httpBody: input,
  });
}

export function getAuthStatus(): Promise<AuthStatusResult> {
  return httpRequest<AuthStatusResult>("/api/auth/status");
}

export async function restoreWebAuth(): Promise<AuthStatusResult> {
  const token = getStoredWebSessionToken();
  if (token) {
    const response = await fetch("/api/auth/session", {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, "Content-Type": "application/json" },
      body: "{}",
      credentials: "same-origin",
      cache: "no-store",
      referrerPolicy: "same-origin",
    });
    if ((response.ok || response.status === 401) && getStoredWebSessionToken() === token) {
      setStoredWebSessionToken(null);
    }
  }
  return getAuthStatus();
}

export async function loginWithDeviceKey(deviceKey: string): Promise<AuthLoginResult> {
  const res = await httpRequest<AuthLoginResult>("/api/auth/login", "POST", { deviceKey });
  setStoredWebSessionToken(res.sessionToken ?? null);
  return res;
}

export async function createWebPairingLink(
  targetUrl: string,
  deviceId?: string
): Promise<string> {
  const target = new URL(targetUrl);
  const result = await callHub<WebPairingResult>("issue_web_pairing", "/api/auth/pair", {
    method: "POST",
    tauriArgs: { deviceId, targetOrigin: target.origin },
    httpBody: { targetOrigin: target.origin },
  });
  return `${target.origin}/#pair=${result.ticket}`;
}

export async function redeemWebPairing(ticket: string): Promise<void> {
  const result = await httpRequest<AuthLoginResult>("/api/auth/pair/redeem", "POST", { ticket });
  setStoredWebSessionToken(result.sessionToken ?? null);
  clearWebPairingTicket();
}

export async function logoutWebSession(): Promise<void> {
  await httpRequest("/api/auth/logout", "POST", {});
  setStoredWebSessionToken(null);
  window.dispatchEvent(new CustomEvent(WEB_UNAUTHORIZED_EVENT));
}

export function getDashboard(): Promise<DashboardSnapshot> {
  return callHub<DashboardSnapshot>("get_dashboard", "/api/dashboard");
}

export function updateSettings(input: {
  dataDir?: string;
  agyBinaryPath?: string;
  t3Dir?: string;
  staggerDelayMs?: number;
  quotaConcurrency?: number;
  probeConcurrency?: number;
  autoRefreshOnEnter?: boolean;
  autoRefreshIntervalMinutes?: number;
  closeToTray?: boolean;
  toggleShortcut?: string;
  autoResolveShortcutConflict?: boolean;
  t3Apply?: T3ApplySettings;
  globalProxy?: GlobalProxySettings;
  savedProxies?: string[];
  defaultOauthClientId?: string;
  defaultOauthClientSecret?: string;
  clearDefaultOauthClientSecret?: boolean;
}): Promise<PublicAppSettings> {
  return callHubInput<PublicAppSettings>("update_settings", "/api/settings", input);
}

export function discoverOAuthDefaults(): Promise<PublicAppSettings> {
  return callHubPost<PublicAppSettings>("discover_oauth_defaults", "/api/settings/discover-oauth");
}

export function syncDefaultsFromT3(): Promise<SyncDefaultsFromT3Result> {
  return callHubPost<SyncDefaultsFromT3Result>("sync_defaults_from_t3", "/api/settings/sync-from-t3");
}

export function importFromT3(): Promise<ImportApplyResult> {
  return callHubPost<ImportApplyResult>("import_from_t3", "/api/import/from-t3");
}

export function batchAccountAction(
  ids: string[],
  action: "disable" | "enable" | "delete",
  alsoRemoveFromT3: boolean
): Promise<BatchAccountActionResult> {
  return callHubPost<BatchAccountActionResult>("batch_account_action", "/api/accounts/batch", {
    ids,
    action,
    alsoRemoveFromT3,
  });
}

export type ImportSource = string | readonly string[];
export const MAX_IMPORT_BYTES = 8 * 1024 * 1024;

export interface JsonImportFile {
  name: string;
  content: string;
}

function importRequest(
  source: ImportSource,
  explicitFormat: SourceFormat | null,
  strategy: DedupeStrategy
) {
  const input = typeof source === "string" ? { rawJson: source } : { rawJsonFiles: source };
  const request = { ...input, explicitFormat, strategy };
  if (
    !isTauriRuntime() &&
    new TextEncoder().encode(JSON.stringify(request)).byteLength > MAX_IMPORT_BYTES
  ) {
    throw new Error("导入请求超过 8 MiB，请分批选择文件");
  }
  return request;
}

export function previewImport(
  source: ImportSource,
  explicitFormat: SourceFormat | null,
  strategy: DedupeStrategy = "merge"
): Promise<ImportPreviewResult> {
  return callHubPost<ImportPreviewResult>(
    "preview_import",
    "/api/import/preview",
    importRequest(source, explicitFormat, strategy)
  );
}

export function applyImport(
  source: ImportSource,
  explicitFormat: SourceFormat | null,
  strategy: DedupeStrategy
): Promise<ImportApplyResult> {
  return callHubPost<ImportApplyResult>(
    "apply_import",
    "/api/import/apply",
    importRequest(source, explicitFormat, strategy)
  );
}

export function exportPool(params: {
  accountIds: string[] | null;
  format: ExportFormat;
  includeSecrets: boolean;
  confirmedSecretExport: boolean;
}): Promise<ExportResult> {
  return callHubPost<ExportResult>("export_pool", "/api/export", params);
}

export function resolveRtAccount(input: {
  refreshToken: string;
  proxy?: AccountProxyConfig;
}): Promise<RtResolveResult> {
  return callHubInput<RtResolveResult>("resolve_rt_account", "/api/accounts/resolve-rt", input);
}

export function startOfficialLogin(input: {
  accountId?: string;
  proxy?: AccountProxyConfig;
}): Promise<OfficialLoginStartResult> {
  return callHubInput<OfficialLoginStartResult>(
    "start_official_login",
    "/api/accounts/login/start",
    input
  );
}

export function completeOfficialLogin(input: {
  sessionId: string;
  callbackInput: string;
  alias?: string;
  accentColor?: string;
  notes?: string;
  locked?: boolean;
  syncToT3?: boolean;
}): Promise<OfficialLoginCompleteResult> {
  return callHubInput<OfficialLoginCompleteResult>(
    "complete_official_login",
    "/api/accounts/login/complete",
    input
  );
}

export async function cancelOfficialLogin(sessionId: string): Promise<boolean> {
  if (!sessionId.trim()) return false;
  if (isTauriRuntime()) {
    return invoke<boolean>("cancel_official_login", { input: { sessionId } });
  }
  const res = await httpRequest<{ cancelled?: boolean }>("/api/accounts/login/cancel", "POST", {
    sessionId,
  });
  return Boolean(res?.cancelled);
}

export async function openAuthBrowserUrl(url: string): Promise<void> {
  const trimmed = url.trim();
  if (!trimmed.startsWith("https://accounts.google.com/")) {
    throw new Error("Invalid Google login URL");
  }
  if (isTauriRuntime()) {
    await invoke("open_external_url", { url: trimmed });
    return;
  }
  if (typeof window !== "undefined") {
    window.open(trimmed, "_blank", "noopener,noreferrer");
  }
}

export function addManualAccount(input: {
  email?: string;
  alias?: string;
  accentColor?: string;
  refreshToken: string;
  accessToken?: string;
  proxy?: AccountProxyConfig;
  tier?: AccountTier;
  locked?: boolean;
  notes?: string;
  syncToT3?: boolean;
  onDuplicate?: DedupeStrategy;
}): Promise<PublicAccount> {
  return callHubInput<PublicAccount>("add_manual_account", "/api/accounts/add", input);
}

export function updateAccount(input: {
  id: string;
  email?: string;
  alias?: string;
  accentColor?: string;
  label?: string;
  notes?: string;
  tier?: AccountTier;
  disabled?: boolean;
  locked?: boolean;
  t3ApplyLocked?: boolean;
  proxy?: AccountProxyConfig;
}): Promise<PublicAccount> {
  return callHubInput<PublicAccount>("update_account", "/api/accounts/update", input);
}

export async function deleteAccount(id: string, alsoRemoveFromT3: boolean): Promise<void> {
  await callHubPost("delete_account", "/api/accounts/delete", { id, alsoRemoveFromT3 });
}

export function refreshSingleQuota(id: string): Promise<PublicAccount> {
  return callHubPost<PublicAccount>("refresh_single_quota", "/api/accounts/refresh", { id });
}

export function startQuotaRefresh(
  accountIds: string[],
  scope: QuotaJobScope
): Promise<StartQuotaRefreshResult> {
  return callHubPost<StartQuotaRefreshResult>("start_quota_refresh", "/api/accounts/refresh-start", {
    accountIds,
    scope,
  });
}

export function getQuotaRefreshStatus(): Promise<QuotaJobSnapshot> {
  return callHub<QuotaJobSnapshot>("get_quota_refresh_status", "/api/accounts/refresh-status");
}

export function subscribeHubEvents(
  onEvent: (event: HubEvent) => void,
  onReconnect?: () => void
): () => void {
  if (isTauriRuntime()) {
    let active = true;
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event").then(({ listen }) =>
      listen<HubEvent>("hub-event", (event) => {
        if (active) onEvent(event.payload);
      }).then((fn) => {
        if (active) unlisten = fn;
        else fn();
      })
    );
    return () => {
      active = false;
      unlisten?.();
    };
  }

  let closed = false;
  let openedOnce = false;
  const source = new EventSource("/api/events", { withCredentials: true });
  const handleHubMessage = (message: MessageEvent<string>) => {
    if (closed) return;
    try {
      const parsed = JSON.parse(message.data) as HubEvent;
      onEvent(parsed);
    } catch {
      // Ignore malformed keepalive or non-JSON frames.
    }
  };
  source.addEventListener("hub", handleHubMessage as EventListener);
  source.addEventListener("open", () => {
    if (closed) return;
    if (openedOnce) onReconnect?.();
    openedOnce = true;
  });

  const onVisibilityChange = () => {
    if (!closed && typeof document !== "undefined" && document.visibilityState === "visible") {
      onReconnect?.();
    }
  };
  if (typeof document !== "undefined") {
    document.addEventListener("visibilitychange", onVisibilityChange);
  }

  return () => {
    closed = true;
    source.removeEventListener("hub", handleHubMessage as EventListener);
    source.close();
    if (typeof document !== "undefined") {
      document.removeEventListener("visibilitychange", onVisibilityChange);
    }
  };
}

export async function probeAccountManual(
  id: string,
  model?: string,
  prompt?: string
): Promise<{ account: PublicAccount; probe: ProbeResult }> {
  const payload = {
    id,
    model: model?.trim() || null,
    prompt: prompt?.trim() || null,
  };
  if (isTauriRuntime()) {
    const [account, probe] = await invoke<[PublicAccount, ProbeResult]>(
      "probe_account_manual",
      payload
    );
    return { account, probe };
  }
  return httpRequest<{ account: PublicAccount; probe: ProbeResult }>(
    "/api/accounts/probe",
    "POST",
    payload
  );
}

export function startProbeBatch(
  accountIds: string[],
  model?: string,
  prompt?: string
): Promise<StartProbeBatchResult> {
  return callHubPost<StartProbeBatchResult>("start_probe_batch", "/api/accounts/probe-start", {
    accountIds,
    model: model?.trim() || null,
    prompt: prompt?.trim() || null,
  });
}

export function getProbeBatchStatus(): Promise<ProbeJobSnapshot> {
  return callHub<ProbeJobSnapshot>("get_probe_batch_status", "/api/accounts/probe-status");
}

export function syncAccountToT3(req: {
  accountId: string;
  instanceId?: string;
  displayName: string;
  accentColor: string;
  enabled: boolean;
  syncCache: boolean;
  hiddenModels?: string[];
}): Promise<T3SyncResponse> {
  return callHub<T3SyncResponse>("sync_account_to_t3", "/api/t3/sync", {
    method: "POST",
    tauriArgs: { req },
    httpBody: req,
  });
}

export function toggleT3Enabled(
  instanceId: string,
  enabled: boolean
): Promise<T3ToggleResponse> {
  return callHubPost<T3ToggleResponse>("toggle_t3_enabled", "/api/t3/toggle", {
    instanceId,
    enabled,
  });
}

export function previewT3Apply(): Promise<T3ApplyPlan> {
  return callHubPost<T3ApplyPlan>("preview_t3_apply", "/api/t3/apply/preview");
}

export function applyT3Selection(expected: T3ApplyPlan): Promise<T3ApplyResult> {
  return callHub<T3ApplyResult>("apply_t3_selection", "/api/t3/apply", {
    method: "POST",
    tauriArgs: { expected },
    httpBody: expected,
  });
}

export function removeFromT3(
  instanceId: string,
  removeSandboxFiles: boolean
): Promise<T3ToggleResponse> {
  return callHubPost<T3ToggleResponse>("remove_from_t3", "/api/t3/remove", {
    instanceId,
    removeSandboxFiles,
  });
}

export async function pickAndReadJsonFiles(): Promise<JsonImportFile[]> {
  const selected = await open({
    multiple: true,
    filters: [{ name: "JSON", extensions: ["json"] }],
  });
  const files: JsonImportFile[] = [];
  const encoder = new TextEncoder();
  let bytes = 0;
  for (const path of selected ?? []) {
    let content: string;
    try {
      content = await invoke<string>("read_local_import_file", { path });
    } catch (error) {
      // Native errors name the failure but must not list the full local path.
      throw new Error("第 " + (files.length + 1) + " 个文件。 " + String(error));
    }
    bytes += encoder.encode(content).byteLength;
    if (bytes > MAX_IMPORT_BYTES) {
      throw new Error("所选 JSON 文件超过 8 MiB，请分批选择");
    }
    files.push({ name: path.split(/[/\\]/).at(-1) ?? "import.json", content });
  }
  return files;
}

export async function saveExportJsonFile(
  suggestedName: string,
  content: string
): Promise<boolean> {
  if (isTauriRuntime()) {
    const dest = await save({
      defaultPath: suggestedName,
      filters: [{ name: "JSON", extensions: ["json"] }],
    });
    if (!dest) return false;
    await invoke("write_local_export_file", { path: dest, content });
    return true;
  }
  const blob = new Blob([content], { type: "application/json;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = suggestedName;
  a.click();
  URL.revokeObjectURL(url);
  return true;
}

export function setAccountAsCliDefault(id: string): Promise<CliSyncResponse> {
  return callHubPost<CliSyncResponse>(
    "set_account_as_cli_default",
    "/api/accounts/set-cli-default",
    { id }
  );
}

export function getWebServerStatus(): Promise<WebServerStatus> {
  return callHub<WebServerStatus>("get_web_server_status", "/api/web-server/status");
}

export function startWebServer(): Promise<WebServerStatus> {
  if (!isTauriRuntime()) {
    return getWebServerStatus();
  }
  return invoke<WebServerStatus>("start_web_server");
}

export function stopWebServer(): Promise<WebServerStatus> {
  if (!isTauriRuntime()) {
    throw new Error("Stop server must be triggered from the Desktop host.");
  }
  return invoke<WebServerStatus>("stop_web_server");
}

export function updateWebServerConfig(config: WebServerConfig): Promise<WebServerStatus> {
  return callHub<WebServerStatus>("update_web_server_config", "/api/web-server/config", {
    method: "POST",
    tauriArgs: { config },
    httpBody: config,
  });
}

export function createWebDevice(deviceName?: string): Promise<CreatedWebDeviceResult> {
  return invoke<CreatedWebDeviceResult>("create_web_device", {
    deviceName: deviceName?.trim() || null,
  });
}

export function rotateWebDeviceKey(deviceId: string): Promise<CreatedWebDeviceResult> {
  return invoke<CreatedWebDeviceResult>("rotate_web_device_key", { deviceId });
}

export function renameWebDevice(
  deviceId: string,
  deviceName: string
): Promise<WebServerStatus> {
  return invoke<WebServerStatus>("rename_web_device", { deviceId, deviceName });
}

export function revokeWebDevice(deviceId: string): Promise<WebServerStatus> {
  return invoke<WebServerStatus>("revoke_web_device", { deviceId });
}

export function revokeAllWebDevices(): Promise<WebServerStatus> {
  return invoke<WebServerStatus>("revoke_all_web_devices");
}

export function getToggleShortcutStatus(): Promise<ToggleShortcutStatus> {
  if (!isTauriRuntime()) {
    throw new Error("Global shortcuts are managed from the Desktop host.");
  }
  return invoke<ToggleShortcutStatus>("get_toggle_shortcut_status");
}

export function checkToggleShortcut(shortcut: string): Promise<ShortcutCheckResult> {
  if (!isTauriRuntime()) {
    throw new Error("Global shortcuts are managed from the Desktop host.");
  }
  return invoke<ShortcutCheckResult>("check_toggle_shortcut", { shortcut });
}

export function resolveToggleShortcut(
  preferred?: string | null
): Promise<ShortcutCheckResult> {
  if (!isTauriRuntime()) {
    throw new Error("Global shortcuts are managed from the Desktop host.");
  }
  return invoke<ShortcutCheckResult>("resolve_toggle_shortcut", {
    preferred: preferred ?? null,
  });
}

export function setToggleShortcutPaused(paused: boolean): Promise<ToggleShortcutStatus> {
  if (!isTauriRuntime()) {
    throw new Error("Global shortcuts are managed from the Desktop host.");
  }
  return invoke<ToggleShortcutStatus>("set_toggle_shortcut_paused", { paused });
}

export function getAppVersion(): Promise<string> {
  if (!isTauriRuntime()) {
    return Promise.resolve("");
  }
  return invoke<string>("get_app_version");
}

export function getUpdateState(): Promise<UpdateState> {
  if (!isTauriRuntime()) {
    return Promise.resolve({ status: "idle" });
  }
  return invoke<UpdateState>("get_update_state");
}

export function checkForUpdate(silent = false): Promise<UpdateState> {
  if (!isTauriRuntime()) {
    return Promise.resolve({ status: "idle" });
  }
  return invoke<UpdateState>("check_for_update", { silent });
}

export function downloadUpdate(): Promise<UpdateState> {
  if (!isTauriRuntime()) {
    throw new Error("Updates are only available in the Desktop app.");
  }
  return invoke<UpdateState>("download_update");
}

export function pauseUpdateDownload(): Promise<UpdateState> {
  if (!isTauriRuntime()) {
    throw new Error("Updates are only available in the Desktop app.");
  }
  return invoke<UpdateState>("pause_update_download");
}

export function cancelUpdateDownload(): Promise<UpdateState> {
  if (!isTauriRuntime()) {
    throw new Error("Updates are only available in the Desktop app.");
  }
  return invoke<UpdateState>("cancel_update_download");
}

export function installUpdate(): Promise<UpdateState> {
  if (!isTauriRuntime()) {
    throw new Error("Updates are only available in the Desktop app.");
  }
  return invoke<UpdateState>("install_update");
}

export function openReleaseUrl(url: string): Promise<void> {
  if (isTauriRuntime()) {
    return invoke<void>("open_release_url", { url });
  }
  if (typeof window !== "undefined") {
    window.open(url, "_blank", "noopener,noreferrer");
  }
  return Promise.resolve();
}

export function subscribeUpdateState(onState: (state: UpdateState) => void): () => void {
  if (!isTauriRuntime()) {
    return () => {};
  }
  let active = true;
  let unlisten: (() => void) | undefined;
  void import("@tauri-apps/api/event").then(({ listen }) =>
    listen<UpdateState>("update-state", (event) => {
      if (active) onState(event.payload);
    }).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    })
  );
  return () => {
    active = false;
    unlisten?.();
  };
}

export function getAutoStartStatus(): Promise<AutoStartStatus> {
  if (!isTauriRuntime()) {
    return Promise.resolve({ supported: false, enabled: false });
  }
  return invoke<AutoStartStatus>("get_autostart_status");
}

export function setAutoStartEnabled(enabled: boolean): Promise<AutoStartStatus> {
  if (!isTauriRuntime()) {
    throw new Error("Launch at login is managed from the Desktop host.");
  }
  return invoke<AutoStartStatus>("set_autostart_enabled", { enabled });
}

export function getWindowSizeInfo(): Promise<WindowSizeInfo> {
  if (!isTauriRuntime()) {
    throw new Error("Window controls are managed from the Desktop host.");
  }
  return invoke<WindowSizeInfo>("get_window_size_info");
}

export function resetWindowSize(): Promise<WindowSizeInfo> {
  if (!isTauriRuntime()) {
    throw new Error("Window controls are managed from the Desktop host.");
  }
  return invoke<WindowSizeInfo>("reset_window_size");
}

export function subscribeWindowSizeChanged(onChange: (info: WindowSizeInfo) => void): () => void {
  if (!isTauriRuntime()) {
    return () => {};
  }
  let active = true;
  let unlisten: (() => void) | undefined;
  void import("@tauri-apps/api/event").then(({ listen }) =>
    listen<WindowSizeInfo>("window-size-changed", (event) => {
      if (active) onChange(event.payload);
    }).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    })
  );
  return () => {
    active = false;
    unlisten?.();
  };
}

export function setTrayLanguage(language: string): Promise<void> {
  if (!isTauriRuntime()) {
    return Promise.resolve();
  }
  return invoke<void>("set_tray_language", { language });
}

export function setHeaderStyleNative(style: "standard" | "compact"): Promise<void> {
  if (!isTauriRuntime()) {
    return Promise.resolve();
  }
  return invoke<string>("set_header_style", { style }).then(() => {});
}
