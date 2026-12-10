export type SourceFormat = "cpa" | "cockpit" | "sub2api" | "manual";
export type ExportFormat = "cpa" | "cockpit" | "sub2api";
export type AccountTier = "ultra20" | "ultra5" | "pro" | "ultra" | "free" | "unknown" | "jio";
export type AccountHealthStatus =
  | "unchecked"
  | "healthy"
  | "tos_violation"
  | "validation_required"
  | "auth_expired"
  | "rate_limited"
  | "proxy_error"
  | "disabled"
  | "error";

export type AccountProxyMode = "inherit" | "custom" | "direct";
export type DedupeStrategy = "merge" | "skip";

export interface AccountProxyConfig {
  mode: AccountProxyMode;
  proxyUrl: string;
  noProxy: string;
}

export interface GlobalProxySettings {
  proxyUrl: string;
  noProxy: string;
}

export interface QuotaBucket {
  id: string;
  name: string;
  window: string;
  remainingFraction: number;
  remainingPercent: number;
  usedPercent: number;
  resetTime?: string;
  description?: string;
}

export interface QuotaGroup {
  name: string;
  description?: string;
  buckets: QuotaBucket[];
}

export interface QuotaSnapshot {
  checkedAt: string;
  groups: QuotaGroup[];
  rawSummary?: string;
  inferredTier?: AccountTier;
  lastError?: string;
  lastErrorStatus?: AccountHealthStatus;
}

export interface ProbeResult {
  checkedAt: string;
  status: AccountHealthStatus;
  model: string;
  prompt?: string;
  replyPreview?: string;
  rawOutput?: string;
  errorCode?: string;
  message: string;
  latencyMs: number;
}

export interface T3Binding {
  instanceId: string;
  displayName: string;
  accentColor: string;
  enabled: boolean;
  lastSyncedAt?: string;
}

export interface AccountModelInfo {
  id: string;
  name: string;
}

export interface AppliedTarget {
  kind: string;
  label: string;
  active: boolean;
  detail?: string | null;
}

export interface AccountCapabilities {
  editable: boolean;
  locked: boolean;
  canEditAlias: boolean;
  canEditEmail: boolean;
  canEditProxy: boolean;
  canEditTier: boolean;
  canSyncToT3: boolean;
  canRefreshQuota: boolean;
  canDelete: boolean;
  lockReason?: string | null;
}

export interface T3LiveSyncStatus {
  injected: boolean;
  enabled: boolean;
  instanceId?: string | null;
  displayName?: string | null;
  accentColor?: string | null;
  sandboxExists: boolean;
  cacheExists: boolean;
  driftDetected: boolean;
  models?: AccountModelInfo[];
  hiddenModels?: string[];
}

export interface PublicAccount {
  id: string;
  email: string;
  label?: string | null;
  alias?: string | null;
  accentColor: string;
  notes?: string | null;
  sourceFormat: SourceFormat;
  sourceAccountId?: string | null;
  tier: AccountTier;
  disabled: boolean;
  healthStatus: AccountHealthStatus;
  healthMessage?: string | null;
  proxy: AccountProxyConfig;
  effectiveProxyDisplay: string;
  hasRefreshToken: boolean;
  hasAccessToken: boolean;
  hasOauthClient: boolean;
  tokenPreview: string;
  projectId?: string | null;
  tokenExpiry?: string | null;
  lastTokenRefreshAt?: string | null;
  tokenIdleDays?: number | null;
  needsTokenKeepAlive?: boolean;
  quota?: QuotaSnapshot | null;
  availableModels: AccountModelInfo[];
  lastProbe?: ProbeResult | null;
  t3Binding?: T3Binding | null;
  t3ApplyLocked?: boolean;
  t3LiveStatus: T3LiveSyncStatus;
  appliedTargets: AppliedTarget[];
  locked: boolean;
  capabilities: AccountCapabilities;
  createdAt: string;
  updatedAt: string;
}

export interface WebServerConfig {
  autoStart: boolean;
  allowLan: boolean;
  bindHost: string;
  port: number;
  requireAuth: boolean;
}

export interface AuthorizedDeviceInfo {
  deviceId: string;
  deviceName: string;
  keyPreview: string;
  hasKey: boolean;
  activeSessions: number;
  remoteIp: string;
  userAgent: string;
  createdAt: string;
  lastSeenAt?: string | null;
  isCurrent: boolean;
}

