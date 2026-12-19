/**
 * Emulator console types, mirroring `src-tauri/src/console/`.
 *
 * The console is the only way to reach location, battery, radio, SMS, sensors,
 * rotation, folding, port redirection, proxying, packet capture, screen
 * recording, Wi-Fi and snapshots. Everything below is the wire contract for
 * that channel.
 *
 * # No free-text commands
 *
 * There is deliberately no `console_send(command: string)`. A console typo does
 * not fail loudly, it comes back as a bare `KO:` at runtime on a user's
 * machine, so the only way to name a command is a `ConsoleVerb` — a
 * discriminated union whose Rust twin renders to a string checked against the
 * emulator binary. An unknown `kind` fails to deserialize at the IPC boundary
 * instead of reaching a device.
 *
 * The shapes here are pinned by a Rust test
 * (`the_wire_shape_is_the_one_the_frontend_types_mirror`); if a rename lands on
 * one side, that test fails rather than the feature breaking silently.
 *
 * # Calling
 *
 * Tauri maps camelCase argument names to the Rust snake_case parameters:
 *
 * ```ts
 * const reply = await invoke<ConsoleReply>("console_send", {
 *   deviceId: device.id,
 *   verb: { kind: "geoFix", longitude: -0.1276, latitude: 51.5072 },
 * });
 * ```
 *
 * A rejected call throws a `ConsoleError`, not a string.
 */

// ---------------------------------------------------------------------------
// Argument value types
// ---------------------------------------------------------------------------

/** `power status <state>`. */
export type BatteryStatus =
  "unknown" | "charging" | "discharging" | "not-charging" | "full";

/** `power health <state>`. */
export type BatteryHealth =
  "unknown" | "good" | "overheat" | "dead" | "overvoltage" | "failure";

/**
 * A `network speed` profile.
 *
 * `5g` exists on emulator 36.2.12.0 and is not expected on much older builds.
 * Capability discovery cannot catch that: it enumerates verbs, not their
 * argument values, so an old emulator answers `KO` and that is what surfaces.
 */
export type NetworkProfile =
  | "gsm"
  | "hscsd"
  | "gprs"
  | "edge"
  | "umts"
  | "hsdpa"
  | "lte"
  | "5g"
  | "evdo"
  | "full";

/**
 * A `network delay` profile.
 *
 * The emulator prints **no list** for this one — `help network delay` ends with
 * "where <latency> is one of the following:" and then nothing — so this set was
 * established by trying every `network speed` name against a live emulator
 * (36.2.12.0).
 *
 * Note the one difference from {@link NetworkProfile}, which is a real trap:
 * `full` means "no limit" to `speed` but is a **hard error** for `delay`
 * (`KO: invalid <delay> argument`). The delay side spells that idea `none`. An
 * unshaped link is `-netspeed full -netdelay none`, not the same word twice.
 */
export type DelayProfile =
  | "gsm"
  | "hscsd"
  | "gprs"
  | "edge"
  | "umts"
  | "hsdpa"
  | "lte"
  | "evdo"
  | "5g"
  | "none";

/**
 * The `cdma ssource` argument. The emulator accepts exactly these two:
 * `cdma ssource sim` answers `KO: Don't know source sim`.
 */
export type CdmaSource = "nv" | "ruim";

/** The `<speed>` argument: a profile, one rate, or `<up>:<down>`. Kbit/s. */
export type NetworkSpeedSpec =
  | { kind: "profile"; name: NetworkProfile }
  | { kind: "symmetric"; kbits: number }
  | { kind: "asymmetric"; up: number; down: number };

/**
 * The `<latency>` argument: a profile, one figure, or `<min>:<max>`.
 * Milliseconds. Note the pair is min/max, not the up/down of `speed`.
 */
export type NetworkDelaySpec =
  | { kind: "profile"; name: DelayProfile }
  | { kind: "fixed"; millis: number }
  | { kind: "range"; min: number; max: number };

/** A `gsm data`/`gsm voice` registration state. */
export type GsmState =
  "unregistered" | "home" | "roaming" | "searching" | "denied" | "off" | "on";

/** The protocol half of a `redir` rule. */
export type RedirProtocol = "tcp" | "udp";

