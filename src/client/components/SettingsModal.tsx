import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import {
  AppWindow,
  ExternalLink,
  Globe,
  Info,
  KeyRound,
  Laptop,
  Loader2,
  RefreshCw,
  RotateCcw,
  SlidersHorizontal,
  Wrench,
} from "lucide-react";
import type {
  AuthorizedDeviceInfo,
  AutoStartStatus,
  EnvironmentStatus,
  PublicAppSettings,
  UpdateState,
  WebServerStatus,
  WindowSizeInfo,
} from "@shared/types";
import {
  createWebDevice,
  createWebPairingLink,
  getAppVersion,
  getAutoStartStatus,
  getWindowSizeInfo,
  isTauriRuntime,
  logoutWebSession,
  resetWindowSize,
  revokeAllWebDevices,
  revokeWebDevice,
  rotateWebDeviceKey,
  setAutoStartEnabled,
  setHeaderStyleNative,
  startWebServer,
  stopWebServer,
  subscribeWindowSizeChanged,
  syncDefaultsFromT3,
  updateSettings,
  updateWebServerConfig,
} from "../api";
import { copyTextToClipboard } from "../lib/clipboard";
import { interpolate, useI18n, type LocalePreference } from "../lib/i18n";
import { DEFAULT_TOGGLE_SHORTCUT, formatShortcutReadable } from "../lib/shortcut";
import {
  applyThemeToDocument,
  getInitialThemeMode,
  useOptionalTheme,
  type ThemeMode,
} from "../lib/theme";
import {
  applyHeaderStyleToDocument,
  getInitialHeaderStyle,
  useOptionalUiPrefs,
  type HeaderStyle,
} from "../lib/ui-prefs";
import {
  getUpdatePercent,
  isActionableUpdateState,
  openUpdateReleaseUrl,
  RELEASES_PAGE_URL,
  triggerUpdateCheck,
} from "../lib/updater";
import { cn } from "../lib/utils";
import { Button } from "./ui/button";
import {
  Dialog,
  DialogContent,
  DialogHeader,
  DialogTitle,
} from "./ui/dialog";
import { Input, Select } from "./ui/input";
import { Notice } from "./ui/notice";
import { Switch } from "./ui/switch";
import { ConfirmModal } from "./ConfirmModal";
import { SettingGroup, SettingHeader, SettingRow } from "./SettingPrimitives";
import { ShortcutField } from "./settings/ShortcutField";
import {
  AuthorizedDevicesSection,
  type RevealedDeviceKey,
} from "./settings/AuthorizedDevicesSection";
import { IntegrationsSection } from "./settings/IntegrationsSection";
import { WebAccessSection } from "./settings/WebAccessSection";

export type SettingsSection = "general" | "window" | "integrations" | "web" | "devices" | "about";

type SettingsPendingConfirm =
  | { kind: "revoke_device"; device: AuthorizedDeviceInfo }
  | { kind: "revoke_all" }
  | { kind: "rotate_device_key"; device: AuthorizedDeviceInfo }
  | { kind: "stop_web" }
  | { kind: "restart_web" };

type IpKind = "loopback" | "lan" | "invalid";

function classifyBindIp(raw: string): IpKind {
  const trimmed = raw.trim();
  if (!trimmed) return "invalid";
  const v4 = /^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$/.exec(trimmed);
  if (v4) {
    const octets = v4.slice(1).map(Number);
    if (octets.some((n) => n < 0 || n > 255)) return "invalid";
    return octets[0] === 127 ? "loopback" : "lan";
  }
  if (trimmed.includes(":") && /^[0-9a-fA-F:.]+$/.test(trimmed)) {
    try {
      const parsed = new URL(`http://[${trimmed}]/`);
      const host = parsed.hostname.toLowerCase();
      if (host === "[::1]" || host === "[0:0:0:0:0:0:0:1]") return "loopback";
      return "lan";
    } catch {
      return "invalid";
    }
  }
  return "invalid";
}

interface SettingsModalProps {
  settings: PublicAppSettings;
  environment: EnvironmentStatus;
  webServer: WebServerStatus;
  updateState?: UpdateState;
  initialTab?: SettingsSection;
  onClose: () => void;
  onSaved: (msg: string) => void;
  onUpdated: () => void;
  onNotice?: (msg: string) => void;
  onOpenUpdate?: () => void;
}

function stripUrlToken(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    parsed.searchParams.delete("token");
    const qs = parsed.searchParams.toString();
    return `${parsed.origin}${parsed.pathname === "/" ? "" : parsed.pathname}${qs ? `?${qs}` : ""}`;
  } catch {
    return rawUrl.split("?")[0] ?? rawUrl;
  }
}

