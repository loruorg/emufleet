/**
 * Per-device locale, timezone, clipboard, root and property settings.
 *
 * Mirrors `src-tauri/src/devsettings/` and `src-tauri/src/commands/devsettings.rs`.
 * Every struct there carries `#[serde(rename_all = "camelCase")]`, so the field
 * names below are the wire names.
 *
 * # The one thing to understand before building this screen
 *
 * Almost every tool behind these settings **reports success while doing
 * nothing**. All of the following were measured on a live Pixel_9a (API 36,
 * `google_apis_playstore/arm64-v8a`) with platform-tools 36.0.0 and emulator
 * 36.2.12.0:
 *
 * ```text
 * adb shell cmd clipboard get-primary  → "No shell command implementation."  exit 0
 * adb shell dumpsys clipboard          → 0 bytes                             exit 0
 * adb shell cmd alarm set-timezone Not/AZone
 *                                      → no output, zone UNCHANGED           exit 0
 * adb shell setprop 'debug.x y' 1      → "usage: setprop NAME VALUE"         exit 0
 * adb root                             → "adbd cannot run as root in production builds"
 *                                                                            exit 0
 * ```
 *
 * The backend therefore validates before sending and **re-reads after writing**,
 * and it is the read-back that every reply below is built from. A resolved
 * promise from `set_timezone` means the device was asked afterwards and agreed.
 * A rejection carrying "accepted … without complaint and is still reporting" is
 * the read-back catching a silent failure, and should be shown as an error, not
 * a retry prompt.
 *
 * # Asked-for is not in-force
 *
 * Three of these settings are emulator **launch flags** and cannot apply to a
 * running device. `DeviceSettings.desired` is what the user chose;
 * `DeviceSettings.locale` / `.timezone` / `.writableSystem` are what the device
 * is actually doing. When they disagree, `restartRequired` is true and
 * `restartReasons` says how. Never render `desired` as the live state.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names to the Rust snake_case parameters:
 *
 * ```ts
 * const settings = await invoke<DeviceSettings>("get_device_settings", {
 *   id: device.id,
 * });
 * await invoke<TimezoneChange>("set_timezone", {
 *   id: device.id,
 *   timezone: "Europe/Paris",
 * });
 * ```
 *
 * Every command takes a device `id` from `devices.json`, never a serial. The
 * backend turns the id into a serial and then proves the emulator on that
 * console port is still the AVD the record names — a console port is a lease
 * the pool re-issues as soon as a device stops, and a stale one would let
 * `set_timezone` reconfigure a **different** emulator with no error.
 *
 * A rejected call throws a string; the messages are written to be shown as-is.
 */

import type { Fix } from "@/types/geo";
import type { BatteryPatch, NetworkShaping } from "@/types/state";

/* -------------------------------------------------------------------------- */
/* Shared                                                                     */
/* -------------------------------------------------------------------------- */

/**
 * One route that was tried, and what it answered.
 *
 * Present throughout this module because "not available" is not a useful thing
 * to tell a user about a setting they can see in the emulator's own UI. Show
 * these verbatim: `command` is runnable in a terminal, and `answer` is what the
 * device actually said. An empty answer is recorded as `"(no output)"` rather
 * than a blank, so a silent tool does not look like a missing measurement.
 */
export interface Probe {
  /** The exact command line, so the user can run it themselves. */
  command: string;
  /** What came back, trimmed. `"(no output)"` when the tool printed nothing. */
  answer: string;
  /** Whether this route is usable on this device. */
  usable: boolean;
}

/* -------------------------------------------------------------------------- */
/* Desired settings                                                           */
/* -------------------------------------------------------------------------- */

/**
 * What the user asked for, persisted in `device-settings.json` beside
 * `devices.json`.
 *
 * This is the input to the next launch, not a description of the running
 * device. `stored_device_settings` returns it with the exact flags.
 */
export interface DesiredSettings {
  /** BCP-47 tag for `-change-locale`, e.g. `"fr-FR"`. Null keeps the image default. */
  locale: string | null;
  /** IANA zone for `-timezone`, e.g. `"Europe/Paris"`. Null uses the host's. */
  timezone: string | null;
  /** Add `-writable-system` to the next launch. */
  writableSystem: boolean;
  /** See `ClipboardSyncReport`: remembered, but not currently achievable. */
  clipboardSync: boolean;
  /** Battery, link shaping and pin set at each start. */
  boot: BootState;
  /** The folder of this computer that the device has. */
  folder: string | null;
}

