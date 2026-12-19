"use client";

import type { TFunction } from "i18next";
import { useEffect, useId, useState } from "react";

import { CameraRows } from "@/components/extras/camera-rows";
import { AudioRows } from "@/components/inspector/device/audio-rows";
import {
  ErrorNote,
  Loading,
  LongFact,
  Note,
  Notice,
  NumberInput,
  Stepper,
} from "@/components/inspector/device/controls";
import { RamRail, ramScale } from "@/components/inspector/device/instruments";
import {
  Actions,
  Body,
  Fact,
  Field,
  RowPicker,
  Rows,
  Segmented,
} from "@/components/inspector/kit";
import { Pill, Row, Switch } from "@/components/phone/screen";
import {
  ceilingReasonKey,
  hardwareResource,
  previewClamps,
  settingsEqual,
  useDeviceHardware,
} from "@/hooks/use-device-hardware";
import { isActiveStatus } from "@/lib/device-status";
import { NO_VALUE } from "@/lib/format";
import { useAnimatedNumber } from "@/lib/motion";
import { showSuccessToast } from "@/lib/toast-utils";
import type { HardwareSettings, Orientation } from "@/types/avd";
import type { Device } from "@/types/device";

/**
 * The hardware editor.
 *
 * The point of this surface is that the value you set is the value you get.
 * The emulator silently rewrites `hw.ramSize` and `vm.heapSize` at every
 * launch, so the clamp is mirrored client-side and drawn WHILE typing: ask for
 * 2048 MB on API 34 and the figure, the rail and the note all say 2560 before
 * anything is written.
 */

/** `4096` → `4 GB`, `2560` → `2.5 GB`. Short enough for a row's summary. */
function ramShort(mb: number): string {
  if (mb < 1024) return `${mb} MB`;
  const gb = mb / 1024;
  return `${Number.isInteger(gb) ? gb : gb.toFixed(1)} GB`;
}

export function HardwareSummary({
  device,
  t,
}: {
  device: Device;
  t: TFunction;
}) {
  const entry = hardwareResource.useEntry(device.id, undefined, device.status);
  // The effective figure, not the request: this row says what will run.
  const effective = entry.data?.effective;
  if (!effective) return <span className="text-muted">{NO_VALUE}</span>;
  return (
    <span>
      {t("deviceInspector.hardware.summary", {
        ram: ramShort(effective.ram_mb),
        cores: effective.cores,
      })}
    </span>
  );
}

