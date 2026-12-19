"use client";

import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group, Pill, Row } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { CountedBytes } from "@/components/routes/counted-bytes";
import { DeleteSheet } from "@/components/routes/delete-sheet";
import { CheckGlyph } from "@/components/routes/marks";
import { checkWhen } from "@/components/routes/model";
import { LatencySparkline } from "@/components/routes/sparkline";
import {
  assignRoute,
  checkHistory,
  checkRoute,
  devicesOn,
  onChecked,
  useDeviceRoutes,
  useEgress,
} from "@/components/routes/store";
import {
  Empty,
  FactRow,
  Failed,
  Waiting,
} from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { useDevices } from "@/hooks/use-devices";
import { messageOf } from "@/hooks/use-fleet";
import { NO_VALUE } from "@/lib/format";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { DeviceRoute, RouteCheck, RouteEntry } from "@/types/egress";

/**
 * The parts a proxy and a VPN detail screen share: the path with its check,
 * the check history, the devices that use the route, and the way to delete it.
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

/** What the devices on a route do with it, the loudest state first. */
type SharedState = "idle" | "pending" | "active" | "failed";

function sharedState(users: string[], routes: DeviceRoute[]): SharedState {
  if (users.length === 0) return "idle";
  if (routes.some((route) => route.state === "failed")) return "failed";
  if (routes.some((route) => route.state === "active")) return "active";
  return "pending";
}

/** The devices on a route: a name, or "3 devices". */
function useDeviceLabel(users: string[]): string | null {
  const { t } = useTranslation();
  const devices = useDevices();
  if (users.length === 0) return null;
  if (users.length === 1) {
    return (
      devices.find((device) => device.id === users[0])?.display_name ??
      t("routes.usage.oneDevice")
    );
  }
  return t("routes.row.devices", { count: users.length });
}

/**
 * One line that says what the devices on the route do with it, the button
 * that checks it, and what the last check found. The check is the screen's
 * main action.
 */
export function CheckPanel({ route }: { route: RouteEntry }) {
  const { t } = useTranslation();
  const egress = useEgress();
  const users = devicesOn(egress.library, route.id);
  const routes = useDeviceRoutes(users);
  const label = useDeviceLabel(users);
  const state = sharedState(users, routes);
  const check = route.lastCheck;
  const checking = egress.checking.has(route.id);
  const runError = egress.checkErrors[route.id] ?? null;
  const up = routes.reduce((sum, item) => sum + item.bytesUp, 0);
  const down = routes.reduce((sum, item) => sum + item.bytesDown, 0);
  const country = countryName(check?.country ?? null);

  return (
    <>
      <div className="flex items-center justify-between gap-3 px-5 pb-6">
        <p
          className={cn(
            "text-muted min-w-0 text-xs text-pretty",
            state === "active" && "font-data",
          )}
          aria-live="polite"
        >
          {state === "active" ? (
            <>
              {label ? `${label} · ` : null}
              {t("routes.detail.up")} <CountedBytes value={up} />
              {` · ${t("routes.detail.down")} `}
              <CountedBytes value={down} />
            </>
          ) : state === "idle" ? (
            t("routes.detail.noTraffic")
          ) : (
            t(`routes.usage.state.${state}`, { device: label })
          )}
        </p>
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
            <FactRow
              label={t("routes.detail.dns")}
              value={
                check.dnsReachable === null
                  ? NO_VALUE
                  : check.dnsReachable
                    ? t("routes.detail.dnsYes")
                    : t("routes.detail.dnsNo")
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

/** The devices that send their traffic through this route. */
export function UsersGroup({
  route,
  kind,
}: {
  route: RouteEntry;
  kind: "proxy" | "vpn";
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const devices = useDevices();
  const egress = useEgress();
  const users = devicesOn(egress.library, route.id);
  const routes = useDeviceRoutes(users);
  const [busy, setBusy] = useState<string | null>(null);

  const direct = async (deviceId: string, name: string) => {
    setBusy(deviceId);
    try {
      await assignRoute(deviceId, null);
      showSuccessToast(t("routes.users.directDone", { name }));
    } catch (failure) {
      showErrorToast(t("routes.users.directFailed"), messageOf(failure));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Group
      title={t("routes.users.title")}
      footer={users.length === 0 ? undefined : t("routes.users.footer")}
    >
      {users.length === 0 ? (
        <div className="px-4 py-3">
          <Empty hint={t("routes.users.emptyHint")}>
            {t(`routes.users.empty.${kind}`)}
          </Empty>
        </div>
      ) : (
        users.map((deviceId) => {
          const device = devices.find((item) => item.id === deviceId);
          const name = device?.display_name ?? deviceId;
          const state = routes.find((item) => item.deviceId === deviceId);
          return (
            <div
              key={deviceId}
              className="group-row flex min-h-12 items-center gap-1 pr-2"
            >
              <button
                type="button"
                data-pressable
                onClick={() => device && push("device", { id: deviceId })}
                disabled={!device}
                className="flex min-h-12 min-w-0 flex-1 items-center gap-3 py-2 pl-4 text-left"
              >
                <span className="text-ink grid size-7 shrink-0 place-items-center">
                  <StatusDot status={device?.status ?? "stopped"} />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="text-ink block truncate text-base leading-5">
                    {name}
                  </span>
                  <span className="text-muted mt-0.5 block truncate text-xs">
                    {state
                      ? t(`routes.device.short.${state.state}`)
                      : t("routes.device.reading")}
                  </span>
                </span>
              </button>
              <Pill
                size="sm"
                tone="ghost"
                disabled={busy !== null}
                aria-busy={busy === deviceId || undefined}
                onClick={() => void direct(deviceId, name)}
              >
                {t("routes.users.setDirect")}
              </Pill>
            </div>
          );
        })
      )}
    </Group>
  );
}

/** The quiet way out: delete the route, with its devices handled first. */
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
