"use client";

import { useMemo, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { Download } from "@/components/icons";
import { Group, Pill, Screen, SelectMark } from "@/components/phone/screen";
import { CheckMark } from "@/components/routes/marks";
import {
  LINE_PROTOCOLS,
  PROTOCOL_NAME,
  ROUTES,
} from "@/components/routes/model";
import { TEXTAREA } from "@/components/routes/proxy-form";
import {
  findRoute,
  importCommit,
  importPreview,
  readImportFile,
  useEgress,
} from "@/components/routes/store";
import {
  Failed,
  Note,
  QuietAction,
  Segmented,
} from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { messageOf } from "@/hooks/use-fleet";
import { useFileDropClaim } from "@/lib/file-drop-claim";
import { formatBytes } from "@/lib/format";
import { showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { ImportItem, ImportPreview, ProxyProtocol } from "@/types/egress";

/** A file larger than this is not a list of proxies. */
const MAX_FILE_BYTES = 4 * 1024 * 1024;
const ACCEPT = ".txt,.json,.conf,text/plain,application/json";

interface ReadFile {
  name: string;
  size: number;
}

/**
 * Bring many routes in at once. Paste the text, choose a file, or drop files
 * anywhere on the window while this screen is open (the window-wide APK drop
 * steps aside). Say what a line with no scheme is, then see every item the
 * backend found: ready, already saved, or the reason it cannot be used.
 * Choose which to keep. The text goes to the backend again on import, so no
 * parsed secret ever travels back to this screen.
 */
export function ImportScreen({ kind }: { kind: "proxy" | "vpn" }) {
  const { t } = useTranslation();
  const { pop, push } = useShell();
  const [text, setText] = useState("");
  const [protocol, setProtocol] = useState<ProxyProtocol>("http");
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [keep, setKeep] = useState<ReadonlySet<number>>(new Set());
  const [busy, setBusy] = useState<"preview" | "commit" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [files, setFiles] = useState<ReadFile[]>([]);
  const [over, setOver] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const defaultProtocol = kind === "proxy" ? protocol : undefined;

  useFileDropClaim(preview === null, {
    onOver: setOver,
    onDrop: (paths) => void readPaths(paths),
  });

  const readPaths = async (paths: string[]) => {
    try {
      const texts = await Promise.all(paths.map(readImportFile));
      setText(texts.join("\n\n"));
      setFiles(
        paths.map((path, index) => ({
          name: path.split(/[\\/]/).pop() ?? path,
          size: new TextEncoder().encode(texts[index] ?? "").length,
        })),
      );
      setPreview(null);
      setError(null);
    } catch (failure) {
      setError(messageOf(failure));
    }
  };

  const readFiles = async (list: FileList | null) => {
    const chosen = [...(list ?? [])];
    if (chosen.length === 0) return;
    const large = chosen.find((file) => file.size > MAX_FILE_BYTES);
    if (large) {
      setError(t("routes.import.tooLarge", { name: large.name }));
      return;
    }
    try {
      const texts = await Promise.all(chosen.map(readText));
      setText(texts.join("\n\n"));
      setFiles(chosen.map((file) => ({ name: file.name, size: file.size })));
      setPreview(null);
      setError(null);
    } catch (failure) {
      setError(messageOf(failure));
    }
  };

  const runPreview = async () => {
    setBusy("preview");
    setError(null);
    try {
      const next = await importPreview(text, defaultProtocol);
      const items = Array.isArray(next?.items) ? next.items : [];
      setPreview({ ...next, items });
      setKeep(
        new Set(
          items
            .filter((item) => item.ok && !item.duplicateOf)
            .map((item) => item.line),
        ),
      );
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(null);
    }
  };

  const commit = async () => {
    if (keep.size === 0) return;
    setBusy("commit");
    setError(null);
    try {
      const result = await importCommit(
        text,
        [...keep].sort((a, b) => a - b),
        defaultProtocol,
      );
      showSuccessToast(
        t("routes.import.done", { count: result.added }),
        result.skipped > 0
          ? t("routes.import.skipped", { count: result.skipped })
          : undefined,
      );
      pop();
      if (result.added > 0) {
        push(kind === "proxy" ? ROUTES.proxies : ROUTES.vpns);
      }
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(null);
    }
  };

  const title = t(`routes.import.${kind}.title`);

  if (preview) {
    return (
      <PreviewStep
        title={title}
        preview={preview}
        keep={keep}
        setKeep={setKeep}
        busy={busy}
        error={error}
        onBack={() => {
          setPreview(null);
          setError(null);
        }}
        onCommit={() => void commit()}
      />
    );
  }

  return (
    <Screen title={title} subtitle={t(`routes.import.${kind}.subtitle`)}>
      <Group
        title={t("routes.import.text")}
        footer={t(`routes.import.${kind}.footer`)}
      >
        <section
          aria-label={t("routes.import.dropLabel")}
          data-over={over}
          className="route-drop flex flex-col gap-3 p-3"
        >
          <textarea
            value={text}
            rows={9}
            aria-label={t("routes.import.text")}
            placeholder={t(`routes.import.${kind}.placeholder`)}
            autoComplete="off"
            spellCheck={false}
            className={TEXTAREA}
            onChange={(event) => {
              setText(event.target.value);
              setFiles([]);
            }}
          />
          <div className="flex items-center gap-3">
            <svg
              viewBox="0 0 28 28"
              className="text-faint size-7 shrink-0"
              aria-hidden="true"
            >
              <path
                d="M7 3.5h9l5.5 5.5v15.5H7z"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeDasharray="3 2.5"
                strokeLinejoin="round"
              />
              <path
                d="M14 11v8m-3.5-3.5L14 19l3.5-3.5"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
            <p className="text-muted min-w-0 flex-1 text-xs text-pretty">
              {over ? t("routes.import.dropNow") : t("routes.import.drop")}
            </p>
            <Pill size="sm" onClick={() => picker.current?.click()}>
              {t("routes.import.choose")}
            </Pill>
            <input
              ref={picker}
              type="file"
              accept={ACCEPT}
              multiple
              tabIndex={-1}
              aria-hidden="true"
              className="sr-only"
              onChange={(event) => {
                void readFiles(event.target.files);
                event.target.value = "";
              }}
            />
          </div>
          {files.length > 0 ? (
            <p className="font-data text-muted text-xs break-all">
              {files
                .map((file) => `${file.name} · ${formatBytes(file.size)}`)
                .join("  ")}
            </p>
          ) : null}
        </section>
      </Group>

      {kind === "proxy" ? (
        <Group
          title={t("routes.import.noScheme")}
          footer={t("routes.import.noSchemeFooter")}
        >
          <div className="p-3">
            <Segmented<ProxyProtocol>
              label={t("routes.import.noScheme")}
              value={protocol}
              options={LINE_PROTOCOLS.map((value) => ({
                value,
                label: PROTOCOL_NAME[value],
              }))}
              onChange={(next) => setProtocol(next)}
              layoutId="routes-import-protocol"
            />
          </div>
        </Group>
      ) : null}

      {error ? (
        <div className="px-5 pb-4">
          <Failed title={t("routes.import.failed")} detail={error} />
        </div>
      ) : null}

      <div className="px-4 pb-6">
        <Pill
          tone="solid"
          size="lg"
          className="w-full"
          disabled={!text.trim() || busy !== null}
          aria-busy={busy === "preview" || undefined}
          onClick={() => void runPreview()}
        >
          <Download className="size-4" />
          {busy === "preview"
            ? t("routes.import.reading")
            : t("routes.import.preview")}
        </Pill>
      </div>
    </Screen>
  );
}

function readText(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result ?? ""));
    reader.onerror = () => reject(reader.error ?? new Error(file.name));
    reader.readAsText(file);
  });
}

