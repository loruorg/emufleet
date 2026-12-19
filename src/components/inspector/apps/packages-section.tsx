"use client";

/**
 * Apps: install one, then live with the ones already there.
 *
 * The install comes first because it is the action people open this for. The
 * list below is a windowed list of 60px rows, each carrying the app's short
 * name, its package id and the one fact that ranks it. Tapping a row pushes
 * that app's own screen, where its verbs live: five buttons on every row of a
 * three-hundred-row list is not a manager, it is a wall.
 */

import type { TFunction } from "i18next";
import {
  type CSSProperties,
  useCallback,
  useEffect,
  useMemo,
  useState,
} from "react";
import { useTranslation } from "react-i18next";

import { Icon } from "@/components/icons";
import { useAppLabel } from "@/components/inspector/apps/app-labels";
import { chooseApks } from "@/components/inspector/apps/dialogs";
import {
  ApkSummary,
  installFraction,
} from "@/components/inspector/apps/install-panel";
import {
  baseName,
  type InstallState,
  inspectApk,
  installTargets,
  planSources,
  runInstall,
  runInstallSets,
  setInstallOption,
  setInstallPath,
  useInstall,
} from "@/components/inspector/apps/install-store";
import {
  PathField,
  ReadState,
  SwitchRow,
  shortName,
  Verdict,
  VerdictMark,
} from "@/components/inspector/apps/parts";
import {
  useViewportHeight,
  VirtualList,
} from "@/components/inspector/apps/virtual-list";
import {
  Actions,
  Body,
  Caption,
  Figure,
  Ring,
  Rows,
  Segmented,
  TextInput,
} from "@/components/inspector/kit";
import { Pill, RoundButton } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { Waiting } from "@/components/ui/states";
import { useDevices } from "@/hooks/use-devices";
import { invalidatePackages, usePackages } from "@/hooks/use-packages";
import { useAnimatedNumber } from "@/lib/motion";
import type { InstallSet, PackageEntry, PackageFilter } from "@/types/apps";
import type { Device } from "@/types/device";

const ROW = 60;

/* -------------------------------------------------------------------------
 * The section
 * ---------------------------------------------------------------------- */

