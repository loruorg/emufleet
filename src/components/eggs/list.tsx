"use client";

import { useTranslation } from "react-i18next";

import { EGGS } from "@/components/eggs/catalog";
import { playEgg } from "@/components/eggs/player";
import { useFoundEggs } from "@/components/eggs/store";
import { Group, Row, Screen } from "@/components/phone/screen";
import { useShell } from "@/components/shell/shell-context";

/** The About row. It does not exist until the first egg is found. */
export function EggCountRow() {
  const { t } = useTranslation();
  const { push } = useShell();
  const found = useFoundEggs();
  if (found.length === 0) return null;
  return (
    <Row
      label={t("eggs.about.label")}
      detail={t("eggs.about.count", {
        found: found.length,
        total: EGGS.length,
      })}
      onPress={() => push("settings.eggs")}
    />
  );
}

/** Every egg: found ones by name, with a replay; the rest unnamed. */
export function EggListScreen() {
  const { t } = useTranslation();
  const found = useFoundEggs();
  return (
    <Screen
      title={t("eggs.list.title")}
      subtitle={t("eggs.list.subtitle", {
        found: found.length,
        total: EGGS.length,
      })}
    >
      <Group footer={t("eggs.list.footer")}>
        {EGGS.map((id) => {
          if (!found.includes(id)) {
            return (
              <Row
                key={id}
                label={
                  <span className="text-muted">{t("eggs.list.hidden")}</span>
                }
              />
            );
          }
          if (id === "teapot") {
            return (
              <Row
                key={id}
                label={t(`eggs.names.${id}`)}
                detail={t("eggs.list.terminal")}
              />
            );
          }
          return (
            <Row
              key={id}
              label={t(`eggs.names.${id}`)}
              detail={t("eggs.list.play")}
              onPress={() => playEgg(id)}
            />
          );
        })}
      </Group>
    </Screen>
  );
}
