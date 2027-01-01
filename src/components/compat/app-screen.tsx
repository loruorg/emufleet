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
import { ReopenBar } from "@/components/compat/reopen-bar";
import { useLast } from "@/components/compat/use-last";
import { FolderField } from "@/components/folder/folder-field";
import { Play, Stop } from "@/components/icons";
import { Toggle } from "@/components/phone/controls";
import { useLayer } from "@/components/phone/layer";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { StatusDot } from "@/components/phone/status-dot";
import { PhoneRow } from "@/components/phones/home-head";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { CopyButton, Segmented } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  closeApp,
  reopenApp,
  setAppOptions,
  useCompatApp,
  useCompatLoading,
} from "@/hooks/use-compat";
import { usePhone } from "@/hooks/use-phones";
import { formatBytes } from "@/lib/format";
import type { CompatApp, CompatOptions } from "@/types/compat";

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
  const { push } = useShell();
  const phone = usePhone(app.phoneId);
  const { options } = app;
  const change = (next: Partial<CompatOptions>) => {
    void changeOptions(app, next);
  };

  return (
    <Screen title={app.name} hero={<Hero app={app} />}>
      {phone ? (
        <Group>
          <PhoneRow
            phone={phone}
            description={t("compat.options.phone")}
            onPress={() => push(PHONE_SCREENS.phone, { id: phone.id })}
          />
        </Group>
      ) : null}

      <Group>
        <FolderField
          value={options.folder}
          onChange={(folder) => setAppOptions(app.id, { folder })}
        />
      </Group>

      <Group>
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
      </Group>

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

      {app.needsRestart ? (
        <ReopenBar
          text={t("compat.options.waits")}
          onReopen={() => void reopenApp(app.id)}
        />
      ) : null}
    </Screen>
  );
}

/** The icon, the name and the one action: open it, or close it. */
function Hero({ app }: { app: CompatApp }) {
  const { t } = useTranslation();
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
          else launchApp(app);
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
