"use client";

import { useState } from "react";
import { useTranslation } from "react-i18next";

import { Plus } from "@/components/icons";
import { Choice, Toggle } from "@/components/phone/controls";
import {
  Group,
  Pill,
  Row,
  Screen,
  SelectMark,
} from "@/components/phone/screen";
import { attempt, change } from "@/components/phones/actions";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { ReopenLine } from "@/components/phones/reopen-line";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { TextValue } from "@/components/phones/text-value";
import { UnseenNote } from "@/components/phones/unseen-note";
import { ROUTES } from "@/components/routes/model";
import { useEgress } from "@/components/routes/store";
import { Segmented } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import {
  followPhoneRoute,
  setPhoneRoute,
  usePhoneCountries,
} from "@/hooks/use-phones";
import type { Phone, PhoneMobile, PhoneRoute } from "@/types/phones";

const KINDS = ["wifi", "mobile", "none"] as const;
const MOBILE: readonly PhoneMobile["type"][] = ["5g", "lte", "3g", "2g"];

/** What a strong, a middle and a weak signal measure. */
const SIGNAL = {
  strong: { wifi: -48, mobile: -80 },
  good: { wifi: -62, mobile: -95 },
  weak: { wifi: -82, mobile: -116 },
} as const;
type Signal = keyof typeof SIGNAL;
const SIGNALS: readonly Signal[] = ["strong", "good", "weak"];

function signalOf(dbm: number, kind: "wifi" | "mobile"): Signal {
  const near = (signal: Signal) => Math.abs(SIGNAL[signal][kind] - dbm);
  return SIGNALS.reduce((a, b) => (near(b) < near(a) ? b : a));
}

export function InternetScreen({ id }: { id: string }) {
  return (
    <PhoneGuard id={id}>{(phone) => <Internet phone={phone} />}</PhoneGuard>
  );
}

