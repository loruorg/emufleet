/**
 * Phones: profiles that apps run on. Everything that an app can read from a
 * device comes from its phone.
 *
 * The shapes and names here are the contract between the interface and
 * `src-tauri/src/phones`. There is always at least one phone. An app belongs to
 * one phone (`CompatApp.phoneId`).
 *
 * # Values
 *
 * `Phone.device` holds what apps read now. Its names are those of BareAPK,
 * which shows them to the apps, so they have underscores. Names, units and
 * limits are in `src-tauri/src/phones/device.schema.json`.
 *
 * Every value is there from the start: the model, the identifiers and the
 * country of the phone give it. Values that follow from others keep doing so
 * until somebody changes them too: a new `build.incremental` is in
 * `build.fingerprint` as well, and another country brings a SIM, a language, a
 * time zone and a place of that country.
 *
 * A value has a path: `battery.percent`. `Phone.changed`, `Phone.live`,
 * `Phone.waiting` and `Phone.unseen` are lists of paths. A path stands for
 * everything below it too, so `bluetooth` is every value in that group. Use
 * `isListed` to look a value up. In `Phone.live`, `sensors.values` is that
 * field of each sensor: an open app takes it, and no other change of the list.
 */

// ---------------------------------------------------------------------------
// The phone
// ---------------------------------------------------------------------------

/** Where the internet traffic of a phone goes. */
export type PhoneRoute =
  /** The connection of this computer. */
  | { kind: "computer" }
  /** A route of the library of proxies and VPNs. */
  | { kind: "route"; routeId: string };

export interface Phone {
  id: string;
  /** The name that the user gave, or that of the model. */
  name: string;
  /** `PhoneModel.id`. */
  modelId: string;
  createdAt: number;
  /** ISO 3166-1, two big letters: `PhoneCountry.code`. */
  country: string;
  device: PhoneDevice;
  route: PhoneRoute;
  /**
   * Country, language, time zone and place come from the address where the
   * traffic of the route leaves. What the user has changed stays.
   */
  followsRoute: boolean;
  /** How the place moves now. Null while it stands still. */
  movement: PhoneMovement | null;
  /** Paths that the user has changed. */
  changed: string[];
  /** Paths that reach open apps at once. The others wait for the next start. */
  live: string[];
  /** Paths whose new value an open app of this phone has not got yet. */
  waiting: string[];
  /**
   * Paths that apps cannot see yet, because the program that runs them does not
   * take them. They read something else there. Say so next to the value.
   */
  unseen: string[];
}

/** True when `path` or something above it is in a list of paths. */
export function isListed(paths: readonly string[], path: string): boolean {
  return paths.some((known) => path === known || path.startsWith(`${known}.`));
}

/**
 * A change names only what is new. Objects are merged, lists are replaced as a
 * whole. `null` brings the own value of the phone back, for one value or for a
 * group.
 */
export type PhoneChanges = {
  [Group in keyof PhoneDevice]?: Changes<PhoneDevice[Group]> | null;
};

type Changes<Value> = Value extends readonly unknown[]
  ? Value
  : Value extends object
    ? { [Name in keyof Value]?: Changes<Value[Name]> | null }
    : Value;

// ---------------------------------------------------------------------------
// What apps read
// ---------------------------------------------------------------------------

/** A field with `?` is absent when the model has none. */
export interface PhoneDevice {
  identity: PhoneIdentity;
  build: PhoneBuild;
  processor: PhoneProcessor;
  memory: PhoneMemory;
  graphics: PhoneGraphics;
  screen: PhoneScreen;
  battery: PhoneBattery;
  place: PhonePlace;
  network: PhoneNetwork;
  sim: PhoneSim;
  sensors: PhoneSensor[];
  cameras: PhoneCamera[];
  codecs: PhoneCodec[];
  audio: PhoneAudio;
  bluetooth: PhoneBluetooth;
  /**
   * What `PackageManager` lists, such as `android.hardware.nfc`. `false` takes
   * one away, a number is its version.
   */
  features: Record<string, boolean | number>;
  /**
   * Next to the apps that the phone has in EmuFleet. Apps see them by the rules
   * of Android, and cannot open them.
   */
  apps: PhoneOtherApp[];
  /** Android's own settings, by table. */
  settings: {
    global: Record<string, string>;
    secure: Record<string, string>;
    system: Record<string, string>;
  };
  region: PhoneRegion;
  clock: PhoneClock;
  web: PhoneWeb;
  files: PhoneFile[];
  /** What the phone has saved. Empty at first. */
  contacts: PhoneContact[];
  messages: PhoneMessage[];
  calls: PhoneCall[];
  calendar: PhoneCalendarEvent[];
}

