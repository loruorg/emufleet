"use client";

import { type ReactNode, useId } from "react";
import { useTranslation } from "react-i18next";

import { Dock, StepMeter } from "@/components/create/chrome";
import {
  STEP_SCREEN,
  useCreateFlow,
  useStepNav,
  useStepPresence,
} from "@/components/create/flow";
import { modelName } from "@/components/create/geometry";
import {
  DEFAULT_CORES,
  DEFAULT_STORAGE_GB,
  gbLabel,
  MIN_CORES,
  STORAGE_CHOICES_GB,
  stepThrough,
} from "@/components/create/hardware";
import { Stage } from "@/components/create/stage";
import { glowOf, versionLine } from "@/components/create/step-form";
import {
  patchCreation,
  patchDraft,
  useCreateState,
} from "@/components/create/store";
import { FolderField } from "@/components/folder/folder-field";
import { Chevron, Plus } from "@/components/icons";
import {
  Group,
  Pill,
  RoundButton,
  Row,
  Screen,
} from "@/components/phone/screen";
import { androidName } from "@/lib/android";
import { cn } from "@/lib/utils";

/**
 * Step 4: the name, then RAM, storage and cores under Advanced. The slab
 * turns to show its side whenever one of the three changes, so the change
 * reads as something inside the device.
 */
export function DetailsStep({ serial }: { serial: string }) {
  const { t } = useTranslation();
  const flow = useCreateFlow();
  const go = useStepNav();
  const { draft, creation } = useCreateState();
  const { live, onTop } = useStepPresence(STEP_SCREEN.details, serial);
  const nameId = useId();
  const panelId = useId();
  const hw = flow.hardware;
  const open = draft.advanced;
  const api = flow.image?.image.api_major ?? null;

  const ramDefault = Math.min(
    Math.max(hw.presetRamMb, hw.ramFloor),
    hw.ramCeiling,
  );
  const setRam = (value: number) =>
    patchDraft({ ramMb: value === ramDefault ? null : value });
  const setCores = (value: number) =>
    patchDraft({ cores: value === DEFAULT_CORES ? null : value });
  const setStorage = (value: number) =>
    patchDraft({ storageGb: value === DEFAULT_STORAGE_GB ? null : value });

  const coreChoices = Array.from(
    { length: hw.coresMax - MIN_CORES + 1 },
    (_, index) => MIN_CORES + index,
  );

  const summary = t("create.hardware.summary", {
    ram: gbLabel(hw.ramMb),
    storage: hw.storageGb,
    cores: hw.cores,
  });

  return (
    <Screen
      title={t("create.steps.details")}
      compact
      actions={<StepMeter step={4} />}
    >
      <div className="px-4">
        <Stage
          preset={flow.preset}
          height="clamp(11rem, 26vh, 14.5rem)"
          live={live}
          onTop={onTop}
          turn={`${hw.ramMb}|${hw.storageGb}|${hw.cores}`}
          glow={glowOf(creation)}
          fill={0.68}
        >
          <Spec
            rows={[
              [t("create.hardware.ram"), `${gbLabel(hw.ramMb)} GB`],
              [t("create.hardware.storage"), `${hw.storageGb} GB`],
              [t("create.hardware.cores"), String(hw.cores)],
            ]}
          />
        </Stage>
      </div>

      <Group title={t("create.details.name")} className="pt-4">
        <div className="group-row flex min-h-12 items-center gap-3 px-4">
          <label htmlFor={nameId} className="sr-only">
            {t("create.details.name")}
          </label>
          <input
            id={nameId}
            value={flow.name}
            disabled={creation.running}
            autoComplete="off"
            spellCheck={false}
            placeholder={t("create.details.placeholder")}
            onChange={(event) => {
              patchDraft({ name: event.target.value, nameDirty: true });
              patchCreation({ failure: null, createdId: null });
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter" && flow.blocker === null) flow.submit();
            }}
            className="text-ink placeholder:text-faint min-w-0 flex-1 bg-transparent py-3 text-base outline-none disabled:opacity-(--disabled)"
          />
          {draft.nameDirty ? (
            <Pill
              size="sm"
              tone="ghost"
              onClick={() => patchDraft({ nameDirty: false, name: "" })}
            >
              {t("create.details.resetName")}
            </Pill>
          ) : null}
        </div>
      </Group>

      <Group>
        <FolderField
          value={draft.folder}
          disabled={creation.running}
          onChange={(folder) => patchDraft({ folder })}
        />
      </Group>

      <Group title={t("create.details.makes")}>
        <Row
          label={t("create.steps.model")}
          description={flow.preset ? modelName(flow.preset) : undefined}
          onPress={() => go("model")}
        />
        <Row
          label={t("create.steps.version")}
          description={versionLine(flow, t)}
          onPress={() => go("version")}
        />
      </Group>

      <Group footer={open ? t("create.hardware.footer") : undefined}>
        <button
          type="button"
          data-pressable
          aria-expanded={open}
          aria-controls={panelId}
          onClick={() => patchDraft({ advanced: !open })}
          className="group-row flex min-h-12 w-full items-center gap-3 px-4 py-2.5 text-left"
        >
          <span className="min-w-0 flex-1">
            <span className="text-ink block text-base leading-5">
              {t("create.details.advanced")}
            </span>
            <span className="text-muted mt-0.5 block text-xs leading-4">
              {t("create.details.advancedBody")}
            </span>
          </span>
          <span className="font-data text-muted shrink-0 text-xs">
            {summary}
          </span>
          <Chevron
            className={cn(
              "create-chevron text-faint size-4 shrink-0",
              open && "rotate-180",
            )}
          />
        </button>
        {open ? (
          <div id={panelId} className="create-reveal">
            <Stepper
              label={t("create.hardware.ram")}
              note={
                hw.ramFloor > 0 && api !== null
                  ? t("create.hardware.ramFloor", {
                      floor: gbLabel(hw.ramFloor),
                      version: androidName(api),
                    })
                  : t("create.hardware.ramModel", {
                      ram: gbLabel(hw.presetRamMb),
                    })
              }
              value={gbLabel(hw.ramMb)}
              unit="GB"
              less={t("create.hardware.less", {
                what: t("create.hardware.ram"),
              })}
              more={t("create.hardware.more", {
                what: t("create.hardware.ram"),
              })}
              onLess={() => setRam(stepThrough(hw.ramChoices, hw.ramMb, -1))}
              onMore={() => setRam(stepThrough(hw.ramChoices, hw.ramMb, 1))}
              canLess={hw.ramMb > (hw.ramChoices[0] ?? hw.ramMb)}
              canMore={hw.ramMb < (hw.ramChoices.at(-1) ?? hw.ramMb)}
              disabled={creation.running}
            />
            <Stepper
              label={t("create.hardware.storage")}
              note={t("create.hardware.storageNote", {
                min: DEFAULT_STORAGE_GB,
              })}
              value={String(hw.storageGb)}
              unit="GB"
              less={t("create.hardware.less", {
                what: t("create.hardware.storage"),
              })}
              more={t("create.hardware.more", {
                what: t("create.hardware.storage"),
              })}
              onLess={() =>
                setStorage(stepThrough(STORAGE_CHOICES_GB, hw.storageGb, -1))
              }
              onMore={() =>
                setStorage(stepThrough(STORAGE_CHOICES_GB, hw.storageGb, 1))
              }
              canLess={hw.storageGb > STORAGE_CHOICES_GB[0]}
              canMore={hw.storageGb < (STORAGE_CHOICES_GB.at(-1) ?? 0)}
              disabled={creation.running}
            />
            <Stepper
              label={t("create.hardware.cores")}
              note={
                hw.hostThreads
                  ? t("create.hardware.coresNote", { max: hw.hostThreads })
                  : t("create.hardware.coresRange", { max: hw.coresMax })
              }
              value={String(hw.cores)}
              less={t("create.hardware.less", {
                what: t("create.hardware.cores"),
              })}
              more={t("create.hardware.more", {
                what: t("create.hardware.cores"),
              })}
              onLess={() => setCores(stepThrough(coreChoices, hw.cores, -1))}
              onMore={() => setCores(stepThrough(coreChoices, hw.cores, 1))}
              canLess={hw.cores > MIN_CORES}
              canMore={hw.cores < hw.coresMax}
              disabled={creation.running}
            />
            {hw.changed ? (
              <div className="group-row flex justify-end px-3 py-2">
                <Pill
                  size="sm"
                  tone="ghost"
                  disabled={creation.running}
                  onClick={() =>
                    patchDraft({ ramMb: null, storageGb: null, cores: null })
                  }
                >
                  {t("create.hardware.reset")}
                </Pill>
              </div>
            ) : null}
          </div>
        ) : null}
      </Group>

      <Dock flow={flow} step="details" />
    </Screen>
  );
}