/** Every item the backend found, and the choice of which to keep. */
function PreviewStep({
  title,
  preview,
  keep,
  setKeep,
  busy,
  error,
  onBack,
  onCommit,
}: {
  title: string;
  preview: ImportPreview;
  keep: ReadonlySet<number>;
  setKeep: (next: ReadonlySet<number>) => void;
  busy: "preview" | "commit" | null;
  error: string | null;
  onBack: () => void;
  onCommit: () => void;
}) {
  const { t } = useTranslation();
  const items = preview.items;
  const counts = useMemo(
    () => ({
      ready: items.filter((item) => item.ok && !item.duplicateOf).length,
      duplicate: items.filter((item) => item.ok && item.duplicateOf).length,
      failed: items.filter((item) => !item.ok).length,
    }),
    [items],
  );
  // The backend always skips an item that is saved before, so only new
  // items can be chosen.
  const usable = items.filter((item) => item.ok && !item.duplicateOf);
  const allKept =
    usable.length > 0 && usable.every((item) => keep.has(item.line));

  const toggle = (line: number) => {
    const next = new Set(keep);
    if (next.has(line)) next.delete(line);
    else next.add(line);
    setKeep(next);
  };

  return (
    <Screen
      title={title}
      subtitle={t("routes.import.summary", {
        ready: counts.ready,
        duplicate: counts.duplicate,
        failed: counts.failed,
      })}
    >
      {items.length === 0 ? (
        <div className="px-5 pb-6">
          <Failed
            title={t("routes.import.nothing")}
            detail={t("routes.import.nothingDetail")}
            action={t("routes.import.change")}
            onAction={onBack}
          />
        </div>
      ) : (
        <Group
          title={t(`routes.import.format.${preview.format}`)}
          footer={
            counts.duplicate > 0
              ? t("routes.import.duplicateFooter")
              : undefined
          }
        >
          <div className="group-row flex min-h-12 items-center gap-3 px-4 py-2">
            <span className="text-ink flex-1 text-sm" aria-live="polite">
              {t("routes.import.kept", { count: keep.size })}
            </span>
            <QuietAction
              disabled={usable.length === 0}
              onClick={() =>
                setKeep(
                  allKept
                    ? new Set()
                    : new Set(usable.map((item) => item.line)),
                )
              }
            >
              {allKept
                ? t("routes.list.selectNone")
                : t("routes.list.selectAll")}
            </QuietAction>
          </div>
          {items.map((item, index) => (
            <ImportRow
              key={`${item.line}-${index}`}
              item={item}
              format={preview.format}
              index={index}
              kept={keep.has(item.line)}
              onToggle={() => toggle(item.line)}
            />
          ))}
        </Group>
      )}

      {error ? (
        <div className="px-5 pb-4">
          <Failed title={t("routes.import.failed")} detail={error} />
        </div>
      ) : null}

      <div className="flex flex-col gap-2 px-4 pb-6">
        <Pill
          tone="solid"
          size="lg"
          className="w-full"
          disabled={keep.size === 0 || busy !== null}
          aria-busy={busy === "commit" || undefined}
          onClick={onCommit}
        >
          {busy === "commit"
            ? t("routes.import.importing")
            : t("routes.import.commit", { count: keep.size })}
        </Pill>
        <Pill
          tone="ghost"
          className="h-11 w-full"
          disabled={busy !== null}
          onClick={onBack}
        >
          {t("routes.import.change")}
        </Pill>
        <Note className="text-center">{t("routes.import.secretNote")}</Note>
      </div>
    </Screen>
  );
}