export function AppsSection({ device }: { device: Device }) {
  const { t } = useTranslation();
  const { selectedIds, push } = useShell();
  const devices = useDevices();
  const install = useInstall();

  const [filter, setFilter] = useState<PackageFilter>("third_party");
  const [query, setQuery] = useState("");

  const running = device.status === "running";
  const list = usePackages(device.id, filter, running);
  const { state: listState, reload } = list;

  // A palette refresh or an uninstall on the app's own screen drops the cached
  // list. Read it again rather than sitting on an idle, empty section.
  useEffect(() => {
    if (running && listState === "idle") reload();
  }, [running, listState, reload]);

  const targets = useMemo(
    () => installTargets(devices, selectedIds),
    [devices, selectedIds],
  );

  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (needle.length === 0) return list.entries;
    return list.entries.filter((entry) =>
      entry.name.toLowerCase().includes(needle),
    );
  }, [list.entries, query]);

  const height = useViewportHeight(ROW, shown.length, ROW * 6);
  const count = useAnimatedNumber(shown.length);

  // Several apps chosen at once install one after the other.
  const [sets, setSets] = useState<InstallSet[] | null>(null);
  const [pickError, setPickError] = useState<string | null>(null);

  const onInstall = useCallback(() => {
    const ids = targets.map((item) => item.id);
    if (sets && sets.length > 1) void runInstallSets(ids, sets);
    else void runInstall(ids);
  }, [targets, sets]);

  const choose = useCallback(async () => {
    setPickError(null);
    const picked = await chooseApks(t("inspectorApps.install.choose"));
    if (picked.length === 0) return;
    try {
      const plan = await planSources(picked);
      const [first, ...rest] = plan.sets;
      setSets(rest.length > 0 ? plan.sets : null);
      if (plan.ignored.length > 0) {
        setPickError(
          t("inspectorApps.drop.ignored", {
            count: plan.ignored.length,
            names: plan.ignored.map(baseName).join(", "),
          }),
        );
      }
      if (!first) return;
      const [base, ...parts] = first.paths;
      if (base) await inspectApk(base, parts);
    } catch (error) {
      setPickError(String(error));
    }
  }, [t]);

  if (!running) {
    return (
      <Body>
        <p className="text-muted text-sm text-pretty">
          {t("inspectorApps.state.needsRunning")}
        </p>
      </Body>
    );
  }

  const hasPath = install.path.trim().length > 0;

  return (
    <Body>
      {/* ---------------------------------------------------------- install */}
      <InstallFigure device={device} install={install} t={t} />

      <PathField
        label={t("inspectorApps.install.pathLabel")}
        value={install.path}
        placeholder={t("inspectorApps.install.pathPlaceholder")}
        onChange={(next) => {
          setSets(null);
          setInstallPath(next);
        }}
        onSubmit={() => void inspectApk(install.path)}
        disabled={install.running}
      />
      {install.parts.length > 0 ? (
        <p className="font-data text-muted -mt-2 text-xs break-all">
          {t("inspectorApps.install.parts", {
            count: install.parts.length,
            names: install.parts.map(baseName).join(", "),
          })}
        </p>
      ) : null}
      {sets && sets.length > 1 ? (
        <p className="text-muted -mt-2 text-xs text-pretty">
          {t("inspectorApps.install.sets", { count: sets.length })}
        </p>
      ) : null}
      {pickError ? (
        <p className="text-muted -mt-2 text-xs text-pretty">{pickError}</p>
      ) : null}

      {install.inspecting ? (
        <Waiting>{t("inspectorApps.install.reading")}</Waiting>
      ) : null}

      {install.inspectError ? (
        <Verdict
          ok={false}
          title={t("inspectorApps.install.unreadable")}
          body={install.inspectError}
          detailsLabel={t("inspectorApps.state.details")}
          hideLabel={t("inspectorApps.state.hideDetails")}
        />
      ) : null}

      {install.inspection ? (
        <ApkSummary inspection={install.inspection} device={device} t={t} />
      ) : null}

      <div className="flex flex-col gap-2">
        <Actions className="flex-nowrap">
          <Pill
            size="md"
            className="h-11 shrink-0"
            disabled={install.running || install.inspecting}
            onClick={() => void choose()}
          >
            {t("inspectorApps.install.choose")}
          </Pill>
          <Pill
            tone="solid"
            size="md"
            className="h-11 min-w-0 flex-1"
            disabled={!hasPath || install.running || targets.length === 0}
            onClick={onInstall}
            title={targets.map((item) => item.display_name).join(", ")}
          >
            <span className="min-w-0 truncate">
              {targets.length === 1
                ? t("inspectorApps.install.installOn", {
                    name: targets[0].display_name,
                  })
                : t("inspectorApps.install.installOnCount", {
                    count: targets.length,
                  })}
            </span>
          </Pill>
        </Actions>
        {targets.length === 0 ? (
          <p className="text-muted px-1 text-xs">
            {t("inspectorApps.install.noTarget")}
          </p>
        ) : null}
      </div>

      <Caption>{t("inspectorApps.install.optionsTitle")}</Caption>
      <Rows>
        <SwitchRow
          label={t("inspectorApps.install.options.reinstall")}
          checked={install.options.reinstall}
          onChange={(next) => setInstallOption("reinstall", next)}
        />
        <SwitchRow
          label={t("inspectorApps.install.options.allowTest")}
          checked={install.options.allow_test}
          onChange={(next) => setInstallOption("allow_test", next)}
        />
        <SwitchRow
          label={t("inspectorApps.install.options.allowDowngrade")}
          checked={install.options.allow_downgrade}
          onChange={(next) => setInstallOption("allow_downgrade", next)}
        />
        <SwitchRow
          label={t("inspectorApps.install.options.grantPermissions")}
          checked={install.options.grant_permissions}
          onChange={(next) => setInstallOption("grant_permissions", next)}
        />
      </Rows>

      {/* ------------------------------------------------------------- list */}
      <Caption
        aside={
          list.state === "ready" || shown.length > 0
            ? t("inspectorApps.packages.counted", {
                shown: count,
                total: list.entries.length,
              })
            : undefined
        }
      >
        {t("inspectorApps.sections.packages")}
      </Caption>

      <Segmented<PackageFilter>
        label={t("inspectorApps.packages.filter")}
        value={filter}
        onChange={setFilter}
        options={[
          { value: "third_party", label: t("inspectorApps.packages.third") },
          { value: "system", label: t("inspectorApps.packages.system") },
          { value: "all", label: t("inspectorApps.packages.all") },
        ]}
      />

      <div className="-mt-2 flex items-center gap-2">
        <TextInput
          type="search"
          value={query}
          spellCheck={false}
          autoComplete="off"
          autoCapitalize="off"
          aria-label={t("inspectorApps.packages.search")}
          placeholder={t("inspectorApps.packages.search")}
          onChange={(event) => setQuery(event.target.value)}
          className="flex-1"
        />
        <RoundButton
          label={t("inspectorApps.packages.refresh")}
          disabled={list.state === "loading"}
          onClick={() => {
            invalidatePackages(device.id);
            reload();
          }}
          className="size-11 shrink-0"
        >
          <Icon name="restart" className="size-5" />
        </RoundButton>
      </div>

      <ReadState
        state={
          list.state === "loading" && shown.length > 0 ? "ready" : list.state
        }
        error={list.error}
        onRetry={reload}
        retryLabel={t("inspectorApps.state.retry")}
        loadingLabel={t("inspectorApps.state.loading", {
          what: t("inspectorApps.packages.what"),
        })}
        failedLabel={t("inspectorApps.state.failedTitle", {
          what: t("inspectorApps.packages.what"),
        })}
      />

      {list.state === "ready" && shown.length === 0 ? (
        <p className="text-muted text-sm text-pretty">
          {query.trim().length > 0 || filter !== "third_party"
            ? t("inspectorApps.packages.empty")
            : t("inspectorApps.packages.emptyThird")}
        </p>
      ) : null}

      {shown.length > 0 ? (
        <Rows>
          <VirtualList
            ariaLabel={t("inspectorApps.sections.packages")}
            count={shown.length}
            rowHeight={ROW}
            height={height}
            renderRow={(index) => (
              <PackageRow
                key={shown[index].name}
                deviceId={device.id}
                entry={shown[index]}
                onOpen={() =>
                  push("apps.package", {
                    device: device.id,
                    package: shown[index].name,
                  })
                }
                t={t}
              />
            )}
          />
        </Rows>
      ) : null}
    </Body>
  );
}

