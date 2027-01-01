"use client";

import { memo, useCallback, useState } from "react";
import { useTranslation } from "react-i18next";

import { Plus } from "@/components/icons";
import { Pill, RoundButton, Screen } from "@/components/phone/screen";
import { useHold } from "@/components/phone/use-hold";
import { EmptyFront, frontSize, PhoneFront } from "@/components/phones/front";
import { modelLine } from "@/components/phones/names";
import { PhoneSheet } from "@/components/phones/phone-sheet";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { isOpen, usePhoneApps } from "@/components/phones/use-phone-apps";
import { useShell } from "@/components/shell/shell-context";
import {
  reloadPhones,
  usePhoneModel,
  usePhoneModels,
  usePhones,
  usePhonesError,
  usePhonesLoading,
} from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

/** The room for one front in the grid. */
const FRONT = { width: 128, height: 212 };

/** The Phones tab: every phone as its own front, as large as it really is. */
export function PhonesHome() {
  const { t } = useTranslation();
  const { push } = useShell();
  const phones = usePhones();
  const models = usePhoneModels();
  const loading = usePhonesLoading();
  const error = usePhonesError();
  const [menuFor, setMenuFor] = useState<string | null>(null);
  const openMenu = useCallback((phone: Phone) => setMenuFor(phone.id), []);

  // One scale for all, so that a small phone is small next to a large one.
  const tallest = Math.max(
    150,
    ...phones
      .map((phone) => models.find((model) => model.id === phone.modelId))
      .filter((model) => model?.kind !== "tablet")
      .map((model) => frontSize(model ?? null).height),
  );
  const scale = FRONT.height / tallest;

  return (
    <Screen
      title={t("phones.title")}
      actions={
        <RoundButton
          label={t("phones.new.action")}
          onClick={() => push(PHONE_SCREENS.new)}
        >
          <Plus className="size-5" />
        </RoundButton>
      }
    >
      {error ? (
        <div className="px-5 pb-6">
          <p className="text-ink text-base">{t("phones.unread")}</p>
          <p className="text-muted mt-1 text-sm break-words">{error}</p>
          <Pill className="mt-4" onClick={() => void reloadPhones()}>
            {t("phone.retry")}
          </Pill>
        </div>
      ) : loading ? null : (
        <ul
          aria-label={t("phones.title")}
          className="phone-grid grid gap-x-2 gap-y-6 px-3"
        >
          {phones.map((phone) => (
            <li key={phone.id} className="min-w-0">
              <PhoneTile phone={phone} scale={scale} onMenu={openMenu} />
            </li>
          ))}
          <li className="min-w-0">
            <button
              type="button"
              onClick={() => push(PHONE_SCREENS.new)}
              className="phone-tile"
            >
              <span
                className="flex items-end justify-center"
                style={{ height: FRONT.height }}
              >
                <EmptyFront height={150 * scale}>
                  <Plus className="text-ink size-7" />
                </EmptyFront>
              </span>
              <span className="text-ink mt-3 text-base font-medium">
                {t("phones.new.action")}
              </span>
            </button>
          </li>
        </ul>
      )}
      <PhoneSheet phoneId={menuFor} onClose={() => setMenuFor(null)} />
    </Screen>
  );
}

const PhoneTile = memo(function PhoneTile({
  phone,
  scale,
  onMenu,
}: {
  phone: Phone;
  scale: number;
  onMenu: (phone: Phone) => void;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const model = usePhoneModel(phone.modelId);
  const apps = usePhoneApps(phone.id);
  const open = apps.filter(isOpen).length;
  const { swallow, ...hold } = useHold(() => onMenu(phone));
  const size = frontSize(model);
  const line = modelLine(model, phone);

  return (
    <button
      type="button"
      data-phone-id={phone.id}
      onClick={() => {
        if (!swallow()) push(PHONE_SCREENS.phone, { id: phone.id });
      }}
      onContextMenu={(event) => {
        event.preventDefault();
        onMenu(phone);
      }}
      className="phone-tile"
      {...hold}
    >
      <span
        className="flex items-end justify-center"
        style={{ height: FRONT.height }}
      >
        <PhoneFront
          model={model}
          height={Math.min(FRONT.height, size.height * scale)}
          width={FRONT.width}
          apps={apps}
        />
      </span>
      <span
        dir="auto"
        className="text-ink mt-3 w-full text-base leading-5 font-medium break-words"
      >
        {phone.name}
      </span>
      {line ? (
        <span className="text-muted mt-0.5 w-full text-xs break-words">
          {line}
        </span>
      ) : null}
      <span className="text-muted mt-0.5 flex items-center gap-1.5 text-xs">
        {open > 0 ? (
          <span
            aria-hidden="true"
            className="bg-ink block size-[5px] rounded-full"
          />
        ) : null}
        {open > 0
          ? t("phones.open", { count: open })
          : t("phones.apps", { count: apps.length })}
      </span>
    </button>
  );
});
