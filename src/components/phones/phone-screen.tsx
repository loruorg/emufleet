"use client";

import { type ReactNode, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { useLast } from "@/components/compat/use-last";
import {
  Battery,
  Clone,
  Eye,
  Location,
  Network,
  Package,
  Rename,
  Trash,
} from "@/components/icons";
import {
  Calendar,
  Call,
  Camera,
  Globe,
  Message,
  Person,
  Photos,
  Renew,
} from "@/components/icons/phones";
import { useIsOnTop } from "@/components/phone/layer";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import {
  askNewIdentifiers,
  askRemovePhone,
  makeAnother,
} from "@/components/phones/actions";
import { PhoneFront } from "@/components/phones/front";
import { useInternetLine } from "@/components/phones/internet-line";
import { usePlaceName } from "@/components/phones/map/use-place-name";
import {
  countryName,
  languageName,
  modelName,
} from "@/components/phones/names";
import { RenamePhone } from "@/components/phones/phone-sheet";
import { ReopenLine } from "@/components/phones/reopen-line";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { usePhoneApps } from "@/components/phones/use-phone-apps";
import { useShell } from "@/components/shell/shell-context";
import {
  choosePhone,
  usePhone,
  usePhoneModel,
  usePhonesLoading,
} from "@/hooks/use-phones";
import type { Phone } from "@/types/phones";

/**
 * A screen of one phone. It stays drawn while the screen of a removed phone
 * slides away, and then it is gone.
 */
export function PhoneGuard({
  id,
  children,
}: {
  id: string;
  children: (phone: Phone) => ReactNode;
}) {
  const live = usePhone(id);
  const loading = usePhonesLoading();
  const { pop } = useShell();
  const onTop = useIsOnTop();
  const phone = useLast(live);

  useEffect(() => {
    if (!live && !loading && onTop) pop();
  }, [live, loading, onTop, pop]);
  // The phone that somebody looks at is the one that gets a dropped app.
  useEffect(() => {
    if (onTop) choosePhone(id);
  }, [id, onTop]);

  return phone ? children(phone) : null;
}

/** One phone: what changes often comes first, what it is comes last. */
export function PhoneScreen({ id }: { id: string }) {
  return (
    <PhoneGuard id={id}>{(phone) => <Details phone={phone} />}</PhoneGuard>
  );
}

function Details({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const apps = usePhoneApps(phone.id);
  const [renaming, setRenaming] = useState(false);
  const go = (screen: string, params: Record<string, string> = {}) =>
    push(screen, { id: phone.id, ...params });

  const { device } = phone;
  const place = usePlaceName(device.place);
  const internet = useInternetLine(phone);

  return (
    <Screen title={phone.name} hero={<Hero phone={phone} />}>
      <Group>
        <Row
          icon={<Location className="size-5" />}
          label={t("phones.place.title")}
          detail={
            phone.movement?.state === "playing"
              ? t("phones.place.moves")
              : device.place.is_on
                ? place
                : t("phones.off")
          }
          numeric={false}
          onPress={() => go(PHONE_SCREENS.place)}
        />
        <Row
          icon={<Battery className="size-5" />}
          label={t("phones.battery.title")}
          detail={t(
            device.battery.status === "charging"
              ? "phones.battery.charging"
              : "phones.battery.level",
            { percent: device.battery.percent },
          )}
          numeric={false}
          onPress={() => go(PHONE_SCREENS.battery)}
        />
        <Row
          icon={<Network className="size-5" />}
          label={t("phones.internet.title")}
          detail={internet}
          numeric={false}
          onPress={() => go(PHONE_SCREENS.internet)}
        />
        <Row
          icon={<Globe className="size-5" />}
          label={t("phones.region.title")}
          detail={t("phones.region.line", {
            country: countryName(phone.country),
            language: languageName(device.region.locale),
          })}
          numeric={false}
          onPress={() => go(PHONE_SCREENS.region)}
        />
      </Group>

      <Group title={t("phones.on.title")}>
        <Row
          icon={<Photos className="size-5" />}
          label={t("phones.files.title")}
          detail={count(device.files)}
          onPress={() => go(PHONE_SCREENS.files)}
        />
        {device.cameras.length > 0 ? (
          <Row
            icon={<Camera className="size-5" />}
            label={t("phones.camera.title")}
            onPress={() => go(PHONE_SCREENS.camera)}
          />
        ) : null}
        {(
          [
            ["contacts", Person, device.contacts],
            ["messages", Message, device.messages],
            ["calls", Call, device.calls],
            ["calendar", Calendar, device.calendar],
            ["apps", Package, device.apps],
          ] as const
        ).map(([kind, Glyph, list]) => (
          <Row
            key={kind}
            icon={<Glyph className="size-5" />}
            label={t(`phones.records.${kind}.title`)}
            detail={count(list)}
            onPress={() => go(PHONE_SCREENS.records, { kind })}
          />
        ))}
      </Group>

      <Group>
        <Row
          icon={<Eye className="size-5" />}
          label={t("phones.values.title")}
          description={t("phones.values.body")}
          onPress={() => go(PHONE_SCREENS.values)}
        />
        <Row
          icon={<Renew className="size-5" />}
          label={t("phones.renew.label")}
          description={t("phones.renew.note")}
          chevron={false}
          onPress={() => void askNewIdentifiers(phone)}
        />
      </Group>

      <Group>
        <Row
          icon={<Rename className="size-5" />}
          label={t("phones.rename.action")}
          chevron={false}
          onPress={() => setRenaming(true)}
        />
        <Row
          icon={<Clone className="size-5" />}
          label={t("phones.another")}
          description={t("phones.anotherNote")}
          chevron={false}
          onPress={async () => {
            const next = await makeAnother(phone);
            if (next) push(PHONE_SCREENS.phone, { id: next.id });
          }}
        />
        <Row
          icon={<Trash className="size-5" />}
          label={t("phones.remove.action")}
          chevron={false}
          onPress={() => void askRemovePhone(phone, apps.length)}
        />
      </Group>

      <ReopenLine phone={phone} />
      <RenamePhone
        phone={renaming ? phone : null}
        onClose={() => setRenaming(false)}
      />
    </Screen>
  );
}

/** Nothing is no number that somebody has to read. */
const count = (list: readonly unknown[]) =>
  list.length > 0 ? String(list.length) : undefined;

function Hero({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { tab, setPane } = useShell();
  const model = usePhoneModel(phone.modelId);
  const apps = usePhoneApps(phone.id);
  const full = modelName(model, phone);
  return (
    <div className="flex flex-col items-center px-5 pt-1 pb-7 text-center">
      <PhoneFront model={model} height={208} width={220} apps={apps} />
      <h2
        tabIndex={-1}
        data-screen-title=""
        dir="auto"
        className="font-display text-ink mt-5 max-w-full text-[1.375rem] leading-7 break-words uppercase"
      >
        {phone.name}
      </h2>
      <p className="text-muted mt-0.5 text-sm text-pretty">
        {full === phone.name ? model?.processor : full}
      </p>
      {tab === "apps" ? null : (
        <Pill
          size="lg"
          tone="solid"
          className="mt-4 min-w-44"
          onClick={() => {
            choosePhone(phone.id);
            setPane("apps");
          }}
        >
          {t("phones.show")}
        </Pill>
      )}
    </div>
  );
}
