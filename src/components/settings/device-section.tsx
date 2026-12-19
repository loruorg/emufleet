"use client";

/**
 * Language, timezone, root, clipboard and writable /system for one device.
 *
 * A running device shows what it reports back, never the request: several of
 * the tools behind these settings exit 0 while doing nothing. A stopped
 * device shows what it starts with next time. Both show the exact flags the
 * next start passes.
 */

import { invoke } from "@tauri-apps/api/core";
import type { TFunction } from "i18next";
import { useCallback, useEffect, useState } from "react";

import {
  CommitField,
  Disclosure,
  Empty,
  Failed,
  Field,
  Note,
  ProbeRow,
  QuietAction,
  Waiting,
} from "@/components/settings/primitives";
import { createKeyedStore } from "@/components/settings/signals";
import {
  inspectorSections,
  SECTION_BAND,
} from "@/components/shell/shell-context";
import {
  type DeviceSettingsView,
  useDeviceSettings,
} from "@/hooks/use-device-settings";
import { startHeadless } from "@/hooks/use-settings";
import { NO_VALUE } from "@/lib/format";
import { useChangeFlash } from "@/lib/motion";
import { showErrorToast, showSuccessToast } from "@/lib/toast-utils";
import { cn } from "@/lib/utils";
import type { Device } from "@/types/device";
import type {
  BootState,
  DeviceSettings,
  LocaleChange,
  Probe,
  RootToggleReport,
  StoredSettings,
  TimezoneChange,
  WritableSystemState,
} from "@/types/devsettings";
import type { InputOutcome } from "@/types/stream";

/** What the closed header row shows, published by the body once it has loaded. */
interface DeviceSummary {
  locale: string | null;
  timezone: string | null;
}

const summaries = createKeyedStore<DeviceSummary>();

export function useDeviceSettingsSection(t: TFunction) {
  inspectorSections.useRegister(
    [
      {
        id: "settings.device",
        order: SECTION_BAND.advanced,
        title: t("settings.device.title"),
        summary: (device) => <DeviceSummaryRow device={device} />,
        render: (device) => <DeviceBody device={device} t={t} />,
      },
    ],
    [t],
  );
}

function DeviceSummaryRow({ device }: { device: Device }) {
  const summary = summaries.useValue(device.id);
  const text = [summary?.locale, summary?.timezone].filter(Boolean).join(" · ");
  const fresh = useChangeFlash(summary ? text : null);

  if (!text) return <span className="text-muted">{NO_VALUE}</span>;

  return (
    <span
      className={cn(
        "transition-colors duration-200",
        fresh ? "text-ink" : "text-muted",
      )}
    >
      {text}
    </span>
  );
}

function summaryOf(view: DeviceSettingsView): DeviceSummary {
  if (view.kind === "live") {
    return {
      locale: view.settings.locale.effective,
      timezone: view.settings.timezone.current,
    };
  }
  return {
    locale: view.stored.desired.locale,
    timezone: view.stored.desired.timezone,
  };
}

