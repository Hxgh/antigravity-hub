import type { ReactNode } from "react";
import { cn } from "../lib/utils";

export function SettingHeader({
  title,
  action,
}: {
  title: string;
  action?: ReactNode;
}) {
  return (
    <div className="flex min-h-7 flex-wrap items-center justify-between gap-x-3 gap-y-2">
      <h3 className="min-w-0 text-[13px] font-semibold tracking-tight text-foreground">{title}</h3>
      {action}
    </div>
  );
}

export function SettingGroup({
  title,
  children,
  className,
}: {
  title?: string;
  children: ReactNode;
  className?: string;
}) {
  return (
    <div className="space-y-1.5">
      {title && (
        <div className="px-0.5 text-[11px] font-medium text-muted-foreground">{title}</div>
      )}
      <div
        className={cn(
          "divide-y divide-border overflow-hidden rounded-[11px] border border-border bg-card",
          className
        )}
      >
        {children}
      </div>
    </div>
  );
}

export function SettingRow({
  icon,
  title,
  description,
  badge,
  titleControl,
  children,
  stack = false,
  monoDescription = false,
  className,
}: {
  icon?: ReactNode;
  title: ReactNode;
  description?: ReactNode;
  badge?: ReactNode;
  titleControl?: ReactNode;
  children?: ReactNode;
  stack?: boolean;
  monoDescription?: boolean;
  className?: string;
}) {
  return (
    <div
      className={cn(
        "min-h-14 px-3.5 py-2.5 text-xs",
        stack
          ? "flex flex-col gap-2"
          : "flex flex-wrap items-center justify-between gap-x-4 gap-y-2",
        className
      )}
    >
      <div className={cn("min-w-0 space-y-0.5", !stack && "flex-[1_1_9rem]")}>
        <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
          {icon && <span className="inline-flex shrink-0 items-center text-muted-foreground">{icon}</span>}
          <span className="inline-flex min-w-0 flex-wrap items-center gap-2">
            <span className="min-w-0 wrap-anywhere font-medium text-foreground">{title}</span>
            {titleControl}
          </span>
          {badge}
        </div>
        {description && (
          <p
            className={cn(
              "wrap-anywhere text-[11px] leading-snug text-muted-foreground",
              monoDescription && "select-all break-all font-mono text-foreground/85"
            )}
          >
            {description}
          </p>
        )}
      </div>
      {children !== undefined && children !== null && (
        <div className={cn("max-w-full", stack ? "w-full" : "ml-auto flex items-center justify-end gap-1.5")}>
          {children}
        </div>
      )}
    </div>
  );
}
