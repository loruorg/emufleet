/**
 * Snapshot and boot-policy types, mirroring `src-tauri/src/snapshot/` and
 * `src-tauri/src/commands/snapshot.rs`.
 *
 * # The one constraint that shapes the UI
 *
 * Snapshots and `-read-only` are mutually exclusive. `emulator -help-all`
 * describes `-read-only` as "allow running multiple instances of emulators on
 * the same AVD, **but cannot save snapshot**", and the console answers every
 * `avd snapshot save|load|del` with
 * `KO: ... is disabled because "-read-only" was specified`.
 *
 * So a device running as a read-only fan-out clone must not be offered snapshot
 * controls at all. Do not decide that from a device flag by hand — read
 * {@link SnapshotAvailability}, which is the same decision the backend makes
 * before it refuses.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names onto the Rust snake_case parameters:
 *
 * ```ts
 * const snapshots = await invoke<Snapshot[]>("list_snapshots", {
 *   deviceId: device.id,
 * });
 * await invoke<void>("set_boot_policy", {
 *   deviceId: device.id,
 *   policy: { mode: "namedSnapshot", name: "signed-in" },
 * });
 * ```
 *
 * A rejected call throws a {@link SnapshotError}, never a bare string.
 */

import type { Device } from "@/types/device";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/** Why a snapshot request failed, in a form the UI can branch on. */
export type SnapshotErrorKind =
  /** No snapshot by that name, on disk or in the console's list. */
  | "notFound"
  /**
   * The device runs as a read-only clone, so the emulator refuses every
   * snapshot operation. Not recoverable without restarting it writable — show
   * an explanation, not a retry.
   */
  | "readOnly"
  /** The device must be running for this and is not. */
  | "notRunning"
  /** The device must be stopped for this and is running. */
  | "running"
  /** The emulator understood and said no; `message` is its own words. */
  | "refused"
  /** A filesystem operation failed. */
  | "io"
  /** An archive cannot be imported into this AVD; `message` names every reason. */
  | "incompatible"
  /** The argument was rejected before anything was attempted. */
  | "invalid"
  /** This emulator build cannot do it. */
  | "unsupported";

export interface SnapshotError {
  kind: SnapshotErrorKind;
  /** A sentence naming what was attempted, on which device, and what the tool said. */
  message: string;
}

// ---------------------------------------------------------------------------
// Boot policy
// ---------------------------------------------------------------------------

/**
 * How a device boots.
 *
 * `emulator.rs` used to hard-code `-no-snapshot-save -no-snapshot-load` on every
 * start, so every start was a 30-60 second cold boot. This is the per-device
 * replacement.
 */
export type BootPolicy =
  /** A full boot every time, saving nothing. The default, and the only reproducible one. */
  | { mode: "coldBoot" }
  /** Load the Quick Boot snapshot and save back to it on exit. The emulator's own default. */
  | { mode: "quickBoot" }
  /** Boot from a named checkpoint, and never write back to it. */
  | { mode: "namedSnapshot"; name: string };

/** Why a requested boot policy could not be honoured. */
export type Downgrade =
  /** The device is a read-only fan-out clone. */
  | "readOnlyClone"
  /** A factory reset is pending; restoring saved state would undo it. */
  | "pendingWipe"
  /** The checkpoint name could not be put on a command line safely. */
  | "invalidSnapshotName";

/**
 * What the next start will actually do.
 *
 * Show `effective` rather than `requested` whenever `downgradedBecause` is set,
 * so a user is never surprised by a cold boot they did not ask for.
 */
export interface LaunchPlan {
  requested: BootPolicy;
  effective: BootPolicy;
  readOnly: boolean;
  wipeData: boolean;
  downgradedBecause: Downgrade | null;
  /** The exact arguments appended to the emulator command line. */
  args: string[];
}

/**
 * Whether a device may use snapshots at all. Gate every snapshot control on
 * `available`; when it is false, `blockedBy` says why.
 */
export interface SnapshotAvailability {
  available: boolean;
  blockedBy: Downgrade | null;
}

/** A device's boot policy, plus everything needed to explain it. */
export interface BootPolicyView {
  policy: BootPolicy;
  availability: SnapshotAvailability;
  plan: LaunchPlan;
  /**
   * `fastboot.forceColdBoot` as it currently stands in `config.ini`, so a
   * disagreement introduced by Android Studio is visible rather than silent.
   * `null` when the key is absent or unreadable.
   */
  configIniColdBoot: boolean | null;
  pendingWipe: boolean;
}

// ---------------------------------------------------------------------------
// Snapshots
// ---------------------------------------------------------------------------

/** Where a snapshot was seen. */
export type SnapshotSource = "disk" | "console" | "both";

