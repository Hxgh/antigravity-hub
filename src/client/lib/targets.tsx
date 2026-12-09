import { Terminal } from "lucide-react";
import type { EnvironmentStatus, PublicAccount } from "@shared/types";
import { T3CodeMark } from "../components/Icons";
import { cn } from "./utils";

/**
 * Canonical registry of external tool integrations supported by Antigravity Hub.
 * Adding a new external tool in the future only requires adding an entry here;
 * top Legend filters, account card badges, and bottom StatusBar summaries all
 * stay visually and behaviorally consistent automatically.
 */
export type TargetId = "t3" | "cli";

export interface TargetDefinition {
  id: TargetId;
  name: string;
}

export const TARGET_DEFINITIONS: Record<TargetId, TargetDefinition> = {
  t3: {
    id: "t3",
    name: "T3 Code",
  },
  cli: {
    id: "cli",
    name: "agy CLI",
  },
};

/** Maximum individual target summaries shown inline in the bottom StatusBar before folding overflow into "+N". */
export const MAX_INLINE_STATUS_TARGETS = 2;

export interface TargetRuntimeSummary {
  id: TargetId;
  name: string;
  /** Whether this tool is detected or configured on this machine. */
  detected: boolean;
  /** Number of managed pool accounts currently active/enabled in this tool. */
  activeCount: number;
  /** Number of pool accounts configured/linked into this tool (including paused ones). */
  linkedCount: number;
  /** Total linked/configured instances in this tool (for ratio display like 2/3). */
  totalCount: number;
  /** Concise value rendered beside the tool mark in the StatusBar. */
  statusValue: string;
  /** Full human-readable tooltip text for the StatusBar. */
  statusTitle: string;
}

export function TargetMark({
  targetId,
  className,
  compact = false,
  surface = "none",
}: {
  targetId: TargetId;
  className?: string;
  compact?: boolean;
  surface?: "none" | "outline" | "solid";
}) {
  const Icon = targetId === "t3" ? T3CodeMark : Terminal;
  const size = compact || surface !== "none" ? "size-3" : "size-3.5";
  if (surface === "none") {
    return <Icon aria-hidden="true" className={cn(size, "shrink-0", className)} />;
  }
  return (
    <span
      aria-hidden="true"
      className={cn(
        "inline-flex h-[18px] w-[18px] shrink-0 items-center justify-center rounded-[5px] border transition-colors",
        surface === "solid"
          ? "border-line-strong/80 bg-secondary text-foreground"
          : "border-border/70 bg-transparent text-muted-foreground/55",
        className,
      )}
    >
      <Icon className={size} />
    </span>
  );
}

/** The visible tool identity, with an accessible name for icon-only labels. */
export function TargetLabel({
  targetId,
  className,
}: {
  targetId: TargetId;
  className?: string;
}) {
  const def = TARGET_DEFINITIONS[targetId];
  return (
    <span
      className={cn("inline-flex items-center gap-1.5 leading-none", className)}
      title={targetId === "t3" ? def.name : undefined}
    >
      <TargetMark targetId={targetId} />
      <span className={targetId === "t3" ? "sr-only" : undefined}>{def.name}</span>
    </span>
  );
}

/**
 * Uniform monochrome target presence badge used on Account Cards and Table Rows.
 * - active: high-contrast solid monochrome mark
 * - paused: subtle muted outline mark
 */
export function TargetBadge({
  targetId,
  state = "active",
  label,
  disabled = false,
  onClick,
}: {
  targetId: TargetId;
  state?: "active" | "paused";
  label: string;
  disabled?: boolean;
  onClick?: () => void;
}) {
  const mark = <TargetMark targetId={targetId} surface={state === "active" ? "solid" : "outline"} />;

  if (onClick) {
    return (
      <button
        type="button"
        disabled={disabled}
        onClick={onClick}
        aria-label={label}
        className={cn(
          "inline-flex shrink-0 rounded-[5px] transition-colors disabled:opacity-50",
          state === "active"
            ? "[&:hover>span]:border-foreground/40 [&:hover>span]:bg-accent"
            : "[&:hover>span]:bg-soft [&:hover>span]:text-foreground",
        )}
      >
        {mark}
      </button>
    );
  }

  return (
    <span role="img" aria-label={label} className="inline-flex shrink-0">
      {mark}
    </span>
  );
}

