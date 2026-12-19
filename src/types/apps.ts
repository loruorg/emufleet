/**
 * Types for the apps feature: APK install, package management, file transfer.
 *
 * These mirror the serde shapes in `src-tauri/src/apps/` and
 * `src-tauri/src/commands/apps.rs` exactly. Nothing here is cached: a package
 * list, an enabled state and a folder listing all describe the device as it is
 * right now, and every one of them goes stale the moment the user touches the
 * device from anywhere else.
 *
 * Every command takes a device `id` from `devices.json`, not a serial. The
 * backend turns the id into a serial and then **proves** the emulator on that
 * console port is still the AVD the record names, because a console port is a
 * lease the pool re-issues as soon as a device stops. Without that check,
 * `uninstall_package` would remove an app from a stranger's emulator and
 * `list_packages` would show an app list that is not the user's.
 */

import type {
  InstallOptions,
  PackageEntry,
  PackageFilter,
  PackageInfo,
} from "./adb";

/* -------------------------------------------------------------------------- */
/* APK manifests                                                              */
/* -------------------------------------------------------------------------- */

/**
 * Which host-side tool read the APK's manifest.
 *
 * `"none"` means the SDK has no `build-tools` package, so there is no `aapt2`
 * and **nothing was read**. The install still works; the package name, version
 * and ABI simply are not known until the app has landed and `dumpsys package`
 * can be asked. Show that as an absence, never as a zero.
 */
export type ManifestSource = "aapt2" | "aapt" | "none";

/**
 * What an APK says about itself, as `aapt2 dump badging` reports it.
 *
 * Every field is optional because every field is optional in the output: a
 * config split has no label, an APK with no JNI has no `native_code` line at
 * all, and a library APK has no launchable activity.
 */
export interface ApkManifest {
  package: string | null;
  version_code: number | null;
  version_name: string | null;
  /**
   * Present only on a split APK, e.g. `"config.arm64_v8a"`. This is the
   * reliable way to tell a base APK from a split — the filename is not.
   */
  split: string | null;
  min_sdk: number | null;
  target_sdk: number | null;
  compile_sdk: number | null;
  label: string | null;
  /** The activity with a LAUNCHER intent filter, if the app has one. */
  launchable_activity: string | null;
  /** True for a Gradle debug build. */
  debuggable: boolean;
  permissions: string[];
  /**
   * The ABIs this APK ships native code for. **Empty means it has none**, so it
   * runs on any device — not "unknown".
   */
  native_code: string[];
  alt_native_code: string[];
  densities: string[];
  locales: string[];
}

/** What kind of file the user selected. */
export type ContainerKind =
  "apk" | "apks" | "xapk" | "apkm" | "zip" | "unsupported";

/** One APK inside whatever the user selected. */
export interface ApkPart {
  /** The entry name inside the container, or the file name for a plain APK. */
  name: string;
  size_bytes: number;
  manifest: ApkManifest | null;
  /** Why the manifest could not be read, when it could not. */
  error: string | null;
}

/** Everything known about a file before it is installed anywhere. */
export interface ApkInspection {
  path: string;
  file_name: string;
  size_bytes: number;
  kind: ContainerKind;
  manifest_source: ManifestSource;
  /** The base APK's manifest, when one could be read. */
  base: ApkManifest | null;
  parts: ApkPart[];
  /**
   * `Android/obb/**` payloads found inside a container. These are reported, not
   * installed: push them to `/sdcard/Android/obb/<package>/` if the app needs
   * them.
   */
  obb: string[];
  /** Anything the user should know before trying to install this. */
  warnings: string[];
  /** False when the file cannot be installed at all; `warnings` says why. */
  installable: boolean;
}

/* -------------------------------------------------------------------------- */
/* Install                                                                    */
/* -------------------------------------------------------------------------- */

/**
 * A package-manager status code, explained.
 *
 * Prefer `i18n_key` over `summary` for display — `summary` is the English
 * fallback the backend composed, and it already has the real values (both ABIs,
 * both API levels) interpolated into it. `raw` is always what the tool actually
 * printed and should stay available behind a "details" disclosure, because a
 * code this build has not seen still has to be visible.
 */
export interface InstallDiagnosis {
  /** `INSTALL_FAILED_*`, `INSTALL_PARSE_FAILED_*` or `DELETE_FAILED_*`. */
  code: string | null;
  summary: string;
  /** What the user can do about it, when there is something. */
  hint: string | null;
  /** e.g. `"apps.install.errors.noMatchingAbis"`. Always present. */
  i18n_key: string;
  /** Everything the tool printed, verbatim. */
  raw: string;
}