export function HardwareBody({ device, t }: { device: Device; t: TFunction }) {
  const ids = useId();
  const { hardware, limits, loading, error, reload, save, saving, saveError } =
    useDeviceHardware(device.id, true, device.status);
  const [draft, setDraft] = useState<HardwareSettings | null>(null);

  const saved = hardware?.settings ?? null;
  useEffect(() => {
    setDraft(saved ? { ...saved } : null);
  }, [saved]);

  if (loading) {
    return (
      <Body>
        <Loading label={t("deviceInspector.hardware.reading")} />
      </Body>
    );
  }

  if (error || !hardware || !limits || !draft || !saved) {
    return (
      <Body>
        <ErrorNote
          title={t("deviceInspector.hardware.readFailed")}
          detail={error ?? t("deviceInspector.hardware.readFailed")}
          actionLabel={t("deviceInspector.hardware.retry")}
          onAction={() => void reload()}
        />
      </Body>
    );
  }

  const active = isActiveStatus(device.status);
  const locked = hardware.lock.locked;
  const editable = !active && !locked;
  const dirty = !settingsEqual(draft, saved);

  const preview = previewClamps({
    requestedRamMb: draft.ram_mb,
    requestedHeapMb: hardware.vm_heap_mb,
    requestedCores: draft.cores,
    apiLevel: device.api_level,
    limits,
  });
  // A clean form shows the backend's own figure, which is the truth; a dirty
  // one shows the mirror, which is the only thing that can answer live.
  const shown = dirty
    ? { ram: preview.ramMb, cores: preview.cores, heap: preview.vmHeapMb }
    : {
        ram: hardware.effective.ram_mb,
        cores: hardware.effective.cores,
        heap: hardware.effective.vm_heap_mb,
      };
  const disagrees =
    !dirty &&
    (preview.ramMb !== hardware.effective.ram_mb ||
      preview.cores !== hardware.effective.cores);

  const patch = (change: Partial<HardwareSettings>) =>
    setDraft((prev) => (prev ? { ...prev, ...change } : prev));

  const density = draft.density > 0 ? draft.density / 160 : 1;
  const dpWidth = Math.round(draft.width / density);
  const dpHeight = Math.round(draft.height / density);
  const sizeChanged =
    draft.width !== saved.width || draft.height !== saved.height;
  const onOff = (value: boolean) =>
    value
      ? t("deviceInspector.hardware.on")
      : t("deviceInspector.hardware.off");

  return (
    <Body>
      {active ? (
        <Notice
          title={t("deviceInspector.hardware.runningTitle")}
          detail={t("deviceInspector.hardware.runningBody", {
            name: device.display_name,
          })}
        />
      ) : null}
      {!active && locked ? (
        <ErrorNote
          title={t("deviceInspector.hardware.lockedTitle")}
          detail={hardware.lock.detail}
          actionLabel={t("deviceInspector.hardware.retry")}
          onAction={() => void reload()}
        />
      ) : null}

      <EffectiveFigure
        t={t}
        apiLevel={device.api_level}
        requestedMb={draft.ram_mb}
        ramMb={shown.ram}
        cores={shown.cores}
        heapMb={shown.heap}
        floorMb={limits.ram_min_mb}
        ceilingMb={limits.ram_max_mb}
        notes={preview.notes}
        disagrees={disagrees}
        backendRam={hardware.effective.ram_mb}
        backendCores={hardware.effective.cores}
        skinNote={
          sizeChanged
            ? t("deviceInspector.hardware.skinNote", {
                value: `${draft.width}x${draft.height}`,
              })
            : null
        }
      />

      <Field
        label={t("deviceInspector.hardware.ram")}
        htmlFor={`${ids}-ram`}
        aside={`${limits.ram_min_mb}–${limits.ram_max_mb}`}
      >
        <NumberInput
          id={`${ids}-ram`}
          label={t("deviceInspector.hardware.ram")}
          value={draft.ram_mb}
          onChange={(ram_mb) => patch({ ram_mb })}
          min={limits.ram_min_mb}
          max={limits.ram_max_mb}
          suffix={t("deviceInspector.hardware.ramUnit")}
          disabled={!editable}
        />
      </Field>

      <Rows>
        <Row
          label={t("deviceInspector.hardware.cores")}
          description={
            <span className="font-data">
              {limits.cores_min}–{limits.cores_max}
            </span>
          }
        >
          <Stepper
            value={draft.cores}
            min={limits.cores_min}
            max={limits.cores_max}
            onChange={(cores) => patch({ cores })}
            label={t("deviceInspector.hardware.cores")}
            decreaseLabel={t("deviceInspector.hardware.fewerCores")}
            increaseLabel={t("deviceInspector.hardware.moreCores")}
            disabled={!editable}
          />
        </Row>
        <Row label={t("deviceInspector.hardware.gpu")}>
          <RowPicker
            label={t("deviceInspector.hardware.gpu")}
            value={draft.gpu_mode}
            disabled={!editable}
            data
            onChange={(gpu_mode) => patch({ gpu_mode })}
            options={(limits.gpu_modes.includes(draft.gpu_mode)
              ? limits.gpu_modes
              : [draft.gpu_mode, ...limits.gpu_modes]
            ).map((mode) => ({ value: mode, label: mode }))}
          />
        </Row>
        <Row
          label={t("deviceInspector.hardware.keyboard")}
          description={onOff(draft.keyboard)}
        >
          <Switch
            checked={draft.keyboard}
            onChange={(keyboard) => patch({ keyboard })}
            disabled={!editable}
            label={t("deviceInspector.hardware.keyboard")}
          />
        </Row>
        <Row
          label={t("deviceInspector.hardware.sdCard")}
          description={onOff(draft.sd_card)}
        >
          <Switch
            checked={draft.sd_card}
            onChange={(sd_card) => patch({ sd_card })}
            disabled={!editable}
            label={t("deviceInspector.hardware.sdCard")}
          />
        </Row>
        <AudioRows device={device} t={t} />
      </Rows>

      <Field
        label={t("deviceInspector.hardware.resolution")}
        htmlFor={`${ids}-width`}
        aside={`${limits.lcd_min_px}–${limits.lcd_max_px}`}
        hint={
          <span className="font-data">
            {t("deviceInspector.hardware.dp", {
              width: dpWidth,
              height: dpHeight,
              scale: density.toFixed(2),
            })}
          </span>
        }
      >
        <div className="flex min-w-0 items-center gap-2">
          <NumberInput
            id={`${ids}-width`}
            label={t("deviceInspector.hardware.width")}
            value={draft.width}
            onChange={(width) => patch({ width })}
            min={limits.lcd_min_px}
            max={limits.lcd_max_px}
            suffix={t("deviceInspector.hardware.pxUnit")}
            disabled={!editable}
          />
          <span aria-hidden="true" className="text-muted shrink-0 text-sm">
            ×
          </span>
          <NumberInput
            id={`${ids}-height`}
            label={t("deviceInspector.hardware.height")}
            value={draft.height}
            onChange={(height) => patch({ height })}
            min={limits.lcd_min_px}
            max={limits.lcd_max_px}
            suffix={t("deviceInspector.hardware.pxUnit")}
            disabled={!editable}
          />
        </div>
      </Field>

      <Field
        label={t("deviceInspector.hardware.density")}
        htmlFor={`${ids}-density`}
        aside={`${limits.density_min}–${limits.density_max}`}
      >
        <NumberInput
          id={`${ids}-density`}
          label={t("deviceInspector.hardware.density")}
          value={draft.density}
          onChange={(dens) => patch({ density: dens })}
          min={limits.density_min}
          max={limits.density_max}
          suffix={t("deviceInspector.hardware.densityUnit")}
          disabled={!editable}
        />
      </Field>

      <Field label={t("deviceInspector.hardware.orientation")}>
        <Segmented<Orientation>
          label={t("deviceInspector.hardware.orientation")}
          value={draft.orientation}
          disabled={!editable}
          onChange={(orientation) => patch({ orientation })}
          options={[
            {
              value: "portrait",
              label: t("deviceInspector.hardware.portrait"),
            },
            {
              value: "landscape",
              label: t("deviceInspector.hardware.landscape"),
            },
          ]}
        />
      </Field>

      {saveError ? (
        <ErrorNote
          title={t("deviceInspector.hardware.saveFailed")}
          detail={saveError}
        />
      ) : null}

      {editable ? (
        <div className="flex flex-col gap-2">
          <Actions fill>
            <Pill
              tone="solid"
              size="lg"
              disabled={!dirty || saving}
              onClick={() => {
                void save(draft)
                  .then(() =>
                    showSuccessToast(t("deviceInspector.hardware.saved")),
                  )
                  .catch(() => {
                    // Already surfaced in `saveError` above, on the surface
                    // the reader is looking at. A toast as well is noise.
                  });
              }}
            >
              {saving
                ? t("deviceInspector.hardware.saving")
                : t("deviceInspector.hardware.save")}
            </Pill>
            {dirty ? (
              <Pill
                tone="soft"
                size="lg"
                disabled={saving}
                onClick={() => setDraft({ ...saved })}
              >
                {t("deviceInspector.hardware.revert")}
              </Pill>
            ) : null}
          </Actions>
          {dirty ? (
            <Note className="px-1">
              {t("deviceInspector.hardware.coldBootNote")}
            </Note>
          ) : null}
        </div>
      ) : null}

      <CameraRows device={device} t={t} />

      <Rows>
        <Fact
          label={t("deviceInspector.hardware.vmHeap")}
          value={`${hardware.vm_heap_mb} MB`}
        />
        <Fact
          label={t("deviceInspector.hardware.skin")}
          value={hardware.skin_name ?? NO_VALUE}
          title={hardware.skin_name ?? undefined}
        />
        <LongFact
          label={t("deviceInspector.hardware.avdPath")}
          value={hardware.avd_path}
          copy={hardware.avd_path}
        />
      </Rows>
    </Body>
  );
}