export interface Snapshot {
  name: string;
  /** The Quick Boot snapshot (`default_boot`). Present it as a state, not as a user checkpoint. */
  isQuickboot: boolean;
  source: SnapshotSource;
  /** Exact bytes on disk. `null` when only the running console reported it. */
  sizeBytes: number | null;
  /** RFC 3339, when the snapshot was taken. */
  createdAt: string | null;
  /** The emulator's own rounded "VM SIZE" column. Approximate — prefer `sizeBytes`. */
  vmSizeBytes: number | null;
  /** Guest uptime at save time, as the console reports it (`10:02:24.002`). */
  vmClock: string | null;
  /** Absolute path to `screenshot.png` — a real thumbnail of the state this restores. */
  screenshotPath: string | null;
  /**
   * Whether `ram.bin` — the saved memory the snapshot exists for — is on disk.
   * `false` means the folder is there but nothing can be restored from it;
   * `null` means only the running console reported it, so there was no folder
   * to check.
   *
   * Show the "cannot be restored" state on `false` only, never on `null`.
   * Being in the console's list is not evidence: on the machine this was built
   * against, the emulator listed a `default_boot` as `68M` whose `ram.bin` did
   * not exist.
   */
  hasRam: boolean | null;
  /**
   * Whether the disk overlays hold this snapshot's disk part. `false` means it
   * cannot load. `null` when the overlays could not be read.
   */
  hasDiskState: boolean | null;
  /** The device state stored in the disk overlays, not counted in `sizeBytes`. */
  diskStateBytes: number | null;
}

/** True when nothing known stops the snapshot from loading. */
export function isLoadable(snapshot: Snapshot): boolean {
  return snapshot.hasRam !== false && snapshot.hasDiskState !== false;
}

/** The snapshot's whole size: its folder and its part in the disk overlays. */
export function snapshotBytes(snapshot: Snapshot): number | null {
  if (snapshot.sizeBytes === null) return snapshot.vmSizeBytes;
  return snapshot.sizeBytes + (snapshot.diskStateBytes ?? 0);
}

/**
 * The verdict of `emulator -check-snapshot-loadable`.
 *
 * `unknown` is **not** a soft "no". The emulator refuses to run this check at
 * all while another instance of the same AVD is up, and exits non-zero without
 * ever inspecting the snapshot — so treating it as a failure would call a
 * perfectly healthy snapshot broken exactly when the user is most likely to
 * ask. Render it as "could not check", with `reason`.
 */
export type Loadable =
  | { verdict: "yes" }
  | { verdict: "no"; reason: string }
  | { verdict: "unknown"; reason: string };

// ---------------------------------------------------------------------------
// Factory reset
// ---------------------------------------------------------------------------

/** What a factory reset will do, decided before anything is touched. */
export interface WipePlan {
  /**
   * Snapshots removed now. Always includes `default_boot`: leaving it would let
   * the next Quick Boot restore a RAM image captured before the reset, and the
   * reset would appear to undo itself.
   */
  delete: string[];
  /** Named checkpoints kept. They predate the reset, so say so. */
  kept: string[];
  resetPolicyTo: BootPolicy;
}

export interface WipeReport {
  plan: WipePlan;
  /** The reset is armed; the next start passes `-wipe-data` and clears it. */
  pending: boolean;
  deviceName: string;
}

// ---------------------------------------------------------------------------
// Export and import
// ---------------------------------------------------------------------------

export interface ArchiveFile {
  name: string;
  sizeBytes: number;
}

/**
 * What an archive holds. An archive carries the snapshot and the whole device
 * it belongs to, because the snapshot's disk state lives in the device's
 * disks. An import makes a new device.
 */
export interface ArchiveManifest {
  format: number;
  exportedAt: string;
  snapshotName: string;
  sourceDevice: string;
  sourceAvd: string;
  presetId: string;
  apiLevel: number;
  abi: string;
  tag: string;
  /** The system image the device boots, relative to the SDK root. */
  systemImage: string;
  hardware: Record<string, string>;
  emulatorVersion: string | null;
  files: ArchiveFile[];
  avdFiles: ArchiveFile[];
  totalBytes: number;
}

/** One reason an archive cannot import, or a difference worth showing. */
export type Mismatch =
  | { field: "format"; expected: number; found: number }
  | { field: "systemImage"; path: string }
  | { field: "noSdk" }
  | { field: "emulator"; expected: string; found: string };

export interface Compatibility {
  compatible: boolean;
  /** Problems that stop an import. */
  blocking: Mismatch[];
  /** Differences worth showing but not worth refusing over. */
  warnings: Mismatch[];
}

/** `inspect_snapshot_archive`. */
export interface ArchiveInspection {
  manifest: ArchiveManifest;
  compatibility: Compatibility;
  /** The name the new device gets unless the user types one. */
  suggestedName: string;
}

/** `import_snapshot`: the new device and the emulator's verdict. */
export interface ImportReport {
  device: Device;
  snapshot: Snapshot;
  compatibility: Compatibility;
  /** The device boots from the snapshot only when this is `yes`. */
  verified: Loadable | null;
}

/** `snapshot-archive-progress`. `job` is what `cancel_snapshot_archive` takes. */
export interface ArchiveProgress {
  job: string;
  doneBytes: number;
  totalBytes: number;
}

export const EVENT_ARCHIVE_PROGRESS = "snapshot-archive-progress";

/** The job key of an import. An export's key is its device id. */
export function importJob(archive: string): string {
  return `import:${archive}`;
}

/** The extension `export_snapshot` writes. */
export const SNAPSHOT_ARCHIVE_EXTENSION = "emufleetsnap";

/** The Quick Boot snapshot's name on disk. Underscore, not hyphen. */
export const QUICKBOOT_SNAPSHOT = "default_boot";
