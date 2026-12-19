/**
 * Networking types, mirroring `src-tauri/src/nettools/`.
 *
 * Port mappings, proxy, DNS and packet capture. The shapes here are pinned by
 * a Rust test (`the_wire_shape_is_the_one_the_frontend_types_mirror`); a rename
 * on either side fails that test rather than silently handing the UI an
 * `undefined` field.
 *
 * # The three port mappings are not one thing
 *
 * This is the part users get wrong, so the API keeps them apart and the UI has
 * to as well:
 *
 * | | direction | lives in | dies when |
 * |---|---|---|---|
 * | `emulatorRedirect` | host to guest | the emulator's own network stack | the emulator stops |
 * | `adbForward` | host to guest | the adb server | the device disconnects |
 * | `adbReverse` | **guest to host** | the adb daemon on the device | the device disconnects |
 *
 * `adbReverse` is the one that lets an app inside the emulator reach a dev
 * server running on this computer. The other two point the other way and
 * cannot do it at any port.
 *
 * # What takes effect when
 *
 * Half of this module is launch flags, so "saved" and "in effect" are
 * different states and the UI must not conflate them:
 *
 * - redirects, forwards, reverses, proxy, live capture: **at once**
 * - DNS: **next start only**. There is no console command for it.
 * - boot capture (`-tcpdump`): **next start only**.
 *
 * `LaunchPlan.restartRequired` and `CaptureStatus.restartRequired` are how the
 * UI knows which state it is in.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names to the Rust snake_case parameters:
 *
 * ```ts
 * const rule = await invoke<RedirectRule>("add_redirect", {
 *   deviceId: device.id,
 *   protocol: "tcp",
 *   hostPort: 8080,
 *   guestPort: 80,
 * });
 * ```
 *
 * A rejected call throws a `NetError`, not a string.
 */

import type { IpFamily, RedirProtocol } from "./console";

export type { IpFamily, RedirProtocol };

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/**
 * What kind of failure it was.
 *
 * - `invalid` — refused here, before any tool ran. The message says what to fix.
 * - `portConflict` — a host port cannot be used. `port` names it.
 * - `deviceUnavailable` — not in the catalog, or not running.
 * - `console` — the emulator console refused or could not be reached.
 * - `adb` — adb refused.
 * - `unsupported` — this emulator build has no such command. Disable the
 *   control rather than showing an error.
 * - `notFound` — the mapping or setting being removed was not there.
 * - `storage` — the setting could not be saved.
 */
export type NetErrorKind =
  | "invalid"
  | "portConflict"
  | "deviceUnavailable"
  | "console"
  | "adb"
  | "unsupported"
  | "notFound"
  | "storage";

/** A failure, with a sentence worth showing as-is. */
export interface NetError {
  kind: NetErrorKind;
  /**
   * Ready to display. It names what was attempted, which port or device it
   * concerned, and what the tool said.
   */
  message: string;
  /**
   * The host port at issue, when the failure was about one. Present so the UI
   * can highlight the field instead of parsing the sentence.
   */
  port?: number;
}

/**
 * Why a host port cannot be used.
 *
 * Not returned directly — it is folded into `NetError.message` — but the
 * distinctions are worth knowing when writing copy:
 *
 * - `notARealPort` — 0. The emulator accepts it and binds nothing.
 * - `privileged` — below 1024. The emulator's own error blames another
 *   program, which is wrong and sends people hunting for a process that does
 *   not exist.
 * - `fleetReserved` — inside the range this app hands out to emulators. Free
 *   now, taken by the next device to start.
 * - `inUse` — something is listening on it.
 */
export type PortIssue =
  "notARealPort" | "privileged" | "fleetReserved" | "inUse";

// ---------------------------------------------------------------------------
// Port mappings
// ---------------------------------------------------------------------------

/** Which of the three mappings a row is. See the module docs. */
export type MappingKind = "emulatorRedirect" | "adbForward" | "adbReverse";

/** One row of the emulator's own `redir list`. */
export interface RedirectRule {
  family: IpFamily;
  protocol: RedirProtocol;
  /** Port opened on this computer. Loopback only — not reachable from the network. */
  hostPort: number;
  /** Port the traffic arrives on inside the device. */
  guestPort: number;
}

/** One `adb forward` or `adb reverse` mapping. */
export interface AdbMapping {
  kind: MappingKind;
  /** The socket that listens: on this computer for a forward, on the device for a reverse. */
  listen: string;
  /** Where the traffic is sent. */
  connect: string;
  /**
   * The port actually bound, when it is a TCP mapping. Differs from the
   * requested port exactly when `hostPort: 0` asked the system to pick one.
   */
  boundPort: number | null;
}

/** Both adb directions for one device, from `list_forwards`. */
export interface AdbMappings {
  /** `adb forward` — host to guest. */
  forwards: AdbMapping[];
  /** `adb reverse` — guest to host. */
  reverses: AdbMapping[];
}

