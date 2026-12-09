import type { ReactNode } from "react";
import { Check, ChevronUp, Loader2 } from "lucide-react";
import { cn } from "../lib/utils";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "./ui/dropdown-menu";

export type StatusDotTone = "ok" | "error" | "muted";

export interface StatusBarItem {
  id: string;
  icon?: ReactNode;
  label?: string;
  menuLabel?: string;
  value: string;
  mobileValue?: string;
  mobilePrimary?: boolean;
  mono?: boolean;
  dot?: StatusDotTone;
  active?: boolean;
  title?: string;
  onClick?: () => void;
  action?: {
    label: string;
    loading?: boolean;
    onClick: () => void;
  };
}

function dotToneClass(dot?: StatusDotTone): string | null {
  if (dot === "ok") return "bg-status-success";
  if (dot === "error") return "bg-status-danger";
  if (dot === "muted") return "bg-muted-foreground/50";
  return null;
}

function StatusRowBody({
  item,
  text,
  compact = false,
}: {
  item: StatusBarItem;
  text: string;
  compact?: boolean;
}) {
  const dotClass = dotToneClass(item.dot);
  return (
    <span className="inline-flex min-w-0 items-center gap-1.5" title={item.title ?? item.value}>
      {dotClass && <span aria-hidden="true" className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dotClass)} />}
      {item.icon && (
        <span aria-hidden="true" className="inline-flex shrink-0 items-center text-foreground/80">
          {item.icon}
        </span>
      )}
      {!compact && item.label && <span className="shrink-0 text-muted-foreground">{item.label}</span>}
      <span
        className={cn(
          "min-w-0 truncate text-foreground/90",
          !compact && "max-w-[200px]",
          item.mono && "font-mono tabular-nums"
        )}
      >
        {text}
      </span>
    </span>
  );
}

