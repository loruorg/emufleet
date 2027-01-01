"use client";

import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { putOnPhone } from "@/components/compat/actions";
import { AppIcon, BusyRing } from "@/components/compat/app-icon";
import { Plus } from "@/components/icons";
import { Group, Row } from "@/components/phone/screen";
import { useCompatApps } from "@/hooks/use-compat";
import type { Phone } from "@/types/phones";

/** On an empty phone: the apps of the other phones, one press from this one. */
export function OtherPhonesApps({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const apps = useCompatApps();
  const [busy, setBusy] = useState<ReadonlySet<string>>(new Set());
  // The same app on three phones is one line.
  const offered = useMemo(() => {
    const byPackage = new Map(apps.map((app) => [app.package, app]));
    return [...byPackage.values()].filter((app) => app.phoneId !== phone.id);
  }, [apps, phone.id]);
  if (offered.length === 0) return null;

  return (
    <Group title={t("phones.others.title")} className="pt-8">
      {offered.map((app) => (
        <Row
          key={app.id}
          icon={
            <span className="relative grid size-9 place-items-center">
              {busy.has(app.id) ? <BusyRing /> : null}
              <AppIcon
                name={app.name}
                icon={app.icon}
                className={busy.has(app.id) ? "size-6" : "size-9"}
              />
            </span>
          }
          label={
            <span dir="auto" className="break-words">
              {app.name}
            </span>
          }
          className="app-row"
          disabled={busy.has(app.id)}
          chevron={false}
          onPress={async () => {
            setBusy((set) => new Set(set).add(app.id));
            await putOnPhone(app, phone.id);
            setBusy((set) => {
              const next = new Set(set);
              next.delete(app.id);
              return next;
            });
          }}
        >
          <Plus className="text-muted size-5 shrink-0" />
        </Row>
      ))}
    </Group>
  );
}