/** Check whether an account matches an active target filter. */
export function accountMatchesTarget(
  account: PublicAccount,
  targetId: TargetId,
  agyCliActiveEmail?: string | null
): boolean {
  if (targetId === "t3") {
    return account.t3LiveStatus.injected;
  }
  if (targetId === "cli") {
    return (
      Boolean(agyCliActiveEmail) &&
      account.email.toLowerCase() === agyCliActiveEmail!.toLowerCase()
    );
  }
  return false;
}

/**
 * Compute live summaries for all registered targets.
 * Drives both the Top Target Legend (targets linked to >= 1 pool account)
 * and the Bottom StatusBar (only detected/configured targets, capped at MAX_INLINE_STATUS_TARGETS).
 */
export function resolveTargetSummaries(
  accounts: PublicAccount[],
  env: Pick<
    EnvironmentStatus,
    "agyCliActiveEmail" | "t3SettingsExists" | "t3TotalAntigravityCount" | "t3EnabledAntigravityCount"
  >
): TargetRuntimeSummary[] {
  const summaries: TargetRuntimeSummary[] = [];

  let t3Linked = 0;
  let t3Active = 0;
  let cliActive = 0;
  const cliEmailLower = env.agyCliActiveEmail?.toLowerCase() ?? null;

  for (const acc of accounts) {
    if (acc.t3LiveStatus.injected) {
      t3Linked++;
      if (acc.t3LiveStatus.enabled) t3Active++;
    }
    if (cliEmailLower && acc.email.toLowerCase() === cliEmailLower) cliActive++;
  }

  const t3Total = Math.max(env.t3TotalAntigravityCount, t3Linked);
  const t3Detected = env.t3SettingsExists || t3Total > 0;
  if (t3Detected && t3Total > 0) {
    summaries.push({
      id: "t3",
      name: TARGET_DEFINITIONS.t3.name,
      detected: true,
      activeCount: t3Active,
      linkedCount: t3Linked,
      totalCount: t3Total,
      statusValue: `${env.t3EnabledAntigravityCount}/${t3Total}`,
      statusTitle: `${TARGET_DEFINITIONS.t3.name}: ${env.t3EnabledAntigravityCount}/${t3Total}`,
    });
  }

  if (env.agyCliActiveEmail) {
    summaries.push({
      id: "cli",
      name: TARGET_DEFINITIONS.cli.name,
      detected: true,
      activeCount: cliActive,
      linkedCount: cliActive,
      totalCount: 1,
      statusValue: env.agyCliActiveEmail,
      statusTitle: `${TARGET_DEFINITIONS.cli.name}: ${env.agyCliActiveEmail}`,
    });
  }

  return summaries;
}

/**
 * Partition configured targets for the bottom StatusBar so adding many tools in the future
 * never overflows the bar: keep up to `maxInline` prioritized targets inline and fold the rest.
 */
export function partitionStatusBarTargets(
  summaries: TargetRuntimeSummary[],
  maxInline: number = MAX_INLINE_STATUS_TARGETS
): {
  inline: TargetRuntimeSummary[];
  overflow: TargetRuntimeSummary[];
} {
  if (summaries.length <= maxInline) return { inline: summaries, overflow: [] };
  const prioritized = [...summaries].sort((a, b) => {
    if (b.activeCount !== a.activeCount) return b.activeCount - a.activeCount;
    return b.totalCount - a.totalCount;
  });
  return {
    inline: prioritized.slice(0, maxInline),
    overflow: prioritized.slice(maxInline),
  };
}
