"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Check, Download, Plus } from "@/components/icons";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { CountedBytes } from "@/components/routes/counted-bytes";
import { CheckMark } from "@/components/routes/marks";
import {
  addressOf,
  checkForm,
  checkReadout,
  PROTOCOL_NAME,
  ROUTES,
} from "@/components/routes/model";
import {
  assignRoute,
  findRoute,
  useDeviceRoute,
  useEgress,
} from "@/components/routes/store";
import { Failed, Note } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import { useDevices } from "@/hooks/use-devices";
import { messageOf } from "@/hooks/use-fleet";
import { isActiveStatus } from "@/lib/device-status";
import { useChangeFlash } from "@/lib/motion";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type { DeviceRoute, RouteCoverage, RouteEntry } from "@/types/egress";

/** The route a device uses, from its live state or else the library. */
function useRouteOf(device: Device) {
  const egress = useEgress();
  const live = useDeviceRoute(device.id);
  const assigned =
    live?.routeId ??
    egress.library?.assignments.find(
      (assignment) => assignment.deviceId === device.id,
    )?.routeId ??
    null;
  const route = findRoute(egress.library, assigned);
  const state: DeviceRoute["state"] =
    live?.state ?? (assigned ? "pending" : "direct");
  return { live, route, state, egress };
}

/* -------------------------------------------------------------------------
 * The device screen row
 * ---------------------------------------------------------------------- */

/** The route row's readout on the device screen: the name and its state. */
export function RouteSummary({ device }: { device: Device }) {
  const { t } = useTranslation();
  const { route, state } = useRouteOf(device);
  const text = route
    ? t(`routes.device.summary.${state}`, { name: route.name })
    : t("routes.device.direct");
  const fresh = useChangeFlash(text);
  return (
    <span
      className={cn(
        "transition-colors duration-200",
        fresh || state === "failed" ? "text-ink" : "text-muted",
      )}
      title={text}
    >
      {text}
    </span>
  );
}

/* -------------------------------------------------------------------------
 * The route card: device section and network section
 * ---------------------------------------------------------------------- */

const COVERAGE_KEYS = ["tcp", "dns", "udp"] as const;

/**
 * Where a device's traffic goes: the state (pending until the device starts,
 * active, or failed), and which traffic the route carries and which goes
 * direct, each with the reason. The button opens the picker.
 */
