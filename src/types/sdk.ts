/**
 * Wire types for the Rust SDK subsystem (`src-tauri/src/sdk`).
 *
 * These mirror the `Serialize` shapes in `sdk::manager`, `sdk::repository`,
 * `sdk::licenses`, `sdk::detect` and `sdk::installer`. Keep them in step with
 * those modules; the Rust side is the source of truth.
 */

/**
 * An Android API level in every form the repository actually publishes.
 *
 * A plain integer level (`34`) arrives as a JSON **number**, so existing code
 * that treated the level as numeric keeps working. Everything else arrives as
 * a **string**, because it genuinely is not a number:
 *
 * - `"36.1"`, `"37.0"` - dotted minor releases
 * - `"37.2-beta1"` - a dotted release with a preview qualifier
 * - `"35-ext15"` - an SDK extension level on top of a base API
 * - `"CANARY"` - a codename with no number at all
 *
 * Parsing this as an integer is what previously hid the four newest Android
 * releases from the image list, so do not `Number()` it. Use
 * {@link apiLevelLabel} to display one and `SystemImage.api_major` when a
 * number is genuinely required.
 */
export type ApiLevel = number | string;

/** Display text for an API level, in either wire form. */
export function apiLevelLabel(level: ApiLevel): string {
  return String(level);
}

/** True when a level is a plain integer, and so usable where a number is required. */
export function isPlainApiLevel(level: ApiLevel): level is number {
  return typeof level === "number";
}

/** A package revision, `major.minor.micro`. */
export interface Revision {
  major: number;
  minor: number;
  micro: number;
}

/** Render a revision the way the SDK writes it into `source.properties`. */
export function revisionLabel(revision: Revision): string {
  return `${revision.major}.${revision.minor}.${revision.micro}`;
}

/** A system image, installed or merely advertised. */
export interface SystemImage {
  /** Full-fidelity API level. See {@link ApiLevel}. */
  api_level: ApiLevel;
  /**
   * Numeric part of the API level, for anything that needs a plain integer
   * (creating a device, AVD config). `null` for a codename such as `CANARY`,
   * which cannot be expressed as a number - such an image cannot back a device.
   */
  api_major: number | null;
  abi: string;
  tag: string;
  /** Package id, e.g. `system-images;android-36.1;google_apis;arm64-v8a`. */
  package: string;
  display_name: string;
  installed: boolean;
  /** Bytes on disk when installed; the advertised archive size otherwise. */
  size_bytes: number | null;
  /** Revision recorded in the installed `source.properties`, when present. */
  installed_revision: Revision | null;
  /** Revision the manifest currently advertises. */
  available_revision: Revision | null;
  /** True only when both revisions are known and the advertised one is newer. */
  update_available: boolean;
  /** False when the image is listed but has no archive for this host. */
  installable_here: boolean;
  /**
   * True for a beta or codename release (`37.2-beta1`, `CANARY`). These are
   * visible in the catalogue now, so the UI has to be able to mark them as
   * preview rather than offer them as ordinary choices.
   */
  preview: boolean;
  /** The licence a download of this image needs accepted. */
  license_id: string | null;
}

/**
 * The result of `list_images_detailed_cmd`.
 *
 * Prefer this over the plain image list: it is the only shape that separates
 * "the repository says there are no images" from "we could not reach the
 * repository", which otherwise both render as an empty list.
 */
export interface ImageListing {
  images: SystemImage[];
  /**
   * True when no manifest could be read at all. `images` then holds only what
   * is already installed locally, and the UI must say so rather than present
   * an empty catalogue as fact.
   */
  repository_unreachable: boolean;
  /** Human-readable description of any manifest that failed. */
  warning: string | null;
}

/** A device that would break if a system image were removed. */
export interface ImageDependent {
  device_id: string;
  display_name: string;
  avd_name: string;
}

/** SDK readiness. `ready` is the single definition: emulator AND adb present. */
export interface SdkStatus {
  /** The usable SDK path; `null` until the SDK is actually usable. */
  sdk_path: string | null;
  /** Alias of `ready`, kept for wire compatibility. */
  has_tools: boolean;
  has_emulator: boolean;
  has_adb: boolean;
  ready: boolean;
  /** Components still missing, empty when ready. */
  missing: string[];
  /** Where a bootstrap will land, whether or not the SDK is complete. */
  managed_path: string;
}

