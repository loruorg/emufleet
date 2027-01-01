"use client";

import { useDeferredValue, useMemo, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group, Row, Screen } from "@/components/phone/screen";
import { askReset } from "@/components/phones/actions";
import { fold } from "@/components/phones/map/city-search";
import { PhoneGuard } from "@/components/phones/phone-screen";
import { ReopenLine } from "@/components/phones/reopen-line";
import { PHONE_SCREENS } from "@/components/phones/screens";
import { SearchField } from "@/components/phones/search-field";
import { useLabels } from "@/components/phones/value-labels";
import { ValueRow } from "@/components/phones/value-row";
import { ValueSheet } from "@/components/phones/value-sheet";
import {
  GROUP_ORDER,
  groupLeaves,
  isChanged,
  isOpenObject,
  isUnseen,
  type Leaf,
  sectionsAt,
  VALUE_GROUPS,
  type ValueGroup,
  writeValue,
} from "@/components/phones/values-model";
import { Segmented } from "@/components/settings/primitives";
import { useShell } from "@/components/shell/shell-context";
import type { Phone } from "@/types/phones";

/** More rows than this are no answer to a search. */
const MAX_FOUND = 80;

/** Everything that an app reads from the phone, by what it is about. */
export function ValuesScreen({ id }: { id: string }) {
  return <PhoneGuard id={id}>{(phone) => <Values phone={phone} />}</PhoneGuard>;
}

function Values({ phone }: { phone: Phone }) {
  const { t } = useTranslation();
  const { push } = useShell();
  const labels = useLabels();
  const [text, setText] = useState("");
  const [only, setOnly] = useState<"all" | "changed">("all");
  const query = fold(useDeferredValue(text));
  const { device } = phone;

  const all = useMemo(
    () =>
      GROUP_ORDER.map((group) => ({
        group,
        leaves: groupLeaves(device, group),
      })),
    [device],
  );
  const changed = all.flatMap(({ leaves }) =>
    leaves.filter((leaf) => isChanged(phone, leaf.path)),
  ).length;
  const showsChanged = only === "changed" && changed > 0;
  const isList = query !== "" || showsChanged;

  const matches = (leaf: Leaf) =>
    (!showsChanged || isChanged(phone, leaf.path)) &&
    (query === "" ||
      fold(
        `${labels.value(leaf.path)} ${leaf.path.join(" ")} ${writeValue(leaf.value)}`,
      ).includes(query));
  const found = isList
    ? all
        .map(({ group, leaves }) => ({ group, leaves: leaves.filter(matches) }))
        .filter(({ leaves }) => leaves.length > 0)
    : [];
  let left = MAX_FOUND;
  const shown = found.flatMap(({ group, leaves }) => {
    const part = leaves.slice(0, Math.max(0, left));
    left -= part.length;
    return part.length > 0 ? [{ group, leaves: part }] : [];
  });

  const noneSeen =
    shown.length > 0 &&
    shown.every(({ leaves }) =>
      leaves.every((leaf) => isUnseen(phone, leaf.path)),
    );

  return (
    <Screen
      title={t("phones.values.title")}
      compact
      toolbar={
        <div className="flex flex-col gap-2">
          <SearchField
            value={text}
            onChange={setText}
            label={t("phones.values.search")}
          />
          {changed > 0 ? (
            <Segmented
              label={t("phones.values.filter")}
              value={only}
              options={[
                { value: "all", label: t("phones.values.all") },
                {
                  value: "changed",
                  label: t("phones.values.changedCount", { count: changed }),
                },
              ]}
              onChange={setOnly}
              layoutId={`phone-values-${phone.id}`}
            />
          ) : null}
        </div>
      }
    >
      <div className="pt-2">
        {isList ? (
          <>
            {noneSeen ? (
              <p className="text-muted px-5 pb-4 text-sm">
                {t("phones.unseen")}
              </p>
            ) : null}
            {shown.map(({ group, leaves }) => (
              <LeafGroup
                key={group}
                phone={phone}
                title={t(`phones.values.groups.${group}`)}
                leaves={leaves}
                withContext
                isUnseenSaid={noneSeen}
              />
            ))}
            {shown.length === 0 ? (
              <p
                role="status"
                className="text-muted px-5 pt-6 text-center text-sm"
              >
                {t("phones.none", { text: text.trim() })}
              </p>
            ) : null}
            {left < 0 || found.length > shown.length ? (
              <p className="text-muted px-5 text-center text-sm">
                {t("phones.values.tooMany", { count: MAX_FOUND })}
              </p>
            ) : null}
            {showsChanged && query === "" ? (
              <Group>
                <Row
                  label={t("phones.values.reset")}
                  chevron={false}
                  onPress={() => void askReset(phone)}
                />
              </Group>
            ) : null}
          </>
        ) : (
          <Group>
            {all.map(({ group, leaves }) => {
              const count = leaves.filter((leaf) =>
                isChanged(phone, leaf.path),
              ).length;
              return (
                <Row
                  key={group}
                  label={t(`phones.values.groups.${group}`)}
                  detail={
                    count > 0
                      ? t("phones.values.changedCount", { count })
                      : undefined
                  }
                  numeric={false}
                  onPress={() =>
                    push(PHONE_SCREENS.group, { id: phone.id, group })
                  }
                />
              );
            })}
          </Group>
        )}
      </div>
      <ReopenLine phone={phone} />
    </Screen>
  );
}

