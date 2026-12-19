/**
 * Wire types for first-run setup (`src-tauri/src/commands/setup.rs`).
 *
 * The Rust side is the source of truth. `auto_setup_cmd` is safe on every
 * launch: when the SDK, a system image and a device are there it returns at
 * once. Cancel a running setup with `cancel_bootstrap_cmd`. The downloads
 * report on `package-progress` (`PackageProgress` in `./sdk`).
 */

import type { ApiLevel } from "@/types/sdk";

/** Event name for {@link SetupStageEvent}. */
export const SETUP_STAGE_EVENT = "setup-stage";

/** Command name, with its argument shape in {@link AutoSetupArgs}. */
export const AUTO_SETUP_COMMAND = "auto_setup_cmd";

/** One step of a setup run, in the order they happen. */
export type SetupStage =
  "checking_host" | "downloading" | "creating_device" | "ready" | "failed";

/** What a planned package is for. Setup draws one part per role. */
export type PackageRole = "platform_tools" | "emulator" | "system_image";

/** One package a setup run installs. */
export interface PlannedPackage {
  path: string;
  role: PackageRole;
  /** Archive size for this host, in bytes. */
  size: number;
}

/** Payload of the `setup-stage` event. */
export interface SetupStageEvent {
  stage: SetupStage;
  /** One sentence for the user. For `failed`, the reason. */
  message: string;
  /** For `downloading`: the packages this run installs. Empty otherwise. */
  packages: PlannedPackage[];
  /** For `failed`: what stopped the run. `null` otherwise. */
  failure?: SetupFailure | null;
}

/** What stopped a setup run; the screen picks its fix from `kind`. */
export type FailureKind =
  | "no_acceleration"
  | "unsupported_host"
  | "disk_space"
  | "network"
  | "download"
  | "device"
  | "cancelled"
  | "other";

export interface SetupFailure {
  kind: FailureKind;
  message: string;
  /** For `disk_space`: the free disk setup needs, and what there is. */
  needed_bytes: number | null;
  free_bytes: number | null;
}

/** Arguments of `auto_setup_cmd`. */
export interface AutoSetupArgs {
  /**
   * The user's consent to the Android SDK licences. With `false`, nothing
   * licence-gated is downloaded unless its licence was already accepted, and
   * the call fails with the licence ids.
   */
  acceptLicenses: boolean;
  /** The image the user chose; `null` takes the newest stable one. */
  image: string | null;
}

/** What `auto_setup_cmd` found and did. */
export interface SetupSummary {
  /** The managed SDK root, under EmuFleet's data directory. */
  sdk_path: string;
  /** Package paths this call downloaded. Empty when nothing was missing. */
  installed_packages: string[];
  /** The image a new device uses, e.g. `system-images;android-36;google_apis;arm64-v8a`. */
  image: string | null;
  /** True when this call installed `image`. */
  image_installed: boolean;
  /** The device this call created, when the fleet was empty. */
  created_device_id: string | null;
  /** Devices in the fleet after this call. */
  device_count: number;
  /** Host problems worth showing. None of them stopped the setup. */
  warnings: string[];
}

/** `setup_status_cmd`: whether a run is going, and its last step. */
export interface SetupStatus {
  running: boolean;
  last: SetupStageEvent | null;
}

/** An Android version setup can install. */
export interface ImageChoice {
  package: string;
  api_level: ApiLevel;
  size: number;
  /** The one setup picks when the user does not. */
  default: boolean;
}

/** `setup_preview_cmd`: what setup would download, before the user agrees. */
export interface SetupPreview {
  packages: PlannedPackage[];
  download_bytes: number;
  /** The versions setup offers. Empty when an image is already there. */
  images: ImageChoice[];
  create_device: boolean;
  /** Free disk where the SDK goes, when the OS reports it. */
  free_bytes: number | null;
  /** What would stop a run now, found before one starts. */
  blocker: SetupFailure | null;
}