/** Which address family a redirection is added to. */
export type IpFamily = "v4" | "v6";

/** A foldable posture. */
export type Posture = "closed" | "half-opened" | "opened" | "flipped" | "tent";

/** Which input device an `event mouse` is attributed to. */
export type PointerDevice = "touchScreen" | "trackball";

/**
 * One `<type>:<code>:<value>` triple for `event send`. `eventType` and `code`
 * may each be a name or an integer; the `eventTypes` and `eventCodes` verbs
 * enumerate the names at runtime.
 */
export interface EventTriple {
  eventType: string;
  code: string;
  value: number;
}

/** Optional flags for `screenrecord start`. */
export interface RecordOptions {
  /** Both or neither: they render as one `--size WIDTHxHEIGHT` flag. */
  width?: number | null;
  height?: number | null;
  /** Bits per second. Default 4 Mbps. */
  bitRate?: number | null;
  /** Seconds, 1-180. Default and maximum are both 180. */
  timeLimit?: number | null;
  /** 1-60. Default 24. */
  fps?: number | null;
  /** Display id. Default 0. */
  display?: number | null;
}

// ---------------------------------------------------------------------------
// The verb
// ---------------------------------------------------------------------------

/**
 * One console command.
 *
 * Arguments are validated in Rust before anything reaches the wire, against
 * the ranges the emulator documents, so an out-of-range value comes back as a
 * `ConsoleError` with `kind: "invalid"` and a sentence naming the problem.
 *
 * Nothing that ends an emulator is here (`kill`, `quit`, `restart`, `crash`):
 * device lifecycle belongs to the start/stop commands, which track the process
 * and release the port.
 */