/**
 * One found item: ready, saved before (the import skips it), or the reason
 * it cannot be used.
 */
function ImportRow({
  item,
  format,
  index,
  kept,
  onToggle,
}: {
  item: ImportItem;
  format: ImportPreview["format"];
  index: number;
  kept: boolean;
  onToggle: () => void;
}) {
  const { t } = useTranslation();
  const egress = useEgress();
  const duplicate = item.duplicateOf
    ? findRoute(egress.library, item.duplicateOf)
    : null;
  const selectable = item.ok && !item.duplicateOf;
  // A JSON export numbers its items; every other text numbers its lines.
  const line =
    format === "json"
      ? t("routes.import.item", { item: item.line })
      : t("routes.import.line", { line: item.line });
  const heading = item.name ?? item.address ?? line;
  const data = [
    heading === line ? null : line,
    item.protocol ? PROTOCOL_NAME[item.protocol] : null,
    item.name ? item.address : null,
  ]
    .filter(Boolean)
    .join(" · ");

  const body = (
    <>
      <span className="text-ink grid size-7 shrink-0 place-items-center pt-0.5">
        {selectable ? (
          <SelectMark on={kept} />
        ) : (
          <CheckMark form={item.ok ? "none" : "failed"} />
        )}
      </span>
      <span className="min-w-0 flex-1">
        <span
          className={cn(
            "block truncate text-base leading-5",
            selectable ? "text-ink" : "text-muted",
          )}
        >
          {heading}
        </span>
        {data ? (
          <span className="font-data text-muted mt-0.5 block truncate text-xs">
            {data}
          </span>
        ) : null}
        {!item.ok ? (
          <span
            className="mt-1 block text-xs break-words text-pretty"
            style={{ color: "var(--error-ink)" }}
          >
            {item.error ?? t("routes.import.unusable")}
          </span>
        ) : item.duplicateOf ? (
          <span className="text-muted mt-1 block text-xs text-pretty">
            {duplicate
              ? t("routes.import.duplicateOf", { name: duplicate.name })
              : t("routes.import.duplicate")}
          </span>
        ) : null}
      </span>
    </>
  );

  const style = { "--i": index } as React.CSSProperties;
  const shape =
    "route-list-in group-row flex min-h-14 w-full items-start gap-3 px-4 py-2.5 text-left";

  if (!selectable) {
    return (
      <div className={shape} style={style}>
        {body}
      </div>
    );
  }
  return (
    <button
      type="button"
      data-pressable
      aria-pressed={kept}
      onClick={onToggle}
      className={shape}
      style={style}
    >
      {body}
    </button>
  );
}
