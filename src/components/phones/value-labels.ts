"use client";

import { useMemo } from "react";
import { useTranslation } from "react-i18next";

import { isOpenObject } from "@/components/phones/values-model";
import type { PhoneDevice } from "@/types/phones";

const isIndex = (part: string) => /^\d+$/.test(part);

/** `security_patch` as `Security patch`, for a name without words of its own. */
const plain = (name: string) =>
  (name.charAt(0).toUpperCase() + name.slice(1)).replaceAll("_", " ");

export interface Labels {
  /** What a value is called. The name of a system setting stays as it is. */
  value: (path: readonly string[]) => string;
  /** The title over the values of one part. */
  section: (path: readonly string[]) => string;
  /** The name of one thing in a list. */
  item: (device: PhoneDevice, path: readonly string[]) => string;
  /** Which thing of a list a value belongs to, or null. */
  context: (device: PhoneDevice, path: readonly string[]) => string | null;
}

export function useLabels(): Labels {
  const { t, i18n } = useTranslation();
  return useMemo(() => {
    const word = (kind: "fields" | "sections", path: readonly string[]) => {
      const names = path.filter((part) => !isIndex(part));
      const own = `phones.values.${kind}.${names.join("-")}`;
      if (i18n.exists(own)) return t(own);
      const shared = `phones.values.${kind}.${names.at(-1)}`;
      return i18n.exists(shared) ? t(shared) : plain(names.at(-1) ?? "");
    };
    const item = (device: PhoneDevice, path: readonly string[]) => {
      const [list, index] = [path.slice(0, -1), Number(path.at(-1))];
      const value = list.reduce<unknown>(
        (tree, key) => (tree as Record<string, unknown> | undefined)?.[key],
        device,
      );
      const entry = Array.isArray(value)
        ? (value[index] as Record<string, unknown> | undefined)
        : undefined;
      const name = entry?.name ?? entry?.facing ?? entry?.ssid ?? entry?.part;
      return typeof name === "string" ? name : word("sections", list);
    };
    return {
      value: (path) =>
        isOpenObject(path.slice(0, -1))
          ? (path.at(-1) ?? "")
          : word("fields", path),
      section: (path) => word("sections", path),
      item,
      context: (device, path) => {
        const at = path.findIndex(isIndex);
        return at > 0 ? item(device, path.slice(0, at + 1)) : null;
      },
    };
  }, [t, i18n]);
}
