"use client";

import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group, Pill, Row } from "@/components/phone/screen";
import { DeleteSheet } from "@/components/routes/delete-sheet";
import { CheckGlyph } from "@/components/routes/marks";
import { checkWhen } from "@/components/routes/model";
import { LatencySparkline } from "@/components/routes/sparkline";
import {
  checkHistory,
  checkRoute,
  onChecked,
  useEgress,
} from "@/components/routes/store";
import {
  Empty,
  FactRow,
  Failed,
  Waiting,
} from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { NO_VALUE } from "@/lib/format";
import { messageOf } from "@/lib/message";
import type { RouteCheck, RouteEntry } from "@/types/egress";

/**
 * The parts a proxy and a VPN detail screen share: the check, its history, and
 * the way to delete the route.
 */

/** "Germany" for "DE", in the interface language. */
function countryName(code: string | null): string | null {
  if (!code) return null;
  try {
    return new Intl.DisplayNames(["en"], { type: "region" }).of(code) ?? null;
  } catch {
    return null;
  }
}

/**
 * The button that checks the route, and what the last check found. The check
 * is the screen's main action.
 */
export function CheckPanel({ route }: { route: RouteEntry }) {
  const { t } = useTranslation();
  const egress = useEgress();
  const check = route.lastCheck;
  const checking = egress.checking.has(route.id);
  const runError = egress.checkErrors[route.id] ?? null;
  const country = countryName(check?.country ?? null);

  return (
    <>
      <div className="flex justify-end px-5 pb-6">
        <Pill
          tone="solid"
          size="sm"
          disabled={checking}
          aria-busy={checking || undefined}
          onClick={() => void checkRoute(route.id)}
        >
          <CheckGlyph className="size-4" />
          {checking ? t("routes.check.running") : t("routes.check.now")}
        </Pill>
      </div>

      <Group
        title={t("routes.detail.lastCheck")}
        footer={
          checkWhen(check)
            ? t("routes.detail.checkedAt", {
                when: checkWhen(check),
              })
            : t("routes.detail.checkFooter")
        }
      >
        {runError ? (
          <div className="group-row px-4 py-3">
            <Failed title={t("routes.check.couldNotRun")} detail={runError} />
          </div>
        ) : null}
        {!check ? (
          <Row label={t("routes.check.never")} />
        ) : (
          <>
            <FactRow
              label={t("routes.detail.result")}
              value={
                check.ok ? t("routes.check.answered") : t("routes.check.failed")
              }
              tone="var(--ink)"
            />
            {!check.ok && check.error ? (
              <FactRow
                label={t("routes.detail.error")}
                value={check.error}
                stacked
              />
            ) : null}
            <FactRow
              label={t("routes.detail.exitIp")}
              value={check.exitIp ?? NO_VALUE}
            />
            <FactRow
              label={t("routes.detail.country")}
              value={
                check.country
                  ? country
                    ? `${check.country} · ${country}`
                    : check.country
                  : NO_VALUE
              }
            />
            <FactRow
              label={t("routes.detail.latency")}
              value={
                check.latencyMs === null
                  ? NO_VALUE
                  : `${Math.round(check.latencyMs)} ms`
              }
            />
          </>
        )}
      </Group>
    </>
  );
}

/** The last twenty checks as a latency line. Reads again after each check. */
export function HistoryGroup({ id }: { id: string }) {
  const { t } = useTranslation();
  const [history, setHistory] = useState<RouteCheck[] | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(async () => {
    try {
      setHistory(await checkHistory(id));
      setError(null);
    } catch (failure) {
      setError(messageOf(failure));
    }
  }, [id]);

  useEffect(() => {
    void load();
    return onChecked((checked) => {
      if (checked === id) void load();
    });
  }, [id, load]);

  return (
    <Group
      title={t("routes.history.title")}
      footer={
        history && history.length > 0 ? t("routes.history.footer") : undefined
      }
    >
      <div className="px-4 py-3">
        {error ? (
          <Failed
            title={t("routes.history.failed")}
            detail={error}
            action={t("routes.common.retry")}
            onAction={() => void load()}
          />
        ) : history === null ? (
          <Waiting>{t("routes.history.reading")}</Waiting>
        ) : history.length === 0 ? (
          <Empty>{t("routes.history.empty")}</Empty>
        ) : (
          <LatencySparkline history={history} />
        )}
      </div>
    </Group>
  );
}

/** The quiet way out. */
export function DeleteGroup({
  route,
  label,
}: {
  route: RouteEntry;
  label: string;
}) {
  const { pop } = useShell();
  const [ids, setIds] = useState<string[] | null>(null);
  return (
    <>
      <Group>
        <button
          type="button"
          data-destructive=""
          onClick={() => setIds([route.id])}
          className="group-row text-ink flex min-h-12 w-full items-center px-4 text-left text-base"
        >
          {label}
        </button>
      </Group>
      <DeleteSheet
        ids={ids}
        onClose={() => setIds(null)}
        onDeleted={() => {
          setIds(null);
          pop();
        }}
      />
    </>
  );
}