export interface PhoneIdentity {
  brand: string;
  /** Such as `Google`, `samsung` or `Xiaomi`. */
  manufacturer: string;
  /** Such as `Pixel 8` or `SM-S921B`. */
  model: string;
  device: string;
  product: string;
  board: string;
  hardware: string;
  platform: string;
  soc_manufacturer: string;
  soc_model: string;
  bootloader: string;
  /** Version of the modem. */
  radio?: string;
  serial: string;
  /** 16 hex digits. Each app gets its own one made from it, as on a phone. */
  android_id: string;
  /** What Settings, Bluetooth and the network call the phone. */
  name: string;
}

export interface PhoneBuild {
  /** Such as `UQ1A.240205.004`. */
  id: string;
  /** The build number that Settings shows. */
  display: string;
  incremental: string;
  /** `YYYY-MM-DD`. */
  security_patch: string;
  /** Milliseconds since 1970, as every time here. */
  time: number;
  type: string;
  tags: string;
  user?: string;
  host?: string;
  base_os?: string;
  fingerprint: string;
  /** The Android version that the model came with. */
  first_api_level: number;
  kernel_release: string;
  kernel_version?: string;
  /** More properties of the maker's system, by partition. */
  properties: Partial<Record<PhonePartition, Record<string, string>>>;
}

export type PhonePartition =
  "system" | "system_ext" | "product" | "vendor" | "odm" | "bootimage";

export interface PhoneCore {
  /** Such as `0x41`. */
  implementer: string;
  /** Such as `0xd4e`. */
  part: string;
  variant?: string;
  revision?: number;
  min_khz: number;
  max_khz: number;
}

export interface PhoneProcessor {
  abis: string[];
  hardware?: string;
  /** One entry for each core, the slowest first. */
  cores: PhoneCore[];
  features?: string[];
}

export interface PhoneMemory {
  total_bytes: number;
  available_bytes: number;
  is_low_ram: boolean;
  heap_growth_limit_mb: number;
  heap_size_mb: number;
  storage_total_bytes: number;
  storage_free_bytes: number;
}

export interface PhoneGraphics {
  vendor: string;
  renderer: string;
  /** Begins with `OpenGL ES 3.2`, `3.1` or `3.0`. */
  version: string;
  egl_vendor?: string;
  egl_version?: string;
  extensions?: string[];
  egl_extensions?: string[];
  limits?: Record<string, number>;
  vulkan?: {
    name: string;
    vendor_id: number;
    device_id: number;
    driver_version: number;
    /** Such as `1.3.128`. */
    api_version: string;
  };
}

export interface PhoneScreen {
  /** Pixels, upright. */
  width: number;
  height: number;
  density: number;
  /** Real dots per inch. */
  x_dpi: number;
  y_dpi: number;
  /** The one in use. One of `refresh_rates`. */
  refresh_rate: number;
  refresh_rates: number[];
  /** The space that the camera takes at each edge, in pixels. */
  cutout?: { left: number; top: number; right: number; bottom: number };
  status_bar_height: number;
  navigation_bar_height: number;
  corner_radius: number;
  hdr: ("dolby_vision" | "hdr10" | "hlg" | "hdr10_plus")[];
  is_wide_color: boolean;
  /** 0 to 255. */
  brightness: number;
  /** The time until the screen goes dark. */
  is_on_timeout_ms: number;
}

export interface PhoneBattery {
  percent: number;
  status: "charging" | "discharging" | "full" | "not_charging";
  plugged: "none" | "ac" | "usb" | "wireless";
  health: "good" | "overheat" | "dead" | "over_voltage" | "cold";
  /** Degrees Celsius. */
  temperature: number;
  voltage_mv: number;
  /** Negative while it is discharged. */
  current_ma: number;
  capacity_mah: number;
  cycles: number;
  technology: string;
  is_power_save: boolean;
}