export function SettingsModal({
  settings,
  environment,
  webServer,
  updateState = { status: "idle" },
  initialTab = "general",
  onClose,
  onSaved,
  onUpdated,
  onNotice,
  onOpenUpdate,
}: SettingsModalProps) {
  const { preference, setPreference, t } = useI18n();
  const themeCtx = useOptionalTheme();
  const [fallbackThemeMode, setFallbackThemeMode] = useState<ThemeMode>(getInitialThemeMode);
  const themeMode = themeCtx?.mode ?? fallbackThemeMode;
  const handleThemeChange = (next: ThemeMode) => {
    if (themeCtx) {
      themeCtx.setMode(next);
    } else {
      setFallbackThemeMode(next);
      applyThemeToDocument(next);
    }
  };
  const uiPrefsCtx = useOptionalUiPrefs();
  const [fallbackHeaderStyle, setFallbackHeaderStyle] = useState<HeaderStyle>(getInitialHeaderStyle);
  const headerStyle = uiPrefsCtx?.headerStyle ?? fallbackHeaderStyle;
  const handleHeaderStyleChange = (next: HeaderStyle) => {
    if (uiPrefsCtx) {
      uiPrefsCtx.setHeaderStyle(next);
    } else {
      const resolved = applyHeaderStyleToDocument(next);
      setFallbackHeaderStyle(resolved);
      void setHeaderStyleNative(resolved).catch(() => {});
    }
  };
  const isDesktop = isTauriRuntime();
  const t3ApplyLimitHintId = useId();
  const t3ApplyMinQuotaHintId = useId();

  const resolvedInitialTab: SettingsSection =
    initialTab === "window" && !isDesktop ? "general" : initialTab;
  const [activeSection, setActiveSection] = useState<SettingsSection>(resolvedInitialTab);
  const dialogContentRef = useRef<HTMLDivElement>(null);
  const scrollContainerRef = useRef<HTMLDivElement | null>(null);
  const sectionRefs = useRef<Record<SettingsSection, HTMLElement | null>>({
    general: null,
    window: null,
    integrations: null,
    web: null,
    devices: null,
    about: null,
  });
  const mobileNavRefs = useRef<Record<SettingsSection, HTMLButtonElement | null>>({
    general: null,
    window: null,
    integrations: null,
    web: null,
    devices: null,
    about: null,
  });
  const scrollLockUntilRef = useRef<number>(0);
  const confirmTriggerRef = useRef<HTMLElement | null>(null);
  const copyTimeoutRef = useRef<number | undefined>(undefined);
  const copyRequestRef = useRef(0);

  // General & Proxy state (local paths, loopback NO_PROXY & OAuth Client are managed automatically)
  const [savedSettings, setSavedSettings] = useState(settings);
  const [quotaConcurrency, setQuotaConcurrency] = useState(String(settings.quotaConcurrency ?? 3));
  const [probeConcurrency, setProbeConcurrency] = useState(String(settings.probeConcurrency ?? 3));
  const [staggerDelayMs, setStaggerDelayMs] = useState(String(settings.staggerDelayMs));
  const [autoRefreshOnEnter, setAutoRefreshOnEnter] = useState(settings.autoRefreshOnEnter);
  const savedAutoRefreshInterval = savedSettings.autoRefreshIntervalMinutes ?? 15;
  const [autoRefreshInterval, setAutoRefreshInterval] = useState(String(savedAutoRefreshInterval));
  const [closeToTray, setCloseToTray] = useState(settings.closeToTray);
  const initialToggleShortcut =
    settings.toggleShortcut === undefined
      ? DEFAULT_TOGGLE_SHORTCUT
      : (settings.toggleShortcut ?? "");
  const initialAutoResolveShortcut = settings.autoResolveShortcutConflict ?? true;
  const [toggleShortcut, setToggleShortcut] = useState(initialToggleShortcut);
  const [autoResolveShortcut, setAutoResolveShortcut] = useState(initialAutoResolveShortcut);
  const [isRecordingShortcut, setIsRecordingShortcut] = useState(false);
  const [proxyUrl, setProxyUrl] = useState(settings.globalProxy.proxyUrl);
  const [t3ApplyLimit, setT3ApplyLimit] = useState(String(settings.t3Apply.limit));
  const [t3ApplyStrategy, setT3ApplyStrategy] = useState(settings.t3Apply.strategy);
  const [t3ApplyMinQuota, setT3ApplyMinQuota] = useState(String(settings.t3Apply.minQuotaPercent ?? 20));

  // Web Server & Device state
  const [ws, setWs] = useState<WebServerStatus>(webServer);
  const [wsAutoStart, setWsAutoStart] = useState(webServer.autoStart);
  const [wsAllowLan, setWsAllowLan] = useState(webServer.allowLan);
  const [wsBindHost, setWsBindHost] = useState(webServer.bindHost);
  const [wsPort, setWsPort] = useState(String(webServer.port));
  const [copiedField, setCopiedField] = useState<string | null>(null);
  const [addingDevice, setAddingDevice] = useState(false);
  const [newDeviceName, setNewDeviceName] = useState("");
  const newDeviceInputRef = useRef<HTMLInputElement>(null);
  const [revealedKey, setRevealedKey] = useState<RevealedDeviceKey | null>(null);

  const [appVersion, setAppVersion] = useState<string>("");
  const [autoStart, setAutoStart] = useState<AutoStartStatus | null>(null);
  const [windowSize, setWindowSize] = useState<WindowSizeInfo | null>(null);
  const [busyAction, setBusyAction] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pendingConfirm, setPendingConfirm] = useState<SettingsPendingConfirm | null>(null);

  useEffect(() => () => {
    copyRequestRef.current += 1;
    window.clearTimeout(copyTimeoutRef.current);
  }, []);

  useEffect(() => {
    if (!isDesktop) return;
    let active = true;
    void getAppVersion()
      .then((ver) => {
        if (active && ver) setAppVersion(ver);
      })
      .catch(() => {});
    void getAutoStartStatus()
      .then((status) => {
        if (active) setAutoStart(status);
      })
      .catch(() => {});
    void getWindowSizeInfo()
      .then((info) => {
        if (active) setWindowSize(info);
      })
      .catch(() => {});
    const unlistenResize = subscribeWindowSizeChanged((info) => {
      if (active) setWindowSize(info);
    });
    return () => {
      active = false;
      unlistenResize();
    };
  }, [isDesktop]);

  const savedQuotaConcurrency = savedSettings.quotaConcurrency ?? 3;
  const parsedConcurrency = Number(quotaConcurrency);
  const validConcurrency =
    Number.isInteger(parsedConcurrency) &&
    parsedConcurrency >= 1 &&
    parsedConcurrency <= 8;
  const savedProbeConcurrency = savedSettings.probeConcurrency ?? 3;
  const parsedProbeConcurrency = Number(probeConcurrency);
  const validProbeConcurrency =
    Number.isInteger(parsedProbeConcurrency) &&
    parsedProbeConcurrency >= 1 &&
    parsedProbeConcurrency <= 6;
  const parsedStagger = Math.max(0, Number.parseInt(staggerDelayMs || "0", 10) || 0);
  const parsedAutoRefreshInterval = Number(autoRefreshInterval);
  const validAutoRefreshInterval =
    Number.isInteger(parsedAutoRefreshInterval) &&
    parsedAutoRefreshInterval >= 1 &&
    parsedAutoRefreshInterval <= 1440;
  const parsedT3ApplyLimit = Number(t3ApplyLimit);
  const validT3ApplyLimit = Number.isInteger(parsedT3ApplyLimit) && parsedT3ApplyLimit >= 1 && parsedT3ApplyLimit <= 20;
  const parsedT3ApplyMinQuota = Number(t3ApplyMinQuota);
  const validT3ApplyMinQuota =
    Number.isInteger(parsedT3ApplyMinQuota) &&
    parsedT3ApplyMinQuota >= 0 &&
    parsedT3ApplyMinQuota <= 100;
  const savedT3Apply = savedSettings.t3Apply;
  const savedT3MinQuota = savedT3Apply.minQuotaPercent ?? 20;
  const t3ApplyChanged = parsedT3ApplyLimit !== savedT3Apply.limit ||
    t3ApplyStrategy !== savedT3Apply.strategy ||
    parsedT3ApplyMinQuota !== savedT3MinQuota;
  const parsedPort = Number(wsPort);
  const validPort = Number.isInteger(parsedPort) && parsedPort >= 1 && parsedPort <= 65535;
  const trimmedBindHost = wsBindHost.trim();
  const bindHostKind = classifyBindIp(trimmedBindHost);
  const bindHostError =
    bindHostKind === "invalid"
      ? t.modals.webServerBindHostInvalid
      : !wsAllowLan && bindHostKind !== "loopback"
        ? t.modals.webServerBindHostMustBeLoopback
        : wsAllowLan && bindHostKind === "loopback"
          ? t.modals.webServerBindHostMustBeLan
          : null;
  const validBindHost = bindHostError === null;
  const activeExternalDeviceCount = ws.devices.filter((d) => d.activeSessions > 0).length;
  const webBindChanged = isDesktop && (
    wsAllowLan !== ws.allowLan ||
    trimmedBindHost !== ws.bindHost ||
    parsedPort !== ws.port
  );
  const webSettingsChanged = wsAutoStart !== ws.autoStart || webBindChanged;

  const savedToggleShortcut =
    savedSettings.toggleShortcut === undefined
      ? DEFAULT_TOGGLE_SHORTCUT
      : (savedSettings.toggleShortcut ?? "");
  const savedAutoResolveShortcut = savedSettings.autoResolveShortcutConflict ?? true;

  const appChanges = {
    autoRefreshOnEnter: autoRefreshOnEnter === savedSettings.autoRefreshOnEnter ? undefined : autoRefreshOnEnter,
    autoRefreshIntervalMinutes: validAutoRefreshInterval && parsedAutoRefreshInterval !== savedAutoRefreshInterval
      ? parsedAutoRefreshInterval
      : undefined,
    quotaConcurrency:
      validConcurrency && parsedConcurrency !== savedQuotaConcurrency
        ? parsedConcurrency
        : undefined,
    probeConcurrency:
      validProbeConcurrency && parsedProbeConcurrency !== savedProbeConcurrency
        ? parsedProbeConcurrency
        : undefined,
    staggerDelayMs: parsedStagger === savedSettings.staggerDelayMs ? undefined : parsedStagger,
    globalProxy: proxyUrl.trim() === savedSettings.globalProxy.proxyUrl.trim()
      ? undefined
      : { proxyUrl, noProxy: savedSettings.globalProxy.noProxy },
    t3Apply: validT3ApplyLimit && validT3ApplyMinQuota && t3ApplyChanged
      ? {
          limit: parsedT3ApplyLimit,
          strategy: t3ApplyStrategy,
          minQuotaPercent: parsedT3ApplyMinQuota,
        }
      : undefined,
  };
  const appSettingsChanged = Object.values(appChanges).some((value) => value !== undefined);
  const hasChanges = appSettingsChanged || webSettingsChanged;

  const scrollToSection = useCallback(
    (key: SettingsSection, behavior: ScrollBehavior = "smooth") => {
      setActiveSection(key);
      const container = scrollContainerRef.current;
      const target = sectionRefs.current[key];
      if (!container || !target) return;
      const resolvedBehavior = window.matchMedia("(prefers-reduced-motion: reduce)").matches
        ? "instant"
        : behavior;
      if (resolvedBehavior === "smooth") {
        scrollLockUntilRef.current = Date.now() + 450;
      }
      const targetTop = Math.max(0, target.offsetTop - 20);
      container.scrollTo({ top: targetTop, behavior: resolvedBehavior });
    },
    []
  );

  // Position to initialTab after the settings portal mounts.
  useLayoutEffect(() => {
    const raf = window.requestAnimationFrame(() => {
      scrollToSection(resolvedInitialTab, "instant");
    });
    return () => window.cancelAnimationFrame(raf);
  }, [resolvedInitialTab, scrollToSection]);

  // Keep mobile horizontal nav synced with the active section.
  useEffect(() => {
    mobileNavRefs.current[activeSection]?.scrollIntoView({
      behavior: window.matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth",
      inline: "nearest",
      block: "nearest",
    });
  }, [activeSection]);

  function handleContentScroll() {
    if (Date.now() < scrollLockUntilRef.current) return;
    const container = scrollContainerRef.current;
    if (!container) return;

    if (container.scrollTop + container.clientHeight >= container.scrollHeight - 12) {
      setActiveSection("about");
      return;
    }

    const activationY = container.scrollTop + 48;
    const order: SettingsSection[] = isDesktop
      ? ["general", "window", "integrations", "web", "devices", "about"]
      : ["general", "integrations", "web", "devices", "about"];
    let nextActive: SettingsSection = "general";
    for (const key of order) {
      const el = sectionRefs.current[key];
      if (el && el.offsetTop <= activationY) {
        nextActive = key;
      }
    }
    setActiveSection(nextActive);
  }

  async function markCopied(field: string, text: string) {
    const request = ++copyRequestRef.current;
    const copied = await copyTextToClipboard(text);
    if (request !== copyRequestRef.current) return;
    window.clearTimeout(copyTimeoutRef.current);
    setCopiedField(copied ? field : null);
    if (copied) {
      setError((prev) => prev === t.modals.settingsCopyFailed ? null : prev);
      copyTimeoutRef.current = window.setTimeout(() => setCopiedField(null), 1800);
    } else {
      setError(t.modals.settingsCopyFailed);
    }
  }

  async function pairWebAddress(address: string, deviceId?: string) {
    setError(null);
    setBusyAction("pairWeb");
    try {
      const link = await createWebPairingLink(address, deviceId);
      if (isDesktop) {
        await markCopied(`pair-${deviceId ?? "self"}-${address}`, link);
      } else {
        window.location.assign(link);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function signOutWeb() {
    setError(null);
    setBusyAction("logout");
    try {
      await logoutWebSession();
      onClose();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  function requestConfirmation(action: SettingsPendingConfirm, trigger: HTMLElement | null) {
    confirmTriggerRef.current = trigger;
    setPendingConfirm(action);
  }

  function handleAllowLanToggle(enabled: boolean) {
    setWsAllowLan(enabled);
    const kind = classifyBindIp(wsBindHost);
    if (enabled && (kind === "loopback" || kind === "invalid")) {
      setWsBindHost("0.0.0.0");
    } else if (!enabled && kind !== "loopback") {
      setWsBindHost("127.0.0.1");
    }
  }

  function handleSaveAll(e: React.FormEvent<HTMLFormElement>) {
    e.preventDefault();
    if (busyAction || !hasChanges) return;
    if (!validConcurrency) {
      setError(t.modals.quotaConcurrencyInvalid);
      return;
    }
    if (!validProbeConcurrency) {
      setError(t.modals.probeConcurrencyInvalid);
      return;
    }
    if (autoRefreshOnEnter && !validAutoRefreshInterval) {
      setError(t.modals.autoRefreshIntervalInvalid);
      return;
    }
    if (!validT3ApplyLimit) {
      setError(t.t3Apply.limitInvalid);
      return;
    }
    if (!validT3ApplyMinQuota) {
      setError(t.t3Apply.minQuotaInvalid);
      return;
    }
    if (isDesktop && !validBindHost) {
      setError(bindHostError);
      return;
    }
    if (!validPort) {
      setError(t.modals.webServerPortInvalid);
      return;
    }
    if (webBindChanged && ws.running && activeExternalDeviceCount > 0) {
      requestConfirmation(
        { kind: "restart_web" },
        (e.nativeEvent as SubmitEvent).submitter
      );
      return;
    }
    void saveAll();
  }

  function saveWebConfig() {
    return updateWebServerConfig({
      autoStart: wsAutoStart,
      allowLan: wsAllowLan,
      bindHost: trimmedBindHost || (wsAllowLan ? "0.0.0.0" : "127.0.0.1"),
      port: parsedPort,
      requireAuth: true,
    });
  }

  async function saveAll() {
    setError(null);
    setBusyAction("save");
    let savedAppSettings = false;
    try {
      if (appSettingsChanged) {
        const nextSettings = await updateSettings(appChanges);
        setSavedSettings(nextSettings);
        setProxyUrl(nextSettings.globalProxy.proxyUrl);
        savedAppSettings = true;
      }

      if (webSettingsChanged) {
        setWs(await saveWebConfig());
      }
      onSaved(t.toasts.settingsSaved);
      onClose();
    } catch (err) {
      if (savedAppSettings) onUpdated();
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleSyncFromT3() {
    if (busyAction) return;
    setError(null);
    setBusyAction("syncT3");
    try {
      const res = await syncDefaultsFromT3();
      setProxyUrl(res.settings.globalProxy.proxyUrl);
      setSavedSettings((prev) => ({ ...prev, globalProxy: res.settings.globalProxy }));
      onSaved(
        interpolate(t.toasts.defaultsSynced, {
          proxy: res.discoveredProxyUrl ?? t.proxyDirect,
        })
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  function requestToggleWebServer(e: React.MouseEvent<HTMLButtonElement>) {
    if (!isDesktop || busyAction) return;
    if (ws.running && activeExternalDeviceCount > 0) {
      requestConfirmation({ kind: "stop_web" }, e.currentTarget);
      return;
    }
    if (!ws.running && !validBindHost) {
      setError(bindHostError);
      return;
    }
    if (!ws.running && !validPort) {
      setError(t.modals.webServerPortInvalid);
      return;
    }
    void executeToggleWebServer();
  }

  async function executeToggleWebServer() {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction("toggleWs");
    let savedWebSettings = false;
    try {
      if (!ws.running && webSettingsChanged) {
        setWs(await saveWebConfig());
        savedWebSettings = true;
      }
      const next = ws.running ? await stopWebServer() : await startWebServer();
      setWs(next);
      onUpdated();
    } catch (err) {
      if (savedWebSettings) onUpdated();
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleCreateDevice() {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction("createDevice");
    try {
      const created = await createWebDevice(newDeviceName.trim() || undefined);
      setWs(created.status);
      setRevealedKey({
        deviceId: created.device.deviceId,
        deviceName: created.device.deviceName,
        deviceKey: created.deviceKey,
      });
      setNewDeviceName("");
      setAddingDevice(false);
      onSaved(interpolate(t.toasts.webDeviceCreated, { name: created.device.deviceName }));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function executeRotateDeviceKey(device: AuthorizedDeviceInfo) {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction(`rotate-${device.deviceId}`);
    try {
      const rotated = await rotateWebDeviceKey(device.deviceId);
      setWs(rotated.status);
      setRevealedKey({
        deviceId: rotated.device.deviceId,
        deviceName: rotated.device.deviceName,
        deviceKey: rotated.deviceKey,
      });
      onSaved(interpolate(t.toasts.webKeyRotated, { name: rotated.device.deviceName }));
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function executeRevokeDevice(deviceId: string) {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction(`revoke-${deviceId}`);
    try {
      const next = await revokeWebDevice(deviceId);
      setWs(next);
      setRevealedKey((prev) => (prev?.deviceId === deviceId ? null : prev));
      onSaved(t.toasts.webDeviceRevoked);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function executeRevokeAllDevices() {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction("revokeAll");
    try {
      const next = await revokeAllWebDevices();
      setWs(next);
      setRevealedKey(null);
      onSaved(t.toasts.webAllRevoked);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleConfirmPending() {
    if (!pendingConfirm) return;
    const action = pendingConfirm;
    try {
      if (action.kind === "revoke_device") {
        await executeRevokeDevice(action.device.deviceId);
      } else if (action.kind === "revoke_all") {
        await executeRevokeAllDevices();
      } else if (action.kind === "rotate_device_key") {
        await executeRotateDeviceKey(action.device);
      } else if (action.kind === "stop_web") {
        await executeToggleWebServer();
      } else {
        await saveAll();
      }
    } finally {
      setPendingConfirm(null);
    }
  }

  const navItems: Array<{
    key: SettingsSection;
    label: string;
    icon: typeof SlidersHorizontal;
  }> = [
    { key: "general", label: t.modals.settingsNavGeneral, icon: SlidersHorizontal },
    ...(isDesktop
      ? [{ key: "window" as const, label: t.modals.settingsNavWindow, icon: AppWindow }]
      : []),
    { key: "integrations", label: t.modals.settingsNavIntegrations, icon: Wrench },
    { key: "web", label: t.modals.settingsNavWeb, icon: Globe },
    { key: "devices", label: t.modals.settingsNavDevices, icon: Laptop },
    { key: "about", label: t.modals.settingsNavAbout, icon: Info },
  ];

  async function handleCloseToTrayChange(nextCloseToTray: boolean) {
    if (!isDesktop || busyAction || nextCloseToTray === savedSettings.closeToTray) return;
    setError(null);
    setBusyAction("closeToTray");
    try {
      const nextSettings = await updateSettings({ closeToTray: nextCloseToTray });
      setSavedSettings(nextSettings);
      setCloseToTray(nextSettings.closeToTray);
      onUpdated();
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleToggleShortcutChange(nextShortcut: string) {
    const trimmed = nextShortcut.trim();
    if (!isDesktop || busyAction || trimmed === savedToggleShortcut) return;
    setError(null);
    setBusyAction("toggleShortcut");
    try {
      const nextSettings = await updateSettings({
        toggleShortcut: trimmed,
        autoResolveShortcutConflict: autoResolveShortcut,
      });
      const resolvedShortcut =
        nextSettings.toggleShortcut === undefined
          ? DEFAULT_TOGGLE_SHORTCUT
          : (nextSettings.toggleShortcut ?? "");
      setSavedSettings(nextSettings);
      setToggleShortcut(resolvedShortcut);
      setAutoResolveShortcut(nextSettings.autoResolveShortcutConflict ?? true);
      onUpdated();
      if (trimmed && resolvedShortcut && resolvedShortcut !== trimmed) {
        onNotice?.(
          interpolate(t.toasts.shortcutAutoResolved, {
            shortcut: formatShortcutReadable(resolvedShortcut),
          })
        );
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleAutoResolveShortcutChange(nextEnabled: boolean) {
    if (!isDesktop || busyAction || nextEnabled === savedAutoResolveShortcut) return;
    setError(null);
    setBusyAction("autoResolveShortcut");
    try {
      const nextSettings = await updateSettings({
        autoResolveShortcutConflict: nextEnabled,
      });
      const resolvedShortcut =
        nextSettings.toggleShortcut === undefined
          ? DEFAULT_TOGGLE_SHORTCUT
          : (nextSettings.toggleShortcut ?? "");
      const previousShortcut = savedToggleShortcut;
      setSavedSettings(nextSettings);
      setToggleShortcut(resolvedShortcut);
      setAutoResolveShortcut(nextSettings.autoResolveShortcutConflict ?? true);
      onUpdated();
      if (nextEnabled && resolvedShortcut && resolvedShortcut !== previousShortcut) {
        onNotice?.(
          interpolate(t.toasts.shortcutAutoResolved, {
            shortcut: formatShortcutReadable(resolvedShortcut),
          })
        );
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleToggleAutoStart(nextEnabled: boolean) {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction("autostart");
    try {
      const updated = await setAutoStartEnabled(nextEnabled);
      setAutoStart(updated);
      onNotice?.(
        updated.enabled ? t.toasts.autoStartEnabled : t.toasts.autoStartDisabled
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleResetWindowSize() {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction("resetWindowSize");
    try {
      const info = await resetWindowSize();
      setWindowSize(info);
      onNotice?.(t.modals.windowSizeResetDone);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  async function handleManualUpdateCheck() {
    if (!isDesktop || busyAction) return;
    setError(null);
    setBusyAction("checkUpdate");
    try {
      const res = await triggerUpdateCheck(false);
      if (isActionableUpdateState(res)) {
        onOpenUpdate?.();
      } else if (res.status === "up_to_date") {
        onNotice?.(interpolate(t.toasts.updateUpToDateToast, { version: res.current }));
      } else if (res.status === "error") {
        setError(res.message);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setBusyAction(null);
    }
  }

  const cleanLocalUrl = ws.localUrl ? stripUrlToken(ws.localUrl) : null;
  const cleanLanUrl = ws.lanUrl ? stripUrlToken(ws.lanUrl) : null;
  const currentOrigin = isDesktop ? null : window.location.origin;
  const showLocalUrl = cleanLocalUrl && (isDesktop || ["127.0.0.1", "localhost", "[::1]"].includes(window.location.hostname));
  const webAddresses = [
    showLocalUrl && { address: cleanLocalUrl, title: t.modals.webServerLocalUrl, field: "local-addr" },
    cleanLanUrl && { address: cleanLanUrl, title: t.modals.webServerLanUrl, field: "lan-addr" },
  ].filter((address) => typeof address === "object" && address !== null);
  const activeNavIndex = Math.max(
    0,
    navItems.findIndex((item) => item.key === activeSection)
  );

  return (
    <>
    <Dialog
      open
      onOpenChange={(open) =>
        !open && !pendingConfirm && !busyAction && !isRecordingShortcut && onClose()
      }
    >
      <DialogContent
        ref={dialogContentRef}
        hideClose
        onEscapeKeyDown={(event) => {
          if (isRecordingShortcut) event.preventDefault();
        }}
        className="h-[min(600px,calc(100dvh-2rem))] max-h-none w-[min(820px,calc(100vw-2rem))] max-w-none overflow-hidden"
      >
        <form onSubmit={handleSaveAll} aria-busy={Boolean(busyAction)} className="flex h-full min-h-0 flex-col">
          <DialogHeader className="flex-row flex-wrap items-center justify-between gap-x-3 gap-y-2 bg-card px-3 py-2.5 sm:px-5">
            <DialogTitle className="min-w-0">{t.modals.settingsTitle}</DialogTitle>
            <div className="inline-grid shrink-0 grid-flow-col auto-cols-fr gap-2">
              {hasChanges ? (
                <>
                  <Button
                    type="button"
                    variant="outline"
                    size="sm"
                    className="min-w-[68px] px-3 text-xs"
                    disabled={Boolean(busyAction)}
                    onClick={onClose}
                  >
                    {t.cancel}
                  </Button>
                  <Button
                    type="submit"
                    variant="default"
                    size="sm"
                    className="min-w-[68px] px-3 text-xs"
                    disabled={Boolean(busyAction)}
                  >
                    {busyAction === "save" && <Loader2 className="h-3 w-3 motion-safe:animate-spin" />}
                    {t.save}
                  </Button>
                </>
              ) : (
                <Button
                  type="button"
                  variant="outline"
                  size="sm"
                  className="min-w-[68px] px-3 text-xs"
                  disabled={Boolean(busyAction)}
                  onClick={onClose}
                >
                  {t.close}
                </Button>
              )}
            </div>
          </DialogHeader>

          <div className="flex min-h-0 flex-1 flex-col md:flex-row">
            {/* Mobile Horizontal Nav */}
            <nav aria-label={t.modals.settingsTitle} className="flex shrink-0 gap-1 overflow-x-auto border-b bg-surface-subtle/80 px-3 py-2 md:hidden">
              {navItems.map((item) => {
                const Icon = item.icon;
                const active = activeSection === item.key;
                return (
                  <button
                    key={item.key}
                    ref={(el) => {
                      mobileNavRefs.current[item.key] = el;
                    }}
                    type="button"
                    aria-current={active ? "location" : undefined}
                    onClick={() => scrollToSection(item.key)}
                    className={cn(
                      "inline-flex h-8 shrink-0 items-center gap-1.5 rounded-md px-2.5 text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
                      active
                        ? "bg-soft font-semibold text-foreground"
                        : "font-medium text-muted-foreground hover:bg-soft/60 hover:text-foreground"
                    )}
                  >
                    <Icon className="h-3.5 w-3.5" />
                    <span>{item.label}</span>
                  </button>
                );
              })}
            </nav>

            {/* Unified Recessed Sidebar Nav with Smooth Sliding Active Indicator */}
            <aside className="hidden w-[188px] shrink-0 border-r border-border bg-surface-subtle/80 p-3 md:block">
              <nav className="relative flex flex-col gap-0.5" aria-label={t.modals.settingsTitle}>
                <span
                  aria-hidden="true"
                  className="pointer-events-none absolute inset-x-0 top-0 h-8 rounded-md bg-soft motion-safe:transition-transform motion-safe:duration-200 motion-safe:ease-out"
                  style={{ transform: `translateY(${activeNavIndex * 34}px)` }}
                />
                {navItems.map((item) => {
                  const Icon = item.icon;
                  const active = activeSection === item.key;
                  return (
                    <button
                      key={item.key}
                      type="button"
                      aria-current={active ? "location" : undefined}
                      onClick={() => scrollToSection(item.key)}
                      className={cn(
                        "relative z-10 flex h-8 items-center gap-2 rounded-md px-2.5 text-left text-xs transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-ring",
                        active
                          ? "font-semibold text-foreground"
                          : "font-medium text-muted-foreground hover:text-foreground"
                      )}
                    >
                      <Icon
                        className={cn(
                          "h-3.5 w-3.5 shrink-0 transition-colors",
                          active ? "text-foreground" : "text-muted-foreground"
                        )}
                      />
                      <span className="truncate">{item.label}</span>
                    </button>
                  );
                })}
              </nav>
            </aside>

            {/* Continuous Scroll-Spy Settings Canvas */}
            <div className="flex min-h-0 min-w-0 flex-1 flex-col bg-background">
              {error && (
                <div className="max-h-[40%] shrink-0 overflow-y-auto border-b border-border bg-background px-3 py-2.5 sm:px-6">
                  <Notice role="alert" variant="error" className="wrap-anywhere">{error}</Notice>
                </div>
              )}

              <div
                ref={scrollContainerRef}
                onScroll={handleContentScroll}
                className="relative flex-1 space-y-7 overflow-y-auto overscroll-contain px-3 py-4 pb-16 text-xs sm:px-6 sm:py-5 sm:pb-24"
              >
                <section
                  ref={(el) => {
                    sectionRefs.current.general = el;
                  }}
                  className="space-y-3"
                >
                  <SettingHeader title={t.modals.settingsNavGeneral} />

                  <SettingGroup>
                    <SettingRow
                      title={t.modals.appearanceLabel}
                      description={t.modals.appearanceHint}
                    >
                      <Select
                        aria-label={t.modals.appearanceLabel}
                        value={themeMode}
                        disabled={Boolean(busyAction)}
                        onChange={(e) => handleThemeChange(e.target.value as ThemeMode)}
                        className="h-8 w-[var(--kit-control-w)] max-w-full"
                      >
                        <option value="system">{t.themeSystem}</option>
                        <option value="light">{t.themeLight}</option>
                        <option value="dark">{t.themeDark}</option>
                      </Select>
                    </SettingRow>

                    <SettingRow
                      title={t.modals.languageLabel}
                      description={isDesktop ? t.modals.languageHint : t.modals.languageHintWeb}
                    >
                      <Select
                        aria-label={t.modals.languageLabel}
                        value={preference}
                        disabled={Boolean(busyAction)}
                        onChange={(e) => setPreference(e.target.value as LocalePreference)}
                        className="h-8 w-[var(--kit-control-w)] max-w-full"
                      >
                        <option value="system">{t.langSystem}</option>
                        <option value="zh-CN">简体中文</option>
                        <option value="en-US">English</option>
                      </Select>
                    </SettingRow>
                  </SettingGroup>

                  <SettingGroup>
                    <SettingRow
                      title={t.modals.autoRefreshOnEnter}
                      description={
                        autoRefreshOnEnter
                          ? t.modals.autoRefreshOnEnterHint
                          : t.modals.autoRefreshOffHint
                      }
                    >
                      <div className="flex items-center gap-3">
                        {autoRefreshOnEnter && (
                          <div className="flex items-center gap-1.5 whitespace-nowrap">
                            <Input
                              type="number"
                              min={1}
                              max={1440}
                              step={1}
                              required
                              aria-label={t.modals.autoRefreshInterval}
                              value={autoRefreshInterval}
                              disabled={Boolean(busyAction)}
                              onChange={(e) => setAutoRefreshInterval(e.target.value)}
                              className="w-[4.5rem] font-mono tabular-nums"
                            />
                            <span aria-hidden="true" className="text-muted-foreground">
                              {t.modals.autoRefreshIntervalUnit}
                            </span>
                          </div>
                        )}
                        <Switch
                          checked={autoRefreshOnEnter}
                          disabled={Boolean(busyAction)}
                          aria-label={t.modals.autoRefreshOnEnter}
                          onCheckedChange={setAutoRefreshOnEnter}
                        />
                      </div>
                    </SettingRow>

                    <SettingRow
                      title={t.modals.quotaConcurrency}
                      description={t.modals.quotaConcurrencyHint}
                    >
                      <Input
                        type="number"
                        min={1}
                        max={8}
                        step={1}
                        required
                        aria-label={t.modals.quotaConcurrency}
                        value={quotaConcurrency}
                        disabled={Boolean(busyAction)}
                        onChange={(e) => setQuotaConcurrency(e.target.value)}
                        className="w-24 font-mono tabular-nums"
                      />
                    </SettingRow>

                    <SettingRow
                      title={t.modals.probeConcurrency}
                      description={t.modals.probeConcurrencyHint}
                    >
                      <Input
                        type="number"
                        min={1}
                        max={6}
                        step={1}
                        required
                        aria-label={t.modals.probeConcurrency}
                        value={probeConcurrency}
                        disabled={Boolean(busyAction)}
                        onChange={(e) => setProbeConcurrency(e.target.value)}
                        className="w-24 font-mono tabular-nums"
                      />
                    </SettingRow>

                    <SettingRow
                      title={t.modals.staggerDelay}
                      description={t.modals.staggerDelayHint}
                    >
                      <Input
                        type="number"
                        min={0}
                        max={30000}
                        step={1}
                        required
                        aria-label={t.modals.staggerDelay}
                        value={staggerDelayMs}
                        disabled={Boolean(busyAction)}
                        onChange={(e) => setStaggerDelayMs(e.target.value)}
                        className="w-24 font-mono tabular-nums"
                      />
                    </SettingRow>
                  </SettingGroup>
                </section>

                {isDesktop && (
                  <section
                    ref={(el) => {
                      sectionRefs.current.window = el;
                    }}
                    className="space-y-3"
                  >
                    <SettingHeader title={t.modals.settingsNavWindow} />

                    <SettingGroup>
                      <SettingRow
                        title={t.modals.headerStyleLabel}
                        description={t.modals.headerStyleHint}
                      >
                        <Select
                          aria-label={t.modals.headerStyleLabel}
                          value={headerStyle}
                          disabled={Boolean(busyAction)}
                          onChange={(e) => handleHeaderStyleChange(e.target.value as HeaderStyle)}
                          className="h-8 w-[var(--kit-control-w)] max-w-full"
                        >
                          <option value="standard">{t.modals.headerStyleStandard}</option>
                          <option value="compact">{t.modals.headerStyleCompact}</option>
                        </Select>
                      </SettingRow>

                      <SettingRow
                        title={t.modals.windowSizeLabel}
                        description={
                          windowSize
                            ? windowSize.maximized
                              ? interpolate(t.modals.windowSizeMaximized, {
                                  width: windowSize.defaultWidth,
                                  height: windowSize.defaultHeight,
                                })
                              : interpolate(t.modals.windowSizeCurrent, {
                                  width: windowSize.width,
                                  height: windowSize.height,
                                })
                            : interpolate(t.modals.windowSizeCurrent, {
                                width: 1120,
                                height: 740,
                              })
                        }
                      >
                        <Button
                          type="button"
                          variant="outline"
                          size="default"
                          className="h-8 w-[var(--kit-control-w)] max-w-full gap-1.5 text-xs"
                          disabled={
                            Boolean(busyAction) || !windowSize || windowSize.isDefault
                          }
                          onClick={() => void handleResetWindowSize()}
                        >
                          {busyAction === "resetWindowSize" ? (
                            <Loader2 className="h-3.5 w-3.5 motion-safe:animate-spin" />
                          ) : (
                            <RotateCcw className="h-3.5 w-3.5" />
                          )}
                          <span>
                            {busyAction === "resetWindowSize"
                              ? t.modals.windowSizeResetting
                              : interpolate(t.modals.windowSizeReset, {
                                  width: windowSize?.defaultWidth ?? 1120,
                                  height: windowSize?.defaultHeight ?? 740,
                                })}
                          </span>
                        </Button>
                      </SettingRow>
                    </SettingGroup>

                    <SettingGroup>
                      <SettingRow
                        title={t.modals.closeBehaviorLabel}
                        description={
                          closeToTray
                            ? t.modals.closeBehaviorTrayHint
                            : t.modals.closeBehaviorQuitHint
                        }
                      >
                        <Select
                          aria-label={t.modals.closeBehaviorLabel}
                          value={closeToTray ? "tray" : "quit"}
                          disabled={Boolean(busyAction)}
                          onChange={(e) => void handleCloseToTrayChange(e.target.value === "tray")}
                          className="h-8 w-[var(--kit-control-w)] max-w-full"
                        >
                          <option value="tray">{t.modals.closeBehaviorTray}</option>
                          <option value="quit">{t.modals.closeBehaviorQuit}</option>
                        </Select>
                      </SettingRow>

                      <SettingRow
                        title={t.modals.autoStartLabel}
                        description={
                          autoStart && !autoStart.supported
                            ? autoStart.reason ?? t.modals.autoStartUnsupported
                            : closeToTray
                              ? t.modals.autoStartHint
                              : t.modals.autoStartWindowHint
                        }
                      >
                        <Switch
                          checked={Boolean(autoStart?.enabled)}
                          disabled={
                            Boolean(busyAction) || !autoStart || !autoStart.supported
                          }
                          aria-label={t.modals.autoStartLabel}
                          onCheckedChange={(checked) => void handleToggleAutoStart(checked)}
                        />
                      </SettingRow>

                      <SettingRow
                        title={t.modals.toggleShortcutLabel}
                        description={t.modals.toggleShortcutHint}
                        stack
                      >
                        <ShortcutField
                          value={toggleShortcut}
                          autoResolve={autoResolveShortcut}
                          disabled={Boolean(busyAction)}
                          isDesktop={isDesktop}
                          onChange={(next) => void handleToggleShortcutChange(next)}
                          onRecordingChange={setIsRecordingShortcut}
                        />
                      </SettingRow>

                      <SettingRow
                        title={t.modals.shortcutAutoResolveLabel}
                        description={t.modals.shortcutAutoResolveHint}
                      >
                        <Switch
                          checked={autoResolveShortcut}
                          disabled={Boolean(busyAction)}
                          aria-label={t.modals.shortcutAutoResolveLabel}
                          onCheckedChange={(checked) => void handleAutoResolveShortcutChange(checked)}
                        />
                      </SettingRow>
                    </SettingGroup>
                  </section>
                )}

                <IntegrationsSection
                  sectionRef={(el) => {
                    sectionRefs.current.integrations = el;
                  }}
                  environment={environment}
                  busyAction={busyAction}
                  proxyUrl={proxyUrl}
                  onProxyUrlChange={setProxyUrl}
                  t3ApplyLimit={t3ApplyLimit}
                  onT3ApplyLimitChange={setT3ApplyLimit}
                  t3ApplyLimitHintId={t3ApplyLimitHintId}
                  validT3ApplyLimit={validT3ApplyLimit}
                  t3ApplyStrategy={t3ApplyStrategy}
                  onT3ApplyStrategyChange={setT3ApplyStrategy}
                  t3ApplyMinQuota={t3ApplyMinQuota}
                  onT3ApplyMinQuotaChange={setT3ApplyMinQuota}
                  t3ApplyMinQuotaHintId={t3ApplyMinQuotaHintId}
                  validT3ApplyMinQuota={validT3ApplyMinQuota}
                  onSyncFromT3={handleSyncFromT3}
                />

                <WebAccessSection
                  sectionRef={(el) => {
                    sectionRefs.current.web = el;
                  }}
                  isDesktop={isDesktop}
                  ws={ws}
                  busyAction={busyAction}
                  wsAutoStart={wsAutoStart}
                  onWsAutoStartChange={setWsAutoStart}
                  wsAllowLan={wsAllowLan}
                  onAllowLanToggle={handleAllowLanToggle}
                  wsBindHost={wsBindHost}
                  onWsBindHostChange={setWsBindHost}
                  bindHostError={bindHostError}
                  validBindHost={validBindHost}
                  wsPort={wsPort}
                  onWsPortChange={setWsPort}
                  webAddresses={webAddresses}
                  currentOrigin={currentOrigin}
                  copiedField={copiedField}
                  onToggleWebServer={requestToggleWebServer}
                  onPairWebAddress={(address) => void pairWebAddress(address)}
                  onMarkCopied={markCopied}
                  onSignOutWeb={() => void signOutWeb()}
                />

                <AuthorizedDevicesSection
                  sectionRef={(el) => {
                    sectionRefs.current.devices = el;
                  }}
                  isDesktop={isDesktop}
                  ws={ws}
                  busyAction={busyAction}
                  addingDevice={addingDevice}
                  onToggleAddingDevice={() => {
                    setAddingDevice((prev) => !prev);
                    requestAnimationFrame(() => newDeviceInputRef.current?.focus());
                  }}
                  onCancelAddingDevice={() => {
                    setAddingDevice(false);
                    setNewDeviceName("");
                  }}
                  newDeviceName={newDeviceName}
                  onNewDeviceNameChange={setNewDeviceName}
                  newDeviceInputRef={newDeviceInputRef}
                  onCreateDevice={() => void handleCreateDevice()}
                  revealedKey={revealedKey}
                  onDismissRevealedKey={() => setRevealedKey(null)}
                  webAddresses={webAddresses}
                  copiedField={copiedField}
                  onMarkCopied={markCopied}
                  onPairWebAddress={(address, deviceId) => void pairWebAddress(address, deviceId)}
                  onRequestRevokeAll={(trigger) =>
                    requestConfirmation({ kind: "revoke_all" }, trigger)
                  }
                  onRequestRotateDeviceKey={(device, trigger) =>
                    requestConfirmation({ kind: "rotate_device_key", device }, trigger)
                  }
                  onRequestRevokeDevice={(device, trigger) =>
                    requestConfirmation({ kind: "revoke_device", device }, trigger)
                  }
                  onSignOutWeb={() => void signOutWeb()}
                />

                <section
                  ref={(el) => {
                    sectionRefs.current.about = el;
                  }}
                  className="space-y-3"
                >
                  <SettingHeader title={t.modals.settingsNavAbout} />

                  <SettingGroup>
                    <SettingRow
                      title={`${t.appName}${appVersion ? ` v${appVersion}` : "current" in updateState && updateState.current ? ` v${updateState.current}` : ""}`}
                      description={(() => {
                        if (!isDesktop) return t.modals.aboutWebNotice;
                        if (updateState.status === "checking") return t.modals.updateChecking;
                        if (updateState.status === "up_to_date") {
                          const ts = new Date(updateState.checked_at * 1000).toLocaleTimeString([], {
                            hour: "2-digit",
                            minute: "2-digit",
                          });
                          return `${t.modals.updateUpToDate} · ${interpolate(t.modals.updateLastChecked, { time: ts })}`;
                        }
                        if (updateState.status === "available") {
                          return interpolate(t.modals.updateAvailableTitle, {
                            version: updateState.version,
                          });
                        }
                        if (updateState.status === "restart_required") return t.modals.updateRestartRequired;
                        if (updateState.status === "downloading") {
                          if (!updateState.total) return interpolate(t.modals.updateDownloadingTitle, { version: updateState.version });
                          return interpolate(t.modals.updateBadgeDownloading, {
                            pct: getUpdatePercent(updateState) ?? 0,
                          });
                        }
                        if (updateState.status === "paused") {
                          if (!updateState.total) return interpolate(t.modals.updatePausedTitle, { version: updateState.version });
                          return interpolate(t.modals.updateBadgePaused, {
                            pct: getUpdatePercent(updateState) ?? 0,
                          });
                        }
                        if (updateState.status === "ready") {
                          return interpolate(t.modals.updateReadyTitle, {
                            version: updateState.version,
                          });
                        }
                        if (updateState.status === "installing") {
                          return interpolate(t.modals.updateInstallingTitle, {
                            version: updateState.version,
                          });
                        }
                        if (updateState.status === "error") {
                          return <span className="text-destructive">{updateState.message}</span>;
                        }
                        return undefined;
                      })()}
                    >
                      {isDesktop && (
                        isActionableUpdateState(updateState) && onOpenUpdate ? (
                          <Button
                            type="button"
                            variant="outline"
                            size="default"
                            className="h-8 w-[var(--kit-control-w)] max-w-full gap-1.5 text-xs"
                            disabled={updateState.status === "installing"}
                            onClick={onOpenUpdate}
                          >
                            <span>
                              {updateState.status === "installing"
                                ? t.modals.updateInstallingHead
                                : t.modals.updateDetails}
                            </span>
                          </Button>
                        ) : (
                          <Button
                            type="button"
                            variant="outline"
                            size="default"
                            className="h-8 w-[var(--kit-control-w)] max-w-full gap-1.5 text-xs"
                            disabled={
                              Boolean(busyAction) || updateState.status === "checking"
                            }
                            onClick={() => void handleManualUpdateCheck()}
                          >
                            <RefreshCw
                              className={cn(
                                "h-3.5 w-3.5",
                                (busyAction === "checkUpdate" ||
                                  updateState.status === "checking") &&
                                  "motion-safe:animate-spin"
                              )}
                            />
                            <span>
                              {busyAction === "checkUpdate" ||
                              updateState.status === "checking"
                                ? t.modals.updateChecking
                                : updateState.status === "error"
                                  ? t.modals.updateRetry
                                  : t.modals.updateCheck}
                            </span>
                          </Button>
                        )
                      )}
                    </SettingRow>

                    <SettingRow
                      title={t.modals.aboutReleaseNotesLink}
                      description={RELEASES_PAGE_URL}
                    >
                      <Button
                        type="button"
                        variant="outline"
                        size="default"
                        className="h-8 w-[var(--kit-control-w)] max-w-full gap-1.5 text-xs"
                        onClick={() => void openUpdateReleaseUrl(RELEASES_PAGE_URL)}
                      >
                        <ExternalLink className="h-3.5 w-3.5" />
                        <span>{t.modals.aboutOpenGithub}</span>
                      </Button>
                    </SettingRow>
                  </SettingGroup>
                </section>
              </div>
            </div>
          </div>
        </form>
      </DialogContent>
    </Dialog>

    {pendingConfirm && (
      <ConfirmModal
        title={
          pendingConfirm.kind === "revoke_device"
            ? t.modals.confirmRevokeDeviceTitle
            : pendingConfirm.kind === "revoke_all"
              ? t.modals.confirmRevokeAllTitle
              : pendingConfirm.kind === "rotate_device_key"
                ? t.modals.confirmRotateKeyTitle
                : pendingConfirm.kind === "stop_web"
                  ? t.modals.confirmStopWebTitle
                  : t.modals.confirmRestartWebTitle
        }
        description={
          pendingConfirm.kind === "revoke_device"
            ? interpolate(t.modals.confirmRevokeDeviceDesc, {
                name: pendingConfirm.device.deviceName,
              })
            : pendingConfirm.kind === "revoke_all"
              ? interpolate(t.modals.confirmRevokeAllDesc, {
                  count: ws.devices.length,
                })
              : pendingConfirm.kind === "rotate_device_key"
                ? interpolate(t.modals.confirmRotateKeyDesc, {
                    name: pendingConfirm.device.deviceName,
                  })
                : interpolate(pendingConfirm.kind === "stop_web" ? t.modals.confirmStopWebDesc : t.modals.confirmRestartWebDesc, {
                    count: activeExternalDeviceCount,
                  })
        }
        confirmLabel={
          pendingConfirm.kind === "revoke_device"
            ? t.modals.webServerRevokeDevice
            : pendingConfirm.kind === "revoke_all"
              ? t.modals.webServerRevokeAll
              : pendingConfirm.kind === "rotate_device_key"
                ? t.modals.webServerRotateShort
                : pendingConfirm.kind === "stop_web"
                  ? t.modals.webServerStop
                  : t.save
        }
        danger={pendingConfirm.kind !== "restart_web"}
        onCloseAutoFocus={(event) => {
          const trigger = confirmTriggerRef.current;
          confirmTriggerRef.current = null;
          const target = trigger?.isConnected ? trigger : dialogContentRef.current;
          if (target?.isConnected) {
            event.preventDefault();
            target.focus({ preventScroll: true });
          }
        }}
        onCancel={() => setPendingConfirm(null)}
        onConfirm={handleConfirmPending}
      />
    )}
    </>
  );
}
