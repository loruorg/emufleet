"use client";

import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Check, Copy, Download } from "@/components/icons";
import { Group, Pill, Screen } from "@/components/phone/screen";
import {
  exportRoutes,
  exportRoutesToFile,
  useEgress,
} from "@/components/routes/store";
import { Failed, Segmented } from "@/components/settings/primitives";
import { messageOf } from "@/hooks/use-fleet";

type Format = "txt" | "json";
type Scope = "selected" | "all";

/**
 * Take routes out as text: one line or link per proxy, WireGuard configs, or
 * JSON with every field. Copy it, or save it as a file through the system
 * save dialog; the backend writes the file, readable by its owner only. The
 * text holds the passwords and keys, and the screen says so before either
 * button.
 */
export function ExportScreen({
  kind,
  ids,
}: {
  kind: "proxy" | "vpn";
  /** The selection, when the list was in select mode. */
  ids: string[];
}) {
  const { t } = useTranslation();
  const egress = useEgress();
  const all =
    kind === "proxy"
      ? (egress.library?.proxies ?? [])
      : (egress.library?.vpns ?? []);
  const chosen = ids.filter((id) => all.some((route) => route.id === id));
  const [scope, setScope] = useState<Scope>(
    ids.length > 0 ? "selected" : "all",
  );
  const [format, setFormat] = useState<Format>("txt");
  const [busy, setBusy] = useState<"copy" | "save" | null>(null);
  const [done, setDone] = useState<"copy" | "save" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const target = scope === "selected" ? chosen : all.map((route) => route.id);

  useEffect(() => {
    if (!done) return;
    const timer = window.setTimeout(() => setDone(null), 1600);
    return () => window.clearTimeout(timer);
  }, [done]);

  const run = async (action: "copy" | "save") => {
    setBusy(action);
    setError(null);
    try {
      if (action === "copy") {
        await navigator.clipboard.writeText(await exportRoutes(target, format));
      } else {
        const path = await saveDialog({
          defaultPath: fileName(kind, format),
          filters: [
            format === "json"
              ? { name: "JSON", extensions: ["json"] }
              : { name: "Text", extensions: [kind === "vpn" ? "conf" : "txt"] },
          ],
        });
        // Cancelled: nothing was written, so nothing is said.
        if (!path) return;
        await exportRoutesToFile(path, target, format);
      }
      setDone(action);
    } catch (failure) {
      setError(messageOf(failure));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Screen
      title={t(`routes.export.${kind}.title`)}
      subtitle={t(`routes.export.${kind}.count`, { count: target.length })}
    >
      {ids.length > 0 ? (
        <Group title={t("routes.export.which")}>
          <div className="p-3">
            <Segmented<Scope>
              label={t("routes.export.which")}
              value={scope}
              options={[
                {
                  value: "selected",
                  label: t("routes.export.selected", { count: chosen.length }),
                },
                {
                  value: "all",
                  label: t("routes.export.all", { count: all.length }),
                },
              ]}
              onChange={(next) => setScope(next)}
              layoutId="routes-export-scope"
            />
          </div>
        </Group>
      ) : null}

      <Group
        title={t("routes.export.format")}
        footer={t(`routes.export.${kind}.${format}`)}
      >
        <div className="p-3">
          <Segmented<Format>
            label={t("routes.export.format")}
            value={format}
            options={[
              { value: "txt", label: t(`routes.export.${kind}.txtLabel`) },
              { value: "json", label: "JSON" },
            ]}
            onChange={(next) => setFormat(next)}
            layoutId="routes-export-format"
          />
        </div>
      </Group>

      <div className="px-5 pb-6">
        <div role="note" className="flex items-start gap-3">
          <svg
            viewBox="0 0 20 20"
            className="text-ink mt-0.5 size-5 shrink-0"
            fill="none"
            stroke="currentColor"
            strokeWidth="1.7"
            strokeLinecap="round"
            strokeLinejoin="round"
            aria-hidden="true"
          >
            <rect x="4" y="9" width="12" height="8.5" rx="2" />
            <path d="M6.5 9V6.5a3.5 3.5 0 0 1 7 0V9M10 12.5v2" />
          </svg>
          <div className="flex flex-col gap-1">
            <p className="text-ink text-sm font-medium">
              {t("routes.export.warnTitle")}
            </p>
            <p className="text-muted text-xs text-pretty">
              {t("routes.export.warnBody")}
            </p>
          </div>
        </div>
      </div>

      {error ? (
        <div className="px-5 pb-4">
          <Failed title={t("routes.export.failed")} detail={error} />
        </div>
      ) : null}

      <div className="flex flex-col gap-2 px-4 pb-6">
        <Pill
          tone="solid"
          size="lg"
          className="w-full"
          disabled={target.length === 0 || busy !== null}
          aria-busy={busy === "copy" || undefined}
          onClick={() => void run("copy")}
        >
          {done === "copy" ? (
            <Check key="done" className="tick-in size-4" />
          ) : (
            <Copy className="size-4" />
          )}
          {done === "copy"
            ? t("routes.export.copied")
            : t("routes.export.copy")}
        </Pill>
        <Pill
          size="lg"
          className="w-full"
          disabled={target.length === 0 || busy !== null}
          aria-busy={busy === "save" || undefined}
          onClick={() => void run("save")}
        >
          {done === "save" ? (
            <Check key="done" className="tick-in size-4" />
          ) : (
            <Download className="size-4" />
          )}
          {done === "save" ? t("routes.export.saved") : t("routes.export.save")}
        </Pill>
        <p className="sr-only" aria-live="polite">
          {done === "copy"
            ? t("routes.export.copied")
            : done === "save"
              ? t("routes.export.saved")
              : ""}
        </p>
      </div>
    </Screen>
  );
}

function fileName(kind: "proxy" | "vpn", format: Format): string {
  const now = new Date();
  const stamp = [
    now.getFullYear(),
    String(now.getMonth() + 1).padStart(2, "0"),
    String(now.getDate()).padStart(2, "0"),
  ].join("");
  const extension =
    format === "json" ? "json" : kind === "vpn" ? "conf" : "txt";
  return `emufleet-${kind === "proxy" ? "proxies" : "vpns"}-${stamp}.${extension}`;
}
