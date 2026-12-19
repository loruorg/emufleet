"use client";

/**
 * Two inspector sections: the port mappings, and the settings a start applies.
 *
 * The three kinds of port mapping are the thing users get wrong, so they are
 * never merged into one list of numbers. Each row says which kind it is, and
 * the add form states the DIRECTION of the kind you picked - including the one
 * answer people actually come here for: `adb reverse` is the only one that lets
 * an app inside the emulator reach a dev server running on this computer.
 *
 * The direction is also drawn: a mark whose travelling dot runs from this
 * computer to the device, or from the device back, depending on the kind. It
 * moves because the direction is the information.
 */

import { invoke } from "@tauri-apps/api/core";
import { save as saveDialog } from "@tauri-apps/plugin-dialog";
import type { TFunction } from "i18next";
import { motion } from "motion/react";
import { useCallback, useEffect, useState } from "react";

import { ConfirmSheet } from "@/components/connect/confirm-sheet";
import { Close, Plus } from "@/components/icons";
import { RouteField } from "@/components/routes/device-route";
import { reasonOf } from "@/components/settings/errors";
import {
  CommitField,
  Empty,
  Failed,
  Field,
  Note,
  QuietAction,
  Segmented,
  Waiting,
} from "@/components/settings/primitives";
import { createKeyedStore } from "@/components/settings/signals";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";
import { Button } from "@/components/ui/button";
import { formatBytes, formatStamp, NO_VALUE } from "@/lib/format";
import { invokeList } from "@/lib/ipc";
import { useChangeFlash, useReveal, useTransitionFor } from "@/lib/motion";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type {
  AdbMappings,
  CaptureMode,
  CaptureStatus,
  DnsOutcome,
  LaunchPlan,
  MappingKind,
  RedirectRule,
} from "@/types/nettools";

interface PortsSummary {
  redirects: number;
  forwards: number;
  reverses: number;
}

const portSummaries = createKeyedStore<PortsSummary>();
const planSummaries = createKeyedStore<LaunchPlan>();

export function useNetworkSections(t: TFunction) {
  inspectorSections.useRegister(
    [
      {
        id: "settings.ports",
        order: SECTION_BAND.advanced + 1,
        title: t("settings.net.title"),
        summary: (device) => <PortsSummaryRow device={device} t={t} />,
        render: (device) => <PortsBody device={device} t={t} />,
      },
      {
        id: "settings.launch",
        order: SECTION_BAND.advanced + 2,
        title: t("settings.net.planTitle"),
        summary: (device) => <PlanSummaryRow device={device} />,
        render: (device) => <PlanBody device={device} t={t} />,
      },
    ],
    [t],
  );
}

/* -------------------------------------------------------------------------
 * Port mappings
 * ---------------------------------------------------------------------- */

function PortsSummaryRow({ device, t }: { device: Device; t: TFunction }) {
  const summary = portSummaries.useValue(device.id);
  const total = summary
    ? summary.redirects + summary.forwards + summary.reverses
    : null;
  const fresh = useChangeFlash(total);

  if (total === null) return <span className="text-muted">{NO_VALUE}</span>;

  return (
    <span
      className={cn(
        "transition-colors duration-200",
        fresh ? "text-ink" : "text-muted",
      )}
      title={`${summary?.redirects} ${t("settings.net.redirect")} · ${summary?.forwards} ${t("settings.net.forward")} · ${summary?.reverses} ${t("settings.net.reverse")}`}
    >
      {total}
    </span>
  );
}

