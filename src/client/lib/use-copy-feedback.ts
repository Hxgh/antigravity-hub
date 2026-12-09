import { useCallback, useEffect, useRef, useState } from "react";
import { copyTextToClipboard, selectElementText } from "./clipboard";

export type CopyFeedbackState = "idle" | "copied" | "error";

export function useCopyFeedback(resetDelayMs = 1600) {
  const [status, setStatus] = useState<CopyFeedbackState>("idle");
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  const timerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (timerRef.current !== null && typeof window !== "undefined") {
        window.clearTimeout(timerRef.current);
      }
    };
  }, []);

  const reset = useCallback(() => {
    if (timerRef.current !== null && typeof window !== "undefined") {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
    setStatus("idle");
    setCopiedKey(null);
  }, []);

  const copy = useCallback(
    async (
      text: string,
      options?: { key?: string; fallbackTarget?: HTMLElement | null }
    ): Promise<boolean> => {
      if (!text) return false;
      if (timerRef.current !== null && typeof window !== "undefined") {
        window.clearTimeout(timerRef.current);
        timerRef.current = null;
      }
      if (await copyTextToClipboard(text)) {
        setStatus("copied");
        setCopiedKey(options?.key ?? "default");
        if (typeof window !== "undefined" && resetDelayMs > 0) {
          timerRef.current = window.setTimeout(() => {
            setStatus("idle");
            setCopiedKey(null);
            timerRef.current = null;
          }, resetDelayMs);
        }
        return true;
      }
      setStatus("error");
      setCopiedKey(null);
      selectElementText(options?.fallbackTarget ?? null);
      return false;
    },
    [resetDelayMs]
  );

  return { status, copiedKey, copy, reset };
}
