/**
 * Battery, network and cellular types, mirroring `src-tauri/src/widgets/` and
 * `src-tauri/src/commands/state.rs`.
 *
 * These three are the widget bar: the row of controls that says a device is at
 * 12% on a roaming EDGE link with two bars, and puts it there in one click.
 *
 * # Read-back is not uniform, and these types say so
 *
 * Measured against a live Android emulator 36.2.12.0:
 *
 * - **Battery** reads back completely. `power display` reports all five fields,
 *   so `BatteryState` is the device's own answer.
 * - **Network** reads back completely. `network status` reports both rates and
 *   both latencies, so `NetworkState` is the device's own answer.
 * - **Cellular** reads back only its registration. `gsm status` reports voice
 *   and data state and nothing else, and `gsm list` answers with no rows even
 *   while a call is ringing. So `RadioState` splits `registration` (what the
 *   device said) from `requested` (what this app last asked for and could not
 *   confirm). A UI must show that difference rather than blend the two.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names to the Rust snake_case parameters.
 *
 * ```ts
 * const battery = await invoke<BatteryState>("set_battery", {
 *   deviceId: device.id,
 *   battery: { capacity: 15, acOnline: false },
 * });
 * ```
 *
 * A rejected call throws a `ConsoleError` from `./console`, not a string.
 */

import type { BatteryHealth, BatteryStatus, GsmState } from "./console";

export type { BatteryHealth, BatteryStatus, GsmState };

// ---------------------------------------------------------------------------
// Battery
// ---------------------------------------------------------------------------

/** The lowest battery percentage the emulator accepts. */
export const MIN_BATTERY_CAPACITY = 0;
/**
 * The highest battery percentage the emulator accepts. `power capacity 101`
 * answers `KO: Usage: "capacity <percentage>"`.
 */
export const MAX_BATTERY_CAPACITY = 100;

/**
 * The guest's whole battery and charger state, as the device reports it.
 *
 * The read half. Returned by `get_battery` and by `set_battery`, which re-reads
 * after writing so the UI never shows a value the device did not take.
 */
export interface BatteryState {
  /** `AC: online` in the emulator's reply; set with `power ac on|off`. */
  acOnline: boolean;
  status: BatteryStatus;
  health: BatteryHealth;
  /**
   * Whether a battery is fitted at all. `false` reports no battery to the
   * guest, which is how a wired-power-only device is simulated.
   */
  present: boolean;
  /** Charge, 0-100. */
  capacity: number;
}

/**
 * A battery change: send only the fields you want to change.
 *
 * The write half, and deliberately not the same type as `BatteryState`.
 * Android's battery service keeps deriving `status` from the charger while the
 * emulator's overrides are in force, so re-sending an untouched `status`
 * alongside a new `capacity` pins the device to a value the user did not touch.
 * Send one field to change one thing.
 *
 * An empty patch is rejected rather than silently succeeding.
 */
export interface BatteryPatch {
  acOnline?: boolean;
  status?: BatteryStatus;
  health?: BatteryHealth;
  present?: boolean;
  /** 0-100. Anything else is refused before it reaches the device. */
  capacity?: number;
}

// ---------------------------------------------------------------------------
// Network
// ---------------------------------------------------------------------------

/**
 * A named link profile.
 *
 * `unlimited` is one value here because the emulator needs two different words
 * for it: `network speed full` is accepted and `network speed none` is refused,
 * while `-netdelay` documents `none` and not `full`. The Rust side picks the
 * right word for each half; nothing in the UI has to know.
 */
export type LinkProfile =
  | "gsm"
  | "hscsd"
  | "gprs"
  | "edge"
  | "umts"
  | "hsdpa"
  | "lte"
  | "evdo"
  | "5g"
  | "unlimited";

/**
 * What to set the link speed to.
 *
 * `custom` rates are in **kilobits per second** and upload comes first, which
 * is the command's own `<up>:<down>` order. Note that the device reports back
 * in **bits** per second and prints download first — the two are deliberately
 * not the same shape, so nothing can feed a reading straight back into a
 * setting and slow the link by a factor of a thousand.
 *
 * `0` in either direction means unshaped.
 */
export type SpeedSetting =
  | { kind: "profile"; profile: LinkProfile }
  | { kind: "custom"; upKbits: number; downKbits: number };

/**
 * What to set the link latency to.
 *
 * The emulator picks a value in `[minMs, maxMs]` per packet, so an equal pair
 * is a fixed delay. `minMs` above `maxMs` is refused.
 */
export type DelaySetting =
  | { kind: "profile"; profile: LinkProfile }
  | { kind: "custom"; minMs: number; maxMs: number };

/** One requested shaping change. Either half may be left out. */
export interface NetworkShaping {
  speed?: SpeedSetting;
  delay?: DelaySetting;
}

/** What the device says its link is doing right now. */
export interface NetworkState {
  /** Bits per second, as the emulator reports them. `0` means unshaped. */
  downloadBitsPerSecond: number;
  uploadBitsPerSecond: number;
  minLatencyMs: number;
  maxLatencyMs: number;
  /**
   * The named profile whose figures match this reading exactly, or `null`.
   *
   * Derived from the numbers, not remembered: the console has no "which profile
   * am I on" query. All four figures must agree, so a device on LTE speeds with
   * 500 ms of latency bolted on reports `null` rather than claiming to be LTE —
   * that combination is one a tester set up on purpose and should not be
   * mislabelled.
   *
   * `5g` and `unlimited` apply identical figures, so an unshaped link is
   * reported as whichever comes first in the table. Treat the two as one state
   * when rendering.
   */
  profile: LinkProfile | null;
}

