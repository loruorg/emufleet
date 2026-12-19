"use client";

import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

import type { AppLabel, PackageEntry } from "@/types/apps";

/**
 * App names for the rows of the app list on screen.
 *
 * A row asks for its name when it renders. The asks of one short moment go
 * to the backend in one call, which reads each base APK once and keeps the
 * name by package and version code. A row that leaves the screen before the
 * call is not read. A name found is kept here too, so a row that comes back
 * shows it at once.
 */

/** Wait this long for more rows before the call, so a scroll is one call. */
const GATHER_MS = 60;
/** The most apps in one call (`label::MAX_APPS` in the backend). */
const MAX_APPS = 64;

type Listener = (label: string) => void;

/** What the backend needs to read one app. */
interface Asked {
  name: string;
  apk_path: string;
  version_code: number | null;
}

interface Pending {
  entry: Asked;
  listeners: Set<Listener>;
}

const known = new Map<string, string>();
const pending = new Map<string, Map<string, Pending>>();
const timers = new Map<string, number>();

function keyOf(entry: Pick<PackageEntry, "name" | "version_code">): string {
  return `${entry.name}@${entry.version_code ?? ""}`;
}

function flush(deviceId: string) {
  timers.delete(deviceId);
  const queue = pending.get(deviceId);
  if (!queue || queue.size === 0) return;
  const batch = [...queue.entries()].slice(0, MAX_APPS);
  for (const [key] of batch) queue.delete(key);
  if (queue.size > 0) schedule(deviceId);
  void invoke<AppLabel[]>("read_app_labels", {
    id: deviceId,
    apps: batch.map(([, item]) => ({
      package: item.entry.name,
      apk_path: item.entry.apk_path,
      version_code: item.entry.version_code,
    })),
  })
    .then((labels) => {
      const byPackage = new Map(labels.map((item) => [item.package, item]));
      for (const [key, item] of batch) {
        const label = byPackage.get(item.entry.name)?.label;
        if (!label) continue;
        known.set(key, label);
        for (const listener of item.listeners) listener(label);
      }
    })
    .catch(() => {
      /* A device that stopped has no names; the rows keep the package name. */
    });
}

function schedule(deviceId: string) {
  if (timers.has(deviceId)) return;
  timers.set(
    deviceId,
    window.setTimeout(() => flush(deviceId), GATHER_MS),
  );
}

function ask(deviceId: string, entry: Asked, listener: Listener): () => void {
  const key = keyOf(entry);
  let queue = pending.get(deviceId);
  if (!queue) {
    queue = new Map();
    pending.set(deviceId, queue);
  }
  let item = queue.get(key);
  if (!item) {
    item = { entry, listeners: new Set() };
    queue.set(key, item);
  }
  item.listeners.add(listener);
  schedule(deviceId);
  const asked = item;
  return () => {
    asked.listeners.delete(listener);
    if (asked.listeners.size === 0 && queue.get(key) === asked) {
      queue.delete(key);
    }
  };
}

/** The app's name, or `null` until it is known or when it has none. */
export function useAppLabel(
  deviceId: string,
  entry: PackageEntry,
): string | null {
  const key = keyOf(entry);
  const [label, setLabel] = useState<string | null>(
    () => known.get(key) ?? null,
  );
  const { apk_path: apkPath, name, version_code: versionCode } = entry;

  useEffect(() => {
    const found = known.get(key);
    setLabel(found ?? null);
    if (found || !apkPath) return;
    return ask(
      deviceId,
      { name, version_code: versionCode, apk_path: apkPath },
      setLabel,
    );
  }, [deviceId, key, apkPath, name, versionCode]);

  return label;
}
