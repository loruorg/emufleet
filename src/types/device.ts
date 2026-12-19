/**
 * Wire types for the device catalog and the emulator runtime
 * (`src-tauri/src/device.rs`, `src-tauri/src/runtime`).
 *
 * The SDK-facing types (`SystemImage`, `SdkStatus`, `PackageProgress`,
 * `BootstrapStage`) used to be declared here too. They now live in
 * `@/types/sdk`, which is the module that matches the Rust `sdk` subsystem;
 * two copies of `SystemImage` had already drifted apart.
 */

type FormFactor = "phone" | "tablet" | "foldable";

export interface DevicePreset {
  id: string;
  brand: string;
  display_name: string;
  year: number;
  avd_device_id: string;
  width: number;
  height: number;
  density: number;
  ram_mb: number;
  form_factor: FormFactor;
  verified_dims: boolean;
}

import type { BootPolicy } from "./snapshot";

/**
 * `stopping`: a stop is in progress and the emulator saves its state.
 * `not_responding`: the emulator runs, but the device did not pass its boot
 * checks in time; `error_message` says what it waits for. It becomes
 * `running` when the checks pass. Booting, running, stopping and
 * not_responding devices own a port and an emulator, and can be stopped.
 */
export type DeviceStatus =
  "stopped" | "booting" | "running" | "stopping" | "not_responding" | "error";

export interface Device {
  id: string;
  display_name: string;
  avd_name: string;
  preset_id: string;
  api_level: number;
  abi: string;
  tag: string;
  status: DeviceStatus;
  port: number;
  created_at: string;
  /** Stable key for the emulator process. Backfilled for older records. */
  instance_id: string;
  /** The reason, set only while `status` is `"error"` or `"not_responding"`. */
  error_message: string | null;
  /** RFC 3339 start of the current boot attempt, or null when not booting. */
  boot_started_at: string | null;
  /**
   * How this device boots. Serde-defaulted, so a record written before this
   * field existed reads as `coldBoot` — which is exactly the behaviour the
   * hard-coded `-no-snapshot-save` / `-no-snapshot-load` pair used to give
   * every device.
   */
  boot_policy: BootPolicy;
  /**
   * Armed by `wipe_device`. `-wipe-data` is a launch flag, so the erase happens
   * on the next start, and the flag is cleared as soon as it has been handed to
   * the emulator.
   */
  pending_wipe: boolean;
  /**
   * True for a read-only fan-out clone. The emulator disables every snapshot
   * command under `-read-only`, so gate snapshot UI on `snapshot_availability`
   * rather than reading this directly.
   */
  read_only: boolean;
  /** Host sound output. Off starts the emulator with `-no-audio`. */
  sound: boolean;
  /** Host microphone (`hw.audioInput`). Off by default. */
  microphone: boolean;
  /** The locale the guest took from the last `-change-locale`. */
  applied_locale: string | null;
}

/** The four barriers an emulator crosses before it is usable. */
export interface EmulatorBootStatus {
  serial: string;
  /** adb sees the device, but the guest has not accepted the host key. */
  unauthorized: boolean;
  transport_online: boolean;
  system_boot_completed: boolean;
  boot_animation_stopped: boolean;
  package_manager_ready: boolean;
}

/** Which barrier a device is still waiting on. */
export type BootBarrier =
  "transport" | "system_boot" | "boot_animation" | "package_manager";

/** What a device waits for: a barrier, or a host key the guest refused. */
export type BootStall = BootBarrier | "unauthorized";

/**
 * Payload of the `device-status` event. The Rust watcher polls each second
 * and emits an event only when a device's state changes.
 */
export interface DeviceStatusEvent {
  id: string;
  status: DeviceStatus;
  port: number;
  error_message: string | null;
  boot: EmulatorBootStatus | null;
  stalled_at: BootStall | null;
}
