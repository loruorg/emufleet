"use client";

/**
 * Easter eggs. Nothing here shows until a user finds one: the surface
 * mounts quiet listeners, one live region, and the overlay while an egg
 * plays. After the first find, Settings > About counts them and lists the
 * found ones to play again.
 */

import type { TFunction } from "i18next";
import dynamic from "next/dynamic";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { EGGS } from "@/components/eggs/catalog";
import { EggListScreen } from "@/components/eggs/list";
import { stopEgg, usePlayingEgg } from "@/components/eggs/player";
import { markText } from "@/components/eggs/scenes/mark";
import { foundEggs, markFound } from "@/components/eggs/store";
import {
  useKeyTriggers,
  useSearchTriggers,
  useShakeTrigger,
  useVersionTaps,
} from "@/components/eggs/triggers";
import { screens } from "@/components/shell/shell-context";
import { useMotionReduced } from "@/hooks/use-motion-preference";
import { API_REQUEST_EVENT, type ApiRequestRow } from "@/types/api";

// The scenes load the first time an egg plays, not with the app.
const EggOverlay = dynamic(
  () => import("@/components/eggs/overlay").then((module) => module.EggOverlay),
  { ssr: false },
);

let bannerShown = false;

/** One line in the developer console at startup, and only one. */
function useBanner(t: TFunction): void {
  useEffect(() => {
    if (bannerShown) return;
    bannerShown = true;
    console.info(`${markText(12).join("\n")}\n\n${t("eggs.banner")}`);
  }, [t]);
}

/** The local API answers `GET /v1/teapot`; the app counts that as a find. */
function useTeapotWatch(): void {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let live = true;
    let stop: (() => void) | null = null;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<ApiRequestRow>(API_REQUEST_EVENT, (event) => {
          if (event.payload.path === "/v1/teapot") markFound("teapot");
        }),
      )
      .then((unlisten) => {
        if (live) stop = unlisten;
        else unlisten();
      })
      .catch(() => {});
    return () => {
      live = false;
      stop?.();
    };
  }, []);
}

export function EggsSurface() {
  const { t } = useTranslation();
  const play = usePlayingEgg();
  const reduced = useMotionReduced();
  const [announcement, setAnnouncement] = useState("");

  useKeyTriggers();
  useSearchTriggers();
  useShakeTrigger();
  useVersionTaps(t);
  useTeapotWatch();
  useBanner(t);

  screens.useRegister(
    [
      {
        id: "settings.eggs",
        title: () => t("eggs.list.title"),
        render: () => <EggListScreen />,
      },
    ],
    [t],
  );

  const name = play ? t(`eggs.names.${play.id}`) : "";
  const found = play ? foundEggs().length : 0;
  useEffect(() => {
    if (!play) return;
    setAnnouncement(t("eggs.announce", { name, found, total: EGGS.length }));
  }, [play, name, found, t]);

  return (
    <>
      <p role="status" aria-live="polite" data-egg-live="" className="sr-only">
        {announcement}
      </p>
      {play ? (
        <EggOverlay
          key={play.key}
          play={play}
          reduced={reduced}
          caption={t("eggs.caption", { name, found, total: EGGS.length })}
          onClose={stopEgg}
        />
      ) : null}
    </>
  );
}
