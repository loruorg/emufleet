/**
 * Types for the adb service layer.
 *
 * These mirror the serde shapes in `src-tauri/src/adb/`. Nothing here is
 * cached: adb answers describe the device as it is right now, and a remembered
 * package list or forward table goes stale the moment the user touches the
 * device from anywhere else.
 *
 * Every command takes a device `id` from `devices.json`, not a serial. The
 * backend turns the id into a serial and then **proves** the emulator on that
 * console port is still the AVD the record names, because a console port is a
 * lease the pool re-issues as soon as a device stops. A stale port would let
 * `adb_pull` copy another device's data or `adb_uninstall_package` remove an
 * app from the wrong emulator.
 */

/* -------------------------------------------------------------------------- */
/* Devices                                                                    */
/* -------------------------------------------------------------------------- */

/**
 * The transport state adb reports for a serial. Only `"device"` can run a
 * command.
 *
 * `{ unknown: string }` is not a bug: adb has added states before (`rescue`,
 * `authorizing`) and the backend keeps the word it was given rather than
 * flattening a new one into `"offline"` and calling a live device dead.
 */
export type TransportState =
  | "device"
  | "offline"
  | "unauthorized"
  | "authorizing"
  | "connecting"
  | "bootloader"
  | "recovery"
  | "rescue"
  | "sideload"
  | "host"
  | "no_permissions"
  | { unknown: string };

/** One row of `adb devices -l`. */
export interface AttachedDevice {
  serial: string;
  state: TransportState;
  /** Only present once the transport is up; an offline device reports none. */
  product: string | null;
  model: string | null;
  device: string | null;
  transport_id: string | null;
}

export function isUsable(state: TransportState): boolean {
  return state === "device";
}

/* -------------------------------------------------------------------------- */
/* Shell                                                                      */
/* -------------------------------------------------------------------------- */

/**
 * What `adb_shell` produced.
 *
 * The two streams stay apart and `exit_code` is the **remote** status, because
 * the backend uses `adb shell` and not `adb exec-out`: `exec-out` merges stderr
 * into stdout and always exits 0, whatever happened on the device.
 */
export interface ShellResult {
  exit_code: number | null;
  stdout: string;
  stderr: string;
  /** True when the output was larger than the capture ceiling. */
  truncated: boolean;
}

/**
 * Arguments for `adb_shell`.
 *
 * `args` is argv, not a command line. Each entry is quoted for the device's
 * shell, so `["pm", "uninstall", "com.foo; rm -rf /sdcard"]` uninstalls one
 * oddly-named package rather than running two commands.
 *
 * `raw: true` opts out of that and lets the device shell interpret pipes,
 * redirection and `&&`. Use it only for a command this app composed itself.
 */
export interface AdbShellArgs {
  id: string;
  args: string[];
  raw: boolean;
}

/* -------------------------------------------------------------------------- */
/* Packages                                                                   */
/* -------------------------------------------------------------------------- */

export type PackageFilter =
  "all" | "third_party" | "system" | "disabled" | "enabled";

/** One entry of `pm list packages`. */
export interface PackageEntry {
  name: string;
  /** The installed APK. Always present, because the backend always passes `-f`. */
  apk_path: string | null;
  /** Only with `withUid`. */
  uid: number | null;
  /** `null` before Android 9, which has no `--show-versioncode`. */
  version_code: number | null;
  origin: PackageOrigin | null;
  /** `false` for an app `pm list packages -d` names. */
  enabled: boolean | null;
}

/**
 * Where an app came from. An updated system app has its APK under `/data`, but
 * uninstall removes only the update and the factory copy stays.
 */
export type PackageOrigin = "user" | "system" | "updated_system";

/**
 * What `dumpsys package <pkg>` could be read out of.
 *
 * Every field is nullable on purpose: `dumpsys` is debug output with no
 * compatibility promise and its keys move between Android releases. A missing
 * `installer` means "could not read it", not "the query failed".
 */
export interface PackageInfo {
  /** False when the device answered `Unable to find package: …`. */
  installed: boolean;
  package: string | null;
  version_name: string | null;
  version_code: number | null;
  /** `null` for a sideloaded app: Android records the installer as `null`. */
  installer: string | null;
  min_sdk: number | null;
  target_sdk: number | null;
  code_path: string | null;
  primary_cpu_abi: string | null;
  first_install_time: string | null;
  last_update_time: string | null;
  origin: PackageOrigin | null;
  /** From the user 0 `enabled=` state. */
  enabled: boolean | null;
}

/** Flags for `adb install`, each one adb's own. */
export interface InstallOptions {
  /** `-r`: replace an existing installation. */
  reinstall: boolean;
  /**
   * `-t`: allow a `testOnly` APK. Gradle sets that flag on every debug build,
   * so installing one without this fails with `INSTALL_FAILED_TEST_ONLY`.
   */
  allow_test: boolean;
  /** `-d`: allow a lower versionCode. Debuggable packages only. */
  allow_downgrade: boolean;
  /** `-g`: grant every runtime permission at install time. */
  grant_permissions: boolean;
  /** `--abi`: override the ABI. */
  abi: string | null;
}

/**
 * The verdict on an install or uninstall.
 *
 * `code` is the package manager's own constant — `INSTALL_FAILED_*`,
 * `INSTALL_PARSE_FAILED_*`, `DELETE_FAILED_*` — and is `null` for a host-side
 * failure such as an unreadable APK, which never reaches the package manager
 * and so has no code to report.
 */
export interface InstallResult {
  success: boolean;
  code: string | null;
  message: string;
}

/* -------------------------------------------------------------------------- */
/* File transfer                                                              */
/* -------------------------------------------------------------------------- */

