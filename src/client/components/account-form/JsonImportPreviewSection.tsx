import type { DedupeStrategy, ImportPreviewResult } from "@shared/types";
import { interpolate, useI18n } from "../../lib/i18n";
import { Badge } from "../ui/badge";
import { Select } from "../ui/input";
import { Notice } from "../ui/notice";
import { SettingRow } from "../SettingPrimitives";

interface JsonImportPreviewSectionProps {
  jsonPreview: ImportPreviewResult | null;
  isPreviewing: boolean;
  jsonSummary: { added: number; updated: number; skipped: number };
  strategy: DedupeStrategy;
  onStrategyChange: (value: DedupeStrategy) => void;
  busy: boolean;
  previewError: string | null;
  error: string | null;
}

export function JsonImportPreviewSection({
  jsonPreview,
  isPreviewing,
  jsonSummary,
  strategy,
  onStrategyChange,
  busy,
  previewError,
  error,
}: JsonImportPreviewSectionProps) {
  const { t } = useI18n();

  return (
    <SettingRow
      stack
      title={
        <div className="flex flex-wrap items-center gap-2">
          <Badge variant="outline">{t.unifiedJsonBadge}</Badge>
          {jsonPreview && (
            <span className="text-[11px] font-normal text-muted-foreground tabular-nums">
              {interpolate(t.modals.accountCount, { count: jsonPreview.items.length })}
              {jsonPreview.items.length > 0 &&
                ` · ${interpolate(t.modals.jsonPreviewSummary, jsonSummary)}`}
            </span>
          )}
          {isPreviewing && (
            <span role="status" className="text-[11px] font-normal text-muted-foreground">
              {t.modals.importPreviewing}
            </span>
          )}
        </div>
      }
      titleControl={
        <Select
          aria-label={t.modals.dedupeStrategy}
          value={strategy}
          disabled={busy}
          onChange={(e) => onStrategyChange(e.target.value as DedupeStrategy)}
          className="h-7 w-auto max-w-full text-[11px]"
        >
          <option value="merge">{t.modals.dedupeMerge}</option>
          <option value="skip">{t.modals.dedupeSkip}</option>
        </Select>
      }
    >
      <div className="space-y-2">
        {previewError && !error && (
          <Notice role="alert" variant="error">
            {previewError}
          </Notice>
        )}

        {jsonPreview &&
          jsonPreview.items.length > 0 &&
          jsonSummary.added === 0 &&
          jsonSummary.updated === 0 &&
          jsonSummary.skipped > 0 && <Notice>{t.modals.jsonAllSkippedHint}</Notice>}

        {jsonPreview && jsonPreview.warnings.length > 0 && (
          <Notice variant="warn" className="max-h-24 overflow-auto">
            <ul className="list-disc space-y-0.5 pl-4">
              {jsonPreview.warnings.map((warning, index) => (
                <li key={index}>{warning}</li>
              ))}
            </ul>
          </Notice>
        )}

        {jsonPreview && jsonPreview.items.length > 0 && (
          <div className="max-h-44 overflow-auto rounded-md border bg-surface-subtle/50">
            <table className="w-full text-left text-[11px]">
              <thead className="border-b bg-muted/40 text-muted-foreground">
                <tr>
                  <th scope="col" className="px-2.5 py-1.5 font-medium">
                    {t.modals.accountEmail}
                  </th>
                  <th scope="col" className="px-2.5 py-1.5 text-right font-medium">
                    {t.colStatus}
                  </th>
                </tr>
              </thead>
              <tbody className="divide-y">
                {jsonPreview.items.map((item, index) => (
                  <tr key={index}>
                    <td className="wrap-anywhere px-2.5 py-1.5 font-mono text-foreground">
                      {item.email}
                    </td>
                    <td className="px-2.5 py-1.5 text-right">
                      <Badge variant={item.alreadyExists ? "outline" : "secondary"}>
                        {item.alreadyExists
                          ? strategy === "merge"
                            ? t.modals.statusMerge
                            : t.modals.statusSkip
                          : t.modals.statusNew}
                      </Badge>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </SettingRow>
  );
}
