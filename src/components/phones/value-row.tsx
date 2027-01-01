"use client";

import { useTranslation } from "react-i18next";

import { Switch } from "@/components/phone/screen";
import { change } from "@/components/phones/actions";
import { useMisfit } from "@/components/phones/use-misfit";
import { useLabels } from "@/components/phones/value-labels";
import {
  isChanged,
  isUnseen,
  type Leaf,
  readable,
  unitOf,
  writeValue,
} from "@/components/phones/values-model";
import { CopyButton } from "@/components/settings/primitives";
import { changeAt } from "@/hooks/phones-model";
import type { Phone } from "@/types/phones";

/** More than this is read in the sheet. */
const MAX_LINES = 6;

/** One value: press it to change it, or copy it. */
export function ValueRow({
  phone,
  leaf,
  withContext,
  isUnseenSaid,
  onPress,
}: {
  phone: Phone;
  leaf: Leaf;
  withContext: boolean;
  isUnseenSaid: boolean;
  onPress: () => void;
}) {
  const { t } = useTranslation();
  const labels = useLabels();
  const misfit = useMisfit(phone, leaf.path);
  const label = labels.value(leaf.path);
  const context = withContext ? labels.context(phone.device, leaf.path) : null;
  const changed = isChanged(phone, leaf.path);
  const text = writeValue(leaf.value);
  const unit = unitOf(leaf.path);
  const words = readable(leaf);
  const lines = text.split("\n");
  const shown =
    lines.length > MAX_LINES
      ? [...lines.slice(0, MAX_LINES - 1), "…"].join("\n")
      : text;
  const isSwitch = typeof leaf.value === "boolean";

  return (
    <div className="split-row flex items-center">
      <button
        type="button"
        data-pressable
        onClick={onPress}
        className="group-row min-h-12 min-w-0 flex-1 py-2.5 pr-2 pl-4 text-left"
      >
        <span className="text-ink flex items-center gap-2 text-base leading-5">
          <span className="min-w-0 wrap-anywhere">{label}</span>
          {changed ? (
            <span
              role="img"
              aria-label={t("phones.values.changed")}
              title={t("phones.values.changed")}
              className="bg-ink block size-1.5 shrink-0 rounded-full"
            />
          ) : null}
        </span>
        {context ? (
          <span className="text-muted block text-xs break-words">
            {context}
          </span>
        ) : null}
        {isSwitch ? null : (
          <span className="font-data text-muted mt-0.5 block text-xs wrap-anywhere whitespace-pre-line">
            {leaf.value === undefined
              ? t("phones.values.derived")
              : shown === ""
                ? t("phones.values.empty")
                : shown}
            {unit && shown ? `${/^[%°]$/.test(unit) ? "" : " "}${unit}` : ""}
            {words ? ` (${words})` : ""}
          </span>
        )}
        {misfit ? (
          <span className="text-ink mt-1 block text-xs text-pretty">
            {misfit}
          </span>
        ) : null}
        {!isUnseenSaid && isUnseen(phone, leaf.path) ? (
          <span className="text-muted mt-1 block text-xs text-pretty">
            {t("phones.unseen")}
          </span>
        ) : null}
      </button>
      {isSwitch ? (
        <span className="mr-4">
          <Switch
            checked={leaf.value === true}
            label={label}
            onChange={(next) =>
              change(phone, changeAt(phone.device, leaf.path, next))
            }
          />
        </span>
      ) : (
        <span className="mr-2">
          <CopyButton
            value={text}
            label={t("phones.values.copy", { name: label })}
          />
        </span>
      )}
    </div>
  );
}