function PortsBody({ device, t }: { device: Device; t: TFunction }) {
  const running = device.status === "running";
  const [redirects, setRedirects] = useState<RedirectRule[] | null>(null);
  const [mappings, setMappings] = useState<AdbMappings | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [kind, setKind] = useState<MappingKind>("adbReverse");

  const load = useCallback(async () => {
    if (!running) return;
    setLoading(true);
    setError(null);
    try {
      const [rules, adb] = await Promise.all([
        invokeList<RedirectRule>("list_redirects", { deviceId: device.id }),
        invoke<AdbMappings>("list_forwards", { deviceId: device.id }),
      ]);
      setRedirects(rules);
      setMappings(adb);
      portSummaries.set(device.id, {
        redirects: rules.length,
        forwards: adb.forwards.length,
        reverses: adb.reverses.length,
      });
    } catch (reason) {
      setError(reasonOf(reason));
    } finally {
      setLoading(false);
    }
  }, [device.id, running]);

  useEffect(() => {
    void load();
  }, [load]);

  if (!running) {
    return (
      <Empty>
        {t("settings.state.notRunning", { name: device.display_name })}
      </Empty>
    );
  }
  if (error) {
    return (
      <Failed
        title={t("settings.net.failed")}
        detail={error}
        action={t("settings.state.retry")}
        onAction={() => void load()}
      />
    );
  }
  if (!redirects || !mappings) {
    return <Waiting>{t("settings.net.reading")}</Waiting>;
  }

  const rows = [
    ...redirects.map((rule) => ({
      kind: "emulatorRedirect" as MappingKind,
      hostPort: rule.hostPort,
      guestPort: rule.guestPort,
      key: `redir-${rule.protocol}-${rule.hostPort}`,
      protocol: rule.protocol,
    })),
    ...mappings.forwards.map((mapping) => ({
      kind: "adbForward" as MappingKind,
      hostPort: portOf(mapping.listen, mapping.boundPort),
      guestPort: portOf(mapping.connect, null),
      key: `fwd-${mapping.listen}`,
      protocol: "tcp" as const,
    })),
    ...mappings.reverses.map((mapping) => ({
      kind: "adbReverse" as MappingKind,
      hostPort: portOf(mapping.connect, null),
      guestPort: portOf(mapping.listen, mapping.boundPort),
      key: `rev-${mapping.listen}`,
      protocol: "tcp" as const,
    })),
  ];

  return (
    <div className="flex flex-col gap-1">
      <AddMapping
        device={device}
        kind={kind}
        onKind={setKind}
        onAdded={load}
        busy={loading}
        t={t}
      />

      {rows.length === 0 ? (
        <Empty>{t("settings.net.empty")}</Empty>
      ) : (
        <ul className="mt-1 flex flex-col">
          {rows.map((row, index) => (
            <MappingRow
              key={row.key}
              index={index}
              device={device}
              kind={row.kind}
              hostPort={row.hostPort}
              guestPort={row.guestPort}
              protocol={row.protocol}
              onRemoved={load}
              t={t}
            />
          ))}
        </ul>
      )}
    </div>
  );
}

/** The port out of an adb socket string such as `tcp:8080`. */
function portOf(socket: string, bound: number | null): number {
  if (bound !== null && bound !== 0) return bound;
  const match = /(\d+)\s*$/.exec(socket);
  return match ? Number(match[1]) : 0;
}