/** A value with a minus and a plus. The value ticks into place when it moves. */
function Stepper({
  label,
  note,
  value,
  unit,
  less,
  more,
  onLess,
  onMore,
  canLess,
  canMore,
  disabled,
}: {
  label: string;
  note: ReactNode;
  value: string;
  unit?: string;
  less: string;
  more: string;
  onLess: () => void;
  onMore: () => void;
  canLess: boolean;
  canMore: boolean;
  disabled?: boolean;
}) {
  return (
    <div className="group-row flex min-h-14 items-center gap-2 px-4 py-2.5">
      <span className="min-w-0 flex-1">
        <span className="text-ink block text-base leading-5">{label}</span>
        <span className="text-muted mt-0.5 block text-xs leading-4">
          {note}
        </span>
      </span>
      <RoundButton
        label={less}
        disabled={disabled || !canLess}
        onClick={onLess}
        className="bg-raised disabled:opacity-(--disabled)"
      >
        <svg
          viewBox="0 0 20 20"
          className="size-4"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.8"
          strokeLinecap="round"
          aria-hidden="true"
        >
          <path d="M4.5 10h11" />
        </svg>
      </RoundButton>
      <output
        aria-label={label}
        className="font-data text-ink w-[4.5rem] overflow-hidden text-center text-sm"
      >
        <span key={value} className="tick-in inline-block">
          {value}
        </span>
        {unit ? <span className="text-muted"> {unit}</span> : null}
      </output>
      <RoundButton
        label={more}
        disabled={disabled || !canMore}
        onClick={onMore}
        className="bg-raised disabled:opacity-(--disabled)"
      >
        <Plus className="size-4" />
      </RoundButton>
    </div>
  );
}

/** The three numbers the turn is about, as a drawing's title block. */
function Spec({ rows }: { rows: [string, string][] }) {
  return (
    <dl className="grid grid-cols-[auto_auto] gap-x-3 gap-y-0.5">
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-muted text-[0.625rem] leading-4 tracking-[0.06em] uppercase">
            {label}
          </dt>
          <dd className="font-data text-ink overflow-hidden text-[0.6875rem] leading-4">
            <span key={value} className="tick-in inline-block">
              {value}
            </span>
          </dd>
        </div>
      ))}
    </dl>
  );
}