export function DeviceRouteCard({
  device,
  labelled = true,
}: {
  device: Device;
  /** Name the row "Route". Off on the Route screen, whose title says it. */
  labelled?: boolean;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { live, route, state } = useRouteOf(device);
  const running = isActiveStatus(device.status);

  const sentence =
    state === "pending" && running
      ? t("routes.device.state.pendingRunning")
      : t(`routes.device.state.${route ? state : "direct"}`);
  const name = route?.name ?? t("routes.device.direct");

  return (
    <div className="flex flex-col gap-3">
      {labelled ? (
        <div className="flex items-baseline justify-between gap-3">
          <span className="text-ink shrink-0 text-base">
            {t("routes.device.title")}
          </span>
          <span className="text-ink min-w-0 truncate text-sm" title={name}>
            {name}
          </span>
        </div>
      ) : (
        <p className="text-ink truncate text-base" title={name}>
          {name}
        </p>
      )}

      <div className="flex items-start gap-2.5">
        <span className="text-ink mt-0.5">
          <CheckMark
            form={
              !route
                ? "none"
                : state === "active"
                  ? "ok"
                  : state === "failed"
                    ? "failed"
                    : "queued"
            }
            size={13}
          />
        </span>
        <div className="flex min-w-0 flex-col gap-0.5">
          <p
            key={sentence}
            className="text-ink tick-in text-sm text-pretty"
            aria-live="polite"
          >
            {sentence}
          </p>
          {state === "failed" && live?.error ? (
            <p className="text-muted text-xs break-words text-pretty">
              {live.error}
            </p>
          ) : null}
          {route && state === "active" ? (
            <p className="font-data text-muted text-xs">
              {t("routes.detail.up")}{" "}
              <CountedBytes value={live?.bytesUp ?? 0} />
              {` · ${t("routes.detail.down")} `}
              <CountedBytes value={live?.bytesDown ?? 0} />
            </p>
          ) : null}
        </div>
      </div>

      {route && live ? <Coverage coverage={live.coverage} /> : null}

      <div className="flex flex-wrap gap-2">
        <Pill
          size="sm"
          tone="solid"
          onClick={() => push(ROUTES.pick, { device: device.id })}
        >
          {t("routes.device.change")}
        </Pill>
        {route ? (
          <Pill
            size="sm"
            onClick={() =>
              push(route.kind === "proxy" ? ROUTES.proxy : ROUTES.vpn, {
                id: route.id,
              })
            }
          >
            {t(`routes.device.open.${route.kind}`)}
          </Pill>
        ) : null}
      </div>
    </div>
  );
}

/**
 * Which traffic the route carries, said plainly, one line per kind, with the
 * reason when it does not. The mark is the form of the path: solid through
 * the route, dashed past it, struck when blocked.
 */
function Coverage({ coverage }: { coverage: RouteCoverage }) {
  const { t } = useTranslation();
  return (
    <ul aria-label={t("routes.coverage.title")} className="flex flex-col gap-2">
      {COVERAGE_KEYS.map((key) => {
        const value = coverage[key];
        const through = value === "route";
        return (
          <li key={key} className="flex items-start gap-2.5">
            <svg
              viewBox="0 0 24 12"
              className={cn(
                "mt-1 h-3 w-6 shrink-0",
                through || value === "blocked" ? "text-ink" : "text-muted",
              )}
              aria-hidden="true"
            >
              <path
                d="M1 6h22"
                stroke="currentColor"
                strokeWidth="1.5"
                strokeDasharray={through ? undefined : "3 3"}
              />
              {value === "blocked" ? (
                <path
                  d="M8 11 16 1"
                  stroke="currentColor"
                  strokeWidth="1.5"
                  strokeLinecap="round"
                />
              ) : null}
            </svg>
            <p className="min-w-0 flex-1 text-xs text-pretty">
              <span className="text-ink font-medium">
                {t(`routes.coverage.${key}`)}
              </span>{" "}
              <span className={through ? "text-ink" : "text-muted"}>
                {t(`routes.coverage.values.${key}.${value}`)}
              </span>
            </p>
          </li>
        );
      })}
    </ul>
  );
}

/**
 * The route card inside the device's launch settings, in place of the old
 * proxy field. Same rhythm as the fields around it.
 */
export function RouteField({ device }: { device: Device }) {
  return (
    <div className="flex flex-col gap-2 pt-1 pb-5">
      <DeviceRouteCard device={device} />
    </div>
  );
}

/* -------------------------------------------------------------------------
 * The picker
 * ---------------------------------------------------------------------- */

/**
 * Choose a device's route: Direct, then each proxy, then each VPN, with its
 * last check so a dead route is visible before it is chosen.
 */
export function RoutePickerScreen({ deviceId }: { deviceId: string }) {
  const { t } = useTranslation();
  const { pop, push } = useShell();
  const devices = useDevices();
  const device = devices.find((candidate) => candidate.id === deviceId);
  const egress = useEgress();
  const live = useDeviceRoute(deviceId);
  const current =
    live?.routeId ??
    egress.library?.assignments.find(
      (assignment) => assignment.deviceId === deviceId,
    )?.routeId ??
    null;
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const proxies = egress.library?.proxies ?? [];
  const vpns = egress.library?.vpns ?? [];
  const running = device ? isActiveStatus(device.status) : false;

  const choose = async (routeId: string | null) => {
    if (busy) return;
    if (routeId === current) {
      pop();
      return;
    }
    setBusy(routeId ?? "direct");
    setError(null);
    try {
      const next = await assignRoute(deviceId, routeId);
      const name = findRoute(egress.library, routeId)?.name;
      showSuccessToast(
        name
          ? t("routes.pick.doneRoute", { name })
          : t("routes.pick.doneDirect"),
        next.state === "pending" ? t("routes.pick.pendingNote") : undefined,
      );
      pop();
    } catch (failure) {
      setError(messageOf(failure));
      showErrorToast(t("routes.pick.failed"), messageOf(failure));
    } finally {
      setBusy(null);
    }
  };

  return (
    <Screen
      title={t("routes.pick.title")}
      subtitle={device?.display_name ?? deviceId}
    >
      {error ? (
        <div className="px-5 pb-4">
          <Failed title={t("routes.pick.failed")} detail={error} />
        </div>
      ) : null}

      <Group
        footer={
          running ? t("routes.pick.footerRunning") : t("routes.pick.footer")
        }
      >
        <PickRow
          label={t("routes.device.direct")}
          description={t("routes.pick.directBody")}
          form="none"
          selected={current === null}
          busy={busy === "direct"}
          disabled={busy !== null}
          onPress={() => void choose(null)}
        />
      </Group>

      <Group title={t("routes.list.proxy.title")}>
        {proxies.length === 0 ? (
          <Row
            icon={<Plus className="size-5" />}
            label={t("routes.pick.addProxy")}
            description={t("routes.pick.noProxies")}
            onPress={() => push(ROUTES.add, { back: "1" })}
          />
        ) : (
          proxies.map((route) => (
            <RoutePickRow
              key={route.id}
              route={route}
              selected={current === route.id}
              busy={busy === route.id}
              disabled={busy !== null}
              onPress={() => void choose(route.id)}
            />
          ))
        )}
      </Group>

      <Group title={t("routes.list.vpn.title")}>
        {vpns.length === 0 ? (
          <Row
            icon={<Download className="size-5" />}
            label={t("routes.pick.addVpn")}
            description={t("routes.pick.noVpns")}
            onPress={() => push(ROUTES.import, { kind: "vpn" })}
          />
        ) : (
          vpns.map((route) => (
            <RoutePickRow
              key={route.id}
              route={route}
              selected={current === route.id}
              busy={busy === route.id}
              disabled={busy !== null}
              onPress={() => void choose(route.id)}
            />
          ))
        )}
      </Group>

      <div className="px-5 pb-6">
        <Note>{t("routes.pick.blockNote")}</Note>
      </div>
    </Screen>
  );
}

function RoutePickRow({
  route,
  selected,
  busy,
  disabled,
  onPress,
}: {
  route: RouteEntry;
  selected: boolean;
  busy: boolean;
  disabled: boolean;
  onPress: () => void;
}) {
  const { t } = useTranslation();
  const egress = useEgress();
  const checking = egress.checking.has(route.id);
  const check = route.lastCheck;
  return (
    <PickRow
      label={route.name}
      description={
        <span className="font-data">{`${PROTOCOL_NAME[route.protocol]} · ${addressOf(route)}`}</span>
      }
      detail={checking ? t("routes.check.running") : checkReadout(check, t)}
      dataDetail={Boolean(check?.ok) && !checking}
      form={checkForm(check, checking, false)}
      selected={selected}
      busy={busy}
      disabled={disabled}
      onPress={onPress}
    />
  );
}

function PickRow({
  label,
  description,
  detail,
  dataDetail = false,
  form,
  selected,
  busy,
  disabled,
  onPress,
}: {
  label: string;
  description: React.ReactNode;
  detail?: string;
  dataDetail?: boolean;
  form: ReturnType<typeof checkForm>;
  selected: boolean;
  busy: boolean;
  disabled: boolean;
  onPress: () => void;
}) {
  return (
    <button
      type="button"
      data-pressable
      aria-current={selected ? "true" : undefined}
      aria-busy={busy || undefined}
      disabled={disabled && !busy}
      onClick={onPress}
      className="group-row flex min-h-14 w-full items-center gap-3 px-4 py-2.5 text-left disabled:opacity-(--disabled)"
    >
      <span className="text-ink grid size-7 shrink-0 place-items-center">
        <CheckMark form={busy ? "queued" : form} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="text-ink block truncate text-base leading-5">
          {label}
        </span>
        <span className="text-muted mt-0.5 block truncate text-xs">
          {description}
        </span>
      </span>
      {detail ? (
        <span
          className={cn(
            "max-w-[34%] shrink-0 truncate text-right text-xs",
            dataDetail ? "font-data text-ink" : "text-muted",
          )}
        >
          {detail}
        </span>
      ) : null}
      <span className="grid size-5 shrink-0 place-items-center">
        {selected ? <Check className="text-ink tick-in size-5" /> : null}
      </span>
    </button>
  );
}
