/**
 * Types for the AVD hardware editor and the data-partition resize.
 *
 * These mirror the serde shapes in `src-tauri/src/avd/`. `config.ini` is the
 * single source of truth for RAM, cores and resolution, so none of this is
 * cached alongside `Device` in `devices.json` — always read it back.
 */

export type Orientation = "portrait" | "landscape";

/** Every hardware key EmuFleet lets you change after creation. */
export interface HardwareSettings {
  ram_mb: number;
  cores: number;
  width: number;
  height: number;
  density: number;
  keyboard: boolean;
  sd_card: boolean;
  orientation: Orientation;
  gpu_mode: string;
}

/**
 * What the emulator will actually run with. It silently rewrites `hw.ramSize`
 * and `vm.heapSize` at every launch, so show `adjustments` rather than letting
 * a user wonder why the number changed.
 */
export interface ClampedHardware {
  ram_mb: number;
  vm_heap_mb: number;
  cores: number;
  /** One entry per silent rewrite. Empty when nothing moved. */
  adjustments: string[];
}

/**
 * Whether something already has the AVD open.
 *
 * Read from the AVD directory, not from this app's process table: the user may
 * have started the same AVD from Android Studio. A leftover lock naming a dead
 * process is reported as unlocked, with `detail` saying so.
 */
export interface AvdLock {
  locked: boolean;
  pid: number | null;
  detail: string;
}

export interface DeviceHardware {
  avd_path: string;
  settings: HardwareSettings;
  /** Read-only here: EmuFleet does not own `vm.heapSize`, it only reports it. */
  vm_heap_mb: number;
  skin_name: string | null;
  effective: ClampedHardware;
  lock: AvdLock;
}

/** The bands a control must offer so the value picked is the value applied. */
export interface HardwareLimits {
  ram_min_mb: number;
  ram_max_mb: number;
  cores_min: number;
  cores_max: number;
  vm_heap_min_mb: number;
  vm_heap_max_mb: number;
  lcd_min_px: number;
  lcd_max_px: number;
  density_min: number;
  density_max: number;
  gpu_modes: string[];
  disk_min_bytes: number;
  disk_alignment_bytes: number;
}

/**
 * How a growth has to be carried out.
 *
 * - `grow_keeping_data`: grow the qcow2 pair, then run `resize2fs` online in
 *   the guest. Keeps every byte of user data, and needs a boot to finish.
 * - `grow_with_wipe`: mandatory on Play Store images, where `adb root` is
 *   refused so the in-guest step can never run.
 * - `config_only`: the AVD has never booted, so there is no disk yet and
 *   patching `config.ini` is the whole job.
 * - `host_side_ext4`: a disk exists but has never booted, so it is still
 *   plaintext ext4 and the bundled `e2fsck`/`resize2fs` finish it on the host.
 *   No boot, no adb, no wipe.
 */
export type ResizeTier =
  "grow_keeping_data" | "grow_with_wipe" | "config_only" | "host_side_ext4";

export interface DiskInfo {
  current_bytes: number;
  configured_bytes: number | null;
  min_bytes: number;
  min_growth_bytes: number;
  alignment_bytes: number;
  tier: ResizeTier;
  wipe_required: boolean;
  host_side_available: boolean;
  base_present: boolean;
  overlay_present: boolean;
  /** Always false. Shrinking is impossible; offer recreate instead. */
  can_shrink: boolean;
  /**
   * The size an undo returns to while a growth waits for its in-guest half.
   * Read from the AVD, so it is there however the growth was started.
   */
  pending_previous_bytes: number | null;
  /** Named snapshots that block a resize or a hardware edit until deleted. */
  blocking_snapshots: string[];
}

export interface ResizeOutcome {
  tier: ResizeTier;
  previous_bytes: number;
  target_bytes: number;
  /** True while the block device is bigger but the ext4 inside it is not. */
  requires_guest_resize: boolean;
  wiped: boolean;
  steps: string[];
}

export interface GuestResizeOutcome {
  resized: boolean;
  /** The online path is closed; only the wipe tier remains. */
  needs_wipe: boolean;
  data_bytes: number | null;
  detail: string;
  steps: string[];
}

/** Arguments for `update_device_hardware`. */
export interface UpdateDeviceHardwareArgs {
  id: string;
  settings: HardwareSettings;
}

/**
 * Arguments for `resize_disk`. `allow_wipe` must be `true` before any path
 * that destroys `/data` runs, so a Play Store device cannot lose its data
 * without the user having been told first.
 */
export interface ResizeDiskArgs {
  id: string;
  targetBytes: number;
  allowWipe: boolean;
}

export interface RollbackDiskResizeArgs {
  id: string;
  previousBytes: number;
}