/* -------------------------------------------------------------------------
 * The drop tray
 * ---------------------------------------------------------------------- */

/**
 * Where an APK goes, drawn as a tray. The arrow draws in when a new file is
 * named; while this device installs, the arrow becomes the real progress of
 * its install; when it lands, the tray holds the verdict.
 */
function InstallFigure({
  device,
  install,
  t,
}: {
  device: Device;
  install: InstallState;
  t: TFunction;
}) {
  const mine = install.targets.includes(device.id);
  const outcome = install.report?.results.find(
    (result) => result.device_id === device.id,
  );
  const phase = install.progress[device.id];
  const state = !mine
    ? "idle"
    : outcome
      ? outcome.success
        ? "done"
        : "failed"
      : install.running
        ? "running"
        : "idle";

  const caption =
    state === "running"
      ? t(`inspectorApps.install.phase.${phase?.phase ?? "resolving"}`)
      : state === "done"
        ? t("inspectorApps.install.phase.done")
        : state === "failed"
          ? t("inspectorApps.install.phase.failed")
          : install.path.trim().length > 0
            ? baseName(install.path)
            : t("inspectorApps.install.pathHint");

  return (
    <Figure
      caption={
        <span
          className={
            state === "idle" && install.path.trim().length > 0
              ? "font-data"
              : undefined
          }
        >
          {caption}
        </span>
      }
    >
      <div className="text-ink relative h-[84px] w-[152px]">
        <svg
          viewBox="0 0 152 84"
          className="absolute inset-0 size-full"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.5"
          strokeLinecap="round"
          strokeLinejoin="round"
          aria-hidden="true"
        >
          {/* The tray: a lip that dips where the file lands. */}
          <path
            d="M10 50v18a8 8 0 0 0 8 8h116a8 8 0 0 0 8-8V50"
            stroke="var(--muted)"
          />
          <path d="M10 50h34l7 10h50l7-10h34" stroke="var(--muted)" />
          {state === "idle" ? (
            <path
              key={install.path}
              d="M76 8v36M64 32l12 12 12-12"
              className="draw-line"
              style={{ "--len": 64 } as CSSProperties}
            />
          ) : null}
        </svg>
        {state === "running" ? (
          <span className="absolute top-0 left-1/2 -translate-x-1/2">
            <Ring
              value={installFraction(phase)}
              size={44}
              label={t("inspectorApps.install.title")}
            />
          </span>
        ) : null}
        {state === "done" || state === "failed" ? (
          <span className="sec-confirm absolute top-3 left-1/2 -translate-x-1/2">
            <VerdictMark ok={state === "done"} size={32} />
          </span>
        ) : null}
      </div>
    </Figure>
  );
}

