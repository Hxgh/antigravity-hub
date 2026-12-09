import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../../lib/utils";

const noticeVariants = cva(
  "min-w-0 wrap-anywhere rounded-lg border px-3 py-2 text-xs leading-relaxed transition-colors",
  {
    variants: {
      variant: {
        info: "border-border bg-muted/50 text-foreground",
        warn: "border-status-warning/35 bg-muted/45 text-foreground",
        error: "border-status-danger/35 bg-muted/45 text-foreground",
      },
    },
    defaultVariants: {
      variant: "info",
    },
  }
);

export interface NoticeProps
  extends React.HTMLAttributes<HTMLDivElement>,
    VariantProps<typeof noticeVariants> {}

export function Notice({ className, variant, ...props }: NoticeProps) {
  return <div className={cn(noticeVariants({ variant }), className)} {...props} />;
}
