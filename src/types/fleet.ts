/**
 * Wire types for cloning, multi-instance fan-out and batch operations
 * (`src-tauri/src/fleet/`, `src-tauri/src/commands/fleet.rs`).
 *
 * Everything below mirrors a serde struct one for one. The Rust side uses
 * `#[serde(rename_all = "camelCase")]` throughout this subsystem, so the field
 * names here are camelCase even though the rest of `@/types/device` is snake
 * case — `Device` itself is unchanged and is imported rather than restated.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names to the Rust snake_case parameters:
 *
 * ```ts
 * const preflight = await invoke<ClonePreflight>("clone_preflight", {
 *   deviceId: device.id,
 * });
 * const clone = await invoke<Device>("clone_device", {
 *   args: { deviceId: device.id, displayName: "Farm node 2" },
 * });
 * ```
 *
 * A rejected call throws a {@link FleetError}, not a string.
 */

import type { InstallOptions } from "@/types/adb";
import type { Device } from "@/types/device";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/**
 * What kind of failure this was.
 *
 * `busy` and `lockHeld` are the two worth branching on: `busy` is fixed by
 * stopping the device, `lockHeld` means another process owns the AVD and
 * nothing may be cleared. `cancelled` is not a failure at all.
 */
export type FleetErrorKind =
  | "unknownDevice"
  | "busy"
  | "lockHeld"
  | "rejected"
  | "io"
  | "tool"
  | "cancelled"
  | "noSdk";

