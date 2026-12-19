"use client";

import { useEffect, useMemo, useRef } from "react";
import { useTranslation } from "react-i18next";

import {
  ChoiceRow,
  Dock,
  radioKeys,
  ShapeGlyph,
  StepMeter,
} from "@/components/create/chrome";
import {
  ALL_BRANDS,
  FORM_FACTORS,
  type FormFactor,
  filterPresets,
} from "@/components/create/facets";
import {
  chooseForm,
  chooseModel,
  STEP_SCREEN,
  useCreateFlow,
  useStepPresence,
} from "@/components/create/flow";
import { modelName, searchKey } from "@/components/create/geometry";
import { Stage } from "@/components/create/stage";
import { Failure, Loading } from "@/components/create/states";
import { patchDraft, useCreateState } from "@/components/create/store";
import { Search } from "@/components/icons";
import { Group, Pill, Screen } from "@/components/phone/screen";
import { Input } from "@/components/ui/input";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { cn } from "@/lib/utils";
import type { DevicePreset } from "@/types/device";

/** Matches from other form factors shown under a search, at most. */
const OTHERS_LIMIT = 24;

/**
 * Step 2: the model, from the real catalog. The slab above the list morphs to
 * each model as it is picked, so the list is read as shapes, not only names.
 */
export function ModelStep({ serial }: { serial: string }) {
  const { t } = useTranslation();
  const flow = useCreateFlow();
  const { draft } = useCreateState();
  const { live, onTop } = useStepPresence(STEP_SCREEN.model, serial);
  const list = useRef<HTMLDivElement>(null);

  const keys = useMemo(() => {
    const map = new Map<string, string>();
    for (const preset of flow.presets) map.set(preset.id, searchKey(preset));
    return map;
  }, [flow.presets]);

  const query = draft.query.trim();
  const rows = useMemo(
    () =>
      filterPresets(flow.presets, keys, {
        query,
        brand: draft.brand,
        form: flow.form,
      }),
    [flow.presets, keys, query, draft.brand, flow.form],
  );
  const others = useMemo(
    () =>
      query.length === 0
        ? []
        : filterPresets(flow.presets, keys, {
            query,
            brand: draft.brand,
            form: null,
          }).filter((preset) => preset.form_factor !== flow.form),
    [flow.presets, keys, query, draft.brand, flow.form],
  );

  const selectedId = flow.preset?.id ?? null;
  const index = rows.findIndex((row) => row.id === selectedId);

  // Open on the chosen model rather than the top of a 200-row list.
  useEffect(() => {
    if (!live) return;
    const node = list.current?.querySelector<HTMLElement>(
      '[aria-checked="true"]',
    );
    node?.scrollIntoView({ block: "center" });
  }, [live]);

  const plural = t(`create.plural.${flow.form}`);

  return (
    <Screen
      title={t("create.steps.model")}
      compact
      actions={<StepMeter step={2} />}
      toolbar={
        <div className="flex flex-col gap-2">
          <Stage
            preset={flow.preset}
            height="clamp(8.5rem, 19vh, 10.5rem)"
            live={live}
            onTop={onTop}
            fill={0.72}
          />
          <div className="relative">
            <Search
              aria-hidden="true"
              className="text-muted pointer-events-none absolute top-1/2 left-3.5 size-4 -translate-y-1/2"
            />
            <Input
              type="search"
              value={draft.query}
              onChange={(event) => patchDraft({ query: event.target.value })}
              aria-label={t("create.model.search")}
              placeholder={t("create.model.search")}
              className="h-10 rounded-full pl-10 text-base"
            />
          </div>
          <div className="flex items-center gap-2">
            <FormSwitch
              form={flow.form}
              counts={flow.facets.forms}
              loading={flow.presetsLoading}
            />
            <Select
              value={draft.brand}
              onValueChange={(brand) => patchDraft({ brand })}
            >
              <SelectTrigger
                aria-label={t("create.model.brand")}
                className="w-[7.75rem] shrink-0 rounded-full pl-3.5 data-[size=default]:h-9"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value={ALL_BRANDS}>
                  {t("create.model.allBrands")}
                </SelectItem>
                {flow.facets.brands.map((brand) => (
                  <SelectItem key={brand.slug} value={brand.slug}>
                    {brand.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
        </div>
      }
    >
      {flow.presetsError ? (
        <Failure
          title={t("create.model.failed")}
          command="list_device_presets"
          message={flow.presetsError}
          action={t("create.retry")}
          onAction={flow.reloadPresets}
        />
      ) : flow.presetsLoading ? (
        <Loading label={t("create.block.catalogLoading")} />
      ) : (
        <>
          {rows.length > 0 ? (
            <Group
              title={t("create.model.count", {
                count: rows.length,
                form: plural,
              })}
            >
              <div
                ref={list}
                role="radiogroup"
                aria-label={t("create.model.listLabel", { form: plural })}
                onKeyDown={(event) =>
                  radioKeys(event, rows, index, chooseModel, (row) => row.id)
                }
              >
                {rows.map((preset, at) => (
                  <ModelRow
                    key={preset.id}
                    preset={preset}
                    checked={preset.id === selectedId}
                    focusable={index === -1 ? at === 0 : at === index}
                  />
                ))}
              </div>
            </Group>
          ) : (
            <div className="px-5 pb-6">
              <p className="text-ink text-sm">
                {t("create.model.emptyTitle", { form: plural.toLowerCase() })}
              </p>
              <p className="text-muted mt-1 text-xs">
                {others.length > 0
                  ? t("create.model.emptyOthers", { count: others.length })
                  : t("create.model.emptyBody")}
              </p>
              {draft.query || draft.brand !== ALL_BRANDS ? (
                <Pill
                  size="sm"
                  className="mt-3"
                  onClick={() => patchDraft({ query: "", brand: ALL_BRANDS })}
                >
                  {t("create.model.clear")}
                </Pill>
              ) : null}
            </div>
          )}

          {others.length > 0 ? (
            <Group title={t("create.model.others", { count: others.length })}>
              <div
                role="radiogroup"
                aria-label={t("create.model.others", { count: others.length })}
              >
                {others.slice(0, OTHERS_LIMIT).map((preset) => (
                  <ModelRow
                    key={preset.id}
                    preset={preset}
                    checked={false}
                    showForm
                  />
                ))}
              </div>
            </Group>
          ) : null}
        </>
      )}

      <Dock
        flow={flow}
        step="model"
        next={{ step: "version", label: t("create.steps.version") }}
      />
    </Screen>
  );
}

function ModelRow({
  preset,
  checked,
  focusable,
  showForm = false,
}: {
  preset: DevicePreset;
  checked: boolean;
  focusable?: boolean;
  showForm?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <ChoiceRow
      checked={checked}
      onSelect={() => chooseModel(preset)}
      focusable={focusable}
      dataKey={preset.id}
      icon={
        <ShapeGlyph
          width={preset.width}
          height={preset.height}
          fold={preset.form_factor === "foldable"}
        />
      }
      label={modelName(preset)}
      description={
        <span className="font-data">
          {showForm ? `${t(`create.form.${preset.form_factor}`)} · ` : ""}
          {preset.year} · {preset.width}×{preset.height} · {preset.density} dpi
        </span>
      }
    />
  );
}

/**
 * Phone, tablet or foldable, as one segmented control. The thumb slides to
 * the choice; switching starts that form on its default model.
 */
function FormSwitch({
  form,
  counts,
  loading,
}: {
  form: FormFactor;
  counts: Record<FormFactor, number>;
  loading: boolean;
}) {
  const { t } = useTranslation();
  const index = FORM_FACTORS.indexOf(form);
  return (
    <div className="min-w-0 flex-1">
      <div
        role="radiogroup"
        aria-label={t("create.form.title")}
        className="bg-sunken relative grid grid-cols-3 rounded-full p-0.5"
        onKeyDown={(event) =>
          radioKeys(
            event,
            FORM_FACTORS.filter((f) => loading || counts[f] > 0),
            index,
            chooseForm,
            (f) => `form-${f}`,
          )
        }
      >
        <span
          aria-hidden="true"
          className="create-thumb bg-thumb absolute inset-y-0.5 left-0.5 rounded-full shadow-[0_1px_3px_var(--cast-near)]"
          style={{
            width: "calc((100% - 0.25rem) / 3)",
            transform: `translateX(${index * 100}%)`,
          }}
        />
        {FORM_FACTORS.map((value) => {
          const active = value === form;
          return (
            <button
              key={value}
              type="button"
              role="radio"
              aria-checked={active}
              tabIndex={active ? 0 : -1}
              data-choice={`form-${value}`}
              disabled={!loading && counts[value] === 0}
              onClick={() => chooseForm(value)}
              className={cn(
                "relative z-10 h-8 rounded-full text-xs font-medium outline-none",
                "focus-visible:shadow-[inset_0_0_0_2px_var(--ring)] disabled:opacity-(--disabled)",
                active ? "text-ink" : "text-muted hover:text-ink",
              )}
            >
              {t(`create.plural.${value}`)}
            </button>
          );
        })}
      </div>
    </div>
  );
}