/** One group of the list, or with `at` one thing in it, such as a sensor. */
export function GroupScreen({
  id,
  group,
  at,
}: {
  id: string;
  group: ValueGroup;
  at: string | null;
}) {
  return (
    <PhoneGuard id={id}>
      {(phone) => (
        <ValueList key={at ?? group} phone={phone} group={group} at={at} />
      )}
    </PhoneGuard>
  );
}

function ValueList({
  phone,
  group,
  at,
}: {
  phone: Phone;
  group: ValueGroup;
  at: string | null;
}) {
  const { t } = useTranslation();
  const { push } = useShell();
  const labels = useLabels();
  const roots: string[][] = at
    ? [at.split(".")]
    : VALUE_GROUPS[group].map((key) => [key]);
  const sections = roots.flatMap((root) => sectionsAt(phone.device, root));
  const [adding, setAdding] = useState<string[] | null>(null);
  const allUnseen = roots.every((root) => isUnseen(phone, root));

  return (
    <Screen
      title={
        at
          ? labels.item(phone.device, roots[0])
          : t(`phones.values.groups.${group}`)
      }
      subtitle={allUnseen ? t("phones.unseen") : undefined}
    >
      {sections.map((section) => {
        const items = section.entries.filter((entry) => entry.kind === "item");
        const leaves = section.entries.filter(
          (entry) => entry.kind === "value",
        );
        const title =
          section.path.length > (at ? roots[0].length : 1) || roots.length > 1
            ? labels.section(section.path)
            : undefined;
        return (
          <div key={section.path.join(".")}>
            {items.length > 0 ? (
              <Group title={title}>
                {items.map((item) => (
                  <Row
                    key={item.path.join(".")}
                    label={
                      <span className="block break-words first-letter:uppercase">
                        {item.title || labels.value(item.path)}
                      </span>
                    }
                    description={
                      item.note ? (
                        <span className="wrap-anywhere">{item.note}</span>
                      ) : undefined
                    }
                    onPress={() =>
                      push(PHONE_SCREENS.group, {
                        id: phone.id,
                        group,
                        at: item.path.join("."),
                      })
                    }
                  />
                ))}
              </Group>
            ) : null}
            {leaves.length > 0 || isOpenObject(section.path) ? (
              <LeafGroup
                phone={phone}
                title={items.length > 0 ? undefined : title}
                leaves={leaves}
                isUnseenSaid={allUnseen}
                onAdd={
                  isOpenObject(section.path)
                    ? () => setAdding(section.path)
                    : undefined
                }
              />
            ) : null}
          </div>
        );
      })}
      <ReopenLine phone={phone} />
      <ValueSheet
        phone={phone}
        leaf={null}
        addTo={adding}
        onClose={() => setAdding(null)}
      />
    </Screen>
  );
}

function LeafGroup({
  phone,
  title,
  leaves,
  withContext = false,
  isUnseenSaid = false,
  onAdd,
}: {
  phone: Phone;
  title?: string;
  leaves: readonly Leaf[];
  /** In a search, a value of a sensor also says which sensor. */
  withContext?: boolean;
  isUnseenSaid?: boolean;
  onAdd?: () => void;
}) {
  const { t } = useTranslation();
  const [open, setOpen] = useState<Leaf | null>(null);
  return (
    <>
      <Group title={title}>
        {leaves.map((leaf) => (
          <ValueRow
            key={leaf.path.join(".")}
            phone={phone}
            leaf={leaf}
            withContext={withContext}
            isUnseenSaid={isUnseenSaid}
            onPress={() => setOpen(leaf)}
          />
        ))}
        {onAdd ? (
          <Row label={t("phones.values.add")} chevron={false} onPress={onAdd} />
        ) : null}
      </Group>
      <ValueSheet
        phone={phone}
        leaf={open}
        addTo={null}
        onClose={() => setOpen(null)}
      />
    </>
  );
}
