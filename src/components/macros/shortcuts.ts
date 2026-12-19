"use client";

import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";

import { playOn } from "@/components/macros/actions";
import { shortcutOf } from "@/components/macros/model";
import { readMacros, useMacros } from "@/components/macros/store";
import { readDevices } from "@/hooks/use-devices";

/** True when the key goes into a field the user types in. */
function typing(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  if (target.isContentEditable) return true;
  return target.closest("input, textarea, select") !== null;
}

/**
 * Play a macro when its shortcut is pressed, on the focused device. The
 * listener is on the capture phase, so a shortcut wins over the device
 * screen, which would else send the key to the device.
 */
export function useShortcuts(focused: () => string | null) {
  const { t } = useTranslation();
  useMacros();
  const pick = useRef(focused);
  pick.current = focused;

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.repeat || typing(event.target)) return;
      const combo = shortcutOf(event);
      if (!combo) return;
      const macro = readMacros().macros.find((item) => item.shortcut === combo);
      if (!macro) return;
      const deviceId = pick.current();
      const device = readDevices().find((item) => item.id === deviceId);
      if (device?.status !== "running") return;
      event.preventDefault();
      event.stopPropagation();
      void playOn(macro, [device.id], t);
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [t]);
}
