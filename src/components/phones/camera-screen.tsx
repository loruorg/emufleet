"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Close } from "@/components/icons";
import { Camera } from "@/components/icons/phones";
import { useIsOnTop } from "@/components/phone/layer";
import { Group, RoundButton, Screen } from "@/components/phone/screen";
import { attempt, change } from "@/components/phones/actions";
import { fileName } from "@/components/phones/files-model";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { ReopenLine } from "@/components/phones/reopen-line";
import { UnseenNote } from "@/components/phones/unseen-note";
import { chooseView } from "@/lib/dialogs";
import { useFileDropClaim } from "@/lib/file-drop-claim";
import { cn } from "@/lib/utils";
import type { Phone, PhoneCamera } from "@/types/phones";

type Facing = PhoneCamera["facing"];
const SIDES: readonly Facing[] = ["back", "front", "external"];

/** What the cameras of one side see: all of them look at the same thing. */
export function viewOf(
  cameras: readonly PhoneCamera[],
  side: Facing,
): string | null {
  return cameras.find((camera) => camera.facing === side)?.view ?? null;
}

export function CameraScreen({ id }: { id: string }) {
  return (
    <PhoneGuard id={id}>{(phone) => <Cameras phone={phone} />}</PhoneGuard>
  );
}

function Cameras({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { cameras } = phone.device;
  const [over, setOver] = useState(false);
  const sides = SIDES.filter((side) =>
    cameras.some((camera) => camera.facing === side),
  );

  const show = (side: Facing, view: string | null) =>
    change(phone, {
      cameras: cameras.map((camera) => {
        if (camera.facing !== side) return camera;
        const { view: _, ...rest } = camera;
        return view === null ? rest : { ...rest, view };
      }),
    });
  const choose = (side: Facing) =>
    attempt(phone.name, async () => {
      const picked = await chooseView(
        t("phones.camera.choose"),
        t("phones.camera.kinds"),
      );
      if (picked) show(side, picked);
    });

  const [first] = sides;
  useFileDropClaim(useIsOnTop() && first !== undefined, {
    onOver: setOver,
    onDrop: ([path]) => {
      if (first && path) show(first, path);
    },
  });

  return (
    <Screen title={t("phones.camera.title")}>
      <UnseenNote phone={phone} path="cameras" />
      {first ? (
        <>
          <div className="px-4 pb-6">
            <button
              type="button"
              onClick={() => void choose(first)}
              className={cn(
                "add-area bg-panel text-ink flex w-full flex-col items-center px-6 py-8 text-center",
                over && "bg-raised",
              )}
            >
              <Camera className="size-9" weight={1.2} />
              <span className="mt-3 text-base font-medium">
                {t(over ? "phones.camera.drop" : "phones.camera.choose")}
              </span>
              <span className="text-muted mt-1 max-w-[32ch] text-sm text-pretty">
                {t("phones.camera.note")}
              </span>
            </button>
          </div>
          <Group>
            {sides.map((side) => (
              <Side
                key={side}
                label={t(`phones.camera.${side}`)}
                view={viewOf(cameras, side)}
                onPress={() => void choose(side)}
                onRemove={() => show(side, null)}
              />
            ))}
          </Group>
        </>
      ) : (
        <p className="text-muted px-5 text-sm">{t("phones.camera.none")}</p>
      )}
      <ReopenLine phone={phone} />
    </Screen>
  );
}

function Side({
  label,
  view,
  onPress,
  onRemove,
}: {
  label: string;
  view: string | null;
  onPress: () => void;
  onRemove: () => void;
}) {
  const { t } = useTranslation();
  const name = view === null ? null : fileName(view);
  return (
    <div className="split-row flex items-center">
      <button
        type="button"
        data-pressable
        onClick={onPress}
        className="group-row min-h-12 min-w-0 flex-1 py-2.5 pr-2 pl-4 text-left"
      >
        <span className="text-ink block text-base leading-5">{label}</span>
        <span className="text-muted mt-0.5 block text-sm wrap-anywhere">
          {name ?? t("phones.camera.room")}
        </span>
      </button>
      {name ? (
        <RoundButton
          label={t("phones.camera.remove", { name })}
          onClick={onRemove}
          className="text-muted hover:text-ink mr-2"
        >
          <Close className="size-4" />
        </RoundButton>
      ) : null}
    </div>
  );
}