export interface WebServerStatus {
  running: boolean;
  autoStart: boolean;
  allowLan: boolean;
  bindHost: string;
  port: number;
  requireAuth: boolean;
  lanIp?: string | null;
  localUrl?: string | null;
  lanUrl?: string | null;
  devices: AuthorizedDeviceInfo[];
  lastError?: string | null;
}

export interface CreatedWebDeviceResult {
  device: AuthorizedDeviceInfo;
  deviceKey: string;
  status: WebServerStatus;
}

export type T3ApplyStrategy = "soonest_reset" | "lowest_remaining" | "highest_remaining";

export interface T3ApplySettings {
  limit: number;
  strategy: T3ApplyStrategy;
  minQuotaPercent?: number;
}

export interface PublicAppSettings {
  dataDir: string;
  agyBinaryPath: string;
  t3Dir: string;
  staggerDelayMs: number;
  quotaConcurrency: number;
  probeConcurrency: number;
  autoRefreshOnEnter: boolean;
  autoRefreshIntervalMinutes: number;
  closeToTray: boolean;
  toggleShortcut?: string | null;
  autoResolveShortcutConflict?: boolean;
  t3Apply: T3ApplySettings;
  globalProxy: GlobalProxySettings;
  savedProxies: string[];
  defaultOauthClientId?: string | null;
  hasDefaultOauthClientSecret: boolean;
  defaultOauthClientSecretPreview?: string | null;
  webServer: WebServerConfig;
}

export interface ShortcutCheckResult {
  input: string;
  normalized?: string | null;
  valid: boolean;
  available: boolean;
  conflict: boolean;
  conflictSource?: string | null;
  conflictReason?: string | null;
  suggestedShortcut?: string | null;
  message: string;
}

export interface ToggleShortcutStatus {
  configuredShortcut?: string | null;
  activeShortcut?: string | null;
  enabled: boolean;
  registered: boolean;
  autoResolveConflict: boolean;
  paused: boolean;
  conflict: boolean;
  conflictSource?: string | null;
  conflictReason?: string | null;
  suggestedShortcut?: string | null;
  resolvedFromShortcut?: string | null;
  message: string;
}

export interface T3InstanceSummary {
  instanceId: string;
  displayName: string;
  accentColor?: string | null;
  enabled: boolean;
  sandboxHash: string;
  sandboxExists: boolean;
  cacheExists: boolean;
  sandboxEmail?: string | null;
  externalEmail?: string | null;
  linkedAccountId?: string | null;
  proxySummary: string;
}

export interface EnvironmentStatus {
  agyDetected: boolean;
  agyPath: string;
  agyVersion?: string | null;
  agyCliActiveEmail?: string | null;
  t3Dir: string;
  t3DirExists: boolean;
  t3SettingsExists: boolean;
  t3SandboxesDirExists: boolean;
  t3CachesDirExists: boolean;
  t3EnabledAntigravityCount: number;
  t3TotalAntigravityCount: number;
  t3PollingWarning: boolean;
  t3Instances: T3InstanceSummary[];
  dataDir: string;
  accentPalette: string[];
}

export interface DashboardSnapshot {
  settings: PublicAppSettings;
  environment: EnvironmentStatus;
  accounts: PublicAccount[];
  webServer: WebServerStatus;
  quotaJob?: QuotaJobSnapshot | null;
  probeJob?: ProbeJobSnapshot | null;
  activeSingleQuotas?: Record<string, QuotaAccountProgressStatus>;
  activeSingleProbes?: Record<string, ProbeAccountProgressStatus>;
  commonProbeModel?: string;
}

export interface CliSyncResponse {
  targetPath: string;
  backupPath?: string | null;
  email: string;
}

export interface AuthStatusResult {
  authenticated: boolean;
  requiresAuth: boolean;
  deviceName?: string | null;
  deviceId?: string | null;
}

export interface AuthLoginResult {
  sessionToken?: string;
  deviceId: string;
  deviceName: string;
}

export interface WebPairingResult {
  ticket: string;
  expiresInSeconds: number;
}

export interface ImportPreviewItem {
  email: string;
  label?: string | null;
  alias?: string | null;
  sourceFormat: SourceFormat;
  tier: AccountTier;
  disabled: boolean;
  hasRefreshToken: boolean;
  hasAccessToken: boolean;
  hasOauthClient: boolean;
  tokenPreview: string;
  alreadyExists: boolean;
  existingAccountId?: string | null;
}

export interface ImportPreviewResult {
  detectedFormat: SourceFormat;
  items: ImportPreviewItem[];
  warnings: string[];
}