function AddMapping({
  device,
  kind,
  onKind,
  onAdded,
  busy,
  t,
}: {
  device: Device;
  kind: MappingKind;
  onKind: (kind: MappingKind) => void;
  onAdded: () => Promise<void>;
  busy: boolean;
  t: TFunction;
}) {
  const [host, setHost] = useState("");
  const [guest, setGuest] = useState("");
  const [problem, setProblem] = useState<string | null>(null);
  const [working, setWorking] = useState(false);
  const reveal = useReveal({ y: 3 });
  const transition = useTransitionFor("state");

  const submit = useCallback(async () => {
    const hostPort = Number(host);
    const guestPort = Number(guest);
    if (!isPort(hostPort) || !isPort(guestPort)) {
      setProblem(t("settings.net.portInvalid"));
      return;
    }
    setProblem(null);
    setWorking(true);
    try {
      if (kind === "emulatorRedirect") {
        await invoke("add_redirect", {
          deviceId: device.id,
          protocol: "tcp",
          hostPort,
          guestPort,
        });
      } else if (kind === "adbForward") {
        await invoke("add_forward", {
          deviceId: device.id,
          hostPort,
          guestPort,
        });
      } else {
        await invoke("add_reverse", {
          deviceId: device.id,
          guestPort,
          hostPort,
        });
      }
      setHost("");
      setGuest("");
      await onAdded();
    } catch (reason) {
      setProblem(reasonOf(reason));
      showErrorToast(t("settings.net.addFailed"), reasonOf(reason));
    } finally {
      setWorking(false);
    }
  }, [device.id, guest, host, kind, onAdded, t]);

  return (
    <div className="flex flex-col gap-2.5 pb-5">
      <Segmented<MappingKind>
        label={t("settings.net.title")}
        value={kind}
        // The short words fit three to a phone-width track; the direction
        // line under it carries the full meaning.
        options={[
          { value: "emulatorRedirect", label: t("settings.net.redirectShort") },
          { value: "adbForward", label: t("settings.net.forwardShort") },
          { value: "adbReverse", label: t("settings.net.reverseShort") },
        ]}
        onChange={onKind}
        layoutId="emufleet-settings-mapping-kind"
      />

      <div className="flex items-center gap-2">
        <DirectionMark reversed={kind === "adbReverse"} />
        <motion.span
          key={kind}
          initial={reveal.initial}
          animate={reveal.animate}
          transition={transition}
          className="text-muted min-w-0 flex-1 text-xs"
        >
          {kind === "adbReverse"
            ? t("settings.net.reverseDirection")
            : kind === "adbForward"
              ? t("settings.net.forwardDirection")
              : t("settings.net.redirectDirection")}
        </motion.span>
      </div>

      <form
        className="flex items-center gap-2"
        onSubmit={(event) => {
          event.preventDefault();
          void submit();
        }}
      >
        <label className="sr-only" htmlFor="net-host-port">
          {t("settings.net.hostPort")}
        </label>
        <input
          id="net-host-port"
          inputMode="numeric"
          value={host}
          onChange={(event) => setHost(event.target.value)}
          placeholder={t("settings.net.hostPort")}
          className={FIELD}
        />
        <label className="sr-only" htmlFor="net-guest-port">
          {t("settings.net.guestPort")}
        </label>
        <input
          id="net-guest-port"
          inputMode="numeric"
          value={guest}
          onChange={(event) => setGuest(event.target.value)}
          placeholder={t("settings.net.guestPort")}
          className={FIELD}
        />
        <Button
          type="submit"
          variant="soft"
          className="h-11 shrink-0 px-4"
          disabled={working || busy}
          aria-busy={working || undefined}
        >
          <Plus className="size-4" />
          {t("settings.net.add")}
        </Button>
      </form>

      {problem ? <Note tone="var(--error-ink)">{problem}</Note> : null}
      <Note>
        {kind === "adbReverse"
          ? t("settings.net.reverseNote")
          : kind === "adbForward"
            ? t("settings.net.forwardNote")
            : t("settings.net.redirectNote")}
      </Note>
    </div>
  );
}

const FIELD = [
  "bg-sunken text-ink placeholder:text-muted font-data h-11 w-full min-w-0",
  "rounded-md px-3 text-sm outline-none",
  "focus:shadow-[inset_0_0_0_1.5px_var(--muted)]",
].join(" ");

function isPort(value: number): boolean {
  return Number.isInteger(value) && value > 0 && value <= 65535;
}

/**
 * Which way the traffic runs, drawn.
 *
 * Two chamfered posts (this computer and the device) and a dot that travels
 * between them in the direction of the mapping. This shows the difference
 * between `forward` and `reverse`. The dot rests at its destination. The loop
 * is CSS (`.port-travel`): it stops for reduced motion and pauses when the
 * screen is covered, the tab is not in front or the window is hidden.
 */
function DirectionMark({ reversed }: { reversed: boolean }) {
  return (
    <svg
      width="34"
      height="10"
      viewBox="0 0 34 10"
      aria-hidden="true"
      focusable="false"
      className="shrink-0"
    >
      <path
        d="M1.6 1H6v8H0V2.6L1.6 1Z"
        fill="none"
        stroke="var(--muted)"
        strokeWidth="1.1"
      />
      <path
        d="M29.6 1H34v8h-6V2.6L29.6 1Z"
        fill="none"
        stroke="var(--muted)"
        strokeWidth="1.1"
      />
      <path d="M8 5h18" stroke="var(--track)" strokeWidth="1.1" />
      <rect
        // A new key restarts the run from the other post.
        key={reversed ? "reverse" : "forward"}
        x={reversed ? 2 : 26}
        y="3.4"
        width="3.2"
        height="3.2"
        fill="var(--muted)"
        data-reversed={reversed}
        className="port-travel"
      />
    </svg>
  );
}

