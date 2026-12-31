"use client";

import { Fragment, type ReactNode, useEffect } from "react";
import { useTranslation } from "react-i18next";

import {
  askRemove,
  changeOptions,
  launchApp,
} from "@/components/compat/actions";
import { AppIcon } from "@/components/compat/app-icon";
import { useAppPhase } from "@/components/compat/app-tile";
import { problemNote } from "@/components/compat/problem-copy";
import { useLast } from "@/components/compat/use-last";
import { FolderField } from "@/components/folder/folder-field";
import { Play, Stop } from "@/components/icons";
import { useLayer } from "@/components/phone/layer";
import { Group, Pill, Row, Screen, Switch } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { useEgress } from "@/components/routes/store";
import { CopyButton, Segmented } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import {
  closeApp,
  reopenApp,
  setAppOptions,
  useCompatApp,
  useCompatLoading,
} from "@/hooks/use-compat";
import { useDevices } from "@/hooks/use-devices";
import { formatBytes } from "@/lib/format";
import type {
  CompatApp,
  CompatNetwork,
  CompatOptions,
  CompatTarget,
} from "@/types/compat";

/** The stack screen of one app, with its id as `id`. */
export const APP_SCREEN = "compat.app";

const THEMES = ["system", "light", "dark"] as const;

export function AppScreen({ id }: { id: string }) {
  const live = useCompatApp(id);
  const loading = useCompatLoading();
  const { pop, stacks } = useShell();
  const { depth } = useLayer();
  // It stays drawn while the screen of a removed app slides away.
  const app = useLast(live);
  const onTop = stacks.apps.length === depth;

  useEffect(() => {
    if (!live && !loading && onTop) pop();
  }, [live, loading, onTop, pop]);

  return app ? <Details app={app} /> : null;
}

function Details({ app }: { app: CompatApp }) {
  const { t } = useTranslation();
  const devices = useDevices();
  const { options } = app;
  const here = options.target.kind === "computer";
  const change = (next: Partial<CompatOptions>) => {
    void changeOptions(app, next);
  };

  return (
    <Screen title={app.name} hero={<Hero app={app} />}>
      {here ? (
        <Group>
          <FolderField
            value={options.folder}
            onChange={(folder) => setAppOptions(app.id, { folder })}
          />
        </Group>
      ) : null}

      <Group>
        {here ? (
          <>
            <Row label={t("compat.options.theme")}>
              <Segmented
                fit
                label={t("compat.options.theme")}
                value={options.theme}
                options={THEMES.map((theme) => ({
                  value: theme,
                  label: t(`compat.options.themes.${theme}`),
                }))}
                onChange={(theme) => change({ theme })}
                layoutId={`compat-theme-${app.id}`}
              />
            </Row>
            <Toggle
              label={t("compat.options.sound")}
              checked={options.sound}
              onChange={(sound) => change({ sound })}
            />
            <Toggle
              label={t("compat.options.notifications")}
              checked={options.notifications}
              onChange={(notifications) => change({ notifications })}
            />
            <Toggle
              label={t("compat.options.microphone")}
              checked={options.microphone}
              onChange={(microphone) => change({ microphone })}
            />
            <Internet
              value={options.network}
              onChange={(network) => change({ network })}
            />
          </>
        ) : null}
        {devices.length > 0 || !here ? (
          <Target
            value={options.target}
            onChange={(target) => change({ target })}
          />
        ) : null}
      </Group>

      {here ? (
        <Group>
          <Toggle
            label={t("compat.options.adb")}
            checked={options.adb}
            onChange={(adb) => change({ adb })}
          />
          {app.adbAddress ? (
            <Command text={`adb connect ${app.adbAddress}`} />
          ) : null}
        </Group>
      ) : null}

      <Group>
        <Fact label={t("compat.facts.version")}>{app.version}</Fact>
        <Fact label={t("compat.facts.package")}>
          {app.package.split(/(?<=\.)/).map((part, index) => (
            // A package name breaks after a dot.
            <Fragment key={index}>
              {part}
              <wbr />
            </Fragment>
          ))}
        </Fact>
        {app.sizeBytes === null ? null : (
          <Fact label={t("compat.facts.size")}>
            {formatBytes(app.sizeBytes)}
          </Fact>
        )}
      </Group>

      <div className="px-4 pb-6">
        <Pill
          size="lg"
          data-destructive=""
          className="bg-panel w-full"
          onClick={() => void askRemove(app)}
        >
          {t("compat.menu.remove")}
        </Pill>
      </div>

      {app.needsRestart ? <ReopenBar app={app} /> : null}
    </Screen>
  );
}

/** The icon, the name and the one action: open it, or close it. */
function Hero({ app }: { app: CompatApp }) {
  const { t } = useTranslation();
  const { openDevice } = useShell();
  const phase = useAppPhase(app);
  const open = phase === "running" || phase === "opening";

  return (
    <div className="flex flex-col items-center px-5 pt-2 pb-7 text-center">
      <AppIcon name={app.name} icon={app.icon} className="size-24" />
      <h2
        tabIndex={-1}
        data-screen-title=""
        dir="auto"
        className="font-display text-ink mt-4 line-clamp-3 max-w-full text-[1.375rem] leading-7 break-words uppercase"
      >
        {app.name}
      </h2>
      <p className="text-muted mt-1 flex min-h-5 items-center gap-2 text-sm text-pretty">
        {phase === "running" ? <StatusDot status="running" /> : null}
        {app.failure && phase === "failed"
          ? problemNote(t, app.failure)
          : phase === "stopped"
            ? null
            : t(`compat.state.${phase}`)}
      </p>
      <Pill
        tone={open || phase === "closing" ? "soft" : "solid"}
        size="lg"
        className="mt-4 min-w-44"
        disabled={phase === "closing"}
        onClick={() => {
          if (open) void closeApp(app.id);
          else launchApp(app, openDevice);
        }}
      >
        {open || phase === "closing" ? (
          <Stop className="size-5" />
        ) : (
          <Play className="size-5" />
        )}
        {open || phase === "closing"
          ? t("compat.menu.close")
          : t("compat.menu.open")}
      </Pill>
    </div>
  );
}