export interface PhonePlace {
  latitude: number;
  longitude: number;
  /** Meters. */
  altitude: number;
  accuracy: number;
  vertical_accuracy: number;
  /** Meters per second. */
  speed: number;
  /** Degrees clockwise from north. */
  bearing: number;
  providers: ("gps" | "network" | "fused")[];
  /** Location is switched on. */
  is_on: boolean;
  satellites: number;
}

export interface PhoneWifiPoint {
  ssid: string;
  bssid: string;
  frequency_mhz: number;
  /** Such as -52. */
  rssi_dbm: number;
}

export interface PhoneWifi extends PhoneWifiPoint {
  /** Of the phone. */
  mac_address: string;
  link_mbps: number;
  /** Wi-Fi 4, 5, 6 and 7. */
  standard: "n" | "ac" | "ax" | "be";
  security: "open" | "wpa2" | "wpa3";
  /** Other networks around. */
  nearby: PhoneWifiPoint[];
}

export interface PhoneMobile {
  type: "2g" | "3g" | "lte" | "5g";
  /** Such as -95. */
  signal_dbm: number;
  is_roaming: boolean;
  /** The tower in use. */
  cell: {
    mcc: string;
    mnc: string;
    area: number;
    id: number;
    physical_id: number;
    channel: number;
  };
}

export interface PhoneNetwork {
  /** `none` takes the apps offline. */
  kind: "wifi" | "mobile" | "ethernet" | "none";
  is_vpn: boolean;
  is_metered: boolean;
  is_airplane: boolean;
  /** In the phone's own network, such as `192.168.1.23/24`. */
  addresses: string[];
  gateway: string;
  dns: string[];
  wifi: PhoneWifi;
  mobile: PhoneMobile;
}

export interface PhoneSim {
  state: "ready" | "absent" | "pin_required";
  /** Country and network code: `PhoneOperator.code`. */
  operator: string;
  operator_name: string;
  /** Two small letters. */
  country: string;
  /** One for each slot. The last digit is a check digit. */
  imei: string[];
  imsi: string;
  iccid: string;
  /** Such as `+4915112345678`. */
  number: string;
  slots: number;
}

export interface PhoneSensor {
  /** Such as `android.sensor.accelerometer`. */
  type: string;
  name: string;
  vendor: string;
  version: number;
  range: number;
  resolution: number;
  power_ma: number;
  /** 0: it tells only changes. */
  min_delay_us: number;
  max_delay_us: number;
  is_wake_up: boolean;
  /** At rest. */
  values: number[];
  /** Size of the small changes at rest. */
  noise: number;
}

export interface PhoneCamera {
  facing: "back" | "front" | "external";
  orientation: number;
  /** Pixels of the sensor. */
  width: number;
  height: number;
  /** Millimeters. */
  focal_lengths: number[];
  apertures: number[];
  sensor_width?: number;
  sensor_height?: number;
  has_flash: boolean;
  level: "limited" | "full" | "level_3" | "external";
  /** A picture or film of this computer that the camera sees. */
  view?: string;
}

/** What the phone can play and record, in its order. */
export interface PhoneCodec {
  /** Such as `c2.qti.avc.decoder`. */
  name: string;
  /** Such as `video/avc`. */
  types: string[];
  is_encoder: boolean;
  is_hardware: boolean;
  aliases?: string[];
  max_width?: number;
  max_height?: number;
}

export interface PhoneAudio {
  sample_rate: number;
  frames_per_buffer: number;
  has_low_latency: boolean;
  has_pro: boolean;
  is_headset_plugged: boolean;
  /** Steps of each stream. */
  volumes: Record<
    "music" | "ring" | "alarm" | "notification" | "voice_call" | "system",
    number
  >;
}

export interface PhoneBluetooth {
  is_on: boolean;
  address: string;
  paired: {
    name: string;
    address: string;
    kind:
      | "headset"
      | "speaker"
      | "watch"
      | "car"
      | "computer"
      | "phone"
      | "keyboard"
      | "other";
  }[];
}

export interface PhoneOtherApp {
  package: string;
  name?: string;
  version_name?: string;
  version_code?: number;
  installed_at?: number;
  updated_at?: number;
  /** The package that installed it, such as `com.android.vending`. */
  installer?: string;
  /** It came with the phone. */
  is_system?: boolean;
  target_sdk?: number;
  permissions?: string[];
  /** A picture on this computer. */
  icon?: string;
}