/**
 * What a device is set to at each start. The link goes on the command line;
 * the battery and the pin go through the console when the boot completes.
 * All null sets nothing.
 */
export interface BootState {
  battery: BatteryPatch | null;
  link: NetworkShaping | null;
  pin: Fix | null;
}

/* -------------------------------------------------------------------------- */
/* Locale                                                                     */
/* -------------------------------------------------------------------------- */

/**
 * How the system locale can be changed on this device.
 *
 * - `"launchFlag"` — `-change-locale` on the next start. The normal case, and
 *   the only one on a Play Store image.
 * - `"rootProperty"` — `setprop persist.sys.locale` on a rooted device.
 */
export type SystemLocaleRoute = "launchFlag" | "rootProperty";

/** The device's locale, as observed. */
export interface LocaleState {
  /**
   * The locale actually in force: `persist.sys.locale` when set, otherwise the
   * image's `ro.product.locale`. `"unknown"` when the device reports neither.
   */
  effective: string;
  /** `persist.sys.locale`. Null on a device whose locale was never changed. */
  persistSysLocale: string | null;
  /** `ro.product.locale`, baked into the system image. */
  productLocale: string | null;
  /** Each locale route with the evidence for it. Safe to show as a list. */
  routes: Probe[];
  /** The route a system-locale change will actually take. */
  systemRoute: SystemLocaleRoute;
}

/**
 * Which locale a `set_locale` call changes.
 *
 * The two have completely different reach and the UI must not blur them. The
 * **system** locale is a launch flag: it needs a restart, and it changes
 * everything. An **app** locale applies immediately and changes one app.
 *
 * On API 36 `cmd locale` is per-app only — its entire command set takes a
 * package name — which is why there is no "change the system locale now"
 * option at all on an unrooted device.
 */
export type LocaleTarget =
  /** A null `locale` clears the stored value: no locale flag at the next start. */
  | { scope: "system"; locale: string | null }
  /** A null `locale` clears the override and returns the app to the system locale. */
  | { scope: "app"; package: string; locale: string | null };

/** What a locale change did. */
export interface LocaleChange {
  /** The canonical tag that was stored or applied, e.g. `"fr-FR"`. */
  locale: string | null;
  /**
   * True when the device already shows it. **False for every system-locale
   * change on an unrooted device** — show `message` and offer a restart rather
   * than reporting the locale as changed.
   */
  appliedNow: boolean;
  /** The flags the next start carries for all stored settings. */
  launchFlags: string[];
  /** A finished sentence, safe to show as-is. */
  message: string;
}

/* -------------------------------------------------------------------------- */
/* Timezone                                                                   */
/* -------------------------------------------------------------------------- */

/**
 * How the timezone can be changed.
 *
 * `"alarmService"` is `cmd alarm set-timezone`, which works live as the
 * unprivileged shell user — unlike `setprop persist.sys.timezone`, which is
 * refused.
 */
export type TimezoneRoute = "alarmService" | "launchFlagOnly";

/** The device's timezone, as observed. */
export interface TimezoneState {
  /** `persist.sys.timezone`, e.g. `"Asia/Yerevan"`. Null when never set. */
  current: string | null;
  route: TimezoneRoute;
}

/** What a timezone change did. */
export interface TimezoneChange {
  /**
   * The zone the device reported after the write. Null when the stored zone
   * was cleared or the device is stopped.
   */
  timezone: string | null;
  /** True when the running device took the zone now. */
  appliedNow: boolean;
  /** The flags the next start carries for all stored settings. */
  launchFlags: string[];
  message: string;
}

/* -------------------------------------------------------------------------- */
/* Clipboard                                                                  */
/* -------------------------------------------------------------------------- */

/** What one clipboard route answered. */
export type RouteStatus =
  | { kind: "working"; detail: string }
  /** `"No shell command implementation."` — registered service, no shell surface. */
  | { kind: "noShellImplementation" }
  /** Exit 0 and nothing at all, which is what `dumpsys clipboard` gives. */
  | { kind: "silent" }
  | { kind: "refused"; detail: string };

