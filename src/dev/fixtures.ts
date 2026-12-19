/**
 * Fixture data for the dev harness: a small fleet, its presets, images and
 * the services around it. Names are invented; screen art is in `./art`.
 */

import type { ArtKind } from "@/dev/art";
import type { Device, DevicePreset } from "@/types/device";
import type { SystemImage } from "@/types/sdk";

export const SDK_PATH = "/Users/dev/Library/Application Support/EmuFleet/sdk";

const ago = (seconds: number) =>
  new Date(Date.now() - seconds * 1000).toISOString();

export const PRESETS: DevicePreset[] = [
  {
    id: "google-pixel-9-pro-2024",
    brand: "google",
    display_name: "Google Pixel 9 Pro (2024)",
    year: 2024,
    avd_device_id: "pixel_9_pro",
    width: 1280,
    height: 2856,
    density: 495,
    ram_mb: 4096,
    form_factor: "phone",
    verified_dims: true,
  },
  {
    id: "google-pixel-9-pro-fold-2024",
    brand: "google",
    display_name: "Google Pixel 9 Pro Fold (2024)",
    year: 2024,
    avd_device_id: "pixel_9_pro_fold",
    width: 2076,
    height: 2152,
    density: 390,
    ram_mb: 6144,
    form_factor: "foldable",
    verified_dims: true,
  },
  {
    id: "google-pixel-tablet-2023",
    brand: "google",
    display_name: "Google Pixel Tablet (2023)",
    year: 2023,
    avd_device_id: "pixel_tablet",
    width: 1600,
    height: 2560,
    density: 320,
    ram_mb: 4096,
    form_factor: "tablet",
    verified_dims: true,
  },
  {
    id: "google-pixel-8a-2024",
    brand: "google",
    display_name: "Google Pixel 8a (2024)",
    year: 2024,
    avd_device_id: "pixel_8a",
    width: 1080,
    height: 2400,
    density: 430,
    ram_mb: 4096,
    form_factor: "phone",
    verified_dims: true,
  },
  {
    id: "google-pixel-10-2025",
    brand: "google",
    display_name: "Google Pixel 10 (2025)",
    year: 2025,
    avd_device_id: "pixel_10",
    width: 1080,
    height: 2424,
    density: 422,
    ram_mb: 4096,
    form_factor: "phone",
    verified_dims: true,
  },
  {
    id: "samsung-galaxy-s24-2024",
    brand: "samsung",
    display_name: "Samsung Galaxy S24 (2024)",
    year: 2024,
    avd_device_id: "pixel_8",
    width: 1080,
    height: 2340,
    density: 416,
    ram_mb: 4096,
    form_factor: "phone",
    verified_dims: true,
  },
];

function device(
  partial: Partial<Device> & Pick<Device, "id" | "display_name">,
): Device {
  return {
    avd_name: partial.display_name.replace(/\W+/g, "_"),
    preset_id: "google-pixel-9-pro-2024",
    api_level: 36,
    abi: "arm64-v8a",
    tag: "google_apis",
    status: "stopped",
    port: 5554,
    created_at: ago(86_400 * 6),
    instance_id: `inst-${partial.id}`,
    error_message: null,
    boot_started_at: null,
    boot_policy: { mode: "quickBoot" },
    pending_wipe: false,
    read_only: false,
    sound: false,
    microphone: false,
    applied_locale: null,
    ...partial,
  };
}

export function fleet(): Device[] {
  return [
    device({
      id: "checkout",
      display_name: "Checkout QA",
      status: "running",
      port: 5554,
    }),
    device({
      id: "fold",
      display_name: "Fold Layout",
      preset_id: "google-pixel-9-pro-fold-2024",
      api_level: 35,
      status: "running",
      port: 5556,
    }),
    device({
      id: "tablet",
      display_name: "Tablet Review",
      preset_id: "google-pixel-tablet-2023",
      api_level: 35,
      status: "booting",
      port: 5558,
      boot_started_at: ago(23),
    }),
    device({
      id: "baseline",
      display_name: "Android 13 Baseline",
      preset_id: "google-pixel-8a-2024",
      api_level: 33,
      tag: "google_apis_playstore",
      status: "stopped",
      port: 5560,
    }),
    device({
      id: "store",
      display_name: "Store Screens",
      preset_id: "google-pixel-10-2025",
      api_level: 36,
      status: "running",
      port: 5562,
    }),
  ];
}

/** What each running device shows. */
export const ART: Record<string, ArtKind[]> = {
  checkout: ["home", "inbox"],
  fold: ["fold"],
  tablet: ["tablet"],
  baseline: ["home"],
  store: ["weather", "music", "photos"],
  first: ["home"],
};

function image(
  api: number,
  tag: string,
  installed: boolean,
  size: number,
  extra: Partial<SystemImage> = {},
): SystemImage {
  const label =
    tag === "google_apis_playstore"
      ? "Google Play"
      : tag === "google_apis"
        ? "Google APIs"
        : "Android Open Source";
  return {
    api_level: api,
    api_major: api,
    abi: "arm64-v8a",
    tag,
    package: `system-images;android-${api};${tag};arm64-v8a`,
    display_name: `${label} ARM 64 v8a System Image`,
    installed,
    size_bytes: size,
    installed_revision: installed ? { major: 7, minor: 0, micro: 0 } : null,
    available_revision: { major: 7, minor: 0, micro: 0 },
    update_available: false,
    installable_here: true,
    preview: false,
    license_id: "android-sdk-license",
    ...extra,
  };
}

export function images(fresh: boolean): SystemImage[] {
  const gb = 1024 ** 3;
  return [
    image(36, "google_apis", !fresh, 1.62 * gb),
    image(36, "google_apis_playstore", false, 1.71 * gb),
    image(35, "google_apis", !fresh, 1.48 * gb),
    image(35, "google_apis_playstore", false, 1.55 * gb),
    image(34, "google_apis", false, 1.39 * gb),
    image(33, "google_apis_playstore", !fresh, 1.31 * gb),
    image(33, "default", false, 0.98 * gb),
    image(31, "google_apis", false, 1.12 * gb),
    image(30, "default", false, 0.84 * gb),
  ];
}

export const PLANNED = [
  { path: "platform-tools", role: "platform_tools", size: 7_340_032 },
  { path: "emulator", role: "emulator", size: 327_155_712 },
  {
    path: "system-images;android-36;google_apis;arm64-v8a",
    role: "system_image",
    size: 1_739_461_427,
  },
] as const;

export const LICENCE_TEXT = `Terms and Conditions

This is the Android Software Development Kit License Agreement

1. Introduction

1.1 The Android Software Development Kit (referred to in the License Agreement as the "SDK" and specifically including the Android system files, packaged APIs, and Google APIs add-ons) is licensed to you subject to the terms of the License Agreement.

(The full licence text appears here in the app.)`;

export function apiRequests() {
  const rows = [
    ["POST", "/mcp", "device_tap", 200, 38],
    ["GET", "/v1/devices", null, 200, 4],
    ["POST", "/mcp", "device_screenshot", 200, 212],
    ["POST", "/v1/devices/checkout/start", null, 202, 11],
    ["POST", "/mcp", "device_type_text", 200, 64],
    ["GET", "/v1/devices/fold/state", null, 200, 7],
  ] as const;
  return rows.map(([method, path, tool, status, ms], i) => ({
    at: ago(12 + i * 47),
    method,
    path,
    tool,
    status,
    ms,
  }));
}