export interface PhoneRegion {
  /** Such as `de-DE`. */
  locale: string;
  /** Such as `Europe/Berlin`. */
  time_zone: string;
  is_24_hour: boolean;
  /** 1 is the normal size of text. */
  font_scale: number;
}

export interface PhoneClock {
  /** How far the phone is ahead of this computer. Mostly 0. */
  offset_ms: number;
  /** When the phone was switched on. */
  started_at: number;
}

/**
 * Web pages in apps. Empty: pages get what fits the rest of the phone and the
 * browser that draws them.
 */
export interface PhoneWeb {
  /** For experts only. A text that does not fit the browser breaks pages. */
  user_agent?: string;
}

/** A file of the phone, added or in place of one. One of the three is given. */
export interface PhoneFile {
  /** On the phone, from `/`. */
  path: string;
  /** The content. */
  text?: string;
  /** A file of this computer with the content. It is read, never written. */
  file?: string;
  /** The path is not there. */
  is_missing?: boolean;
  /** Such as `0444`. */
  mode?: string;
  modified_at?: number;
}

export interface PhoneContact {
  name: string;
  numbers: string[];
  emails: string[];
}

export interface PhoneMessage {
  number: string;
  text: string;
  at: number;
  is_sent: boolean;
  is_read: boolean;
}

export interface PhoneCall {
  number: string;
  at: number;
  seconds: number;
  kind: "incoming" | "outgoing" | "missed";
}

export interface PhoneCalendarEvent {
  title: string;
  starts_at: number;
  ends_at: number;
  is_all_day: boolean;
  place?: string;
}

// ---------------------------------------------------------------------------
// Movement
// ---------------------------------------------------------------------------

/** What the place follows: a GPX, KML or KMZ file, or a way through points. */
export type PhoneTrack =
  | { kind: "file"; file: string }
  | {
      kind: "points";
      /** Two or more. The steps between them are made. */
      points: [latitude: number, longitude: number][];
      meters_per_second: number;
    };

export interface PhoneMovement {
  /** The file on this computer. Null for a way through points. */
  file: string | null;
  name: string | null;
  state: "playing" | "paused" | "finished";
  /** 1 is the time of the track. 0.1 to 10. */
  speed: number;
  repeat: boolean;
  /** Seconds of the track. */
  elapsed: number;
  total: number;
  /** Meters. */
  distance: number;
}

/** Sent about once a second while a phone moves. The phone itself is not sent. */
export interface PhoneMove {
  id: string;
  place: PhonePlace;
  movement: PhoneMovement;
}

// ---------------------------------------------------------------------------
// The catalog
// ---------------------------------------------------------------------------

/**
 * The front of a model as plain measures in millimeters, for a drawing. The
 * origin is the top left corner of the phone.
 */
export interface PhoneFront {
  width: number;
  height: number;
  /** Radius of the corners of the body. */
  corner: number;
  screen: {
    x: number;
    y: number;
    width: number;
    height: number;
    corner: number;
  };
  /**
   * The front camera in the screen, by the middle of it. Null when it sits in
   * the frame.
   */
  camera: {
    shape: "hole" | "pill" | "drop";
    x: number;
    y: number;
    width: number;
    height: number;
  } | null;
}

export interface PhoneModel {
  /** Such as `google-pixel-8`. It never changes. */
  id: string;
  /** For people: `Google`, `Samsung`, `Redmi`. */
  maker: string;
  /** Without the maker: `Pixel 8`. */
  name: string;
  year: number;
  kind: "phone" | "tablet" | "foldable";
  front: PhoneFront;
  /** Of the screen, in inches. */
  diagonal: number;
  /** For people, such as `Google Tensor G3`. */
  processor: string;
  /** What the maker sells. The first one is made when nobody chooses. */
  variants: PhoneVariant[];
  /** The build of Android 14, such as `UQ1A.240205.004`. */
  build: string;
  /** Where the facts come from. */
  sources: string[];
}

/** In GB, as the maker sells it. */
export interface PhoneVariant {
  ram: number;
  storage: number;
}