/** The clipboard picture for one device. */
export interface ClipboardState {
  /** False on every image tested. */
  readSupported: boolean;
  /** False on every image tested. */
  writeSupported: boolean;
  /** Every route with its command and answer. */
  routes: Probe[];
  /** One paragraph explaining the state, safe to show as-is. */
  explanation: string;
}

/** What a `set_clipboard` call actually did. */
export interface SetClipboardReport {
  characters: number;
  /** A finished sentence, safe to show as-is. */
  message: string;
}

/**
 * The answer to "turn clipboard sync on".
 *
 * **Do not render this as a switch.** `effective` is always false: the
 * emulator's host/guest clipboard sharing runs over its gRPC
 * `EmulatorController` service (`getClipboard`, `setClipboard`,
 * `streamClipboard`), there is no adb or console command for it, and this build
 * has no gRPC client. Show `blockedBy` and `routes` as an explanation. A switch
 * that stores a flag and moves no text is the broken control this whole feature
 * was written to avoid.
 */
export interface ClipboardSyncReport {
  /** What the user asked for. Remembered so it can be shown back. */
  requested: boolean;
  /** Always false. */
  effective: boolean;
  /** Why `effective` is false. Never null in practice. */
  blockedBy: string | null;
  routes: Probe[];
}

/* -------------------------------------------------------------------------- */
/* Root                                                                       */
/* -------------------------------------------------------------------------- */

/**
 * Whether `adb root` can ever succeed here.
 *
 * `"productionBuild"` is the important one and is **permanent for the system
 * image**, not a transient failure. Every `google_apis_playstore` image is one.
 * Offering a retry there is the single most confusing thing this screen could
 * do, which is why `RootState` also ships plain booleans.
 */
export type RootAvailability =
  | { kind: "alreadyRoot" }
  | { kind: "available" }
  | { kind: "productionBuild" }
  | { kind: "unknown"; detail: string };

/** The device's root state, and the evidence for it. */
export interface RootState {
  /** True when the adb shell is currently uid 0, asked via `id`. */
  isRoot: boolean;
  availability: RootAvailability;
  /** `ro.build.type`, e.g. `"user"`. */
  buildType: string | null;
  /** `ro.build.tags`, e.g. `"release-keys"`. */
  buildTags: string | null;
  /** `ro.debuggable` — the property `adbd` itself checks. */
  debuggable: string | null;
  /** Branch on this rather than re-deriving it from `availability`. */
  canAttempt: boolean;
  /** True when no retry can ever work: explain, do not offer an action. */
  permanentRefusal: boolean;
  /** A sentence naming the properties and, when refused, the way out. */
  explanation: string;
}

/** What a root toggle did. */
export interface RootToggleReport {
  /** Asked of the device with `id` afterwards, never taken from `adb root`. */
  isRoot: boolean;
  /** Whether the transport dropped and was waited for. */
  reconnected: boolean;
  /** What `adb root`/`unroot` said, as a sentence. */
  message: string;
  /** The refreshed state, so no second round trip is needed. */
  state: RootState;
}

/* -------------------------------------------------------------------------- */
/* Writable system                                                            */
/* -------------------------------------------------------------------------- */

/** One line of `/proc/mounts`. */
export interface MountEntry {
  source: string;
  mountPoint: string;
  filesystem: string;
  options: string[];
}

/**
 * Whether `-writable-system` was asked for, and whether it is in force.
 *
 * `requested` and `active` are different facts and both matter: it is a launch
 * flag, so turning it on changes nothing until the next start. Two things the
 * UI must state, both from `emulator -help-writable-system`: the writable image
 * is a **temporary copy** of several hundred megabytes, and it is **destroyed
 * when the emulator exits**, so `/system` changes do not survive a stop.
 */
export interface WritableSystemState {
  /** Stored; applied on the next start. */
  requested: boolean;
  /** True only when `/system` is genuinely mounted read-write right now. */
  active: boolean;
  /** What the mount table says, in words. Safe to show as-is. */
  detail: string;
}

/* -------------------------------------------------------------------------- */
/* Properties                                                                 */
/* -------------------------------------------------------------------------- */

/**
 * Whether a property can be written, and by whom.
 *
 * - `"settable"` — writable by the adb shell user. Measured, prefix by prefix:
 *   only `debug.`, `log.tag.` and `persist.log.tag.` qualify. Note that
 *   `persist.debug.` is **refused** even though `debug.` is allowed.
 * - `"readOnly"` — a `ro.` property, written once at boot. Nothing can change
 *   it afterwards, root included, so do not present root as a way in.
 * - `"needsRoot"` — refused for the shell user.
 */