/** One split that was deliberately left out of an install, and why. */
export interface SkippedSplit {
  path: string;
  split: string | null;
  reason: string;
}

/** What one device did with one APK. */
export interface DeviceInstallOutcome {
  device_id: string;
  device_name: string;
  success: boolean;
  package: string | null;
  diagnosis: InstallDiagnosis;
  /** How many APKs were sent: 1 for a plain APK, more for a split set. */
  installed_parts: number;
  skipped_parts: SkippedSplit[];
  duration_ms: number;
}

/** A fleet install, device by device. */
export interface FleetInstallReport {
  package: string | null;
  total: number;
  succeeded: number;
  failed: number;
  results: DeviceInstallOutcome[];
  /** Host-side warnings that apply to every device (OBB files, no aapt2). */
  warnings: string[];
  duration_ms: number;
}

/** Phases a device passes through during an install. */
export type InstallPhase =
  "resolving" | "checking" | "uploading" | "done" | "failed";

/**
 * Payload of the `app-install-progress` event, emitted once per device per
 * phase during `install_apk` and `install_apk_fleet`.
 */
export interface InstallProgress {
  device_id: string;
  device_name: string;
  phase: InstallPhase;
  message: string;
  done: number;
  total: number;
}

/** The event name to listen on for install progress. */
export const INSTALL_PROGRESS_EVENT = "app-install-progress";

/* -------------------------------------------------------------------------- */
/* Package management                                                         */
/* -------------------------------------------------------------------------- */

/** Everything known about one installed package. */
export interface PackageDetails extends PackageInfo {
  /** The activity `launch_package` would start, when the app has one. */
  launch_component: string | null;
  /**
   * False when the app is installed but has no launcher activity. That is a
   * normal state for libraries, test APKs and service-only apps — not an error.
   */
  launchable: boolean;
  /** Runtime permissions for user 0, sorted by name. */
  permissions: RuntimePermission[];
}

/** One runtime permission. `fixed` is set by the system; `pm` cannot change it. */
export interface RuntimePermission {
  name: string;
  granted: boolean;
  fixed: boolean;
}

/** One install: a bundle, one APK, or a base and its splits (base first). */
export interface InstallSet {
  paths: string[];
  package: string | null;
}

/** The files of one drop, as install sets. `ignored` are not apps. */
export interface SourcePlan {
  sets: InstallSet[];
  ignored: string[];
}

/** What an uninstall did. */
export interface UninstallOutcome {
  success: boolean;
  package: string;
  diagnosis: InstallDiagnosis;
}

/**
 * What one package-manager verb did.
 *
 * `succeeded` is decided from what the device printed, not from its exit code.
 * `am force-stop` exits 0 for a package that does not exist, and
 * `cmd package resolve-activity` exits 0 when it finds nothing.
 */
export interface VerbOutcome {
  succeeded: boolean;
  /** A sentence naming the verb, the package and what the device said. */
  message: string;
  /** Everything the device printed, verbatim. */
  raw: string;
}

/** The state `pm` reported after an enable or disable. */
export type EnabledState =
  "enabled" | "disabled_user" | "disabled" | { other: string };

/** What `am start -W` did. */
export interface LaunchOutcome {
  started: boolean;
  /**
   * The activity that actually came up, which is often not the one asked for:
   * launching `com.android.settings/.Settings` reports
   * `com.android.settings/.homepage.SettingsHomepageActivity`.
   */
  activity: string | null;
  total_time_ms: number | null;
  wait_time_ms: number | null;
  /** Set when the app was already in front. Not a failure. */
  warning: string | null;
  error: string | null;
}

/** What `launch_package` did. */
export interface LaunchResult {
  /** `null` when no launchable activity could be found. */
  component: string | null;
  outcome: LaunchOutcome;
  message: string;
}

/* -------------------------------------------------------------------------- */
/* File transfer                                                              */
/* -------------------------------------------------------------------------- */

/** What a finished `adb push`/`adb pull` moved. */
export interface TransferOutcome {
  files: number;
  skipped: number;
  bytes: number | null;
  elapsed: string | null;
  /** Everything adb printed, both streams. */
  detail: string;
}