export interface ImportApplyResult {
  detectedFormat: SourceFormat;
  added: number;
  updated: number;
  skipped: number;
  warnings: string[];
  accounts: PublicAccount[];
}

export interface ExportResult {
  format: ExportFormat;
  includeSecrets: boolean;
  accountCount: number;
  json: string;
  suggestedFilename: string;
}

export interface BatchRefreshItemResult {
  accountId: string;
  email: string;
  success: boolean;
  message: string;
  durationMs?: number;
}

export interface BatchRefreshResult {
  total: number;
  succeeded: number;
  failed: number;
  elapsedMs?: number;
  results: BatchRefreshItemResult[];
}

export type AccountQuotaUpdate = Pick<PublicAccount,
  | "email"
  | "tier"
  | "healthStatus"
  | "healthMessage"
  | "hasRefreshToken"
  | "hasAccessToken"
  | "tokenPreview"
  | "tokenExpiry"
  | "lastTokenRefreshAt"
  | "tokenIdleDays"
  | "needsTokenKeepAlive"
  | "quota"
  | "availableModels"
  | "updatedAt"
>;

export type BatchRefreshProgressEvent = {
  current: number;
  total: number;
  accountId: string;
} & (
  | { status: "queued" }
  | { status: "running"; phase: "usage" | "models" }
  | { status: "done"; account: AccountQuotaUpdate }
  | { status: "error"; account?: AccountQuotaUpdate }
);

export type QuotaJobScope = "single" | "selected" | "all" | "enter" | "keep_alive";

export type QuotaAccountProgressStatus = "queued" | "usage" | "models" | "done" | "error";

export interface QuotaJobSnapshot {
  jobId: number;
  running: boolean;
  scope?: QuotaJobScope | null;
  current: number;
  total: number;
  activeAccountId?: string | null;
  activePhase?: "usage" | "models" | null;
  startedAtMs?: number | null;
  finishedAtMs?: number | null;
  elapsedMs?: number;
  statuses: Record<string, QuotaAccountProgressStatus>;
}

export interface StartQuotaRefreshResult {
  started: boolean;
  attached: boolean;
  job: QuotaJobSnapshot;
}

export type ProbeAccountProgressStatus = "queued" | "probing" | "done" | "error";

export interface ProbeJobItemResult {
  accountId: string;
  email: string;
  status: AccountHealthStatus;
  latencyMs: number;
  message: string;
  errorCode?: string | null;
}

export interface ProbeBatchResult {
  model: string;
  total: number;
  succeeded: number;
  failed: number;
  elapsedMs: number;
  results: ProbeJobItemResult[];
}

export interface ProbeJobSnapshot {
  jobId: number;
  running: boolean;
  model: string;
  current: number;
  total: number;
  activeAccountId?: string | null;
  startedAtMs?: number | null;
  finishedAtMs?: number | null;
  elapsedMs?: number;
  statuses: Record<string, ProbeAccountProgressStatus>;
  lastResult?: ProbeBatchResult | null;
}

export interface StartProbeBatchResult {
  started: boolean;
  attached: boolean;
  job: ProbeJobSnapshot;
}

export type HubEvent =
  | { type: "quota_started"; data: QuotaJobSnapshot }
  | {
      type: "quota_progress";
      data: BatchRefreshProgressEvent & {
        jobId: number;
        scope: QuotaJobScope;
        elapsedMs?: number | null;
      };
    }
  | {
      type: "quota_completed";
      data: { jobId: number; scope: QuotaJobScope; result: BatchRefreshResult };
    }
  | {
      type: "quota_failed";
      data: { jobId: number; scope: QuotaJobScope; error: string };
    }
  | { type: "probe_started"; data: ProbeJobSnapshot }
  | {
      type: "probe_progress";
      data: {
        jobId: number;
        model: string;
        current: number;
        total: number;
        accountId: string;
        status: ProbeAccountProgressStatus;
        elapsedMs?: number | null;
        probe?: ProbeResult | null;
        account?: PublicAccount | null;
      };
    }
  | {
      type: "probe_completed";
      data: { jobId: number; result: ProbeBatchResult };
    }
  | {
      type: "probe_failed";
      data: { jobId: number; error: string };
    }
  | { type: "state_changed"; data: { reason: string } };

export interface T3SyncResponse {
  account: PublicAccount;
  backupPath: string;
  sandboxDir: string;
  cachePath: string;
  cacheSynced: boolean;
  cacheNotice: string;
  enabledCount: number;
  pollingWarning: boolean;
}

export interface T3ToggleResponse {
  backupPath: string;
  enabledCount: number;
  pollingWarning: boolean;
}