function DeviceBody({ device, t }: { device: Device; t: TFunction }) {
  const { view, loading, error, gate, refresh, patch } =
    useDeviceSettings(device);
  const done = useCallback(() => void refresh(), [refresh]);

  useEffect(() => {
    if (view) summaries.set(device.id, summaryOf(view));
  }, [view, device.id]);

  if (gate === "busy") {
    return (
      <Empty>{t("settings.device.busy", { name: device.display_name })}</Empty>
    );
  }
  if (gate === "failed") {
    return (
      <Failed
        title={t("settings.device.failed")}
        detail={error}
        action={t("settings.state.retry")}
        onAction={done}
      />
    );
  }
  if (!view) {
    return <Waiting>{t("settings.device.reading")}</Waiting>;
  }

  if (view.kind === "stored") {
    const { desired, launchFlags, storeWarning } = view.stored;
    return (
      <div className="flex flex-col">
        {storeWarning ? (
          <Note tone="var(--booting-ink)">{storeWarning}</Note>
        ) : null}
        <LocaleField
          device={device}
          shown={desired.locale ?? t("settings.device.imageDefault")}
          stored={desired.locale}
          note={<Note>{t("settings.device.storedNote")}</Note>}
          busy={loading}
          onDone={done}
          t={t}
        />
        <TimezoneField
          device={device}
          shown={desired.timezone ?? t("settings.device.hostZone")}
          stored={desired.timezone}
          note={<Note>{t("settings.device.storedNote")}</Note>}
          busy={loading}
          onDone={done}
          t={t}
        />
        <WritableField
          device={device}
          state={{
            requested: desired.writableSystem,
            active: false,
            detail: t("settings.device.writableNote"),
          }}
          onDone={done}
          t={t}
        />
        <StartStateField
          device={device}
          boot={desired.boot}
          live={false}
          onDone={done}
          t={t}
        />
        <LaunchFlags flags={launchFlags} t={t} />
      </div>
    );
  }

  const settings = view.settings;
  return (
    <div className="flex flex-col">
      {settings.restartRequired ? (
        <RestartBanner
          device={device}
          reasons={settings.restartReasons}
          t={t}
        />
      ) : null}

      {settings.storeWarning ? (
        <Note tone="var(--booting-ink)">{settings.storeWarning}</Note>
      ) : null}

      <LocaleField
        device={device}
        shown={settings.locale.effective}
        stored={settings.desired.locale}
        title={localeTitle(settings, t)}
        note={
          <>
            <Note>
              {settings.locale.systemRoute === "launchFlag"
                ? t("settings.device.localeLaunchFlag")
                : t("settings.device.localeRoot")}
            </Note>
            <Probes probes={settings.locale.routes} t={t} />
          </>
        }
        busy={loading}
        onDone={done}
        t={t}
      />
      <TimezoneField
        device={device}
        shown={settings.timezone.current ?? t("settings.state.unset")}
        stored={settings.desired.timezone}
        note={<Note>{t("settings.device.timezoneLive")}</Note>}
        busy={loading}
        onDone={done}
        t={t}
      />
      <RootField
        device={device}
        settings={settings}
        t={t}
        onState={(root) => patch({ root })}
      />
      <ClipboardField device={device} settings={settings} t={t} />
      <WritableField
        device={device}
        state={settings.writableSystem}
        onDone={done}
        t={t}
      />
      <StartStateField
        device={device}
        boot={settings.desired.boot}
        live
        onDone={done}
        t={t}
      />
      <LaunchFlags flags={settings.launchFlags} t={t} />
    </div>
  );
}