/** A finished transfer, plus anything the destination implies. */
export interface TransferReport extends TransferOutcome {
  /**
   * Set when the guest path is on the emulated storage volume (`/sdcard` and
   * its aliases), which is case-insensitive, silently ignores `chmod`, and is
   * mounted `noexec`. Show it — every command involved exits 0, so the user has
   * no other way to find out.
   */
  storage_note: string | null;
}

/** How a host file and a guest file are judged the same. */
export type SyncCompare = "size_only" | "size_and_time" | "checksum";

/** What a folder sync should do. */
export interface SyncOptions {
  /**
   * Defaults to `"size_and_time"`, which is trustworthy because `adb push`
   * reproduces the host mtime on the device to the second.
   */
  compare?: SyncCompare;
  /** Remove guest files the host no longer has. Off by default. */
  delete_extraneous?: boolean;
  /**
   * Go ahead even when two host names differ only in case and the destination
   * is case-insensitive. Off by default, because the result is silent data
   * loss. Leave `target_is_case_insensitive` unset: the backend sets it from
   * the destination path.
   */
  allow_case_collisions?: boolean;
  target_is_case_insensitive?: boolean;
}

/** Why a file is being uploaded. */
export type UploadReason =
  | "new"
  | { size_changed: { from: number; to: number } }
  | { time_changed: { from: number; to: number } }
  | "content_changed"
  | "checksum_unavailable";

/** One file the sync will push. */
export interface SyncUpload {
  rel: string;
  local: string;
  remote: string;
  size: number;
  reason: UploadReason;
}

/** One file the sync will leave alone. */
export interface SyncSkip {
  rel: string;
  size: number;
}

/** Host names that would become one file on a case-insensitive destination. */
export interface CaseCollision {
  lowered: string;
  paths: string[];
}

/** Everything a sync is going to do, decided before anything is sent. */
export interface SyncPlan {
  upload: SyncUpload[];
  skip: SyncSkip[];
  /** Guest paths to delete, absolute. Empty unless `delete_extraneous`. */
  remove: string[];
  /**
   * Non-empty means the sync will be refused unless `allow_case_collisions` is
   * set, because the files would overwrite each other on the device.
   */
  collisions: CaseCollision[];
  upload_bytes: number;
  skipped_bytes: number;
}

/** One file a sync could not push. */
export interface SyncFailure {
  rel: string;
  remote: string;
  reason: string;
}

/** An app's name from `read_app_labels`. `null` when its APK has none. */
export interface AppLabel {
  package: string;
  label: string | null;
}

/** What a folder sync did. */
export interface SyncReport {
  device_id: string;
  device_name: string;
  local_dir: string;
  remote_dir: string;
  plan: SyncPlan;
  pushed: number;
  bytes_pushed: number;
  /** One unwritable file does not abandon the rest of the folder. */
  failures: SyncFailure[];
  removed: number;
  remove_failed: string[];
  /** True when nothing was sent because `dry_run` was asked for. */
  dry_run: boolean;
  /** True when Stop ended the sync. Nothing was removed. */
  stopped: boolean;
  storage_note: string | null;
  duration_ms: number;
}

/** Payload of the `folder-sync-progress` event, emitted once per file. */
export interface SyncProgress {
  device_id: string;
  rel: string;
  done: number;
  total: number;
  bytes_done: number;
  bytes_total: number;
  failed: boolean;
}

/** The event name to listen on for sync progress. */
export const SYNC_PROGRESS_EVENT = "folder-sync-progress";

/** What a push or pull did. `exists`: nothing was copied; ask, then overwrite. */
export type TransferResult =
  | ({ status: "done" } & TransferReport)
  | { status: "exists"; path: string }
  | { status: "stopped" };

/** How far a push or pull is, about once a second. */
export interface TransferProgress {
  device_id: string;
  bytes: number;
  /** `null` when the size could not be read first. */
  total: number | null;
}

export const TRANSFER_PROGRESS_EVENT = "file-transfer-progress";

/** One name in a device folder. */
export interface FolderEntry {
  name: string;
  folder: boolean;
}

/** What a device path holds. */
export type Listing =
  | { kind: "folder"; path: string; entries: FolderEntry[]; truncated: boolean }
  | { kind: "file"; path: string; folder: string }
  | { kind: "unreadable"; path: string; reason: string };

/* -------------------------------------------------------------------------- */
/* Command arguments                                                          */
/* -------------------------------------------------------------------------- */

export interface InspectApkArgs {
  path: string;
}

