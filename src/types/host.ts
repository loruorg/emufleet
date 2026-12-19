/**
 * Host preflight types, mirroring `src-tauri/src/hostcheck`.
 *
 * Serde renames every enum variant to kebab-case, so the string unions below
 * are the exact wire values.
 */

/** Whether the host can hardware-accelerate an x86/x86_64 guest. */
export type AccelState = "accelerated" | "not-accelerated" | "unknown";

/**
 * A structured acceleration verdict. `reason` is written for display and can
 * be shown to the user verbatim.
 */
export interface AccelVerdict {
  state: AccelState;
  /** "Hypervisor.framework", "KVM", "WHPX", "AEHD", ... when one answered. */
  hypervisor: string | null;
  reason: string;
  /** Per-argument return code from `emulator-check accel`, when it ran. */
  check_code: number | null;
  /** The single information line `emulator-check accel` printed. */
  check_message: string | null;
}

/**
 * A named `-gpu <mode>` choice with its justification.
 *
 * `mode` is never "auto": the emulator's own `-help-gpu` states that `auto`
 * defers to `hw.gpu.mode` baked into the AVD's hardware-qemu.ini, which is how
 * a device silently ends up on a CPU rasterizer.
 */
export interface GpuRecommendation {
  /** Pass as `-gpu <mode>` for a windowed launch. */
  mode: string;
  /** Pass for a headless launch; null means reuse `mode`. */
  headless_mode: string | null;
  /** True when `mode` is a CPU renderer chosen because host GL was unusable. */
  is_software_fallback: boolean;
  reason: string;
  /** Every mode the local `emulator -help-gpu` listed. */
  supported_modes: string[];
  /** False when the mode list could not be read from the binary. */
  modes_enumerated: boolean;
  why_not_auto: string;
}

/** Everything the preflight learned about this host. */
export interface HostCapabilities {
  /** Rust `std::env::consts::OS`: "macos" | "linux" | "windows" | ... */
  platform: string;
  /** Rust `std::env::consts::ARCH`: "aarch64" | "x86_64" | ... */
  arch: string;
  sdk_present: boolean;
  accel: AccelVerdict;
  gpu: GpuRecommendation;
  /** Pipe-separated fields of `emulator-check cpu-info`, already split. */
  cpu_info: string[];
  window_manager: string | null;
  desktop_env: string | null;
  emulator_check_available: boolean;
  /** `Pkg.Revision` of the emulator package, e.g. "36.2.12". */
  emulator_revision: string | null;
  recommended_abi: string | null;
  /**
   * Whether this SDK's emulator backs `/data` with a QCOW2 image rather than a
   * raw ext4 one, read from `advancedFeatures.ini`'s `DownloadableSnapshot`.
   * `null` means the flag was absent or the file unreadable, which a disk
   * resize must treat as unknown rather than as permission to proceed.
   */
  userdata_is_qcow2: boolean | null;
  /** Problems worth surfacing before a launch. Empty on a healthy host. */
  warnings: string[];
}

/**
 * Whether an ABI can run on this host. "unknown" means the ABI or the host
 * arch is not in the table and must NOT be treated as a failure.
 */
export type AbiSupport = "native" | "unsupported" | "unknown";

export interface AbiVerdict {
  abi: string;
  support: AbiSupport;
  host_arch: string;
  reason: string;
  /** What to pick instead when `support` is "unsupported". */
  recommended_abi: string | null;
}

/** Only a positively unsupported ABI blocks device creation. */
export function abiBlocksCreation(verdict: AbiVerdict): boolean {
  return verdict.support === "unsupported";
}

/**
 * The emulator's shipped `advancedFeatures.ini`, read at runtime.
 *
 * No value here is a compiled-in default. `flags` is the file verbatim.
 */
export interface EmulatorFeatures {
  source_path: string | null;
  /** True only when the file was found, read and parsed. */
  loaded: boolean;
  flags: Record<string, string>;
  error: string | null;
}

/**
 * Whether a feature flag is on.
 *
 * Returns `null` when the file does not mention the flag, or gives it a
 * non-boolean value. `null` means unknown; it never means "off".
 */
export function featureIsOn(
  features: EmulatorFeatures,
  name: string,
): boolean | null {
  const value = features.flags[name]?.trim();
  if (value === undefined) return null;
  const lower = value.toLowerCase();
  if (lower === "on" || lower === "true" || value === "1") return true;
  if (lower === "off" || lower === "false" || value === "0") return false;
  return null;
}

/**
 * Whether `userdata-qemu.img` is a QCOW2 rather than a raw image, which is
 * what makes resizing the disk hard. Driven by `DownloadableSnapshot`.
 */
export function userdataIsQcow2(features: EmulatorFeatures): boolean | null {
  return featureIsOn(features, "DownloadableSnapshot");
}

/** Tauri command names exposed by `commands/host.rs`. */
export const HOST_COMMANDS = {
  hostCapabilities: "host_capabilities",
  recommendedGpuMode: "recommended_gpu_mode",
  emulatorFeatures: "emulator_features",
  abiSupportedOnHost: "abi_supported_on_host",
  emulatorLaunchFlags: "emulator_launch_flags",
} as const;