// ---------------------------------------------------------------------------
// Proxy
// ---------------------------------------------------------------------------

/**
 * Where a reported proxy value came from.
 *
 * Only ever `localRecord`. The emulator console has no `proxy get`, so there
 * is no way to ask a device what proxy it is using; the value shown is this
 * app's record of what it last set. Label it as such.
 */
export type ProxySource = "localRecord";

/**
 * The proxy this app has recorded for a device.
 *
 * Note there is no `ProxyConfig` in this file, deliberately. The proxy is held
 * decomposed on the Rust side so the password can be kept out of everything
 * that displays it, and it never crosses this boundary: `proxy` below is
 * always redacted.
 */
export interface ProxyStatus {
  /** The proxy address with any password replaced by `***`, or null when none is set. */
  proxy: string | null;
  /** True when the stored proxy carries a user name and password. */
  hasCredentials: boolean;
  /** True when this app has pushed the setting to the running device. */
  appliedToRunningDevice: boolean;
  source: ProxySource;
}

/**
 * What `set_proxy` did.
 *
 * Note that a refusal by a running device is a `warning` here, not a thrown
 * error. The emulator checks that a proxy actually answers before it will use
 * one, so a perfectly valid proxy that happens to be down is refused with a
 * bare "Failed to set proxy". The setting is saved either way and applied
 * again at the next start, so the UI should show the warning beside a saved
 * value rather than treating it as a failed edit.
 */
export interface ProxyOutcome {
  status: ProxyStatus;
  /** True when the running device was told about it just now. */
  appliedNow: boolean;
  /** True when it was only saved, because the device is not running or refused it. */
  savedForNextStart: boolean;
  /** Set when it was saved but the running device would not take it. Ready to display. */
  warning: string | null;
}

// ---------------------------------------------------------------------------
// DNS
// ---------------------------------------------------------------------------

/** What `set_dns` did. */
export interface DnsOutcome {
  /** The servers as saved, or null when cleared. */
  servers: string[] | null;
  /**
   * True whenever the device is running. `-dns-server` is a launch flag and
   * nothing changes a running emulator's resolvers, so this is never a
   * setting that took effect immediately.
   */
  restartRequired: boolean;
}

/** The most DNS servers the emulator accepts. Its own documented limit. */
export const MAX_DNS_SERVERS = 4;

// ---------------------------------------------------------------------------
// Packet capture
// ---------------------------------------------------------------------------

/**
 * Which capture is meant.
 *
 * - `live` — starts now, through the console. **No restart.**
 * - `fromBoot` — `-tcpdump` on the launch command line. The only way to
 *   capture the boot itself, and it does nothing until the device restarts.
 */
export type CaptureMode = "live" | "fromBoot";

/**
 * A validated capture destination.
 *
 * Must be an absolute path with **no spaces**: the emulator console splits its
 * arguments on whitespace, so a path containing one cannot be sent at all.
 */
export interface CaptureFile {
  path: string;
}

/** The libpcap global header, decoded. The emulator writes v2.4, Ethernet, snaplen 65535. */
export interface PcapHeader {
  bigEndian: boolean;
  nanosecond: boolean;
  versionMajor: number;
  versionMinor: number;
  /** Bytes captured per packet. */
  snapLen: number;
  /** libpcap link type. 1 is Ethernet. */
  linkType: number;
}

/** What is on disk at a capture's destination. */
export interface PcapFile {
  path: string;
  /** False when nothing has been written there yet. */
  exists: boolean;
  bytes: number;
  /** Present when the file really is a pcap. */
  header: PcapHeader | null;
  /**
   * Packets counted, or null when the file is not a pcap. Each read counts
   * only what was added, so a large file catches up over a few reads.
   */
  packets: number | null;
  /**
   * True for a file that is exactly the 24-byte header: the capture ran and
   * caught nothing. Distinct from a missing file, and the difference is the
   * whole answer to "why is my capture empty".
   */
  headerOnly: boolean;
}

/** A live capture this app started. */
export interface LiveCapture {
  file: CaptureFile;
  /** RFC 3339 instant the capture was started. */
  startedAt: string;
  instanceId: string;
}

/** What a device's capture is doing. */
export interface CaptureStatus {
  /** The live capture believed to be running, reconciled against the running instance. */
  live: LiveCapture | null;
  /** The `-tcpdump` destination saved for the next start. */
  fromBoot: CaptureFile | null;
  /** True when the device is running and was started with `-tcpdump`. */
  fromBootActive: boolean;
  /**
   * True when a saved boot-capture setting is not what the running device was
   * started with. Say so plainly; the setting does nothing until a restart.
   */
  restartRequired: boolean;
  /** The capture file, read from disk. */
  file: PcapFile | null;
  /** False when the device is not running, in which case no live capture can start. */
  deviceRunning: boolean;
  /** A capture stops when its file grows past this many bytes. */
  limitBytes: number;
}