export type Writability = "settable" | "readOnly" | "needsRoot";

/** One property, as the inspector shows it. */
export interface PropertyEntry {
  key: string;
  /** May contain newlines: `persist.sys.boot.reason.history` really is multi-line. */
  value: string;
  writability: Writability;
}

/** Which properties a search should consider. */
export type PropertyFilter = "all" | "editableOnly";

/** The answer to one property search. */
export interface PropertySnapshot {
  entries: PropertyEntry[];
  /** How many properties the device has in total, before filtering. */
  total: number;
  /** How many matched, before the result ceiling was applied. */
  matched: number;
  /** True when `matched` exceeded the ceiling and `entries` was cut. */
  truncated: boolean;
}

/* -------------------------------------------------------------------------- */
/* The aggregate                                                              */
/* -------------------------------------------------------------------------- */

/**
 * Everything the settings screen needs for one device, from one call.
 *
 * One command rather than six on purpose: the bulk `getprop` behind it answers
 * the locale, the timezone and the root prediction together, so the screen
 * cannot show a locale from one moment beside a root state from another.
 */
export interface DeviceSettings {
  deviceId: string;
  /** The serial that was proved to belong to this device. */
  serial: string;
  /** What the user asked for. May differ from the observed state below. */
  desired: DesiredSettings;
  locale: LocaleState;
  timezone: TimezoneState;
  root: RootState;
  clipboard: ClipboardState;
  writableSystem: WritableSystemState;
  /** Every route to a writable `/system`, with what each says here. */
  writableSystemRoutes: Probe[];
  /** True when `desired` names something the running emulator is not doing. */
  restartRequired: boolean;
  /** What a restart would change. Empty when `restartRequired` is false. */
  restartReasons: string[];
  /** Set when `device-settings.json` did not load cleanly. Surface it. */
  storeWarning: string | null;
  /** The flags these settings add to the next start. */
  launchFlags: string[];
}

/** What a device will start with, read without the device. */
export interface StoredSettings {
  desired: DesiredSettings;
  /** The flags these settings add to the next start. */
  launchFlags: string[];
  storeWarning: string | null;
}

/* -------------------------------------------------------------------------- */
/* Command signatures                                                         */
/* -------------------------------------------------------------------------- */

/**
 * The commands this area registers, with their argument shapes.
 *
 * Written as a type so a call site can be checked against it:
 *
 * ```ts
 * const args: DevSettingsCommands["set_property"] = {
 *   id: device.id,
 *   key: "debug.hwui.overdraw",
 *   value: "show",
 * };
 * const entry = await invoke<PropertyEntry>("set_property", args);
 * ```
 */
export interface DevSettingsCommands {
  get_device_settings: { id: string };
  set_locale: { id: string; target: LocaleTarget };
  get_app_locale: { id: string; package: string };
  set_timezone: { id: string; timezone: string | null };
  get_clipboard: { id: string };
  set_clipboard: { id: string; text: string };
  set_clipboard_sync: { id: string; enabled: boolean };
  root_status: { id: string };
  toggle_root: { id: string; enabled: boolean };
  remount_system: { id: string };
  set_writable_system: { id: string; enabled: boolean };
  list_properties: { id: string; query: string; filter: PropertyFilter };
  set_property: { id: string; key: string; value: string };
  stored_device_settings: { id: string };
  save_boot_state: { id: string };
  clear_boot_state: { id: string };
  forget_device_settings: { id: string };
  device_settings_warning: Record<string, never>;
}

/** What each command resolves to. */
export interface DevSettingsResults {
  get_device_settings: DeviceSettings;
  set_locale: LocaleChange;
  get_app_locale: string[];
  set_timezone: TimezoneChange;
  get_clipboard: string;
  set_clipboard: SetClipboardReport;
  set_clipboard_sync: ClipboardSyncReport;
  root_status: RootState;
  toggle_root: RootToggleReport;
  remount_system: string;
  set_writable_system: WritableSystemState;
  list_properties: PropertySnapshot;
  set_property: PropertyEntry;
  stored_device_settings: StoredSettings;
  save_boot_state: StoredSettings;
  clear_boot_state: StoredSettings;
  forget_device_settings: void;
  device_settings_warning: string | null;
}