function MappingRow({
  index,
  device,
  kind,
  hostPort,
  guestPort,
  protocol,
  onRemoved,
  t,
}: {
  index: number;
  device: Device;
  kind: MappingKind;
  hostPort: number;
  guestPort: number;
  protocol: string;
  onRemoved: () => Promise<void>;
  t: TFunction;
}) {
  const [working, setWorking] = useState(false);
  const reveal = useReveal({ y: 4 });
  const transition = useTransitionFor("state");

  // The row's kind column is 64px, and "Emulator redirect" only ever fit there
  // with an ellipsis through it. The short word is exact and distinct; the
  // whole name stays on the row's title.
  const label =
    kind === "emulatorRedirect"
      ? t("settings.net.redirectShort")
      : kind === "adbForward"
        ? t("settings.net.forwardShort")
        : t("settings.net.reverseShort");
  const kindName =
    kind === "emulatorRedirect"
      ? t("settings.net.redirect")
      : kind === "adbForward"
        ? t("settings.net.forward")
        : t("settings.net.reverse");

  const remove = useCallback(async () => {
    setWorking(true);
    try {
      if (kind === "emulatorRedirect") {
        await invoke("remove_redirect", {
          deviceId: device.id,
          protocol,
          hostPort,
        });
      } else if (kind === "adbForward") {
        await invoke("remove_forward", { deviceId: device.id, hostPort });
      } else {
        await invoke("remove_reverse", { deviceId: device.id, guestPort });
      }
      showSuccessToast(label);
      await onRemoved();
    } catch (reason) {
      showErrorToast(t("settings.net.removeFailed"), reasonOf(reason));
    } finally {
      setWorking(false);
    }
  }, [device.id, guestPort, hostPort, kind, label, onRemoved, protocol, t]);

  return (
    <motion.li
      initial={reveal.initial}
      animate={reveal.animate}
      transition={{ ...transition, delay: Math.min(index * 0.02, 0.2) }}
      className="flex min-h-11 items-center gap-3"
    >
      <span className="text-muted w-[68px] shrink-0 text-xs" title={kindName}>
        {label}
      </span>
      <span className="font-data text-ink min-w-0 flex-1 truncate text-sm">
        {kind === "adbReverse"
          ? `${guestPort} → ${hostPort}`
          : `${hostPort} → ${guestPort}`}
      </span>
      <button
        type="button"
        onClick={() => void remove()}
        disabled={working}
        aria-label={t("settings.net.remove", {
          label: `${kindName} ${hostPort}`,
        })}
        title={t("settings.net.remove", { label: `${kindName} ${hostPort}` })}
        className="pill text-muted hover:bg-raised hover:text-ink grid size-9 shrink-0 cursor-pointer place-items-center rounded-full outline-none disabled:opacity-(--disabled)"
      >
        <Close className="size-4" />
      </button>
    </motion.li>
  );
}

/* -------------------------------------------------------------------------
 * What the next start applies: route, DNS, capture
 * ---------------------------------------------------------------------- */

function PlanSummaryRow({ device }: { device: Device }) {
  const plan = planSummaries.useValue(device.id);
  const fresh = useChangeFlash(plan?.flags.length ?? null);

  if (!plan) return <span className="text-muted">{NO_VALUE}</span>;

  return (
    <span
      className={cn(
        "transition-colors duration-200",
        plan.restartRequired
          ? "text-[color:var(--booting-ink)]"
          : fresh
            ? "text-ink"
            : "text-muted",
      )}
      title={plan.flags.join(" ")}
    >
      {plan.flags.length}
    </span>
  );
}

/** How often a running capture's count and size are read again. */
const CAPTURE_POLL_MS = 2000;