/* -------------------------------------------------------------------------
 * A row
 * ---------------------------------------------------------------------- */

function PackageRow({
  deviceId,
  entry,
  onOpen,
  t,
}: {
  deviceId: string;
  entry: PackageEntry;
  onOpen: () => void;
  t: TFunction;
}) {
  const label = useAppLabel(deviceId, entry);
  return (
    <button
      type="button"
      data-pressable
      onClick={onOpen}
      title={`${entry.name}${entry.apk_path ? ` · ${entry.apk_path}` : ""}`}
      data-package={entry.name}
      className="group-row flex w-full items-center gap-3 px-4 text-left"
      style={{ height: ROW }}
    >
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="text-ink truncate text-base leading-5">
          {label ?? shortName(entry.name)}
        </span>
        <span className="font-data text-muted truncate text-xs leading-4">
          {entry.version_code !== null
            ? t("inspectorApps.packages.nameAndVersion", {
                name: entry.name,
                version: entry.version_code,
              })
            : entry.name}
        </span>
      </span>

      {entry.enabled === false ? (
        <span className="text-ink shrink-0 text-xs font-medium">
          {t("inspectorApps.packages.off")}
        </span>
      ) : entry.origin === "updated_system" ? (
        <span className="text-muted shrink-0 text-xs">
          {t("inspectorApps.packages.updatedSystem")}
        </span>
      ) : entry.origin === "system" ? (
        <span
          className="text-muted shrink-0 text-xs"
          title={t("inspectorApps.packages.systemMark")}
        >
          {t("inspectorApps.packages.system")}
        </span>
      ) : entry.uid !== null ? (
        <span className="font-data text-faint shrink-0 text-xs">
          {t("inspectorApps.packages.uid", { uid: entry.uid })}
        </span>
      ) : null}

      <svg
        viewBox="0 0 20 20"
        className="text-faint size-4 shrink-0"
        fill="none"
        stroke="currentColor"
        strokeWidth={1.8}
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <path d="m7.5 4.5 5.5 5.5-5.5 5.5" />
      </svg>
    </button>
  );
}
