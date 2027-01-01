"use client";

import { type FormEvent, useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { Choice, Toggle } from "@/components/phone/controls";
import { Group, Pill, Row, Screen } from "@/components/phone/screen";
import { change } from "@/components/phones/actions";
import {
  countryName,
  localeName,
  phoneClock,
  zoneCity,
  zoneOffset,
} from "@/components/phones/names";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { ReopenLine } from "@/components/phones/reopen-line";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { UnseenNote } from "@/components/phones/unseen-note";
import { useShell } from "@/components/shell/shell-context";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@/components/ui/dialog";
import { Input } from "@/components/ui/input";
import { isListed, type Phone } from "@/types/phones";

/** The steps of Android's own setting for the size of text. */
const SIZES = ["0.85", "1", "1.15", "1.3", "1.5", "2"] as const;

export function RegionScreen({ id }: { id: string }) {
  return <PhoneGuard id={id}>{(phone) => <Region phone={phone} />}</PhoneGuard>;
}

/** The country first: the values under it come along when it changes. */
function Region({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const { region, sim, clock } = phone.device;
  const now = useNow(clock.offset_ms);
  const [setting, setSetting] = useState(false);
  const choose = (what: string) => () =>
    push(PHONE_SCREENS.choose, { id: phone.id, what });

  return (
    <Screen title={t("phones.region.title")}>
      <UnseenNote phone={phone} path="region" />
      <Group footer={t("phones.region.note")}>
        <Row
          label={t("phones.region.country")}
          detail={countryName(phone.country)}
          numeric={false}
          onPress={choose("country")}
        />
      </Group>
      <Group>
        <Row
          label={t("phones.region.language")}
          detail={localeName(region.locale)}
          numeric={false}
          onPress={choose("language")}
        />
        <Row
          label={t("phones.region.zone")}
          detail={t("phones.region.zoneLine", {
            city: zoneCity(region.time_zone),
            offset: zoneOffset(region.time_zone, now),
          })}
          numeric={false}
          onPress={choose("zone")}
        />
        <Row
          label={t("phones.region.operator")}
          detail={sim.operator_name}
          numeric={false}
          onPress={choose("operator")}
        />
      </Group>
      <Group>
        <Row
          label={t("phones.region.clock")}
          description={
            isListed(phone.unseen, "clock") && !isListed(phone.unseen, "region")
              ? t("phones.unseen")
              : undefined
          }
          detail={phoneClock(phone, now)}
          onPress={() => setSetting(true)}
        />
        <Toggle
          label={t("phones.region.hours")}
          checked={region.is_24_hour}
          onChange={(is_24_hour) => change(phone, { region: { is_24_hour } })}
        />
        <Choice
          label={t("phones.region.size")}
          value={String(region.font_scale)}
          missing={percent(region.font_scale)}
          choices={SIZES.map((key) => ({ key, label: percent(Number(key)) }))}
          onChange={(size) =>
            change(phone, { region: { font_scale: Number(size) } })
          }
        />
      </Group>
      <ReopenLine phone={phone} />
      <ClockSheet
        phone={phone}
        open={setting}
        onClose={() => setSetting(false)}
      />
    </Screen>
  );
}

const percent = (scale: number) => `${Math.round(scale * 100)}%`;

/** Steps on for a clock on screen, and at once when somebody sets it. */
function useNow(offset: number): number {
  const [now, setNow] = useState(() => Date.now());
  // biome-ignore lint/correctness/useExhaustiveDependencies: a new offset is the moment to read the time.
  useEffect(() => {
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), 5_000);
    return () => window.clearInterval(timer);
  }, [offset]);
  return now;
}

/** `2026-03-01T09:30` in the time zone of the phone, for the field. */
function toField(at: number, timeZone: string): string {
  const parts = Object.fromEntries(
    new Intl.DateTimeFormat("en-CA", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    })
      .formatToParts(at)
      .map((part) => [part.type, part.value]),
  );
  return `${parts.year}-${parts.month}-${parts.day}T${parts.hour}:${parts.minute}`;
}

/** How far the clock of the field is from the one of this computer. */
function offsetOf(field: string, timeZone: string, now: number): number {
  const asUtc = (text: string) => Date.parse(`${text}:00Z`);
  const ahead = asUtc(field) - asUtc(toField(now, timeZone));
  return Number.isFinite(ahead) ? ahead : 0;
}

function ClockSheet({
  phone,
  open,
  onClose,
}: {
  phone: Phone;
  open: boolean;
  onClose: () => void;
}) {
  return (
    <Dialog open={open} onOpenChange={(next) => !next && onClose()}>
      <DialogContent>
        {open ? <ClockForm phone={phone} onClose={onClose} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function ClockForm({ phone, onClose }: { phone: Phone; onClose: () => void }) {
  const { t } = useTranslation();
  const id = useId();
  const { region, clock } = phone.device;
  const [field, setField] = useState(() =>
    toField(Date.now() + clock.offset_ms, region.time_zone),
  );
  const set = (offset_ms: number) => {
    onClose();
    change(phone, { clock: { offset_ms } });
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    set(offsetOf(field, region.time_zone, Date.now()));
  };
  return (
    <form onSubmit={submit} className="flex flex-col gap-4">
      <DialogHeader>
        <DialogTitle>{t("phones.region.clock")}</DialogTitle>
        <DialogDescription>{t("phones.region.clockNote")}</DialogDescription>
      </DialogHeader>
      <Input
        id={id}
        type="datetime-local"
        value={field}
        required
        aria-label={t("phones.region.clock")}
        onChange={(event) => setField(event.target.value)}
      />
      <DialogFooter className="flex-col-reverse items-stretch">
        {clock.offset_ms !== 0 ? (
          <Pill tone="ghost" className="h-11 w-full" onClick={() => set(0)}>
            {t("phones.region.clockSame")}
          </Pill>
        ) : null}
        <Pill type="submit" tone="solid" size="lg" className="w-full">
          {t("phones.save")}
        </Pill>
      </DialogFooter>
    </form>
  );
}