/**
 * What the emulator will actually run with: three counted numbers, the RAM
 * rail under them, and one sentence per silent rewrite.
 */
function EffectiveFigure({
  t,
  apiLevel,
  requestedMb,
  ramMb,
  cores,
  heapMb,
  floorMb,
  ceilingMb,
  notes,
  disagrees,
  backendRam,
  backendCores,
  skinNote,
}: {
  t: TFunction;
  apiLevel: number;
  requestedMb: number;
  ramMb: number;
  cores: number;
  heapMb: number;
  floorMb: number;
  ceilingMb: number;
  notes: { id: string; key: string; params: Record<string, string | number> }[];
  disagrees: boolean;
  backendRam: number;
  backendCores: number;
  skinNote: string | null;
}) {
  const ramText = useAnimatedNumber(ramMb);
  const coreText = useAnimatedNumber(cores);
  const heapText = useAnimatedNumber(heapMb);
  const reason = ceilingReasonKey(ceilingMb);

  const readings = [
    {
      id: "ram",
      value: ramText,
      label: t("deviceInspector.hardware.ram"),
      unit: t("deviceInspector.hardware.ramUnit"),
    },
    {
      id: "cores",
      value: coreText,
      label: t("deviceInspector.hardware.coresShort", { count: cores }),
      unit: null,
    },
    {
      id: "heap",
      value: heapText,
      label: t("deviceInspector.hardware.vmHeap"),
      unit: t("deviceInspector.hardware.ramUnit"),
    },
  ];

  return (
    <section
      aria-label={t("deviceInspector.hardware.effective")}
      className="flex min-w-0 flex-col gap-3"
    >
      <p className="text-muted px-1 text-xs font-medium">
        {t("deviceInspector.hardware.effective")}
      </p>
      <dl className="grid grid-cols-3 gap-2">
        {readings.map((reading) => (
          <div
            key={reading.id}
            className="flex min-w-0 flex-col-reverse items-center"
          >
            <dt className="text-muted max-w-full truncate text-xs">
              {reading.label}
              {reading.unit ? (
                <span className="text-faint"> · {reading.unit}</span>
              ) : null}
            </dt>
            <dd className="font-data text-ink text-[1.375rem] leading-7">
              {reading.value}
            </dd>
          </div>
        ))}
      </dl>
      <RamRail
        requestedMb={requestedMb}
        effectiveMb={ramMb}
        floorMb={floorMb}
        scaleMb={ramScale(floorMb, requestedMb, ramMb)}
        askedLabel={t("deviceInspector.hardware.askedMark")}
        floorLabel={t("deviceInspector.hardware.floorMark", { api: apiLevel })}
      />
      <div className="flex flex-col gap-1 px-1">
        {notes.length === 0 ? (
          <Note>{t("deviceInspector.hardware.matches")}</Note>
        ) : (
          notes.map((note) => (
            <Note key={note.id} tone="ink">
              {t(`deviceInspector.hardware.notes.${note.key}`, {
                ...note.params,
                ...(note.key === "ramLowered"
                  ? {
                      reason: t(
                        `deviceInspector.hardware.notes.${reason.key}`,
                        reason.params,
                      ),
                    }
                  : {}),
              })}
            </Note>
          ))
        )}
        {skinNote ? <Note>{skinNote}</Note> : null}
        {disagrees ? (
          <Note tone="error">
            {t("deviceInspector.hardware.notes.disagree", {
              ram: backendRam,
              cores: backendCores,
            })}
          </Note>
        ) : null}
      </div>
    </section>
  );
}