function Internet({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { network, sim } = phone.device;
  const countries = usePhoneCountries();
  const operators =
    countries.find((country) => country.code === phone.country)?.operators ??
    [];
  const kind =
    network.is_airplane || network.kind === "none" ? "none" : network.kind;

  const signal = (on: "wifi" | "mobile") => {
    const dbm =
      on === "wifi" ? network.wifi.rssi_dbm : network.mobile.signal_dbm;
    return (
      <Choice
        label={t("phones.internet.signal")}
        value={signalOf(dbm, on)}
        choices={SIGNALS.map((key) => ({
          key,
          label: t(`phones.internet.signals.${key}`),
        }))}
        onChange={(key) =>
          change(phone, {
            network:
              on === "wifi"
                ? { wifi: { rssi_dbm: SIGNAL[key].wifi } }
                : { mobile: { signal_dbm: SIGNAL[key].mobile } },
          })
        }
      />
    );
  };

  return (
    <Screen title={t("phones.internet.title")}>
      <UnseenNote phone={phone} path="network" />
      <div className="px-4 pb-4">
        <Segmented
          label={t("phones.internet.kind")}
          value={kind === "ethernet" ? "wifi" : kind}
          options={KINDS.map((value) => ({
            value,
            label: t(`phones.internet.${value}`),
          }))}
          onChange={(next) =>
            change(phone, {
              network: {
                kind: next,
                // Airplane mode would keep it off.
                ...(network.is_airplane ? { is_airplane: false } : {}),
              },
            })
          }
          layoutId={`phone-network-${phone.id}`}
        />
      </div>

      {kind === "wifi" || kind === "ethernet" ? (
        <Group>
          <TextValue
            label={t("phones.internet.ssid")}
            value={network.wifi.ssid}
            onChange={(ssid) => change(phone, { network: { wifi: { ssid } } })}
          />
          {signal("wifi")}
        </Group>
      ) : null}
      {kind === "mobile" ? (
        <Group>
          <Row
            label={t("phones.region.operator")}
            detail={sim.operator_name}
            numeric={false}
            disabled={operators.length === 0}
            onPress={() =>
              push(PHONE_SCREENS.choose, { id: phone.id, what: "operator" })
            }
          />
          <Choice
            label={t("phones.internet.type")}
            value={network.mobile.type}
            choices={MOBILE.map((key) => ({
              key,
              label: t(`phones.internet.types.${key}`),
            }))}
            onChange={(type) =>
              change(phone, { network: { mobile: { type } } })
            }
          />
          {signal("mobile")}
        </Group>
      ) : null}

      {kind === "none" ? null : <Routes phone={phone} />}

      <Group>
        <Row
          label={t("phones.internet.more")}
          onPress={() =>
            push(PHONE_SCREENS.group, { id: phone.id, group: "network" })
          }
        />
      </Group>
      <ReopenLine phone={phone} />
    </Screen>
  );
}

/** Where the traffic leaves, and the country that comes with it. */
function Routes({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { library } = useEgress();
  const [busy, setBusy] = useState(false);
  const routes = [...(library?.proxies ?? []), ...(library?.vpns ?? [])];
  const { route } = phone;
  const isGone =
    library !== null &&
    route.kind === "route" &&
    !routes.some((entry) => entry.id === route.routeId);

  const run = async (work: () => Promise<void>) => {
    setBusy(true);
    await attempt(phone.name, work);
    setBusy(false);
  };
  const use = (next: PhoneRoute) =>
    void run(() => setPhoneRoute(phone.id, next, phone.followsRoute));
  const mark = (on: boolean) => <SelectMark on={on} />;

  return (
    <>
      <Group title={t("phones.internet.through")}>
        <div role="radiogroup" aria-label={t("phones.internet.through")}>
          <RadioRow
            label={t("phones.internet.computer")}
            checked={route.kind === "computer"}
            disabled={busy}
            onPress={() => use({ kind: "computer" })}
          />
          {routes.map((entry) => (
            <RadioRow
              key={entry.id}
              label={entry.name}
              description={entry.kind === "vpn" ? entry.endpoint : entry.host}
              checked={route.kind === "route" && route.routeId === entry.id}
              disabled={busy}
              onPress={() => use({ kind: "route", routeId: entry.id })}
            />
          ))}
          {isGone ? (
            <Row
              label={t("phones.internet.goneRoute")}
              description={t("phones.internet.goneNote")}
            >
              {mark(true)}
            </Row>
          ) : null}
        </div>
        <Row
          icon={<Plus className="size-5" />}
          label={t("phones.internet.addProxy")}
          chevron={false}
          onPress={() => push(ROUTES.add, { back: "1" })}
        />
        <Row
          icon={<Plus className="size-5" />}
          label={t("phones.internet.addVpn")}
          chevron={false}
          onPress={() => push(ROUTES.import, { kind: "vpn" })}
        />
      </Group>
      {/* The own connection of the computer moves the phone nowhere. */}
      {route.kind === "route" ? (
        <Group>
          <Toggle
            label={t("phones.internet.follows")}
            description={t("phones.internet.followsNote")}
            checked={phone.followsRoute}
            disabled={busy}
            onChange={(follows) =>
              void run(() => setPhoneRoute(phone.id, phone.route, follows))
            }
          />
          {phone.followsRoute ? (
            <div className="px-4 pb-3.5">
              <Pill
                size="sm"
                disabled={busy}
                onClick={() => void run(() => followPhoneRoute(phone.id))}
              >
                {t(busy ? "phones.internet.reading" : "phones.internet.again")}
              </Pill>
            </div>
          ) : null}
        </Group>
      ) : null}
    </>
  );
}

function RadioRow({
  label,
  description,
  checked,
  disabled,
  onPress,
}: {
  label: string;
  description?: string;
  checked: boolean;
  disabled: boolean;
  onPress: () => void;
}) {
  return (
    <button
      type="button"
      role="radio"
      aria-checked={checked}
      disabled={disabled}
      data-pressable
      onClick={onPress}
      className="group-row flex min-h-12 w-full items-center gap-3 px-4 py-2.5 text-left"
    >
      <span className="min-w-0 flex-1">
        <span className="text-ink block text-base leading-5 break-words">
          {label}
        </span>
        {description ? (
          <span className="font-data text-muted mt-0.5 block text-xs leading-4 wrap-anywhere">
            {description}
          </span>
        ) : null}
      </span>
      <SelectMark on={checked} />
    </button>
  );
}