function Toggle({
  label,
  checked,
  onChange,
}: {
  label: string;
  checked: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <Row label={label}>
      <Switch checked={checked} onChange={onChange} label={label} />
    </Row>
  );
}

const networkKey = (network: CompatNetwork) =>
  network.kind === "route" ? `route:${network.routeId}` : network.kind;

function networkOf(key: string): CompatNetwork {
  if (key.startsWith("route:"))
    return { kind: "route", routeId: key.slice("route:".length) };
  return { kind: key === "off" ? "off" : "computer" };
}

/** On or off. With saved proxies or VPNs, also through one of them. */
function Internet({
  value,
  onChange,
}: {
  value: CompatNetwork;
  onChange: (next: CompatNetwork) => void;
}) {
  const { t } = useTranslation();
  const { library } = useEgress();
  const routes = [...(library?.proxies ?? []), ...(library?.vpns ?? [])];
  const label = t("compat.options.internet");

  if (routes.length === 0 && value.kind !== "route") {
    return (
      <Toggle
        label={label}
        checked={value.kind === "computer"}
        onChange={(on) => onChange({ kind: on ? "computer" : "off" })}
      />
    );
  }
  return (
    <Choice
      label={label}
      value={networkKey(value)}
      onChange={(key) => onChange(networkOf(key))}
      choices={[
        { key: "computer", label: t("compat.options.on") },
        { key: "off", label: t("compat.options.off") },
        ...routes.map((route) => ({
          key: `route:${route.id}`,
          label: route.name,
        })),
      ]}
      missing={t("compat.options.goneRoute")}
    />
  );
}

const targetKey = (target: CompatTarget) =>
  target.kind === "device" ? `device:${target.deviceId}` : target.kind;

function targetOf(key: string): CompatTarget {
  return key.startsWith("device:")
    ? { kind: "device", deviceId: key.slice("device:".length) }
    : { kind: "computer" };
}

function Target({
  value,
  onChange,
}: {
  value: CompatTarget;
  onChange: (next: CompatTarget) => void;
}) {
  const { t } = useTranslation();
  const devices = useDevices();
  return (
    <Choice
      label={t("compat.options.target")}
      value={targetKey(value)}
      onChange={(key) => onChange(targetOf(key))}
      choices={[
        { key: "computer", label: t("compat.options.computer") },
        ...devices.map((device) => ({
          key: `device:${device.id}`,
          label: device.display_name,
        })),
      ]}
      missing={t("compat.options.goneDevice")}
    />
  );
}

/** A row with a menu of choices at its end. */
function Choice({
  label,
  value,
  choices,
  onChange,
  missing,
}: {
  label: string;
  value: string;
  choices: { key: string; label: string }[];
  onChange: (key: string) => void;
  /** Shown when the chosen thing is not in the list any more. */
  missing: string;
}) {
  const known = choices.some((choice) => choice.key === value);
  return (
    <Row label={label}>
      <Select value={known ? value : ""} onValueChange={onChange}>
        <SelectTrigger
          size="sm"
          aria-label={label}
          className="bg-raised hover:bg-raised-hover w-auto max-w-[62%] rounded-full pl-3.5"
        >
          <SelectValue placeholder={missing} />
        </SelectTrigger>
        <SelectContent align="end">
          {choices.map((choice) => (
            <SelectItem key={choice.key} value={choice.key}>
              {choice.label}
            </SelectItem>
          ))}
        </SelectContent>
      </Select>
    </Row>
  );
}

/** A line for a terminal, to copy. */
function Command({ text }: { text: string }) {
  const { t } = useTranslation();
  return (
    <div className="flex min-h-11 items-center justify-between gap-2 py-1 pr-2 pl-4">
      <code className="font-data text-muted min-w-0 text-xs wrap-anywhere select-text">
        {text}
      </code>
      <CopyButton value={text} label={t("compat.options.copyAdb")} />
    </div>
  );
}

function Fact({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-h-11 items-baseline justify-between gap-6 px-4 py-3">
      <span className="text-muted shrink-0 text-sm">{label}</span>
      <span className="font-data text-muted min-w-0 text-right text-xs wrap-anywhere select-text">
        {children}
      </span>
    </div>
  );
}

/** Pinned over the tab bar, so a change never moves the rows under a finger. */
function ReopenBar({ app }: { app: CompatApp }) {
  const { t } = useTranslation();
  return (
    <div
      role="status"
      className="reopen-bar sticky z-10 px-4 pt-3 pb-3"
      style={{ bottom: "-1.5rem" }}
    >
      <div className="bg-float lip cast flex items-center gap-3 rounded-full py-2 pr-2 pl-5">
        <span className="text-ink min-w-0 flex-1 text-sm text-pretty">
          {t("compat.options.waits")}
        </span>
        <Pill tone="solid" size="sm" onClick={() => void reopenApp(app.id)}>
          {t("compat.options.reopen")}
        </Pill>
      </div>
    </div>
  );
}