/** One entry in the profile picker, from `list_network_profiles`. */
export interface NetworkProfileInfo {
  profile: LinkProfile;
  /** The emulator's own label for it, e.g. `UMTS/3G`. */
  label: string;
  uploadBitsPerSecond: number;
  downloadBitsPerSecond: number;
  minLatencyMs: number;
  maxLatencyMs: number;
  /**
   * The `-netspeed`/`-netdelay` pair that gives a device this shaping from its
   * first packet rather than only after boot. Useful to show, because a device
   * shaped after boot already fetched whatever it fetches on the way up at full
   * speed.
   */
  launchFlags: string[];
}

// ---------------------------------------------------------------------------
// Cellular
// ---------------------------------------------------------------------------

/** The highest `gsm signal-profile` level. */
export const MAX_SIGNAL_PROFILE = 4;
/** The highest real `gsm signal` RSSI. */
export const MAX_RSSI = 31;
/** The highest real `gsm signal` bit error rate, in percent. */
export const MAX_BER = 7;
/** The value both `rssi` and `ber` use for "unknown". */
export const UNKNOWN_SIGNAL = 99;

/**
 * How to set the reported signal strength.
 *
 * Both forms take effect on the guest's **next 15-second radio update**, not
 * immediately: the emulator's own help says `changes the reported strength and
 * error rate on next (15s) update`. Re-reading straight after setting will show
 * no change, and that is the device behaving correctly, not the command
 * failing. Do not treat it as an error.
 *
 * `profile` is the 0-4 control a bar-count UI maps onto directly; `raw` is the
 * 3GPP figures, where `rssi` is 0-31 or `UNKNOWN_SIGNAL` and `ber` is 0-7
 * percent or `UNKNOWN_SIGNAL`.
 */
export type SignalStrength =
  | { kind: "profile"; level: number }
  | { kind: "raw"; rssi: number; ber?: number };

/** A partial cellular change: send only the fields you want to change. */
export interface CellularRequest {
  voice?: GsmState;
  data?: GsmState;
  /**
   * Whether the guest treats mobile data as metered, which is what makes
   * Android hold back background sync and large downloads. Not readable back.
   */
  metered?: boolean;
  signal?: SignalStrength;
}

/** The two states `gsm status` reports. Genuinely read back from the device. */
export interface GsmRegistration {
  voice: GsmState;
  data: GsmState;
}

/**
 * What this app last asked a device's radio to be.
 *
 * **Not** a reading. The console has no query for any of these, so this is a
 * record of intent. A field is `null` until this app sets it, which is the
 * honest answer for "the guest booted with some value and never told us what".
 * A UI showing these should mark them as requested rather than confirmed.
 *
 * Cleared when the device stops, because a stopped guest boots again with
 * whatever its image defaults to.
 */
export interface RequestedRadio {
  metered: boolean | null;
  signal: SignalStrength | null;
  phoneNumber: string | null;
}

/** A device's radio, with the confirmed and the merely-requested kept apart. */
export interface RadioState {
  /** Read from `gsm status`. This is what the device says. */
  registration: GsmRegistration;
  /** Last asked for by this app, never confirmed by the device. */
  requested: RequestedRadio;
}

/** What to do to an existing call, beyond placing and ending one. */
export type CallAction = "accept" | "busy" | "hold";

/**
 * A message that was accepted for sending.
 *
 * `encoded` is exactly what went on the wire. It is worth showing in a
 * diagnostics view, because a message with a newline or an emoji in it goes out
 * escaped and would otherwise look mangled in a log.
 */
export interface SmsSent {
  number: string;
  encoded: string;
  /**
   * Whether the body needed UTF-16 surrogate-pair escaping — true for emoji and
   * anything else above U+FFFF. Sending those raw arrives corrupted on the
   * device, so they are escaped; this flag is why the wire text is longer than
   * what the user typed.
   */
  escapedNonBmp: boolean;
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/**
 * The command surface, for reference. Every one is `invoke`d with a
 * `deviceId` except `list_network_profiles`, which needs no device.
 *
 * ```ts
 * invoke<BatteryState>("get_battery", { deviceId });
 * invoke<BatteryState>("set_battery", { deviceId, battery: BatteryPatch });
 *
 * invoke<NetworkState>("get_network_state", { deviceId });
 * invoke<NetworkState>("set_network_profile", { deviceId, shaping: NetworkShaping });
 * invoke<NetworkProfileInfo[]>("list_network_profiles");
 *
 * invoke<RadioState>("get_cellular_state", { deviceId });
 * invoke<RadioState>("set_cellular_state", { deviceId, cellular: CellularRequest });
 * invoke<RadioState>("set_signal", { deviceId, signal: SignalStrength });
 * invoke<RadioState>("set_phone_number", { deviceId, number });
 *
 * invoke<SmsSent>("send_sms", { deviceId, number, message });
 * invoke<void>("place_call", { deviceId, number });
 * invoke<void>("end_call", { deviceId, number });
 * invoke<void>("respond_to_call", { deviceId, number, action: CallAction });
 * ```
 */
export type StateCommand =
  | "get_battery"
  | "set_battery"
  | "get_network_state"
  | "set_network_profile"
  | "list_network_profiles"
  | "get_cellular_state"
  | "set_cellular_state"
  | "set_signal"
  | "send_sms"
  | "place_call"
  | "end_call"
  | "respond_to_call"
  | "set_phone_number";