export interface T3ApplyQuotaBucketSummary {
  groupName: string;
  window: string;
  remainingPercent: number;
  resetTime?: string | null;
}

export type T3ApplyQuotaBand = "sufficient" | "low" | "partial" | "unchecked" | "exhausted";

export interface T3ApplyAccount {
  id: string;
  email: string;
  tier?: AccountTier;
  healthStatus?: AccountHealthStatus;
  unavailableReason?: "missing_rt" | "health_issue" | "quota_error" | "exhausted" | "disabled";
  quotaBand?: T3ApplyQuotaBand;
  quotaStaleReset?: boolean;
  currentlyEnabled?: boolean;
  currentlyLinked?: boolean;
  t3ApplyLocked?: boolean;
  isCliDefault?: boolean;
  groupCount?: number;
  modelCount?: number;
  quotaCheckedAt?: string | null;
  quotaBuckets?: T3ApplyQuotaBucketSummary[];
}

export interface T3ApplyPlan {
  enable: T3ApplyAccount[];
  remove: T3ApplyAccount[];
  locked: T3ApplyAccount[];
  selected: T3ApplyAccount[];
  standby?: T3ApplyAccount[];
  activeLockedCount: number;
  minQuotaPercent?: number;
}

export interface T3ApplyResult {
  enabledCount: number;
  removedCount: number;
}

export interface SyncDefaultsFromT3Result {
  settings: PublicAppSettings;
  discoveredProxyUrl?: string | null;
  discoveredNoProxy?: string | null;
  discoveredBinaryPath?: string | null;
  discoveredOauthClient: boolean;
  sourceInstanceId?: string | null;
}

export interface RtResolveResult {
  resolved: boolean;
  email?: string | null;
  alreadyExists?: boolean;
  existingAccountId?: string | null;
  suggestedAlias?: string | null;
  tier: AccountTier;
  healthStatus: AccountHealthStatus;
  quota?: QuotaSnapshot | null;
  availableModels: AccountModelInfo[];
  accessToken?: string | null;
  expiry?: string | null;
  message?: string | null;
}

export interface BatchAccountActionResult {
  affected: number;
  action: "enable" | "disable" | "delete" | string;
}

export interface OfficialLoginStartResult {
  sessionId: string;
  authUrl: string;
  mode: "new" | "relogin" | string;
  expectedEmail?: string | null;
  expiresAt: string;
}

export interface OfficialLoginCompleteResult {
  mode: "new" | "relogin" | string;
  outcome: "added" | "updated" | string;
  account: PublicAccount;
  t3Resynced: boolean;
  cliDefaultUpdated: boolean;
}

export type UpdateErrorStage = "check" | "download" | "verify" | "install";

export type UpdateState =
  | { status: "idle" }
  | { status: "checking" }
  | { status: "up_to_date"; current: string; checkedAt: number }
  | {
      status: "available";
      current: string;
      version: string;
      tag: string;
      notes: string;
      publishedAt?: string | null;
      releaseUrl: string;
      assetName: string;
      totalBytes: number;
    }
  | {
      status: "downloading";
      current: string;
      version: string;
      tag: string;
      notes: string;
      publishedAt?: string | null;
      releaseUrl: string;
      assetName: string;
      downloadedBytes: number;
      totalBytes: number;
    }
  | {
      status: "paused";
      current: string;
      version: string;
      tag: string;
      notes: string;
      publishedAt?: string | null;
      releaseUrl: string;
      assetName: string;
      downloadedBytes: number;
      totalBytes: number;
    }
  | {
      status: "ready";
      current: string;
      version: string;
      tag: string;
      notes: string;
      publishedAt?: string | null;
      releaseUrl: string;
      assetName: string;
      totalBytes: number;
    }
  | {
      status: "installing";
      current: string;
      version: string;
      tag: string;
      notes: string;
      publishedAt?: string | null;
      releaseUrl: string;
      assetName: string;
    }
  | {
      status: "error";
      current: string;
      stage: UpdateErrorStage;
      message: string;
      version?: string | null;
      tag?: string | null;
      notes?: string | null;
      publishedAt?: string | null;
      releaseUrl?: string | null;
      downloadedBytes?: number | null;
      totalBytes?: number | null;
    };

export interface AutoStartStatus {
  supported: boolean;
  enabled: boolean;
  reason?: string | null;
}

export interface WindowSizeInfo {
  width: number;
  height: number;
  defaultWidth: number;
  defaultHeight: number;
  maximized: boolean;
  isDefault: boolean;
}