export function StatusBar({
  items,
  mobileMenuTitle = "Status",
  mobileTriggerLabel,
}: {
  items: StatusBarItem[];
  mobileMenuTitle?: string;
  mobileTriggerLabel?: string;
}) {
  if (items.length === 0) return null;

  const mobilePrimaryItems = items.filter((item) => item.mobilePrimary);
  const inlineMobileItems = mobilePrimaryItems.length > 0 ? mobilePrimaryItems : items.slice(0, 3);
  const webItem = items.find((item) => item.id === "web");
  const webDotClass = dotToneClass(webItem?.dot);
  const triggerText = mobileTriggerLabel ?? mobileMenuTitle;

  return (
    <footer className="shrink-0 border-t border-border bg-surface-subtle/60 pb-[env(safe-area-inset-bottom)]">
      {/* Desktop: single wrapping hairline row */}
      <div
        className={cn(
          "flex min-h-8 w-full flex-wrap items-center gap-x-2.5 gap-y-1 py-1.5 text-[11px] text-muted-foreground max-[720px]:hidden",
          "pl-[max(var(--gutter),env(safe-area-inset-left))] pr-[max(var(--gutter),env(safe-area-inset-right))]"
        )}
      >
        {items.map((item, idx) => (
          <div key={item.id} className="inline-flex min-w-0 max-w-full items-center gap-2.5">
            {idx > 0 && <span className="h-3 w-px shrink-0 bg-border" aria-hidden="true" />}
            <div className="inline-flex min-w-0 items-center gap-1.5">
              {item.onClick ? (
                <button
                  type="button"
                  aria-pressed={item.active}
                  onClick={item.onClick}
                  className={cn(
                    "inline-flex min-w-0 items-center rounded px-1.5 py-0.5 text-left transition-colors hover:bg-soft hover:text-foreground",
                    item.active && "bg-soft font-medium text-foreground ring-1 ring-border"
                  )}
                >
                  <StatusRowBody item={item} text={item.value} />
                </button>
              ) : (
                <StatusRowBody item={item} text={item.value} />
              )}
              {item.action && (
                <button
                  type="button"
                  disabled={item.action.loading}
                  onClick={item.action.onClick}
                  className="inline-flex items-center gap-1 rounded px-1 py-0.5 text-[11px] text-foreground/80 underline-offset-2 hover:bg-soft hover:text-foreground hover:underline disabled:opacity-50"
                >
                  {item.action.loading && <Loader2 aria-hidden="true" className="h-3 w-3 motion-safe:animate-spin" />}
                  {item.action.label}
                </button>
              )}
            </div>
          </div>
        ))}
      </div>

      {/* Mobile: clean non-scrolling primary strip + upward detail sheet */}
      <div
        className={cn(
          "hidden min-h-9 w-full items-center justify-between gap-2 py-1 text-[11px] text-muted-foreground max-[720px]:flex",
          "pl-[max(var(--gutter),env(safe-area-inset-left))] pr-[max(var(--gutter),env(safe-area-inset-right))]"
        )}
      >
        <div className="flex min-w-0 flex-1 items-center gap-2 overflow-hidden">
          {inlineMobileItems.map((item, idx) => {
            const text = item.mobileValue ?? item.value;
            const shrinkable = item.id === "proxy";
            return (
              <div
                key={item.id}
                className={cn("inline-flex items-center gap-2", shrinkable ? "min-w-0 flex-1" : "shrink-0")}
              >
                {idx > 0 && <span className="h-3 w-px shrink-0 bg-border" aria-hidden="true" />}
                {item.onClick ? (
                  <button
                    type="button"
                    aria-pressed={item.active}
                    onClick={item.onClick}
                    className={cn(
                      "inline-flex min-h-7 items-center rounded px-1.5 py-0.5 text-left transition-colors hover:bg-soft hover:text-foreground",
                      shrinkable ? "min-w-0 max-w-full" : "shrink-0",
                      item.active && "bg-soft font-medium text-foreground ring-1 ring-border"
                    )}
                  >
                    <StatusRowBody item={item} text={text} compact />
                  </button>
                ) : (
                  <span className={cn("inline-flex min-h-6 items-center", shrinkable ? "min-w-0 max-w-full" : "shrink-0")}>
                    <StatusRowBody item={item} text={text} compact />
                  </span>
                )}
              </div>
            );
          })}
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          <span className="h-3 w-px shrink-0 bg-border" aria-hidden="true" />
          <DropdownMenu>
            <DropdownMenuTrigger asChild>
              <button
                type="button"
                aria-label={mobileMenuTitle}
                className="inline-flex min-h-7 shrink-0 items-center gap-1.5 rounded px-1.5 py-0.5 text-[11px] font-medium text-foreground/90 transition-colors hover:bg-soft"
              >
                {webDotClass && (
                  <span aria-hidden="true" className={cn("h-1.5 w-1.5 shrink-0 rounded-full", webDotClass)} />
                )}
                <span className="font-mono tabular-nums">{triggerText}</span>
                <ChevronUp aria-hidden="true" className="h-3 w-3 text-muted-foreground" />
              </button>
            </DropdownMenuTrigger>
            <DropdownMenuContent
              side="top"
              align="end"
              className="w-[min(21rem,calc(100vw-1.5rem))] p-1.5"
            >
              <DropdownMenuLabel className="px-2 py-1 text-[11px]">{mobileMenuTitle}</DropdownMenuLabel>
              <DropdownMenuSeparator />
              {items.map((item) => {
                const dotClass = dotToneClass(item.dot);
                const rowLeft = (
                  <span className="inline-flex shrink-0 items-center gap-1.5 text-muted-foreground">
                    {dotClass && <span aria-hidden="true" className={cn("h-1.5 w-1.5 shrink-0 rounded-full", dotClass)} />}
                    {item.icon && (
                      <span aria-hidden="true" className="inline-flex shrink-0 items-center text-foreground/80">
                        {item.icon}
                      </span>
                    )}
                    <span>{item.menuLabel ?? item.label?.replace(/:$/, "") ?? item.id}</span>
                  </span>
                );
                const rowRight = (
                  <span
                    className={cn(
                      "ml-auto min-w-0 text-right text-foreground wrap-anywhere",
                      item.mono && "font-mono tabular-nums"
                    )}
                  >
                    {item.value}
                  </span>
                );

                if (item.onClick) {
                  return (
                    <DropdownMenuItem
                      key={item.id}
                      onSelect={item.onClick}
                      className={cn("gap-3 py-2 text-xs", item.active && "bg-soft font-medium")}
                    >
                      {rowLeft}
                      {rowRight}
                      {item.active && <Check aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-foreground" />}
                    </DropdownMenuItem>
                  );
                }
                return (
                  <div
                    key={item.id}
                    className="flex items-center gap-3 rounded-md px-2 py-2 text-xs"
                  >
                    {rowLeft}
                    {rowRight}
                  </div>
                );
              })}
            </DropdownMenuContent>
          </DropdownMenu>
        </div>
      </div>
    </footer>
  );
}