export type HostOs = "linux" | "macos" | "windows";
export type HostArch = "x64" | "aarch64";

/**
 * Whether Google publishes the archives this host needs.
 *
 * Two real cases this catches before a gigabyte is downloaded: there is no
 * linux/aarch64 emulator build at all, and the Linux platform-tools archive is
 * x86-64 only, so its `adb` cannot execute on arm64.
 */
export interface HostSupport {
  host_os: HostOs;
  host_arch: HostArch;
  emulator_available: boolean;
  adb_arch_mismatch: boolean;
  /** Reasons bootstrap cannot proceed. Empty means supported. */
  blockers: string[];
  warnings: string[];
}

/** One SDK licence and whether this SDK records acceptance of it. */
export interface LicenseStatus {
  /** Licence id, e.g. `android-sdk-license`. Also the acceptance file name. */
  id: string;
  license_type: string;
  /** The full licence body. Pass it back verbatim when accepting. */
  text: string;
  /** SHA-1 of `text`; what `<sdk>/licenses/<id>` must contain. */
  hash: string;
  accepted: boolean;
  /** Package paths that reference this licence. */
  packages: string[];
}

/**
 * Where one install has got to.
 *
 * `queued` means the package waits for an install slot ("Downloads at once").
 * `extract` reports unpacked bytes in `bytes` and `total`, not archive bytes.
 * Four phases end a run: `done`, `cancelled`, `failed`, and `paused`, which
 * keeps the partial download for Resume.
 */
export type InstallPhase =
  | "queued"
  | "download"
  | "verify"
  | "extract"
  | "done"
  | "cancelled"
  | "paused"
  | "failed";

/** Event name for {@link PackageProgress}. */
export const PACKAGE_PROGRESS_EVENT = "package-progress";

/** A `package-progress` event payload. */
export interface PackageProgress {
  package: string;
  phase: InstallPhase;
  bytes: number | null;
  total: number | null;
  message: string;
}

/** A download a quit, a crash or a pause stopped (`interrupted_installs_cmd`). */
export interface Interrupted {
  package: string;
  bytes: number;
  total: number;
  /** Paused by the user: it waits for Resume. Others continue at launch. */
  paused: boolean;
}

/** The emulator or the platform tools, with their update state (`list_tools_cmd`). */
export interface ToolStatus {
  package: "emulator" | "platform-tools";
  display_name: string;
  installed_revision: Revision | null;
  available_revision: Revision | null;
  update_available: boolean;
  license_id: string | null;
}

/** A device whose system image is gone (`missing_device_images_cmd`). */
export interface MissingImage {
  device_id: string;
  display_name: string;
  package: string;
}

/** Error text the backend returns when an install was cancelled by the user. */
export const INSTALL_CANCELLED = "install cancelled";

/** Error text the backend returns when the user paused an install. */
export const INSTALL_PAUSED = "install paused";

/** True when a failed install was cancelled rather than broken. */
export function isCancellation(error: unknown): boolean {
  return typeof error === "string" && error === INSTALL_CANCELLED;
}

/** True when an install stopped because the user paused it. */
export function isPause(error: unknown): boolean {
  return typeof error === "string" && error === INSTALL_PAUSED;
}

/**
 * A stable key for an image row.
 *
 * Uses the API level's string form, so `36.1` and `36` never collide the way
 * they would if the level were coerced to a number.
 */
export function imageKey(image: SystemImage): string {
  return `${apiLevelLabel(image.api_level)}|${image.tag}|${image.abi}`;
}

/** TV, Wear, Automotive, desktop and XR images cannot back a handheld. */
export function suitsHandheld(tag: string): boolean {
  return !/(tv|wear|automotive|desktop|xr)/i.test(tag);
}

/**
 * True when an image can back a new phone, tablet or foldable: installed, with
 * an API number, of a handheld family. Mirrors `avd_manager::create_avd`.
 */
export function canCreateDeviceFrom(image: SystemImage): boolean {
  return (
    image.installed && image.api_major !== null && suitsHandheld(image.tag)
  );
}

/** What kind of release a level is, for a mark beside a non-plain one. */
export type LevelKind = "plain" | "minor" | "extension" | "preview";

export function levelKind(image: SystemImage): LevelKind {
  if (image.preview) return "preview";
  if (isPlainApiLevel(image.api_level)) return "plain";
  return /-ext\d+$/.test(String(image.api_level)) ? "extension" : "minor";
}
