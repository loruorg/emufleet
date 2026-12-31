"use client";

import { type TFunction } from "i18next";
import { useEffect } from "react";
import { useTranslation } from "react-i18next";

import {
  ChoiceRow,
  Dock,
  radioKeys,
  ShapeGlyph,
  StepMeter,
} from "@/components/create/chrome";
import { FORM_FACTORS, type FormFactor } from "@/components/create/facets";
import {
  chooseForm,
  defaultModel,
  type Flow,
  STEP_SCREEN,
  useCreateFlow,
  useStepNav,
  useStepPresence,
} from "@/components/create/flow";
import { modelName, physicalSize } from "@/components/create/geometry";
import { gbLabel } from "@/components/create/hardware";
import { Stage } from "@/components/create/stage";
import { useCreateState } from "@/components/create/store";
import { installedImages } from "@/components/images/library-store";
import { Group, Row, Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";
import { androidName } from "@/lib/android";
import type { DevicePreset } from "@/types/device";

/**
 * Step 1 of a new emulator: the form factor, with the device it will
 * make already standing on the stage and every later step summarised. Create
 * here makes that device; Next walks the rest of the choices.
 */
export function FormStep({ serial }: { serial: string }) {
  const { t } = useTranslation();
  const flow = useCreateFlow();
  const go = useStepNav();
  const { tab } = useShell();
  const { creation } = useCreateState();
  const { live, onTop } = useStepPresence(STEP_SCREEN.form, serial);
  const sdkPath = flow.sdkPath;

  // An agent can remove an image while this tab is away, with no event.
  useEffect(() => {
    if (tab === "create" && sdkPath) void installedImages.reload();
  }, [tab, sdkPath]);

  const forms = FORM_FACTORS.filter(
    (form) => flow.presetsLoading || flow.facets.forms[form] > 0,
  );
  const formIndex = forms.indexOf(flow.form);

  return (
    <Screen
      title={t("create.title")}
      subtitle={t("create.subtitle")}
      actions={<StepMeter step={1} />}
    >
      <div className="px-4">
        <Stage
          preset={flow.preset}
          height="clamp(14.5rem, 33vh, 19rem)"
          live={live}
          onTop={onTop}
          glow={glowOf(creation)}
        />
      </div>
      <Caption flow={flow} />

      <Group title={t("create.form.title")}>
        <div
          role="radiogroup"
          aria-label={t("create.form.title")}
          onKeyDown={(event) =>
            radioKeys(event, forms, formIndex, chooseForm, (form) => form)
          }
        >
          {forms.map((form) => (
            <FormRow
              key={form}
              form={form}
              flow={flow}
              focusable={form === flow.form}
            />
          ))}
        </div>
      </Group>

      <Group title={t("create.summary.title")}>
        <Row
          label={t("create.steps.model")}
          description={
            flow.preset ? modelName(flow.preset) : t("create.summary.none")
          }
          onPress={() => go("model")}
        />
        <Row
          label={t("create.steps.version")}
          description={versionLine(flow, t)}
          onPress={() => go("version")}
        />
        <Row
          label={t("create.steps.details")}
          description={t("create.summary.details", {
            name: flow.name || t("create.summary.none"),
            ram: gbLabel(flow.hardware.ramMb),
            storage: flow.hardware.storageGb,
          })}
          onPress={() => go("details")}
        />
      </Group>

      <Dock
        flow={flow}
        step="form"
        next={{ step: "model", label: t("create.steps.model") }}
      />
    </Screen>
  );
}

function FormRow({
  form,
  flow,
  focusable,
}: {
  form: FormFactor;
  flow: Flow;
  focusable: boolean;
}) {
  const { t } = useTranslation();
  const sample = defaultModel(flow.presets, form);
  const count = flow.facets.forms[form];
  return (
    <ChoiceRow
      checked={flow.form === form}
      onSelect={() => chooseForm(form)}
      focusable={focusable}
      dataKey={form}
      icon={
        <ShapeGlyph
          width={sample?.width ?? FALLBACK[form].width}
          height={sample?.height ?? FALLBACK[form].height}
          fold={form === "foldable"}
        />
      }
      label={t(`create.form.${form}`)}
      description={
        sample
          ? t("create.form.startsOn", { model: modelName(sample) })
          : undefined
      }
      detail={count > 0 ? t("create.form.count", { count }) : undefined}
    />
  );
}

const FALLBACK: Record<FormFactor, { width: number; height: number }> = {
  phone: { width: 1080, height: 2400 },
  tablet: { width: 1600, height: 2560 },
  foldable: { width: 2076, height: 2152 },
};

/** The device on the stage, by name, with its real numbers. */
function Caption({ flow }: { flow: Flow }) {
  const { t } = useTranslation();
  const preset = flow.preset;
  if (!preset) {
    return (
      <div className="px-5 pt-3 pb-6">
        <p className="text-muted text-sm">
          {flow.presetsError
            ? t("create.block.catalogFailed")
            : t("create.block.catalogLoading")}
        </p>
        {flow.presetsError ? (
          <button
            type="button"
            onClick={flow.reloadPresets}
            className="text-ink mt-2 text-sm font-medium underline-offset-2 hover:underline"
          >
            {t("create.retry")}
          </button>
        ) : null}
      </div>
    );
  }
  return (
    <div className="px-5 pt-3 pb-6">
      <h3
        key={preset.id}
        className="tick-in font-display text-ink truncate text-[1.375rem] leading-7 uppercase"
      >
        {modelName(preset)}
      </h3>
      <p className="font-data text-muted mt-1 text-xs">{specLine(preset)}</p>
      <p className="text-muted mt-1 text-xs">
        {preset.verified_dims
          ? t("create.dims.verified")
          : t("create.dims.template", { template: preset.avd_device_id })}
      </p>
    </div>
  );
}

export function specLine(preset: DevicePreset): string {
  const inches = physicalSize(preset).diagonalIn.toFixed(1);
  return `${inches}″ · ${preset.width}×${preset.height} · ${preset.density} dpi · ${preset.year}`;
}

export function versionLine(flow: Flow, t: TFunction): string {
  if (!flow.sdkReady) return t("create.block.noSdk");
  if (flow.imagesLoading) return t("create.block.imagesLoading");
  const image = flow.image?.image;
  if (!image || image.api_major === null) return t("create.summary.noImage");
  return `${androidName(image.api_major)} · API ${image.api_level}`;
}

/** How far a running create has got, for the glass on the stage. */
export function glowOf(creation: {
  running: boolean;
  phases: unknown[];
  at: number;
}): number {
  if (!creation.running || creation.phases.length === 0) return 0;
  return Math.min(1, (creation.at + 0.5) / creation.phases.length);
}