export type ConsoleVerb =
  // -- liveness and identity ------------------------------------------------
  | { kind: "ping" }
  | { kind: "avdName" }
  | { kind: "avdStatus" }
  | { kind: "avdId" }
  | { kind: "avdPath" }
  /** Answers `windowtype=headless` or `windowtype=qtwindow`. */
  | { kind: "avdWindowType" }

  // -- location -------------------------------------------------------------
  /**
   * `geo fix`. **Longitude first** — that is the emulator's own argument
   * order, and the opposite of every mapping library.
   *
   * The optional fields are positional on the wire, so a later one cannot be
   * sent without every earlier one: `satellites` needs `altitude`, and
   * `velocity` needs both.
   */
  | {
      kind: "geoFix";
      /** Decimal degrees, -180 to 180. */
      longitude: number;
      /** Decimal degrees, -90 to 90. */
      latitude: number;
      /** Metres. */
      altitude?: number | null;
      /** Satellites tracked, 1-12. Requires `altitude`. */
      satellites?: number | null;
      /** Knots. Requires `altitude` and `satellites`. */
      velocity?: number | null;
    }
  /** Only `$GPGGA` and `$GPRMC` sentences are supported. */
  | { kind: "geoNmea"; sentence: string }

  // -- battery and charger --------------------------------------------------
  | { kind: "powerDisplay" }
  | { kind: "powerAc"; on: boolean }
  | { kind: "powerStatus"; status: BatteryStatus }
  | { kind: "powerPresent"; present: boolean }
  | { kind: "powerHealth"; health: BatteryHealth }
  /** 0-100. */
  | { kind: "powerCapacity"; percent: number }

  // -- network shaping and capture -----------------------------------------
  | { kind: "networkStatus" }
  | { kind: "networkSpeed"; speed: NetworkSpeedSpec }
  | { kind: "networkDelay"; delay: NetworkDelaySpec }
  /** libpcap format, readable by Wireshark. The path may not contain spaces. */
  | { kind: "networkCaptureStart"; file: string }
  | { kind: "networkCaptureStop" }

  // -- radio ----------------------------------------------------------------
  | { kind: "gsmList" }
  /** Numbers may only contain digits, `#` and `+`. */
  | { kind: "gsmCall"; number: string }
  | { kind: "gsmAccept"; number: string }
  | { kind: "gsmCancel"; number: string }
  | { kind: "gsmBusy"; number: string }
  | { kind: "gsmHold"; number: string }
  | { kind: "gsmData"; state: GsmState }
  | { kind: "gsmVoice"; state: GsmState }
  | { kind: "gsmMeter"; on: boolean }
  /** `rssi` 0-31 or 99 for unknown; `ber` 0-7 or 99. */
  | { kind: "gsmSignal"; rssi: number; ber?: number | null }
  /** 0-4. */
  | { kind: "gsmSignalProfile"; strength: number }
  | { kind: "gsmStatus" }

  // -- messaging ------------------------------------------------------------
  /**
   * `sender` rather than a phone number: the emulator does **not** apply its
   * `gsm call` number rule here. Measured — `sms send abc "hi"` answers `OK`
   * and the message lands with `address=abc`. Alphanumeric sender IDs are how
   * bank and 2FA messages arrive. It must still be a single word.
   */
  | { kind: "smsSend"; sender: string; message: string }
  /** An even-length hex string. */
  | { kind: "smsPdu"; hex: string }

  // -- cdma -----------------------------------------------------------------
  | { kind: "cdmaSubscriptionSource"; source: CdmaSource }
  /**
   * Write-only despite its help saying "Dump the current PRL version": with no
   * argument it answers `KO: missing argument`. There is no CDMA read path.
   */
  | { kind: "cdmaPrlVersion"; version: number }

  // -- physical model -------------------------------------------------------
  /**
   * `physics` is a **recorder, not a motion driver**. Its only sub-commands are
   * this and `physicsStop`; no verb sets a pose.
   */
  | { kind: "physicsRecordGroundTruth"; path: string }
  | { kind: "physicsStop" }

  // -- crash capture --------------------------------------------------------
  /**
   * Snapshot on an uncaught exception. Takes a **PID, not a package**, and is
   * useless on a device launched `-read-only`, because the snapshot it would
   * take cannot be saved.
   */
  | { kind: "iceboxTrack"; pid: number; maxSnapshots?: number | null }

  // -- sensors --------------------------------------------------------------
  | { kind: "sensorStatus" }
  | { kind: "sensorGet"; name: string }
  /** Values are joined with `:` on the wire. At least one is required. */
  | { kind: "sensorSet"; name: string; values: number[] }

  // -- screen ---------------------------------------------------------------
  /** Rotates the screen clockwise by 90 degrees. Takes no argument. */
  | { kind: "rotate" }
  | { kind: "fold" }
  | { kind: "unfold" }
  | { kind: "setPosture"; posture: Posture }

  // -- port forwarding ------------------------------------------------------
  | { kind: "redirList" }
  | {
      kind: "redirAdd";
      family: IpFamily;
      protocol: RedirProtocol;
      hostPort: number;
      guestPort: number;
    }
  | {
      kind: "redirDel";
      family: IpFamily;
      protocol: RedirProtocol;
      hostPort: number;
    }

  // -- snapshots ------------------------------------------------------------
  // Save, load and delete all answer KO when the emulator was launched with
  // `-read-only`. Snapshots and read-only multi-instance are mutually
  // exclusive, and nothing here can work around that.
  | { kind: "snapshotList" }
  | { kind: "snapshotSave"; name: string }
  | { kind: "snapshotLoad"; name: string }
  | { kind: "snapshotDelete"; name: string }
  /** The snapshot loaded into this session, or `(null)`. */
  | { kind: "snapshotGet" }
  /** `false` deactivates Quickboot auto-save, `true` activates it. */
  | { kind: "snapshotRemap"; autoSave: boolean }
  | { kind: "snapshotsPath" }
  /** Takes the on-disk name. Answers `NO_SNAPSHOT` when there is none. */
  | { kind: "snapshotPath"; name: string }

  // -- fingerprint ----------------------------------------------------------
  /** 1 or greater. */
  | { kind: "fingerTouch"; fingerId: number }
  | { kind: "fingerRemove" }

  // -- input ----------------------------------------------------------------
  /**
   * UTF-8. The console understands `\n`, `\xNN`, `\uNNNN` and `\\` as literal
   * escape sequences *inside* the text; a real newline is rejected, because
   * the protocol is line based and it would end the command.
   */
  | { kind: "eventText"; message: string }
  | { kind: "eventSend"; events: EventTriple[] }
  /**
   * `buttonState` is a mask: 0 none, 1 left, 2 right, 4 middle, 8 wheel up,
   * 16 wheel down.
   */
  | {
      kind: "eventMouse";
      x: number;
      y: number;
      device: PointerDevice;
      buttonState: number;
    }
  | { kind: "eventTypes" }
  | { kind: "eventCodes"; eventType: string }

  // -- recording ------------------------------------------------------------
  /** The file must end in `.webm`, and its path may not contain spaces. */
  | { kind: "screenrecordStart"; file: string; options?: RecordOptions }
  | { kind: "screenrecordStop" }
  | {
      kind: "screenrecordScreenshot";
      directory: string;
      display?: number | null;
    }
  /**
   * The emulator shares on **one handle only**, so this cannot fan out to a
   * grid of live tiles. A multi-tile view needs a different mechanism.
   */
  | { kind: "screenrecordWebrtc"; start: boolean; fps?: number | null }

  // -- wifi -----------------------------------------------------------------
  /** A password sets the SSID up with WPA2-PSK. Neither may contain spaces. */
  | { kind: "wifiAdd"; ssid: string; password?: string | null }
  /** The device stays associated but loses the outside world. */
  | { kind: "wifiBlock"; ssid: string }
  | { kind: "wifiUnblock"; ssid: string }

  // -- proxy ----------------------------------------------------------------
  /** `http://[username:password@]host:port`. The scheme is optional. */
  | { kind: "proxySet"; url: string }
  | { kind: "proxyClear" }

  // -- identity -------------------------------------------------------------
  | { kind: "phoneNumber"; number: string };