export interface InstallApkArgs {
  id: string;
  path: string;
  options?: InstallOptions;
}

export interface InstallApkFleetArgs {
  ids: string[];
  path: string;
  options?: InstallOptions;
  /** Devices installed to at once. Defaults to 4, clamped to 1..=16. */
  concurrency?: number;
}

export interface ListPackagesArgs {
  id: string;
  filter?: PackageFilter;
  /** Defaults to true. */
  withUid?: boolean;
}

export interface PackageDetailsArgs {
  id: string;
  package: string;
}

export interface UninstallPackageArgs {
  id: string;
  package: string;
  /** adb's `-k`: keep the data and cache directories. */
  keepData?: boolean;
}

export interface ClearPackageDataArgs {
  id: string;
  package: string;
  cacheOnly?: boolean;
  user?: number;
}

export interface ForceStopPackageArgs {
  id: string;
  package: string;
  user?: number;
  /**
   * Defaults to true. `am force-stop` exits 0 for a package that does not
   * exist, so without this check the command reports success for a typo.
   */
  confirm?: boolean;
}

export interface LaunchPackageArgs {
  id: string;
  package: string;
  /** Leave unset to resolve the launcher activity automatically. */
  component?: string;
  user?: number;
}

export interface SetPackageEnabledArgs {
  id: string;
  package: string;
  enabled: boolean;
  user?: number;
}

export interface PushFileArgs {
  id: string;
  localPath: string;
  remotePath: string;
  /** adb's `--sync`: only push files whose timestamps differ. */
  onlyIfNewer?: boolean;
}

export interface PullFileArgs {
  id: string;
  remotePath: string;
  localPath: string;
  /** adb's `-a`: preserve the file timestamp and mode. */
  preserveMetadata?: boolean;
}

export interface SyncFolderArgs {
  id: string;
  localDir: string;
  remoteDir: string;
  options?: SyncOptions;
  /** Plan the sync and return without sending anything. */
  dryRun?: boolean;
}

/* -------------------------------------------------------------------------- */
/* Helpers                                                                    */
/* -------------------------------------------------------------------------- */

/** A one-line identity for an APK, for a list row. */
export function apkTitle(manifest: ApkManifest | null): string | null {
  if (!manifest) return null;
  const name = manifest.label ?? manifest.package;
  if (!name) return null;
  return manifest.version_name ? `${name} ${manifest.version_name}` : name;
}

/**
 * True when this APK carries no native code, so it installs on any device.
 * An empty `native_code` is a real answer, not a missing one.
 */
export function isArchitectureIndependent(manifest: ApkManifest): boolean {
  return (
    manifest.native_code.length === 0 && manifest.alt_native_code.length === 0
  );
}

/** Every ABI an APK ships code for, primary and alternate, deduplicated. */
export function apkAbis(manifest: ApkManifest): string[] {
  return [...new Set([...manifest.native_code, ...manifest.alt_native_code])];
}

/**
 * Whether an APK's native code can run on a device.
 *
 * Compare in the underscore form: `arm64-v8a` and `arm64_v8a` are the same ABI
 * spelled two ways, but mapping underscores back to dashes would turn `x86_64`
 * into the non-existent `x86-64`.
 */
export function abisAreCompatible(
  apkAbiList: string[],
  deviceAbis: string[],
): boolean {
  if (apkAbiList.length === 0) return true;
  const device = new Set(
    deviceAbis.map((abi) => abi.toLowerCase().replaceAll("-", "_")),
  );
  return apkAbiList.some((abi) =>
    device.has(abi.toLowerCase().replaceAll("-", "_")),
  );
}

/** True when a guest path is on the emulated storage volume. */
export function isEmulatedStoragePath(path: string): boolean {
  const trimmed = path.replace(/\/+$/, "");
  return [
    "/sdcard",
    "/storage/emulated",
    "/storage/self/primary",
    "/mnt/user",
    "/mnt/runtime",
    "/mnt/androidwritable",
    "/mnt/installer",
  ].some((prefix) => trimmed === prefix || trimmed.startsWith(`${prefix}/`));
}

/** True when a sync plan will actually move something. */
export function syncPlanIsEmpty(plan: SyncPlan): boolean {
  return plan.upload.length === 0 && plan.remove.length === 0;
}

/** Re-exported so a caller can type an install form without a second import. */
export type { InstallOptions, PackageEntry, PackageFilter, PackageInfo };
