/**
 * Sensor, rotation, folding and fingerprint types.
 *
 * Mirrors `src-tauri/src/widgets/{sensors,posture,biometrics}.rs`,
 * `src-tauri/src/widgets/posture/{screen,hinge}.rs` and the response type in
 * `src-tauri/src/commands/sensors.rs`.
 *
 * The emulator console is the only channel that reaches the sensor bank, the
 * device rotation, the hinge and the fingerprint reader. Two things go through
 * adb instead, because only the guest knows them: what the screen shows after
 * a turn, and the auto-rotate switch.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names onto the Rust snake_case parameters:
 *
 * ```ts
 * const device = await invoke<DeviceSensors>("list_sensors", {
 *   deviceId: device.id,
 * });
 * await invoke<SensorReading>("set_sensor", {
 *   deviceId: device.id,
 *   name: "acceleration",
 *   values: [0, 9.81, 0],
 * });
 * ```
 *
 * A rejected call throws a `ConsoleError` from `./console`, not a string.
 */

import type { ConsoleError, Transport } from "./console";

// ---------------------------------------------------------------------------
// Sensors
// ---------------------------------------------------------------------------

/**
 * How a sensor's values should be labelled.
 *
 * Presentation only. The authoritative number of values is the length of
 * `SensorReading.values` that the device returns; this is what puts "m/s²" and
 * "X / Y / Z" beside the numbers. Both fields are empty/null for a sensor name
 * this build has never seen, which is deliberate: an unknown sensor still shows
 * its raw values rather than disappearing.
 */
export interface SensorProfile {
  /** Axis labels, e.g. `["X", "Y", "Z"]`. Empty when the name is unknown. */
  axes: string[];
  /** Unit symbol, e.g. `"m/s²"`. `null` when the name is unknown. */
  unit: string | null;
}

/**
 * One sensor, as the running device reported it.
 *
 * `enabled` is load-bearing. A disabled sensor answers
 * `KO: '<name>' sensor is disabled.` to both reads and writes, so its controls
 * must be disabled rather than offered and left to fail.
 */
export interface SensorInfo {
  name: string;
  enabled: boolean;
  profile: SensorProfile;
}

/** A reading from `get_sensor`, or the read-back from `set_sensor`. */
export interface SensorReading {
  name: string;
  /**
   * One value per axis, in the order the emulator printed them. The length is
   * the sensor's true arity, and `set_sensor` requires exactly this many.
   */
  values: number[];
}

// ---------------------------------------------------------------------------
// Rotation
// ---------------------------------------------------------------------------

/** One of the four screen orientations, as quarter turns clockwise from the
 * device's natural portrait. */
export type Rotation =
  "portrait" | "landscape" | "reversePortrait" | "reverseLandscape";

/** Why the guest screen did not turn with the device. */
export type HoldReason =
  /** Auto-rotate is off in Android. `enable_auto_rotate` lets it follow. */
  | "autoRotateOff"
  /** Auto-rotate is on, but the app on screen or Android keeps this orientation. */
  | "locked";

/** What the guest screen shows, read with adb beside the sensor. */
export type Screen =
  | { kind: "follows" }
  | { kind: "held"; shows: Rotation; reason: HoldReason }
  | { kind: "unread"; message: string };

/**
 * Where the device is facing, read back from the `orientation` sensor, and
 * what the guest screen shows. The screen can stay behind the device.
 */
export interface RotationState {
  rotation: Rotation;
  /** The raw roll in radians the sensor reported. Diagnostics. */
  rollRadians: number;
  /**
   * What `hw.initialOrientation` would need to be for this to survive a
   * restart. Only ever `"portrait"` or `"landscape"` — the emulator's
   * `hardware-properties.ini` allows no other value, so the two reversed
   * rotations have no persistent form of their own.
   */
  persistentOrientation: string;
  screen: Screen;
}

// ---------------------------------------------------------------------------
// Folding
// ---------------------------------------------------------------------------

/**
 * A device posture. These five are the complete set the console accepts;
 * anything else answers `KO: Posture <n> not supported`.
 */
export type Posture = "closed" | "half-opened" | "opened" | "flipped" | "tent";

/** A posture with the numeric id the console takes, for building a picker. */
export interface PostureOption {
  posture: Posture;
  id: number;
}