export interface PushOptions {
  /** `--sync`: only push files whose timestamps differ from the device's. */
  only_if_newer: boolean;
}

export interface PullOptions {
  /** `-a`: preserve file timestamp and mode. */
  preserve_metadata: boolean;
}

/**
 * What a finished transfer moved.
 *
 * A failed transfer is a rejected promise, not a `TransferOutcome` with
 * `files: 0`. adb prints its summary even for a push that then fails, so the
 * exit code is the authority and the backend refuses to call that a success.
 */
export interface TransferOutcome {
  files: number;
  skipped: number;
  bytes: number | null;
  /** As adb printed it, e.g. `"0.090s"`. */
  elapsed: string | null;
  /** Everything adb said, both streams. Worth showing for a partial directory push. */
  detail: string;
}

/* -------------------------------------------------------------------------- */
/* Port forwarding                                                            */
/* -------------------------------------------------------------------------- */

/** `forward` listens on the host; `reverse` listens on the device. */
export type ForwardDirection = "forward" | "reverse";

/** One row of `adb forward --list`, already filtered to this device. */
export interface ForwardEntry {
  serial: string;
  local: string;
  remote: string;
}

export interface ForwardCreated {
  local: string;
  remote: string;
  /**
   * The port adb actually bound. Differs from the request exactly when
   * `tcp:0` was asked for, which is the only way to get a port without racing
   * another process for a fixed one.
   */
  bound_port: number | null;
}

/** The socket schemes adb accepts. Anything else is refused before it is sent. */
export const SOCKET_SCHEMES = [
  "tcp",
  "localabstract",
  "localreserved",
  "localfilesystem",
  "dev",
  "dev-raw",
  "jdwp",
  "vsock",
  "acceptfd",
] as const;

/* -------------------------------------------------------------------------- */
/* Root                                                                       */
/* -------------------------------------------------------------------------- */

/**
 * What `adb root` did.
 *
 * `"production_build"` is the one to branch on. Every `google_apis_playstore`
 * system image is a production build, and on one of those `adb root` prints
 * `adbd cannot run as root in production builds` **and exits 0** — so the exit
 * status says nothing and this enum is the answer. It is a permanent property
 * of that image, not a transient failure: retrying will never work, and the
 * user has to recreate the device on a `google_apis` or `default` image.
 */
export type RootOutcome =
  "restarted" | "already_root" | "production_build" | { unknown: string };

export type UnrootOutcome = "restarted" | "not_root" | { unknown: string };

export function isRoot(outcome: RootOutcome): boolean {
  return outcome === "restarted" || outcome === "already_root";
}

export function isPermanentlyUnrootable(outcome: RootOutcome): boolean {
  return outcome === "production_build";
}

/* -------------------------------------------------------------------------- */
/* Streamed output (logcat and friends)                                       */
/* -------------------------------------------------------------------------- */

export type LogLevel =
  | "verbose"
  | "debug"
  | "info"
  | "warn"
  | "error"
  | "fatal"
  | "silent"
  | { unknown: string };

/** One `logcat -v threadtime` record. */
export interface LogcatEntry {
  /**
   * Exactly as logcat printed it, e.g. `"08-29 04:43:31.597"`. Not a Date:
   * threadtime carries no year and no timezone, so any instant built from it
   * would be a guess.
   */
  timestamp: string;
  pid: number;
  tid: number;
  level: LogLevel;
  tag: string;
  message: string;
}

/**
 * A line of logcat output, which is not always a record: `divider` is
 * logcat switching buffers, and `other` is anything else kept verbatim (a Java
 * stack trace continues on unformatted lines).
 */
export type LogcatLine =
  { entry: LogcatEntry } | { divider: string } | { other: string };

export interface StreamLine {
  text: string;
  /** True when the line exceeded the per-line cap and the rest was discarded. */
  truncated: boolean;
}

/** A batch of streamed lines. `seq` is monotonic per stream. */
export interface StreamBatch {
  id: string;
  seq: number;
  lines: StreamLine[];
}

/** Why a stream ended. */
export interface StreamClosed {
  id: string;
  lines: number;
  /** Lines discarded for exceeding the stream's ceiling. */
  dropped: number;
  /** `null` when the process was killed, which is the normal shape of a stop. */
  exit_code: number | null;
  stopped_by_us: boolean;
  stderr: string;
}

/* -------------------------------------------------------------------------- */
/* Command arguments                                                          */
/* -------------------------------------------------------------------------- */

export interface AdbInstallArgs {
  id: string;
  apkPath: string;
  options?: Partial<InstallOptions>;
}

export interface AdbUninstallArgs {
  id: string;
  package: string;
  /** `-k`: keep the data and cache directories. */
  keepData: boolean;
}

export interface AdbListPackagesArgs {
  id: string;
  filter?: PackageFilter;
  withUid: boolean;
}

export interface AdbPushArgs {
  id: string;
  localPath: string;
  remotePath: string;
  options?: Partial<PushOptions>;
}

export interface AdbPullArgs {
  id: string;
  remotePath: string;
  localPath: string;
  options?: Partial<PullOptions>;
}

export interface AdbForwardAddArgs {
  id: string;
  /** The listening socket: on the host for `forward`, on the device for `reverse`. */
  local: string;
  remote: string;
  direction?: ForwardDirection;
  /** `--no-rebind`: fail rather than silently replace an existing mapping. */
  noRebind: boolean;
}

export interface AdbForwardRemoveArgs {
  id: string;
  local: string;
  direction?: ForwardDirection;
}

export interface AdbWaitForDeviceArgs {
  id: string;
  /** Defaults to 120. `adb wait-for-device` has no timeout of its own. */
  timeoutSecs?: number;
}