function localeTitle(settings: DeviceSettings, t: TFunction): string {
  return [
    settings.locale.persistSysLocale,
    settings.locale.productLocale
      ? `${settings.locale.productLocale} ${t("settings.device.localeFromImage")}`
      : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

/* -------------------------------------------------------------------------
 * Writes
 * ---------------------------------------------------------------------- */

/** One write with its toasts. The backend's own sentence is the detail. */
function useWrite(onDone: () => void) {
  const [working, setWorking] = useState(false);
  const run = useCallback(
    async (
      call: () => Promise<{ message: string }>,
      doneTitle: string,
      failedTitle: string,
    ) => {
      setWorking(true);
      try {
        const reply = await call();
        showSuccessToast(doneTitle, reply.message);
        onDone();
      } catch (reason) {
        showErrorToast(failedTitle, String(reason));
      } finally {
        setWorking(false);
      }
    },
    [onDone],
  );
  return { working, run };
}

/* -------------------------------------------------------------------------
 * Restart
 * ---------------------------------------------------------------------- */

function RestartBanner({
  device,
  reasons,
  t,
}: {
  device: Device;
  reasons: string[];
  t: TFunction;
}) {
  const [busy, setBusy] = useState(false);

  // Launch flags need a new emulator process, not a guest reboot.
  const restart = useCallback(async () => {
    setBusy(true);
    try {
      await invoke("stop_device", { id: device.id });
      await invoke("start_device", {
        id: device.id,
        headless: startHeadless(),
      });
    } catch (reason) {
      showErrorToast(t("settings.device.restartFailed"), String(reason));
    } finally {
      setBusy(false);
    }
  }, [device.id, t]);

  return (
    <div className="flex flex-col gap-1.5 pb-3.5">
      <p
        className="text-base font-medium"
        style={{ color: "var(--booting-ink)" }}
      >
        {t("settings.device.restartTitle")}
      </p>
      <ul className="flex flex-col gap-0.5">
        {reasons.map((reason) => (
          <li key={reason} className="text-muted text-xs text-pretty">
            {reason}
          </li>
        ))}
      </ul>
      <div>
        <QuietAction
          className="-ml-3.5"
          onClick={() => void restart()}
          disabled={busy}
        >
          {busy
            ? t("settings.device.restarting")
            : t("settings.device.restartAction")}
        </QuietAction>
      </div>
    </div>
  );
}

/* -------------------------------------------------------------------------
 * Language
 * ---------------------------------------------------------------------- */

function LocaleField({
  device,
  shown,
  stored,
  title,
  note,
  busy,
  onDone,
  t,
}: {
  device: Device;
  shown: string;
  stored: string | null;
  title?: string;
  note: React.ReactNode;
  busy: boolean;
  onDone: () => void;
  t: TFunction;
}) {
  const { working, run } = useWrite(onDone);
  const fresh = useChangeFlash(shown);

  const send = (locale: string | null) =>
    void run(
      () =>
        invoke<LocaleChange>("set_locale", {
          id: device.id,
          target: { scope: "system", locale },
        }),
      t("settings.device.localeSet"),
      t("settings.device.localeFailed"),
    );

  return (
    <Field
      label={t("settings.device.locale")}
      value={shown}
      valueTone={fresh ? "var(--running-ink)" : "var(--ink)"}
      valueTitle={title}
      note={note}
    >
      <CommitField
        label={t("settings.device.locale")}
        value={stored ?? ""}
        placeholder={t("settings.device.localePlaceholder")}
        action={t("settings.state.apply")}
        busy={working || busy}
        onCommit={(value) => {
          if (value.length > 0) send(value);
        }}
      />
      {stored ? (
        <div>
          <QuietAction
            className="-ml-3.5"
            onClick={() => send(null)}
            disabled={working || busy}
          >
            {t("settings.device.clearLocale")}
          </QuietAction>
        </div>
      ) : null}
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Timezone
 * ---------------------------------------------------------------------- */

function TimezoneField({
  device,
  shown,
  stored,
  note,
  busy,
  onDone,
  t,
}: {
  device: Device;
  shown: string;
  stored: string | null;
  note: React.ReactNode;
  busy: boolean;
  onDone: () => void;
  t: TFunction;
}) {
  const { working, run } = useWrite(onDone);
  const fresh = useChangeFlash(shown);
  const hostZone = Intl.DateTimeFormat().resolvedOptions().timeZone;

  const send = (timezone: string | null) =>
    void run(
      () => invoke<TimezoneChange>("set_timezone", { id: device.id, timezone }),
      t("settings.device.timezoneSet"),
      t("settings.device.timezoneFailed"),
    );

  return (
    <Field
      label={t("settings.device.timezone")}
      value={shown}
      valueTone={fresh ? "var(--running-ink)" : "var(--ink)"}
      note={note}
    >
      <CommitField
        label={t("settings.device.timezone")}
        value={stored ?? ""}
        placeholder={t("settings.device.timezonePlaceholder")}
        action={t("settings.state.apply")}
        busy={working || busy}
        onCommit={(value) => {
          if (value.length > 0) send(value);
        }}
      />
      <div className="flex flex-wrap">
        {hostZone && hostZone !== stored ? (
          <QuietAction
            className="-ml-3.5"
            onClick={() => send(hostZone)}
            disabled={working || busy}
            title={hostZone}
          >
            {t("settings.device.timezoneHost")}
          </QuietAction>
        ) : null}
        {stored ? (
          <QuietAction
            className="-ml-3.5"
            onClick={() => send(null)}
            disabled={working || busy}
          >
            {t("settings.device.clearTimezone")}
          </QuietAction>
        ) : null}
      </div>
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Root
 * ---------------------------------------------------------------------- */

function RootField({
  device,
  settings,
  t,
  onState,
}: {
  device: Device;
  settings: DeviceSettings;
  t: TFunction;
  onState: (root: DeviceSettings["root"]) => void;
}) {
  const [working, setWorking] = useState(false);
  const root = settings.root;

  const toggle = useCallback(
    async (enabled: boolean) => {
      setWorking(true);
      try {
        const report = await invoke<RootToggleReport>("toggle_root", {
          id: device.id,
          enabled,
        });
        onState(report.state);
        showSuccessToast(t("settings.device.root"), report.message);
      } catch (reason) {
        showErrorToast(t("settings.device.rootFailed"), String(reason));
      } finally {
        setWorking(false);
      }
    },
    [device.id, onState, t],
  );

  return (
    <Field
      label={t("settings.device.root")}
      value={
        root.isRoot ? t("settings.device.rootOn") : t("settings.device.rootOff")
      }
      valueTone={root.isRoot ? "var(--running-ink)" : "var(--muted)"}
      note={
        <>
          <Note>
            {root.permanentRefusal
              ? t("settings.device.rootRefusedBody")
              : root.explanation}
          </Note>
          <p className="text-muted font-data mt-1 text-micro break-words">
            {t("settings.device.rootBuild")}: {root.buildType ?? "?"} ·{" "}
            {root.buildTags ?? "?"} · ro.debuggable={root.debuggable ?? "?"}
          </p>
        </>
      }
    >
      {root.permanentRefusal ? (
        <p className="text-xs" style={{ color: "var(--error-ink)" }}>
          {t("settings.device.rootRefused")}
        </p>
      ) : root.canAttempt || root.isRoot ? (
        <div>
          <QuietAction
            className="-ml-3.5"
            onClick={() => void toggle(!root.isRoot)}
            disabled={working}
          >
            {working
              ? t("settings.device.rootWorking")
              : root.isRoot
                ? t("settings.device.rootDisable")
                : t("settings.device.rootEnable")}
          </QuietAction>
        </div>
      ) : null}
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Clipboard and typing
 * ---------------------------------------------------------------------- */

function ClipboardField({
  device,
  settings,
  t,
}: {
  device: Device;
  settings: DeviceSettings;
  t: TFunction;
}) {
  const [working, setWorking] = useState(false);

  // The live screen's input queue: it types any character, in order with
  // the keys and taps sent from the screen.
  const type = useCallback(
    async (text: string) => {
      if (text.length === 0) return;
      setWorking(true);
      try {
        await invoke<InputOutcome>("send_text", { deviceId: device.id, text });
        showSuccessToast(
          t("settings.device.typed", { count: [...text].length }),
        );
      } catch (reason) {
        showErrorToast(t("settings.device.typeFailed"), String(reason));
      } finally {
        setWorking(false);
      }
    },
    [device.id, t],
  );

  return (
    <Field
      label={t("settings.device.clipboard")}
      value={
        settings.clipboard.readSupported || settings.clipboard.writeSupported
          ? t("settings.state.on")
          : t("settings.state.off")
      }
      valueTone="var(--muted)"
      note={
        <>
          <Note>{t("settings.device.clipboardBlocked")}</Note>
          <Probes probes={settings.clipboard.routes} t={t} />
        </>
      }
    >
      <CommitField
        label={t("settings.device.typeLabel")}
        value=""
        placeholder={t("settings.device.typePlaceholder")}
        action={t("settings.device.typeAction")}
        busy={working}
        onCommit={(value) => void type(value)}
      />
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Writable system
 * ---------------------------------------------------------------------- */

function WritableField({
  device,
  state,
  onDone,
  t,
}: {
  device: Device;
  state: WritableSystemState;
  onDone: () => void;
  t: TFunction;
}) {
  const { working, run } = useWrite(onDone);

  const toggle = () =>
    void run(
      async () => {
        const next = await invoke<WritableSystemState>("set_writable_system", {
          id: device.id,
          enabled: !state.requested,
        });
        return { message: next.detail };
      },
      t("settings.device.writableSystem"),
      t("settings.device.writableFailed"),
    );

  return (
    <Field
      label={t("settings.device.writableSystem")}
      value={
        state.active
          ? t("settings.device.writableActive")
          : state.requested
            ? t("settings.device.writableRequested")
            : t("settings.state.off")
      }
      valueTone={state.active ? "var(--running-ink)" : "var(--muted)"}
      note={<Note>{state.detail}</Note>}
    >
      <div>
        <QuietAction className="-ml-3.5" onClick={toggle} disabled={working}>
          {state.requested
            ? t("settings.device.writableStop")
            : t("settings.device.writableAsk")}
        </QuietAction>
      </div>
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Start state
 * ---------------------------------------------------------------------- */

/** `42% · charger off · edge · 48.8566, 2.3522`, or null when nothing is kept. */
function describeBoot(boot: BootState, t: TFunction): string | null {
  const parts: string[] = [];
  if (boot.battery?.capacity != null) {
    parts.push(`${boot.battery.capacity}%`);
  }
  if (boot.battery?.acOnline != null) {
    parts.push(
      boot.battery.acOnline
        ? t("settings.device.bootCharger")
        : t("settings.device.bootNoCharger"),
    );
  }
  const speed = boot.link?.speed;
  if (speed) {
    parts.push(
      speed.kind === "profile"
        ? speed.profile
        : t("settings.device.bootCustomLink"),
    );
  }
  if (boot.pin) {
    parts.push(
      `${boot.pin.latitude.toFixed(4)}, ${boot.pin.longitude.toFixed(4)}`,
    );
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

function StartStateField({
  device,
  boot,
  live,
  onDone,
  t,
}: {
  device: Device;
  boot: BootState;
  live: boolean;
  onDone: () => void;
  t: TFunction;
}) {
  const [working, setWorking] = useState(false);
  const summary = describeBoot(boot, t);

  const send = useCallback(
    async (command: "save_boot_state" | "clear_boot_state") => {
      setWorking(true);
      try {
        await invoke<StoredSettings>(command, { id: device.id });
        showSuccessToast(
          command === "save_boot_state"
            ? t("settings.device.bootSaved")
            : t("settings.device.bootCleared"),
        );
        onDone();
      } catch (reason) {
        showErrorToast(t("settings.device.bootFailed"), String(reason));
      } finally {
        setWorking(false);
      }
    },
    [device.id, onDone, t],
  );

  return (
    <Field
      label={t("settings.device.bootTitle")}
      value={summary ?? t("settings.state.unset")}
      valueTone={summary ? "var(--ink)" : "var(--muted)"}
      note={
        <Note>
          {live
            ? t("settings.device.bootNote")
            : t("settings.device.bootStoppedNote")}
        </Note>
      }
    >
      <div className="flex flex-wrap">
        {live ? (
          <QuietAction
            className="-ml-3.5"
            onClick={() => void send("save_boot_state")}
            disabled={working}
          >
            {t("settings.device.bootSave")}
          </QuietAction>
        ) : null}
        {summary ? (
          <QuietAction
            className="-ml-3.5"
            onClick={() => void send("clear_boot_state")}
            disabled={working}
          >
            {t("settings.device.bootClear")}
          </QuietAction>
        ) : null}
      </div>
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Next start
 * ---------------------------------------------------------------------- */

function LaunchFlags({ flags, t }: { flags: string[]; t: TFunction }) {
  return (
    <Field label={t("settings.device.launchFlags")}>
      <p className="text-muted font-data text-xs break-words">
        {flags.length > 0 ? flags.join(" ") : t("settings.device.noFlags")}
      </p>
    </Field>
  );
}

/* -------------------------------------------------------------------------
 * Evidence
 * ---------------------------------------------------------------------- */

function Probes({ probes, t }: { probes: Probe[]; t: TFunction }) {
  if (probes.length === 0) return null;
  return (
    <Disclosure
      label={t("settings.device.probes")}
      hideLabel={t("settings.device.probesHide")}
    >
      <div className="flex flex-col">
        {probes.map((probe) => (
          <ProbeRow
            key={probe.command}
            command={probe.command}
            answer={probe.answer}
            usable={probe.usable}
            usableLabel={t("settings.device.probeUsable")}
            unusableLabel={t("settings.device.probeUnusable")}
          />
        ))}
      </div>
    </Disclosure>
  );
}