/**
 * Whether a device can fold, and what it accepts if it can.
 *
 * `foldable` is not cosmetic: the Fold and Unfold controls must be **disabled**
 * when it is false. On a device with no hinge, `fold` returns no reply at all —
 * not `OK`, not `KO:` — so the call blocks until its deadline and then costs the
 * device its pooled console connection. The backend refuses the call for this
 * reason, but the control should never be pressable in the first place.
 */
export interface FoldingSupport {
  foldable: boolean;
  /** The enabled `hinge-angle*` sensors. Empty on a phone. */
  hingeSensors: string[];
  /** The postures this emulator build accepts. */
  postures: PostureOption[];
}

/** One hinge sensor and its angle in degrees, as the device reports it. */
export interface HingeAngle {
  name: string;
  degrees: number;
}

/**
 * A foldable's posture, read back from its hinge sensors. No console verb
 * reports a posture, so it is named from the AVD's own angle table: `null`
 * when the AVD has no table or no row holds the angles.
 */
export interface PostureState {
  /** Empty on a phone. */
  hinges: HingeAngle[];
  posture: Posture | null;
}

// ---------------------------------------------------------------------------
// Fingerprint
// ---------------------------------------------------------------------------

/**
 * Which finger, if any, is resting on the sensor.
 *
 * A tagged union: `state` discriminates, and `fingerId` is present only when
 * touching. Tracked because touch and remove are a pair — a guest that debounces
 * will not see a second press while the first finger is still down.
 */
export type FingerState =
  { state: "lifted" } | { state: "touching"; fingerId: number };

/** The result of a fingerprint action. */
export interface FingerOutcome {
  state: FingerState;
  /**
   * Always `false`, and it is meant to be read that way.
   *
   * The console cannot report whether the guest accepted the print. `OK` means
   * the event reached the fingerprint HAL, nothing more — and nothing happens at
   * all unless the guest is currently at a fingerprint prompt.
   */
  authenticatedKnown: boolean;
  /**
   * Whether the id used could match a print enrolled on a stock image.
   *
   * `false` is not an error. An id above the enrolment limit is the ordinary way
   * to exercise a rejection, so show it as an expectation ("this will be
   * refused"), never as a failure.
   */
  plausiblyEnrolled: boolean;
}

// ---------------------------------------------------------------------------
// The one-call overview
// ---------------------------------------------------------------------------

/** Everything a device's sensor, rotation and folding panel needs, from a
 * single `list_sensors` call. */
export interface DeviceSensors {
  /**
   * Every sensor the device reports. Discovered per device, never hardcoded: a
   * live Pixel_9a reports nineteen, and which ones exist depends on the AVD's
   * `config.ini` and the emulator build.
   */
  sensors: SensorInfo[];
  folding: FoldingSupport;
  /**
   * How many fingerprints a stock Android image lets a user enrol. An id above
   * this cannot match an enrolled print.
   */
  maxEnrolledFingers: number;
  /** Which transport answered. Diagnostics only. */
  transport: Transport;
}

// ---------------------------------------------------------------------------
// Command signatures
// ---------------------------------------------------------------------------

/**
 * The commands this area registers, for reference at the call site.
 *
 * ```ts
 * invoke<DeviceSensors>("list_sensors",      { deviceId })
 * invoke<SensorReading>("get_sensor",        { deviceId, name })
 * invoke<SensorReading>("set_sensor",        { deviceId, name, values })
 * invoke<RotationState>("get_rotation",      { deviceId })
 * invoke<RotationState>("rotate_device",     { deviceId })
 * invoke<RotationState>("set_orientation",   { deviceId, rotation })
 * invoke<RotationState>("enable_auto_rotate",{ deviceId })
 * invoke<PostureState>("get_posture",        { deviceId })
 * invoke<PostureState>("set_posture",        { deviceId, posture })
 * invoke<PostureState>("fold_device",        { deviceId })
 * invoke<PostureState>("unfold_device",      { deviceId })
 * invoke<FingerOutcome>("touch_finger",      { deviceId, fingerId })
 * invoke<FingerOutcome>("remove_finger",     { deviceId })
 * ```
 *
 * Every one rejects with {@link ConsoleError}.
 */
export type SensorCommandError = ConsoleError;
