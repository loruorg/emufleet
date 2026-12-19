"use client";

import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmSheet } from "@/components/connect/confirm-sheet";
import { PathText } from "@/components/settings/primitives";
import { Sweep } from "@/components/ui/states";
import { messageOf } from "@/hooks/use-fleet";
import {
  type IntegrationAction,
  type IntegrationPreview,
  integrationsPreview,
} from "@/types/integrations";

/** Lines shown for one file before the rest is counted. */
const MAX_LINES = 24;

export interface PreviewAsk {
  action: IntegrationAction;
  /** The client, for a single add, update or remove. */
  id?: string;
  name?: string;
}

/**
 * Before a write: the lines it changes in each client's file, the token
 * hidden, then Cancel and the action. Nothing is written until the action.
 */
export function PreviewSheet({
  ask,
  onConfirm,
  onClose,
}: {
  ask: PreviewAsk | null;
  onConfirm: (ask: PreviewAsk) => void;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const [previews, setPreviews] = useState<IntegrationPreview[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!ask) return;
    let live = true;
    setPreviews(null);
    setError(null);
    integrationsPreview(ask.action, ask.id)
      .then((next) => {
        if (live) setPreviews(next);
      })
      .catch((failure) => {
        if (live) setError(messageOf(failure));
      });
    return () => {
      live = false;
    };
  }, [ask]);

  const writable = previews?.filter((preview) => !preview.error) ?? [];
  return (
    <ConfirmSheet
      open={ask !== null}
      title={
        ask
          ? t(`integrations.preview.title.${ask.action}`, {
              name: ask.name ?? "",
              count: previews?.length ?? 0,
            })
          : ""
      }
      body={t("integrations.preview.body")}
      action={ask ? t(`integrations.preview.action.${ask.action}`) : ""}
      error={error}
      busy={previews === null && error === null}
      onClose={onClose}
      onConfirm={() => {
        if (ask && writable.length > 0) onConfirm(ask);
      }}
    >
      {previews === null && error === null ? (
        <div className="flex flex-col gap-2" aria-live="polite">
          <p className="text-muted text-sm">
            {t("integrations.preview.reading")}
          </p>
          <Sweep />
        </div>
      ) : null}
      {previews?.length === 0 ? (
        <p className="text-muted text-sm">{t("integrations.preview.none")}</p>
      ) : null}
      <div className="flex max-h-[45vh] flex-col gap-4 overflow-y-auto">
        {previews?.map((preview) => (
          <FileChange key={preview.id} preview={preview} />
        ))}
      </div>
    </ConfirmSheet>
  );
}

function FileChange({ preview }: { preview: IntegrationPreview }) {
  const { t } = useTranslation();
  const lines = [
    ...preview.removed.map((line) => `- ${line}`),
    ...preview.added.map((line) => `+ ${line}`),
  ];
  const shown = lines.slice(0, MAX_LINES);
  return (
    <section className="flex flex-col gap-1.5">
      <p className="text-ink text-sm">{preview.name}</p>
      <p className="font-data text-muted text-[0.6875rem] [overflow-wrap:anywhere]">
        <PathText path={preview.displayPath} />
        {preview.createsFile
          ? ` · ${t("integrations.preview.creates")}`
          : preview.deletesFile
            ? ` · ${t("integrations.preview.deletes")}`
            : preview.firstLine > 0
              ? ` · ${t("integrations.preview.line", { line: preview.firstLine })}`
              : ""}
      </p>
      {preview.error ? (
        <p role="alert" className="text-ink text-xs [overflow-wrap:anywhere]">
          {preview.error}
        </p>
      ) : (
        <pre className="font-data bg-sunken text-ink overflow-x-auto rounded-xl p-3 text-[0.6875rem] leading-relaxed whitespace-pre">
          {shown.join("\n")}
          {lines.length > shown.length
            ? `\n${t("integrations.preview.more", { count: lines.length - shown.length })}`
            : ""}
        </pre>
      )}
    </section>
  );
}
