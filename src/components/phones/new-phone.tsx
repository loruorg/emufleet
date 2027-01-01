"use client";

import { useDeferredValue, useId, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { BusyRing } from "@/components/compat/app-icon";
import { Group, Row, Screen } from "@/components/phone/screen";
import { addPhone } from "@/components/phones/actions";
import { PhoneFront } from "@/components/phones/front";
import { findModels, makersOf } from "@/components/phones/model-search";
import { SearchField } from "@/components/phones/search-field";
import { useShell } from "@/components/shell/shell-context";
import { usePhoneModels } from "@/hooks/use-phones";
import { cn } from "@/lib/utils";
import type { PhoneModel } from "@/types/phones";

/** The room that a front takes in a row. */
const FRONT = { width: 38, height: 46 };

/** Choose a model, and the phone is there. Nothing else is asked. */
export function NewPhone() {
  const { t } = useTranslation();
  const { setPane, pop } = useShell();
  const models = usePhoneModels();
  const [text, setText] = useState("");
  const [maker, setMaker] = useState<string | null>(null);
  const [making, setMaking] = useState<string | null>(null);
  const query = useDeferredValue(text);
  const found = useMemo(
    () => findModels(models, query, maker),
    [models, query, maker],
  );

  const make = async (model: PhoneModel) => {
    if (making) return;
    setMaking(model.id);
    const phone = await addPhone(model.id);
    setMaking(null);
    if (!phone) return;
    // Its apps are the next thing that it needs.
    pop();
    setPane("apps");
  };

  return (
    <Screen
      title={t("phones.new.title")}
      compact
      toolbar={
        <div className="flex flex-col gap-2">
          <SearchField
            autoFocus
            value={text}
            onChange={setText}
            label={t("phones.new.search")}
          />
          <Makers makers={makersOf(models)} value={maker} onChange={setMaker} />
        </div>
      }
    >
      <div className="pt-2" aria-live="polite">
        {found.length === 0 && models.length > 0 ? (
          <p className="text-muted px-5 pt-6 text-center text-sm text-pretty">
            {t("phones.new.none", { text: query.trim() || maker })}
          </p>
        ) : null}
        {found.map(({ maker: name, models: group }) => (
          <Group key={name} title={maker ? undefined : name}>
            {group.map((model) => (
              <Row
                key={model.id}
                icon={
                  <span
                    className="grid place-items-center"
                    style={{ width: FRONT.width }}
                  >
                    {making === model.id ? (
                      <span className="relative block size-7">
                        <BusyRing />
                      </span>
                    ) : (
                      <PhoneFront model={model} {...FRONT} />
                    )}
                  </span>
                }
                label={model.name}
                description={t("phones.new.facts", {
                  year: model.year,
                  diagonal: model.diagonal,
                  processor: model.processor,
                })}
                className="model-row"
                chevron={false}
                disabled={making !== null}
                onPress={() => void make(model)}
              />
            ))}
          </Group>
        ))}
      </div>
    </Screen>
  );
}

/** One press shows one maker, a second press shows them all again. */
function Makers({
  makers,
  value,
  onChange,
}: {
  makers: string[];
  value: string | null;
  onChange: (maker: string | null) => void;
}) {
  const { t } = useTranslation();
  const id = useId();
  if (makers.length < 2) return null;
  return (
    <div
      role="group"
      aria-label={t("phones.new.makers")}
      className="maker-row -mx-4 flex gap-1.5 overflow-x-auto px-4 py-1"
    >
      {makers.map((maker) => (
        <button
          key={`${id}${maker}`}
          type="button"
          aria-pressed={maker === value}
          onClick={() => onChange(maker === value ? null : maker)}
          className={cn(
            "pill h-9 shrink-0 rounded-full px-4 text-sm font-medium whitespace-nowrap",
            maker === value
              ? "bg-ink text-ground"
              : "bg-panel text-ink hover:bg-raised",
          )}
        >
          {maker}
        </button>
      ))}
    </div>
  );
}
