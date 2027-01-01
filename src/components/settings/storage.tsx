"use client";

/** Where EmuFleet keeps things on this computer. The backend names the path. */

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { Group } from "@/components/phone/screen";
import { OldEmulatorsRow } from "@/components/settings/old-emulators";
import {
  CopyButton,
  FactRow,
  PathText,
  RevealButton,
} from "@/components/settings/primitives";
import { NO_VALUE } from "@/lib/format";

export function StorageGroup() {
  const { t } = useTranslation();
  const [folder, setFolder] = useState("");

  useEffect(() => {
    let live = true;
    invoke<string>("data_folder")
      .then((path) => {
        if (live) setFolder(path);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, []);

  return (
    <Group title={t("settings.groups.storage")}>
      <FactRow
        stacked
        label={t("settings.storage.data")}
        value={folder ? <PathText path={folder} /> : NO_VALUE}
        title={folder || undefined}
      >
        <RevealButton path={folder} name={t("settings.storage.data")} />
        <CopyButton value={folder} label={t("settings.storage.copyData")} />
      </FactRow>
      <OldEmulatorsRow />
    </Group>
  );
}
