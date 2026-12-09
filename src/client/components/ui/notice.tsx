import * as React from "react";
import { cva, type VariantProps } from "class-variance-authority";
import { cn } from "../../lib/utils";

const noticeVariants = cva(
  "rounded-lg border px-3 py-2 text-xs leading-relaxed transition-colors",
  {
    variants: {
      variant: {
        info: "border-border bg-muted/50 text-foreground",
        warn: "border-amber-500/35 bg-amber-500/10 text-amber-700 dark:text-amber-300",
        error: "border-rose-500/35 bg-rose-500/10 text-rose-700 dark:text-rose-300",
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
