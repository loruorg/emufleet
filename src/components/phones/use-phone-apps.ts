"use client";

import { useMemo } from "react";

import { useCompatApps } from "@/hooks/use-compat";
import type { CompatApp } from "@/types/compat";

/** The apps on one phone, the oldest first. */
export function usePhoneApps(phoneId: string | null): CompatApp[] {
  const apps = useCompatApps();
  return useMemo(
    () => apps.filter((app) => app.phoneId === phoneId),
    [apps, phoneId],
  );
}

export const isOpen = (app: CompatApp) =>
  app.state === "running" || app.state === "starting";