// ---------------------------------------------------------------------------
// The launch plan
// ---------------------------------------------------------------------------

/** What starting this device now would apply. From `launch_settings`. */
export interface LaunchPlan {
  /**
   * The emulator flags a start would add, with the proxy password removed.
   * Safe to show and to log. This is not the real argv.
   */
  flags: string[];
  /** The proxy that would be applied, redacted. */
  proxy: string | null;
  /** The DNS servers that would be applied, comma separated. */
  dns: string | null;
  /** The `-tcpdump` destination that would be applied. */
  captureFromBoot: string | null;
  /**
   * True when a device is running and these settings are not the ones it was
   * started with, so a restart is needed before they mean anything.
   */
  restartRequired: boolean;
  /** Why the saved settings could not be read, when they could not. */
  settingsWarning: string | null;
}

// ---------------------------------------------------------------------------
// Wi-Fi
// ---------------------------------------------------------------------------

/**
 * What Wi-Fi control this emulator build actually offers.
 *
 * Read from the shipped `advancedFeatures.ini` at runtime. **Every flag is
 * three-valued**: `null` means the file did not mention it, and must be shown
 * as "unknown", never as "off".
 *
 * On the emulator shipped at the time of writing, `configurable` is `false`,
 * and with it off the `wifi` console commands do not exist at all — every
 * button would answer "unknown command". Check `consoleVerbsExpected` before
 * offering any Wi-Fi control.
 */
export interface WifiSupport {
  /** `Wifi` — whether the image and emulator support Wi-Fi at all. */
  wifi: boolean | null;
  /** `WifiConfigurable` — the gate on the `wifi` console commands. */
  configurable: boolean | null;
  /** `VirtioWifi` — which Wi-Fi driver the guest is told to use. */
  virtio: boolean | null;
  /**
   * `WiFiPacketStream` — the netsim Wi-Fi packet streamer. Unrelated to packet
   * capture, which needs none of these flags.
   */
  packetStream: boolean | null;
  /** Whether `wifi add` / `block` / `unblock` are expected to exist. */
  consoleVerbsExpected: boolean | null;
  /**
   * Always false. The `wifi` command has no capture option; packet capture is
   * its own feature and is not gated by any Wi-Fi flag.
   */
  offersPacketCapture: boolean;
  /** True when the flag file was found and read. */
  flagsLoaded: boolean;
  sourcePath: string | null;
  error: string | null;
}

// ---------------------------------------------------------------------------
// Command argument shapes
// ---------------------------------------------------------------------------

/** `list_redirects`, `list_forwards`, `get_proxy`, `capture_status`, `launch_settings`, `reset_network_settings`. */
export interface DeviceArgs {
  deviceId: string;
}

/** `add_redirect`. `family` defaults to IPv4 when omitted. */
export interface AddRedirectArgs extends DeviceArgs {
  protocol: RedirProtocol;
  hostPort: number;
  guestPort: number;
  family?: IpFamily;
}

/** `remove_redirect`. */
export interface RemoveRedirectArgs extends DeviceArgs {
  protocol: RedirProtocol;
  hostPort: number;
  family?: IpFamily;
}

/** `add_forward`. `hostPort: 0` asks the system for a free port. */
export interface AddForwardArgs extends DeviceArgs {
  hostPort: number;
  guestPort: number;
}

/** `remove_forward`. */
export interface RemoveForwardArgs extends DeviceArgs {
  hostPort: number;
}

/** `add_reverse`. Note the order: the device listens, this computer answers. */
export interface AddReverseArgs extends DeviceArgs {
  /** The port opened inside the device. */
  guestPort: number;
  /** The port on this computer the traffic is sent to. */
  hostPort: number;
}

/** `remove_reverse`. */
export interface RemoveReverseArgs extends DeviceArgs {
  guestPort: number;
}

/** `set_proxy`. Omit `proxy`, or pass an empty string, to clear it. */
export interface SetProxyArgs extends DeviceArgs {
  /** `host:port`, or `user:password@host:port`. The `http://` prefix is optional. */
  proxy?: string | null;
}

/** `set_dns`. Omit `servers`, or pass an empty string, to clear them. */
export interface SetDnsArgs extends DeviceArgs {
  /** Up to four names or addresses, comma separated. */
  servers?: string | null;
}

/**
 * `start_packet_capture`. On macOS and Linux a path with spaces reaches the
 * console through a link; on Windows it is refused.
 */
export interface StartCaptureArgs extends DeviceArgs {
  /** Absolute path. */
  file: string;
  mode: CaptureMode;
}

/**
 * `stop_packet_capture`. `fromBoot` clears the saved boot capture and stops
 * it on a device that runs with it.
 */
export interface StopCaptureArgs extends DeviceArgs {
  mode: CaptureMode;
}

/** `default_capture_file` -> string: a new file in the captures folder. */
export type DefaultCaptureFileArgs = DeviceArgs;