export interface PhoneOperator {
  name: string;
  /** `PhoneSim.operator`. */
  code: string;
}

export interface PhoneCountry {
  /** ISO 3166-1, two big letters. Its name comes from `Intl.DisplayNames`. */
  code: string;
  /** The first one is made when nobody chooses. */
  locales: string[];
  timeZones: string[];
  operators: PhoneOperator[];
}

// ---------------------------------------------------------------------------
// Failures, events, commands
// ---------------------------------------------------------------------------

export type PhoneFailureKind =
  /** The phone, the model or a file is not there. */
  | "not_found"
  /** A value has the wrong form, or two do not fit. `path` names it. */
  | "invalid"
  /** The proxy or VPN is gone, or does not answer. */
  | "route"
  | "disk_space"
  /** An app of the phone did not close. */
  | "in_use"
  | "other";

export interface PhoneFailure {
  kind: PhoneFailureKind;
  message: string;
  path: string | null;
}

/** Sent with a `Phone` payload when a phone is new or has changed. */
export const PHONE_EVENT = "phone";
/** Sent with the id of a phone that was removed. Its apps send their own. */
export const PHONE_REMOVED_EVENT = "phone-removed";
/** Sent with a `PhoneMove` payload. */
export const PHONE_MOVE_EVENT = "phone-move";

/** The commands, with their arguments and answers. Each rejects with a `PhoneFailure`. */
export interface PhoneCommands {
  /** Every phone, the oldest first. Never empty. */
  phones: { args: undefined; answer: Phone[] };
  /** The catalog, in the order of a picker. */
  phone_models: { args: undefined; answer: PhoneModel[] };
  /** The countries that a phone can be in. */
  phone_countries: { args: undefined; answer: PhoneCountry[] };
  /**
   * Make a phone. Null is a good default for each: the name of the model, its
   * first variant, and the country of this computer.
   */
  phone_create: {
    args: {
      modelId: string;
      name: string | null;
      variant: PhoneVariant | null;
      country: string | null;
    };
    answer: Phone;
  };
  /** An empty name brings that of the model back. */
  phone_rename: { args: { id: string; name: string }; answer: Phone };
  /** Change values. Nothing changes when one of them has the wrong form. */
  phone_change: { args: { id: string; device: PhoneChanges }; answer: Phone };
  /** Bring every own value of the phone back. */
  phone_reset: { args: { id: string }; answer: Phone };
  /**
   * Another country, with a SIM, a language, a time zone, a place and networks
   * from there. `operator` is a `PhoneOperator.code`, null takes one of them.
   * With `keepsPlace` the phone stays where it is.
   */
  phone_set_country: {
    args: {
      id: string;
      country: string;
      operator: string | null;
      keepsPlace: boolean;
    };
    answer: Phone;
  };
  /**
   * New identifiers: serial number, Android ID, IMEI, SIM, addresses. Apps see
   * another phone after that, and most of them sign the user out.
   */
  phone_new_identifiers: { args: { id: string }; answer: Phone };
  /**
   * A second phone of the same model with the changes of the first and
   * identifiers of its own. `withApps` puts its apps there too, without data.
   */
  phone_duplicate: { args: { id: string; withApps: boolean }; answer: Phone };
  /**
   * Remove a phone with its apps and their data. When it was the last one, a
   * new phone takes its place.
   */
  phone_remove: { args: { id: string }; answer: null };
  /** With `follows`, it also asks where the route leaves, as below. */
  phone_set_route: {
    args: { id: string; route: PhoneRoute; follows: boolean };
    answer: Phone;
  };
  /** Ask where the traffic leaves now, and take country and place from it. */
  phone_follow_route: { args: { id: string }; answer: Phone };
  /** Let the place follow a track, from its start. */
  phone_move: {
    args: { id: string; track: PhoneTrack; speed: number; repeat: boolean };
    answer: Phone;
  };
  /**
   * `stop` ends the movement, and the place stays where it is. A `speed` counts
   * from now on, null keeps it.
   */
  phone_movement: {
    args: {
      id: string;
      action: "play" | "pause" | "stop";
      speed: number | null;
    };
    answer: Phone;
  };
  /** The line on a map, about 500 points at most. Empty without a movement. */
  phone_track: {
    args: { id: string };
    answer: [latitude: number, longitude: number][];
  };
}