/** Every `kind` in the union, for exhaustive switches. */
export type ConsoleVerbKind = ConsoleVerb["kind"];

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

/**
 * Which transport served a request. Diagnostics only — the caller is not meant
 * to care, and the pool picks whichever can reach the device.
 *
 * `adb` means the token file could not be used, so the slower path is being
 * paid on every call. Worth surfacing in a diagnostics view, nowhere else.
 */
export type Transport = "tcp" | "adb";

/** A successful console reply. */
export interface ConsoleReply {
  /**
   * The reply's data lines, plus the terminator's own text when it carried
   * any: `geo fix` answers `OK: sending ...` and nothing else, so that text is
   * the whole answer.
   */
  lines: string[];
  transport: Transport;
}

/**
 * What went wrong.
 *
 * The split that matters: `refused` means the emulator understood the command
 * and said no, and `message` is its own words — show it verbatim. Everything
 * else means the command never got an answer.
 */
export type ConsoleErrorKind =
  /** The verb failed validation and was never sent. */
  | "invalid"
  /** Nothing listening, or no usable transport. */
  | "unreachable"
  /** A token was demanded that could not be read or was rejected. */
  | "auth"
  /** The emulator answered `KO`. `message` is its text. */
  | "refused"
  /** No answer within the deadline. */
  | "timeout"
  /** The connection went away mid-command. */
  | "closed"
  /** This emulator build has no such command. */
  | "unsupported";

/** A console failure: a kind to branch on and a sentence to show. */
export interface ConsoleError {
  kind: ConsoleErrorKind;
  message: string;
}

/** Whether a thrown value from a console command is a structured error. */
export function isConsoleError(value: unknown): value is ConsoleError {
  if (typeof value !== "object" || value === null) {
    return false;
  }
  const candidate = value as Partial<ConsoleError>;
  return (
    typeof candidate.kind === "string" && typeof candidate.message === "string"
  );
}

/** Where a capability set came from. */
export type CapabilitySource =
  /** Parsed from a live console's `help`. */
  | "discovered"
  /**
   * `help` could not be read, so this is the set verified against the shipped
   * emulator. Optimistic on purpose: refusing every feature because discovery
   * failed would be worse than letting the emulator answer for itself.
   */
  | "assumed";

/**
 * The console verbs one emulator build offers, as top-level words (`geo`,
 * `power`, `avd`, ...). Discovered once per build and cached for the session.
 *
 * Use it to grey a control out with a reason instead of letting a user press a
 * button that can only fail. It enumerates verbs, not argument values, so a
 * value an older emulator rejects still surfaces as a `refused` error.
 */
export interface Capabilities {
  verbs: string[];
  source: CapabilitySource;
}
