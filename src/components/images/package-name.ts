import type { TFunction } from "i18next";

/**
 * Reading a package id.
 *
 * `system-images;android-36.1;google_apis;arm64-v8a` is the identity the
 * backend works in, and it is what has to go back over the wire, but it is not
 * a name a person should have to parse at a glance. Every surface here shows
 * the readable form and keeps the raw id in the data face beside it.
 */

export interface PackageParts {
  kind: "platform-tools" | "emulator" | "system-image" | "other";
  /** Only for a system image, and only in its wire form (`36.1`, `CANARY`). */
  api?: string;
  tag?: string;
  abi?: string;
  raw: string;
}

export function parsePackage(pkg: string): PackageParts {
  if (pkg === "platform-tools") return { kind: "platform-tools", raw: pkg };
  if (pkg === "emulator") return { kind: "emulator", raw: pkg };
  const parts = pkg.split(";");
  if (parts.length === 4 && parts[0] === "system-images") {
    return {
      kind: "system-image",
      api: parts[1].replace(/^android-/, ""),
      tag: parts[2],
      abi: parts[3],
      raw: pkg,
    };
  }
  return { kind: "other", raw: pkg };
}

/** The one-line human name for a package. */
export function packageName(pkg: string, t: TFunction): string {
  const parts = parsePackage(pkg);
  switch (parts.kind) {
    case "platform-tools":
      return t("images.first.packages.platformTools.name");
    case "emulator":
      return t("images.first.packages.emulator.name");
    case "system-image":
      return `${t("images.first.packages.systemImage.name")} · ${parts.api} · ${parts.abi}`;
    default:
      return pkg;
  }
}

/** The supporting line under a package name: what it is, or its variant. */
export function packageNote(pkg: string, t: TFunction): string {
  const parts = parsePackage(pkg);
  switch (parts.kind) {
    case "platform-tools":
      return t("images.first.packages.platformTools.note");
    case "emulator":
      return t("images.first.packages.emulator.note");
    case "system-image":
      return t("images.first.packages.systemImage.note", {
        api: parts.api,
        tag: parts.tag,
        abi: parts.abi,
      });
    default:
      return pkg;
  }
}