export interface FleetError {
  kind: FleetErrorKind;
  /** A whole sentence naming what was attempted and on which device. */
  message: string;
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

/** `listen<CloneProgress>(FLEET_CLONE_PROGRESS, …)` */
export const FLEET_CLONE_PROGRESS = "fleet-clone-progress";
/** `listen<BatchProgress>(FLEET_BATCH_PROGRESS, …)` */
export const FLEET_BATCH_PROGRESS = "fleet-batch-progress";
/** `listen<InstanceChanged>(FLEET_INSTANCE_CHANGED, …)` */
export const FLEET_INSTANCE_CHANGED = "fleet-instance-changed";

// ---------------------------------------------------------------------------
// Clone
// ---------------------------------------------------------------------------

/** How much a clone will copy. Measured by walking the AVD, not estimated. */
export interface CopyTotals {
  files: number;
  bytes: number;
}

export type ClonePhase =
  "measuring" | "copying" | "finishing" | "done" | "cancelled" | "failed";

export interface CloneProgress {
  /** The device being cloned. This is also the key `cancel_clone` takes. */
  sourceDeviceId: string;
  /** The id the clone will have once it exists. */
  newDeviceId: string;
  phase: ClonePhase;
  copiedBytes: number;
  totalBytes: number;
  copiedFiles: number;
  totalFiles: number;
  /** 0-100, computed on the Rust side so the two can never disagree. */
  percent: number;
  /** The file being copied, relative to the AVD directory. */
  currentFile: string | null;
  /** Set on `"failed"`. */
  message: string | null;
}

export interface ClonePreflight {
  deviceId: string;
  displayName: string;
  /** False while the device is running or still holds an emulator process. */
  canClone: boolean;
  /** Why not, when `canClone` is false. */
  blockedReason: string | null;
  /** The name the clone gets unless the user types one. */
  suggestedName: string;
  totals: CopyTotals;
  /** True when a clone of this device is already running. */
  alreadyCloning: boolean;
}

/** `invoke<Device>("clone_device", { args })` */
export interface CloneArgs {
  deviceId: string;
  /** Omit or leave blank to use `ClonePreflight.suggestedName`. */
  displayName?: string | null;
}

// ---------------------------------------------------------------------------
// Fan-out
// ---------------------------------------------------------------------------

/**
 * `primary` is the device's own writable instance; `readOnly` is a sibling
 * launched with the emulator's `-read-only`.
 */
export type InstanceRole = "primary" | "readOnly";

/**
 * Whether an instance may be given a snapshot control.
 *
 * `disabledByReadOnly` is a hard constraint, not a preference: `-read-only`'s
 * own help says "cannot save snapshot", and the emulator console answers
 * `KO: ... is disabled because "-read-only" was specified`. Never render a
 * snapshot control for an instance in that state — the Rust call it would make
 * does not typecheck and the command refuses.
 */
export type SnapshotSupport = "available" | "disabledByReadOnly";

/** One instance a fan-out is about to start. */
export interface InstancePlan {
  /** 0 for the primary; 1, 2, 3 … for the read-only siblings. */
  index: number;
  role: InstanceRole;
  /** Passed to the emulator as `-id`. */
  instanceId: string;
  /** `null` for the primary. */
  wifiMac: string | null;
  snapshotSupport: SnapshotSupport;
}

/** A live instance. */
export interface InstanceRecord {
  instanceId: string;
  deviceId: string;
  avdName: string;
  displayName: string;
  index: number;
  role: InstanceRole;
  consolePort: number;
  adbPort: number;
  /** `emulator-<consolePort>`. */
  serial: string;
  wifiMac: string | null;
  headless: boolean;
  snapshotSupport: SnapshotSupport;
  startedAt: string;
}

/**
 * What the AVD's lock files mean.
 *
 * A `stale` verdict may be cleared without asking. An `unproven` one needs an
 * explicit confirmation (`force: true`), because nothing could be checked. A
 * `held` one is never cleared: removing a live emulator's lock lets a second
 * one open the same disks.
 */
export type LockVerdict =
  | { state: "clear" }
  | { state: "held"; pid: number | null; detail: string }
  | { state: "stale"; pids: number[]; files: string[]; detail: string }
  | { state: "unproven"; files: string[]; reason: string };

export interface FanOutPreflight {
  deviceId: string;
  displayName: string;
  /** Instances of this device already up. */
  running: InstanceRecord[];
  /** What the requested count would start. */
  planned: InstancePlan[];
  /** Console/adb port pairs the pool still has. */
  freePorts: number;
  locks: LockVerdict;
  canStart: boolean;
  /**
   * True when the only thing in the way is a lock nothing could be checked
   * against. Show `locks.reason`, get a confirmation, then resend with
   * `forceUnlock: true`.
   */
  needsUnlockConfirmation: boolean;
  blockedReason: string | null;
}

/** `invoke<FanOutReport>("fan_out", { args })` */
export interface FanOutArgs {
  deviceId: string;
  /** How many instances this call should start. 1-32. */
  count: number;
  headless?: boolean;
  /**
   * Clear a lock that could not be proven stale. Only send `true` after
   * showing the user `LockVerdict.reason` and getting a confirmation.
   */
  forceUnlock?: boolean;
}

/** `listen<InstanceChanged>(FLEET_INSTANCE_CHANGED, …)` */
export interface InstanceChanged {
  instance: InstanceRecord;
  /** True when it has just started, false when it has just gone. */
  running: boolean;
}

export interface FanOutReport {
  deviceId: string;
  started: InstanceRecord[];
  /** One sentence per instance that did not start. */
  failures: string[];
  /** Lock files recovered before the launch. */
  recoveredLocks: string[];
}

/** `invoke<LockReport>("recover_avd_locks", { deviceId, clear, force })` */
export interface LockReport {
  deviceId: string;
  verdict: LockVerdict;
  /** The lock files the verdict is about, cleared or not. */
  files: string[];
  /** True only for a proven-stale verdict. */
  canClearWithoutConfirming: boolean;
  /** What was actually removed. */
  removed: string[];
}

// ---------------------------------------------------------------------------
// Batch
// ---------------------------------------------------------------------------

/**
 * What a batch does to each selected device.
 *
 * A snapshot operation only reaches a device's own primary instance. There is
 * deliberately no way to aim one at a read-only fan-out sibling; see
 * {@link SnapshotSupport}.
 */
export type BatchOperation =
  | { kind: "start"; headless: boolean }
  | { kind: "stop" }
  | { kind: "snapshotSave"; name: string }
  | { kind: "snapshotLoad"; name: string }
  | { kind: "snapshotDelete"; name: string }
  | { kind: "installApk"; apkPath: string; options?: InstallOptions }
  | { kind: "wipe" }
  | { kind: "setProperty"; key: string; value: string }
  | { kind: "pause" }
  | { kind: "resume" };

/**
 * Where one device has got to.
 *
 * `skipped` means a precondition ruled it out before anything ran (not in the
 * catalog, wrong state, selected twice). `cancelled` means the batch was
 * stopped before its turn came.
 */
export type BatchItemState =
  "pending" | "running" | "succeeded" | "failed" | "skipped" | "cancelled";

export interface BatchItem {
  deviceId: string;
  /** The user's own label, never a bare uuid. */
  displayName: string;
  state: BatchItemState;
  /** Always set for `failed`, `skipped` and `cancelled`. */
  message: string | null;
}

/** `listen<BatchProgress>(FLEET_BATCH_PROGRESS, …)` */
export interface BatchProgress {
  batchId: string;
  deviceId: string;
  displayName: string;
  state: BatchItemState;
  message: string | null;
  /** Rows that have reached a final state, and how many there are. */
  finished: number;
  total: number;
}

/** `invoke<BatchReport>("run_batch", { request })` */
export interface BatchRequest {
  /**
   * Generated by the caller (`crypto.randomUUID()`), so a cancel can be sent
   * before `run_batch` returns. A second batch under the same id is refused.
   */
  batchId: string;
  deviceIds: string[];
  operation: BatchOperation;
  /** 1-8. Omit for the default of 2. */
  concurrency?: number | null;
}

export interface BatchReport {
  batchId: string;
  /** The operation's label, e.g. `"start"` or `"install an APK on"`. */
  operation: string;
  total: number;
  succeeded: number;
  failed: number;
  skipped: number;
  cancelled: number;
  items: BatchItem[];
}

// ---------------------------------------------------------------------------
// Command signatures
// ---------------------------------------------------------------------------

/**
 * Every command this subsystem registers, with the argument object each one
 * takes. Kept as a type rather than a comment so a renamed field is a compile
 * error in the caller rather than an `invalid args` at runtime.
 */
export interface FleetCommands {
  clone_preflight: { deviceId: string };
  clone_device: { args: CloneArgs };
  cancel_clone: { deviceId: string };
  fan_out_preflight: { deviceId: string; count: number };
  fan_out: { args: FanOutArgs };
  list_instances: { deviceId?: string | null };
  stop_instance: { instanceId: string };
  stop_all_instances: { deviceId: string };
  recover_avd_locks: { deviceId: string; clear: boolean; force: boolean };
  run_batch: { request: BatchRequest };
  cancel_batch: { batchId: string };
  batches_in_flight: Record<string, never>;
  fleet_devices_dir: Record<string, never>;
}

/** What each command resolves to. */
export interface FleetResults {
  clone_preflight: ClonePreflight;
  clone_device: Device;
  cancel_clone: boolean;
  fan_out_preflight: FanOutPreflight;
  fan_out: FanOutReport;
  list_instances: InstanceRecord[];
  stop_instance: string;
  stop_all_instances: string[];
  recover_avd_locks: LockReport;
  run_batch: BatchReport;
  cancel_batch: boolean;
  batches_in_flight: string[];
  fleet_devices_dir: string;
}