function PlanBody({ device, t }: { device: Device; t: TFunction }) {
  const [plan, setPlan] = useState<LaunchPlan | null>(null);
  const [capture, setCapture] = useState<CaptureStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [mode, setMode] = useState<CaptureMode>("live");
  const [chosen, setChosen] = useState("");
  const [working, setWorking] = useState(false);
  const [confirmReset, setConfirmReset] = useState(false);

  const load = useCallback(async () => {
    setError(null);
    try {
      const [next, status] = await Promise.all([
        invoke<LaunchPlan>("launch_settings", { deviceId: device.id }),
        invoke<CaptureStatus>("capture_status", { deviceId: device.id }),
      ]);
      setPlan(next);
      setCapture(status);
      planSummaries.set(device.id, next);
    } catch (reason) {
      setError(reasonOf(reason));
    }
  }, [device.id]);

  useEffect(() => {
    void load();
  }, [load]);

  // A new capture goes to a fresh file in the captures folder unless the
  // user chooses another.
  useEffect(() => {
    void invoke<string>("default_capture_file", { deviceId: device.id })
      .then(setChosen)
      .catch(() => {});
  }, [device.id]);

  // The packet count and size move while a capture runs.
  const capturing = Boolean(capture?.live || capture?.fromBootActive);
  useEffect(() => {
    if (!capturing) return;
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") return;
      void invoke<CaptureStatus>("capture_status", { deviceId: device.id })
        .then(setCapture)
        .catch(() => {});
    }, CAPTURE_POLL_MS);
    return () => window.clearInterval(timer);
  }, [capturing, device.id]);

  const chooseFile = useCallback(async () => {
    const path = await saveDialog({
      defaultPath: chosen || undefined,
      filters: [{ name: "pcap", extensions: ["pcap"] }],
    });
    if (path) setChosen(path);
  }, [chosen]);

  const setDns = useCallback(
    async (value: string) => {
      setWorking(true);
      try {
        const outcome = await invoke<DnsOutcome>("set_dns", {
          deviceId: device.id,
          servers: value.length === 0 ? null : value,
        });
        showSuccessToast(
          t("settings.net.dns"),
          outcome.restartRequired
            ? t("settings.net.restartRequired")
            : undefined,
        );
        await load();
      } catch (reason) {
        showErrorToast(t("settings.net.dnsFailed"), reasonOf(reason));
      } finally {
        setWorking(false);
      }
    },
    [device.id, load, t],
  );

  // What Stop would stop in the chosen mode, if anything.
  const stoppable =
    mode === "live"
      ? Boolean(capture?.live)
      : Boolean(capture?.fromBoot || capture?.fromBootActive);

  const toggleCapture = useCallback(async () => {
    setWorking(true);
    try {
      if (stoppable) {
        await invoke("stop_packet_capture", { deviceId: device.id, mode });
      } else {
        await invoke("start_packet_capture", {
          deviceId: device.id,
          file: chosen,
          mode,
        });
        // The next capture gets a file of its own.
        void invoke<string>("default_capture_file", { deviceId: device.id })
          .then(setChosen)
          .catch(() => {});
      }
      await load();
    } catch (reason) {
      showErrorToast(t("settings.net.captureFailed"), reasonOf(reason));
    } finally {
      setWorking(false);
    }
  }, [stoppable, chosen, device.id, load, mode, t]);

  const reset = useCallback(async () => {
    setWorking(true);
    try {
      await invoke<LaunchPlan>("reset_network_settings", {
        deviceId: device.id,
      });
      showSuccessToast(t("settings.net.resetDone"));
      await load();
    } catch (reason) {
      showErrorToast(t("settings.net.resetFailed"), reasonOf(reason));
    } finally {
      setWorking(false);
    }
  }, [device.id, load, t]);

  if (error) {
    return (
      <Failed
        title={t("settings.net.failed")}
        detail={error}
        action={t("settings.state.retry")}
        onAction={() => void load()}
      />
    );
  }
  if (!plan) return <Waiting>{t("settings.net.reading")}</Waiting>;

  const live = capture?.live ?? null;
  const file = capture?.file ?? null;
  const shownFile = stoppable
    ? (live?.file.path ?? file?.path ?? capture?.fromBoot?.path ?? chosen)
    : chosen;

  return (
    <div className="flex flex-col">
      {plan.settingsWarning ? (
        <Note tone="var(--booting-ink)">{plan.settingsWarning}</Note>
      ) : null}

      <RouteField device={device} />

      <Field
        label={t("settings.net.dns")}
        value={plan.dns ?? t("settings.state.unset")}
        valueTone={plan.dns ? "var(--ink)" : "var(--muted)"}
        note={<Note>{t("settings.net.dnsNote")}</Note>}
      >
        <CommitField
          label={t("settings.net.dns")}
          value={plan.dns ?? ""}
          placeholder={t("settings.net.dnsPlaceholder")}
          action={t("settings.state.apply")}
          busy={working}
          onCommit={(value) => void setDns(value)}
        />
      </Field>

      <Field
        label={t("settings.net.capture")}
        value={
          live
            ? t("settings.net.captureRunning", {
                time: formatStamp(live.startedAt),
              })
            : capture?.fromBootActive
              ? t("settings.net.captureBootRunning")
              : capture?.fromBoot
                ? t("settings.net.captureBootSaved")
                : t("settings.net.captureIdle")
        }
        valueTone={capturing ? "var(--running-ink)" : "var(--muted)"}
        note={
          <>
            {file?.headerOnly ? (
              <Note tone="var(--booting-ink)">
                {t("settings.net.captureHeaderOnly")}
              </Note>
            ) : null}
            {file?.exists && file.packets !== null ? (
              <Note>
                {t("settings.net.capturePackets", { count: file.packets })}
                {` · ${formatBytes(file.bytes)}`}
              </Note>
            ) : null}
            <Note>
              {t("settings.net.captureLimit", {
                size: formatBytes(capture?.limitBytes ?? 0),
              })}
            </Note>
          </>
        }
      >
        <div className="flex flex-col gap-2">
          <Segmented<CaptureMode>
            label={t("settings.net.capture")}
            value={mode}
            options={[
              { value: "live", label: t("settings.net.captureLive") },
              { value: "fromBoot", label: t("settings.net.captureBoot") },
            ]}
            onChange={setMode}
            layoutId="emufleet-settings-capture-mode"
          />
          <p
            className="font-data text-muted text-xs [overflow-wrap:anywhere]"
            title={shownFile}
          >
            {shownFile || NO_VALUE}
          </p>
          <div className="flex flex-wrap gap-2">
            <Button
              size="sm"
              variant={stoppable ? "soft" : "solid"}
              disabled={
                working ||
                (!stoppable && !chosen) ||
                (mode === "live" &&
                  !stoppable &&
                  capture?.deviceRunning === false)
              }
              aria-busy={working || undefined}
              onClick={() => void toggleCapture()}
            >
              {stoppable
                ? t("settings.net.captureStop")
                : t("settings.net.captureStart")}
            </Button>
            {stoppable ? null : (
              <Button
                size="sm"
                variant="quiet"
                disabled={working}
                onClick={() => void chooseFile()}
              >
                {t("settings.net.captureChoose")}
              </Button>
            )}
          </div>
        </div>
      </Field>

      <div className="flex flex-col gap-2 pt-3.5 pb-1">
        {plan.flags.length > 0 ? (
          <p className="text-muted font-data text-xs break-words">
            {plan.flags.join(" ")}
          </p>
        ) : null}
        {plan.restartRequired ? (
          <p className="text-xs" style={{ color: "var(--booting-ink)" }}>
            {t("settings.net.restartRequired")}
          </p>
        ) : null}
        <div>
          <QuietAction
            onClick={() => setConfirmReset(true)}
            disabled={working}
            tone="danger"
            className="-ml-3.5"
          >
            {t("settings.net.reset")}
          </QuietAction>
        </div>
      </div>
      <ConfirmSheet
        open={confirmReset}
        title={t("settings.net.resetConfirm.title")}
        body={t("settings.net.resetConfirm.body")}
        action={t("settings.net.resetConfirm.action")}
        busy={working}
        onClose={() => setConfirmReset(false)}
        onConfirm={() => {
          setConfirmReset(false);
          void reset();
        }}
      />
    </div>
  );
}
