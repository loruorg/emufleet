//! The typed console verb surface.
//!
//! Nothing outside this module may build a console command as free text. A
//! console typo does not fail loudly — it comes back as a bare `KO:` line at
//! runtime, on a user's machine, in a feature nobody tested — so the only way
//! to reach the console is to construct a [`Verb`], which renders to a string
//! that was checked against the emulator binary when it was written.
//!
//! # Provenance
//!
//! Every shape below was read out of the command table and usage strings of the
//! `qemu-system-aarch64` shipped with **Android emulator 36.2.12.0**
//! (`build_id 14214601`) at `~/Library/Android/sdk/emulator`. The quotes in the
//! doc comments are verbatim from that binary. Two of them are worth repeating
//! here because they are the ones that get written backwards:
//!
//! ```text
//! 'geo fix <longitude> <latitude> [<altitude> [<satellites> [<velocity>]]]'
//! 'event mouse <x> <y> <device> <buttonstate>'
//! ```
//!
//! Longitude comes **first**. Latitude second. Every mapping library in the
//! world orders them the other way, which is why this is the single most common
//! mistake made against this protocol.
//!
//! # Injection
//!
//! The console protocol is line based: a bare newline inside an argument ends
//! the command and starts another one. A `sms send` body of
//! `"hi\nkill"` would therefore *shut the emulator down*. [`Verb::validate`]
//! rejects control characters in every free-text field, and that check is the
//! reason it exists — it is a security boundary, not input polish.
//!
//! # What is deliberately absent
//!
//! `kill`, `quit`, `restart`, `crash` and `crash-on-exit` are real verbs in
//! that command table and are **not** here. Device lifecycle belongs to
//! `runtime::supervisor`, which tracks the child handle and releases the port;
//! a console `kill` would take the process out from under it and strand the
//! allocation. Nothing that ends an emulator should sit one wrongly wired
//! button away in a UI.

use serde::{Deserialize, Serialize};

/// Why a verb was rejected before it reached the wire, phrased for a user.
pub type VerbResult = Result<(), String>;

/// The longest line the console takes, without its terminator.
///
/// The console reads a line into a 4096-byte buffer and starts the buffer
/// again when it is full, so the tail of a longer line runs as a new command.
/// A long SMS body that ends in `kill` would stop the device. The margin keeps
/// the line well below the buffer.
pub const MAX_LINE_BYTES: usize = 4000;

// ---------------------------------------------------------------------------
// Argument validation
// ---------------------------------------------------------------------------

/// Reject anything that could end the line early or smuggle a second command.
///
/// This is the injection guard. `is_control` covers CR, LF, NUL and the rest of
/// C0/C1; the console reads one line at a time, so any of them splits the
/// command.
fn no_control(field: &str, value: &str) -> VerbResult {
  if value.chars().any(char::is_control) {
    return Err(format!(
      "{field} must not contain control characters or line breaks"
    ));
  }
  Ok(())
}

/// A free-text argument that may contain spaces: an SMS body, typed text.
/// Always the final argument of its verb, so the spaces are unambiguous.
fn text(field: &str, value: &str) -> VerbResult {
  if value.is_empty() {
    return Err(format!("{field} must not be empty"));
  }
  no_control(field, value)
}

/// A single whitespace-free console argument.
///
/// Anything with a space in it would be split by the console's own argument
/// parser into two arguments, so a value that needs to survive intact must not
/// contain one. This is why paths handed to `screenrecord` and `network
/// capture` may not contain spaces.
fn token(field: &str, value: &str) -> VerbResult {
  if value.is_empty() {
    return Err(format!("{field} must not be empty"));
  }
  no_control(field, value)?;
  if value.chars().any(char::is_whitespace) {
    return Err(format!("{field} must not contain spaces"));
  }
  Ok(())
}

/// A snapshot name. A console snapshot name is a directory name under the
/// AVD's `snapshots/`, so a separator or a `..` in it escapes that directory.
fn snapshot_name(value: &str) -> VerbResult {
  token("snapshot name", value)?;
  if value.contains('/') || value.contains('\\') || value == ".." || value == "." {
    return Err("snapshot name must not contain a path separator".to_string());
  }
  Ok(())
}

/// A phone number as the emulator will accept it.
///
/// `gsm call` answers `KO: bad phone number format, use digits, # and + only`,
/// so this is the emulator's own rule rather than a guess.
fn phone_number(field: &str, value: &str) -> VerbResult {
  if value.is_empty() {
    return Err(format!("{field} must not be empty"));
  }
  if !value
    .chars()
    .all(|c| c.is_ascii_digit() || c == '#' || c == '+')
  {
    return Err(format!("{field} may only contain digits, '#' and '+'"));
  }
  Ok(())
}

/// A finite `f64`. NaN and the infinities have no decimal spelling the
/// console's parser would accept, and a NaN would silently pass a range check.
fn finite(field: &str, value: f64) -> VerbResult {
  if value.is_finite() {
    Ok(())
  } else {
    Err(format!("{field} must be a finite number"))
  }
}

/// Format a float the way the console's `strtod` expects it.
///
/// Rust's `Display` for `f64` emits the shortest decimal that round-trips and
/// never uses exponent notation, so `1e-7` renders as `0.0000001` rather than
/// something `strtod` would have to be lenient about.
fn number(value: f64) -> String {
  format!("{value}")
}

// ---------------------------------------------------------------------------
// Argument value types
// ---------------------------------------------------------------------------

/// `power status <state>`. Verbatim usage:
/// `KO: Usage: "status unknown|charging|discharging|not-charging|full"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryStatus {
  Unknown,
  Charging,
  Discharging,
  NotCharging,
  Full,
}

impl BatteryStatus {
  fn as_str(self) -> &'static str {
    match self {
      Self::Unknown => "unknown",
      Self::Charging => "charging",
      Self::Discharging => "discharging",
      Self::NotCharging => "not-charging",
      Self::Full => "full",
    }
  }
}

/// `power health <state>`. Verbatim usage:
/// `KO: Usage: "health unknown|good|overheat|dead|overvoltage|failure"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatteryHealth {
  Unknown,
  Good,
  Overheat,
  Dead,
  Overvoltage,
  Failure,
}

impl BatteryHealth {
  fn as_str(self) -> &'static str {
    match self {
      Self::Unknown => "unknown",
      Self::Good => "good",
      Self::Overheat => "overheat",
      Self::Dead => "dead",
      Self::Overvoltage => "overvoltage",
      Self::Failure => "failure",
    }
  }
}

/// A `network speed` profile name.
///
/// The contiguous run `hscsd gprs edge umts hsdpa lte 5g` sits in the binary's
/// string table; `gsm`, `evdo` and `full` are in it too but deduplicated away
/// from that run, and each has its matching description (`GSM/CD`, `EVDO`,
/// `no limit`). `5g` is present in **36.2.12.0** and is not expected on much
/// older emulators — capability discovery cannot catch that, because it
/// enumerates verbs and not their argument values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkProfile {
  Gsm,
  Hscsd,
  Gprs,
  Edge,
  Umts,
  Hsdpa,
  Lte,
  #[serde(rename = "5g")]
  FiveG,
  Evdo,
  Full,
}

impl NetworkProfile {
  fn as_str(self) -> &'static str {
    match self {
      Self::Gsm => "gsm",
      Self::Hscsd => "hscsd",
      Self::Gprs => "gprs",
      Self::Edge => "edge",
      Self::Umts => "umts",
      Self::Hsdpa => "hsdpa",
      Self::Lte => "lte",
      Self::FiveG => "5g",
      Self::Evdo => "evdo",
      Self::Full => "full",
    }
  }
}

/// The `<speed>` argument. The binary offers a named profile, one number for
/// both directions, or `<up>:<down>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NetworkSpeed {
  /// A named profile such as `lte`.
  Profile { name: NetworkProfile },
  /// One rate in kilobits per second, applied to both directions.
  Symmetric { kbits: u32 },
  /// `<up>:<down>`, both in kilobits per second.
  Asymmetric { up: u32, down: u32 },
}

impl NetworkSpeed {
  fn render(self) -> String {
    match self {
      Self::Profile { name } => name.as_str().to_string(),
      Self::Symmetric { kbits } => kbits.to_string(),
      Self::Asymmetric { up, down } => format!("{up}:{down}"),
    }
  }
}

/// The `cdma ssource` argument.
///
/// The emulator accepts exactly two, case-insensitively. Measured live on
/// 36.2.12.0:
///
/// ```text
/// $ adb -s emulator-5554 emu cdma ssource nv     -> OK
/// $ adb -s emulator-5554 emu cdma ssource sim    -> KO: Don't know source sim
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CdmaSource {
  Nv,
  Ruim,
}

impl CdmaSource {
  fn as_str(self) -> &'static str {
    match self {
      Self::Nv => "nv",
      Self::Ruim => "ruim",
    }
  }
}

/// A `network delay` profile name.
///
/// **The emulator prints no list for this one.** `help network delay` ends with
/// "where <latency> is one of the following:" and then nothing at all, so the
/// accepted set was established by trying every name `network speed` documents
/// against a live emulator (36.2.12.0). Result, verbatim:
///
/// ```text
/// gsm   hscsd  gprs  edge  umts  hsdpa  lte  evdo  5g  none   -> OK
/// full                                                        -> KO: invalid <delay> argument,
///                                                                see 'help network delay' for valid values
/// ```
///
/// So `delay` and `speed` take *almost* the same vocabulary, and the one
/// difference is the trap: `full` means "no limit" to `speed` and is a **hard
/// error** for `delay`, which spells the same idea `none`. Anything building a
/// pair of flags for an unshaped link needs `-netspeed full -netdelay none`,
/// not the same word twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DelayProfile {
  Gsm,
  Hscsd,
  Gprs,
  Edge,
  Umts,
  Hsdpa,
  Lte,
  Evdo,
  #[serde(rename = "5g")]
  FiveG,
  /// No latency. The delay side's spelling of "unshaped"; `full` is refused
  /// here even though `network speed` accepts it.
  None,
}

impl DelayProfile {
  fn as_str(self) -> &'static str {
    match self {
      Self::Gsm => "gsm",
      Self::Hscsd => "hscsd",
      Self::Gprs => "gprs",
      Self::Edge => "edge",
      Self::Umts => "umts",
      Self::Hsdpa => "hsdpa",
      Self::Lte => "lte",
      Self::Evdo => "evdo",
      Self::FiveG => "5g",
      Self::None => "none",
    }
  }
}

/// The `<latency>` argument: a named profile, one figure in milliseconds, or
/// `<min>:<max>` — the binary spells that pair out as `<min>:<max>`, which is
/// **not** the `<up>:<down>` that `network speed` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum NetworkDelay {
  Profile { name: DelayProfile },
  Fixed { millis: u32 },
  Range { min: u32, max: u32 },
}

impl NetworkDelay {
  fn render(self) -> String {
    match self {
      Self::Profile { name } => name.as_str().to_string(),
      Self::Fixed { millis } => millis.to_string(),
      Self::Range { min, max } => format!("{min}:{max}"),
    }
  }

  fn validate(self) -> VerbResult {
    match self {
      Self::Range { min, max } if min > max => {
        Err("minimum latency must not exceed the maximum".to_string())
      }
      _ => Ok(()),
    }
  }
}

/// A `gsm data`/`gsm voice` registration state.
///
/// Seven states, matching the seven descriptions in the binary: `no network
/// available`, `on local network, non-roaming`, `on roaming network`,
/// `searching networks`, `emergency calls only`, `same as 'unregistered'` and
/// `same as 'home'`. The four names longer than five characters
/// (`unregistered`, `roaming`, `searching`, `denied`) are directly visible in
/// the string table; `home`, `off` and `on` are too short to survive its
/// deduplication but are pinned by their descriptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GsmState {
  Unregistered,
  Home,
  Roaming,
  Searching,
  Denied,
  Off,
  On,
}

impl GsmState {
  fn as_str(self) -> &'static str {
    match self {
      Self::Unregistered => "unregistered",
      Self::Home => "home",
      Self::Roaming => "roaming",
      Self::Searching => "searching",
      Self::Denied => "denied",
      Self::Off => "off",
      Self::On => "on",
    }
  }
}

/// The protocol half of a `redir` rule. `KO: bad redirection format, try
/// (tcp|udp):hostport:guestport`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RedirProtocol {
  Tcp,
  Udp,
}

impl RedirProtocol {
  fn as_str(self) -> &'static str {
    match self {
      Self::Tcp => "tcp",
      Self::Udp => "udp",
    }
  }
}

/// Which address family a redirection is added to. The command table carries
/// `add`/`del` alongside `add-ipv6`/`del-ipv6`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IpFamily {
  V4,
  V6,
}

/// A foldable posture. Verbatim: `KO: Usage: "posture <posture_id>" 1: closed
/// 2: half-opened 3: opened 4: flipped 5: tent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Posture {
  Closed,
  HalfOpened,
  Opened,
  Flipped,
  Tent,
}

impl Posture {
  fn id(self) -> u8 {
    match self {
      Self::Closed => 1,
      Self::HalfOpened => 2,
      Self::Opened => 3,
      Self::Flipped => 4,
      Self::Tent => 5,
    }
  }
}

/// Which input device an `event mouse` is attributed to. Verbatim: `Where
/// device: 0 = touch screen, 1 = trackball`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PointerDevice {
  TouchScreen,
  Trackball,
}

impl PointerDevice {
  fn id(self) -> u8 {
    match self {
      Self::TouchScreen => 0,
      Self::Trackball => 1,
    }
  }
}

/// One `<type>:<code>:<value>` triple for `event send`. Both `<type>` and
/// `<code>` may be a name or an integer; `event types` and `event codes <type>`
/// enumerate the names at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventTriple {
  pub event_type: String,
  pub code: String,
  pub value: i64,
}

impl EventTriple {
  fn render(&self) -> String {
    format!("{}:{}:{}", self.event_type, self.code, self.value)
  }

  fn validate(&self) -> VerbResult {
    token("event type", &self.event_type)?;
    token("event code", &self.code)?;
    if self.event_type.contains(':') || self.code.contains(':') {
      return Err("event type and code must not contain ':'".to_string());
    }
    Ok(())
  }
}

/// Optional flags for `screenrecord start`, taken from its own help text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordOptions {
  /// `--size WIDTHxHEIGHT`. Defaults to the device's main display.
  pub width: Option<u32>,
  pub height: Option<u32>,
  /// `--bit-rate RATE`, in bits per second. Default 4 Mbps.
  pub bit_rate: Option<u32>,
  /// `--time-limit TIME`, in seconds. `Default/maximum is 180.`
  pub time_limit: Option<u32>,
  /// `--fps FPS`. `Default is 24 fps, maximum is 60 fps.`
  pub fps: Option<u32>,
  /// `--display DISPLAY`. `Default is 0.`
  pub display: Option<u32>,
}

impl RecordOptions {
  /// Rendered before the filename, because `screenrecord start [options]
  /// <filename>` puts them there and BSD `getopt_long` stops permuting at the
  /// first non-option argument.
  fn render(self) -> Vec<String> {
    let mut parts = Vec::new();
    if let (Some(width), Some(height)) = (self.width, self.height) {
      parts.push("--size".to_string());
      parts.push(format!("{width}x{height}"));
    }
    if let Some(rate) = self.bit_rate {
      parts.push("--bit-rate".to_string());
      parts.push(rate.to_string());
    }
    if let Some(limit) = self.time_limit {
      parts.push("--time-limit".to_string());
      parts.push(limit.to_string());
    }
    if let Some(fps) = self.fps {
      parts.push("--fps".to_string());
      parts.push(fps.to_string());
    }
    if let Some(display) = self.display {
      parts.push("--display".to_string());
      parts.push(display.to_string());
    }
    parts
  }

  fn validate(self) -> VerbResult {
    if self.width.is_some() != self.height.is_some() {
      return Err("a recording size needs both a width and a height".to_string());
    }
    if let (Some(width), Some(height)) = (self.width, self.height)
      && (width == 0 || height == 0)
    {
      // `KO: Invalid size %ux%u, width and height may not be zero`
      return Err("recording width and height must not be zero".to_string());
    }
    if self.bit_rate == Some(0) {
      return Err("recording bit rate must be greater than zero".to_string());
    }
    if let Some(limit) = self.time_limit
      && !(1..=180).contains(&limit)
    {
      // `Time limit %ds outside acceptable range [1,%d]`, default/max 180.
      return Err("recording time limit must be between 1 and 180 seconds".to_string());
    }
    if let Some(fps) = self.fps
      && !(1..=60).contains(&fps)
    {
      // `FPS %ds outside acceptable range [1,%d]`, maximum 60.
      return Err("recording frame rate must be between 1 and 60 fps".to_string());
    }
    Ok(())
  }
}

// ---------------------------------------------------------------------------
// The verb
// ---------------------------------------------------------------------------

/// One console command.
///
/// [`Verb::render`] is pure and total: it always produces a string. It assumes
/// [`Verb::validate`] has already passed, and every caller inside this crate
/// goes through [`crate::console::pool`], which validates first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum Verb {
  // -- liveness and identity ------------------------------------------------
  /// `ping`.
  Ping,
  /// `avd name` — `will return the name of this virtual device`.
  AvdName,
  /// `avd status` — `will indicate whether the virtual device is running`.
  AvdStatus,
  /// `avd id` — the device id, `possibly separate from the name`.
  AvdId,
  /// `avd path` — the AVD directory, or `NO_AVD_INFO`.
  AvdPath,
  /// `avd windowtype` — answers `windowtype=headless` or `windowtype=qtwindow`.
  AvdWindowType,
  /// `avd pause` — `pause the virtual device`. The process stays; `avd status`
  /// then answers `virtual device is stopped`.
  AvdPause,
  /// `avd resume` — `resume the virtual device`.
  AvdResume,

  // -- location -------------------------------------------------------------
  /// `geo fix <longitude> <latitude> [<altitude> [<satellites> [<velocity>]]]`.
  ///
  /// Longitude first. The optional arguments are positional, so a later one
  /// cannot be given without every earlier one; [`Verb::validate`] enforces
  /// that rather than inventing an altitude nobody asked for.
  GeoFix {
    longitude: f64,
    latitude: f64,
    altitude: Option<f64>,
    /// `number of satellites being tracked (1-12)`.
    satellites: Option<u8>,
    /// `optional velocity in knots`.
    velocity: Option<f64>,
  },
  /// `geo nmea <sentence>`. `<sentence> must begin with '$GP'. Only '$GPGGA'
  /// and '$GPRMC' sentences are supported at the moment.`
  GeoNmea { sentence: String },

  // -- battery and charger --------------------------------------------------
  /// `power display` — `display battery and charger state`.
  PowerDisplay,
  /// `power ac on|off`.
  PowerAc { on: bool },
  /// `power status <state>`.
  PowerStatus { status: BatteryStatus },
  /// `power present true|false`.
  PowerPresent { present: bool },
  /// `power health <state>`.
  PowerHealth { health: BatteryHealth },
  /// `power capacity <percentage>` — `a value 0 - 100`.
  PowerCapacity { percent: u8 },

  // -- network shaping and capture -----------------------------------------
  /// `network status`.
  NetworkStatus,
  /// `network speed <speed>`.
  NetworkSpeed { speed: NetworkSpeed },
  /// `network delay <latency>`.
  NetworkDelay { delay: NetworkDelay },
  /// `network capture start <file>` — libpcap format, readable by Wireshark.
  /// The path may not contain spaces; see [`token`].
  NetworkCaptureStart { file: String },
  /// `network capture stop`.
  NetworkCaptureStop,

  // -- radio ----------------------------------------------------------------
  /// `gsm list` — `lists all inbound and outbound calls and their state`.
  GsmList,
  /// `gsm call <phonenumber>` — simulate a new inbound call.
  GsmCall { number: String },
  /// `gsm accept <remoteNumber>` — move a waiting or held call to active.
  GsmAccept { number: String },
  /// `gsm cancel <phonenumber>` — end an inbound or outbound call.
  GsmCancel { number: String },
  /// `gsm busy <remoteNumber>` — close a waiting outbound call as busy.
  GsmBusy { number: String },
  /// `gsm hold <remoteNumber>` — move a waiting or active call to held.
  GsmHold { number: String },
  /// `gsm data <state>`.
  GsmData { state: GsmState },
  /// `gsm voice <state>`.
  GsmVoice { state: GsmState },
  /// `gsm meter <on|off>` — whether the data plan is metered.
  GsmMeter { on: bool },
  /// `gsm signal <rssi> [<ber>]`. `rssi range is 0..31 and 99 for unknown`;
  /// `ber range is 0..7 percent and 99 for unknown`.
  GsmSignal { rssi: u8, ber: Option<u8> },
  /// `gsm signal-profile <strength>` — `strength range is 0..4`.
  GsmSignalProfile { strength: u8 },
  /// `gsm status` — `displays the current state of the GSM emulation`.
  GsmStatus,

  // -- messaging ------------------------------------------------------------
  /// `sms send <phonenumber> <message>`.
  ///
  /// Despite the help's `<phonenumber>`, the emulator does **not** apply the
  /// `gsm call` number rule here. Measured on 36.2.12.0:
  ///
  /// ```text
  /// $ adb -s emulator-5554 emu sms send abc "hello from a bank"
  /// OK
  /// ```
  ///
  /// and the message lands with `address=abc`. Alphanumeric sender IDs are how
  /// bank and 2FA messages really arrive, so refusing them would block a real
  /// test case. The field is still validated as a token — it has to survive as
  /// one console argument — just not as digits.
  SmsSend { sender: String, message: String },
  /// `sms pdu <hexstring>`.
  ///
  /// The command table names this subcommand `pdu` and its help says
  /// `'sms pdu <hexstring>'`, but the emulator's *error* string for it reads
  /// `try 'sms sendpdu <hexstring>'`. That inconsistency is the emulator's, not
  /// this crate's; `pdu` is what the table dispatches on.
  SmsPdu { hex: String },

  // -- sensors --------------------------------------------------------------
  /// `sensor status` — `list all sensors and their status`.
  SensorStatus,
  /// `sensor get <sensorname>`.
  SensorGet { name: String },
  /// `sensor set <sensorname> <value-a>[:<value-b>[:<value-c>]]`.
  SensorSet { name: String, values: Vec<f64> },

  // -- screen ---------------------------------------------------------------
  /// `rotate` — `rotate the screen clockwise by 90 degrees`. Takes no argument.
  Rotate,
  /// `fold` — fold the device.
  Fold,
  /// `unfold` — unfold the device.
  Unfold,
  /// `posture <posture_id>`.
  SetPosture { posture: Posture },

  // -- port forwarding ------------------------------------------------------
  /// `redir list`.
  RedirList,
  /// `redir add <protocol>:<host-port>:<guest-port>`, or its `add-ipv6` twin.
  RedirAdd {
    family: IpFamily,
    protocol: RedirProtocol,
    host_port: u16,
    guest_port: u16,
  },
  /// `redir del <protocol>:<host-port>`, or its `del-ipv6` twin.
  RedirDel {
    family: IpFamily,
    protocol: RedirProtocol,
    host_port: u16,
  },

  // -- snapshots ------------------------------------------------------------
  //
  // Every save/load/delete answers
  // `KO: Snapshot save is disabled because "-read-only" was specified`
  // when the emulator was launched read-only. Snapshots and read-only
  // multi-instance are mutually exclusive; nothing here can work around that.
  /// `avd snapshot list`.
  SnapshotList,
  /// `avd snapshot save <name>`.
  SnapshotSave { name: String },
  /// `avd snapshot load <name>`.
  SnapshotLoad { name: String },
  /// `avd snapshot del <name>`. The table carries both `del` and `delete`;
  /// `del` is rendered because it is the one the usage strings quote.
  SnapshotDelete { name: String },
  /// `avd snapshot get` — the snapshot loaded into this session, or `(null)`.
  SnapshotGet,
  /// `avd snapshot remap <auto-save>`. `0` deactivates Quickboot auto-save,
  /// `1` activates it. Requires the loaded snapshot to be `default_boot`.
  SnapshotRemap { auto_save: bool },
  /// `avd snapshotspath` — where snapshots are stored for the current AVD.
  SnapshotsPath,
  /// `avd snapshotpath <snapshotname>` — the directory of one snapshot, or
  /// `NO_SNAPSHOT`. Takes the *on-disk* name; the help notes that the
  /// user-specified name `is currently not supported`.
  SnapshotPath { name: String },

  // -- fingerprint ----------------------------------------------------------
  /// `finger touch <fingerid>`.
  FingerTouch { finger_id: u32 },
  /// `finger remove` — `remove finger from the fingerprint sensor`.
  FingerRemove,

  // -- input ----------------------------------------------------------------
  /// `event text <message>`. UTF-8; the console understands `\n`, `\xNN`,
  /// `\uNNNN` and `\\` *as literal escape sequences inside the text*, so a real
  /// newline is still rejected here — it would end the command.
  EventText { message: String },
  /// `event send <type>:<code>:<value> ...`.
  EventSend { events: Vec<EventTriple> },
  /// `event mouse <x> <y> <device> <buttonstate>`.
  ///
  /// `buttonstate` is a mask: `0` none, `1` left, `2` right, `4` middle,
  /// `8` wheel up, `16` wheel down.
  EventMouse {
    x: i32,
    y: i32,
    device: PointerDevice,
    button_state: u32,
  },
  /// `event types` — runtime discovery of the `<type>` aliases.
  EventTypes,
  /// `event codes <type>` — runtime discovery of the `<code>` aliases.
  EventCodes { event_type: String },

  // -- recording ------------------------------------------------------------
  /// `screenrecord start [options] <filename>`. `KO: file must have a .webm
  /// extension`, so that is checked here rather than round-tripped.
  ScreenrecordStart {
    file: String,
    #[serde(default)]
    options: RecordOptions,
  },
  /// `screenrecord stop`.
  ScreenrecordStop,
  /// `screenrecord screenshot [--display ID] <dirname>` — writes a PNG into
  /// the directory.
  ScreenrecordScreenshot {
    directory: String,
    display: Option<u32>,
  },
  /// `screenrecord webrtc [start|stop] [fps]`.
  ///
  /// Its own help says `Sharing will happen on only one handle`, so this
  /// **cannot** fan out to a grid of live tiles. Anything building a multi-tile
  /// view needs a different mechanism.
  ScreenrecordWebrtc { start: bool, fps: Option<u32> },

  // -- wifi -----------------------------------------------------------------
  /// `wifi add <ssid> [password]`. A password sets up WPA2-PSK.
  WifiAdd {
    ssid: String,
    password: Option<String>,
  },
  /// `wifi block <ssid>` — the device stays associated but loses the outside
  /// world.
  WifiBlock { ssid: String },
  /// `wifi unblock <ssid>`.
  WifiUnblock { ssid: String },

  // -- proxy ----------------------------------------------------------------
  /// `proxy set http://[username:password@]<machineName>:<port>`. `The
  /// 'http://' prefix is optional.`
  ProxySet { url: String },
  /// `proxy clear`.
  ProxyClear,

  // -- cdma -----------------------------------------------------------------
  /// `cdma ssource <source>` — `Set the current CDMA subscription source`.
  CdmaSubscriptionSource { source: CdmaSource },
  /// `cdma prl_version <version>`.
  ///
  /// The command table describes this as `Dump the current PRL version`, but
  /// with no argument it answers
  /// `KO: missing argument, try 'cdma prl_version <version>'`, so it only ever
  /// writes — there is no CDMA read path at all. It validates nothing on the
  /// emulator's side either (`cdma prl_version 5` -> `OK`), so the type is what
  /// keeps it a number.
  CdmaPrlVersion { version: u32 },

  // -- physical model -------------------------------------------------------
  /// `physics record-gt <file>` — `start recording ground truth of the
  /// physical model's 6dof poses`.
  ///
  /// The path is required here: with no argument the emulator answers
  /// `KO: failed to record to file (null)`.
  ///
  /// **`physics` is a recorder, not a motion driver.** Its only two
  /// sub-commands are this and [`Self::PhysicsStop`]; there is no verb that
  /// sets a pose. Anything claiming physics can drive device motion is wrong on
  /// this build.
  PhysicsRecordGroundTruth { path: String },
  /// `physics stop` — `stop recording ground truth`. Answers `OK` even when
  /// nothing is recording.
  PhysicsStop,

  // -- crash capture --------------------------------------------------------
  /// `icebox track <pid> [max_snapshots]` — `(experimental) track exceptions in
  /// <pid> and take (up to [max_snapshots]) snasphots when there are assert
  /// failures`. The misspelling is the emulator's own.
  ///
  /// Takes a **PID, not a package**. With no argument it answers
  /// `KO: pid required`.
  ///
  /// Useless on a device launched `-read-only`, because the snapshot it would
  /// take cannot be saved — see [`crate::snapshot::SnapshotAvailability`].
  IceboxTrack {
    pid: u32,
    max_snapshots: Option<u32>,
  },

  // -- identity -------------------------------------------------------------
  /// `phonenumber <gsm-formatted number>`.
  PhoneNumber { number: String },
}

impl Verb {
  /// The top-level verb word, which is what capability discovery enumerates.
  pub fn top_level(&self) -> &'static str {
    match self {
      Self::Ping => "ping",
      Self::AvdName
      | Self::AvdStatus
      | Self::AvdId
      | Self::AvdPath
      | Self::AvdWindowType
      | Self::AvdPause
      | Self::AvdResume
      | Self::SnapshotList
      | Self::SnapshotSave { .. }
      | Self::SnapshotLoad { .. }
      | Self::SnapshotDelete { .. }
      | Self::SnapshotGet
      | Self::SnapshotRemap { .. }
      | Self::SnapshotsPath
      | Self::SnapshotPath { .. } => "avd",
      Self::GeoFix { .. } | Self::GeoNmea { .. } => "geo",
      Self::PowerDisplay
      | Self::PowerAc { .. }
      | Self::PowerStatus { .. }
      | Self::PowerPresent { .. }
      | Self::PowerHealth { .. }
      | Self::PowerCapacity { .. } => "power",
      Self::NetworkStatus
      | Self::NetworkSpeed { .. }
      | Self::NetworkDelay { .. }
      | Self::NetworkCaptureStart { .. }
      | Self::NetworkCaptureStop => "network",
      Self::GsmList
      | Self::GsmCall { .. }
      | Self::GsmAccept { .. }
      | Self::GsmCancel { .. }
      | Self::GsmBusy { .. }
      | Self::GsmHold { .. }
      | Self::GsmData { .. }
      | Self::GsmVoice { .. }
      | Self::GsmMeter { .. }
      | Self::GsmSignal { .. }
      | Self::GsmSignalProfile { .. }
      | Self::GsmStatus => "gsm",
      Self::SmsSend { .. } | Self::SmsPdu { .. } => "sms",
      Self::SensorStatus | Self::SensorGet { .. } | Self::SensorSet { .. } => "sensor",
      Self::Rotate => "rotate",
      Self::Fold => "fold",
      Self::Unfold => "unfold",
      Self::SetPosture { .. } => "posture",
      Self::RedirList | Self::RedirAdd { .. } | Self::RedirDel { .. } => "redir",
      Self::FingerTouch { .. } | Self::FingerRemove => "finger",
      Self::EventText { .. }
      | Self::EventSend { .. }
      | Self::EventMouse { .. }
      | Self::EventTypes
      | Self::EventCodes { .. } => "event",
      Self::ScreenrecordStart { .. }
      | Self::ScreenrecordStop
      | Self::ScreenrecordScreenshot { .. }
      | Self::ScreenrecordWebrtc { .. } => "screenrecord",
      Self::WifiAdd { .. } | Self::WifiBlock { .. } | Self::WifiUnblock { .. } => "wifi",
      Self::ProxySet { .. } | Self::ProxyClear => "proxy",
      Self::CdmaSubscriptionSource { .. } | Self::CdmaPrlVersion { .. } => "cdma",
      Self::PhysicsRecordGroundTruth { .. } | Self::PhysicsStop => "physics",
      Self::IceboxTrack { .. } => "icebox",
      Self::PhoneNumber { .. } => "phonenumber",
    }
  }

  /// Check every argument against the shapes the emulator documents, and the
  /// length of the line.
  ///
  /// Pure. Rejecting here is the difference between a message that names the
  /// problem and a bare `KO:` line from a device.
  pub fn validate(&self) -> VerbResult {
    self.validate_arguments()?;
    let length = self.render().len();
    if length > MAX_LINE_BYTES {
      return Err(format!(
        "this {} command is {length} bytes; the console takes at most {MAX_LINE_BYTES}",
        self.top_level()
      ));
    }
    Ok(())
  }

  fn validate_arguments(&self) -> VerbResult {
    match self {
      Self::Ping
      | Self::AvdName
      | Self::AvdStatus
      | Self::AvdId
      | Self::AvdPath
      | Self::AvdWindowType
      | Self::AvdPause
      | Self::AvdResume
      | Self::PowerDisplay
      | Self::NetworkStatus
      | Self::NetworkCaptureStop
      | Self::GsmList
      | Self::GsmStatus
      | Self::SensorStatus
      | Self::Rotate
      | Self::Fold
      | Self::Unfold
      | Self::RedirList
      | Self::SnapshotList
      | Self::SnapshotGet
      | Self::SnapshotsPath
      | Self::FingerRemove
      | Self::EventTypes
      | Self::ScreenrecordStop
      | Self::ProxyClear
      | Self::PowerAc { .. }
      | Self::PowerStatus { .. }
      | Self::PowerPresent { .. }
      | Self::PowerHealth { .. }
      | Self::GsmData { .. }
      | Self::GsmVoice { .. }
      | Self::GsmMeter { .. }
      | Self::SetPosture { .. }
      | Self::SnapshotRemap { .. }
      | Self::NetworkSpeed { .. }
      | Self::EventMouse { .. } => Ok(()),

      Self::GeoFix {
        longitude,
        latitude,
        altitude,
        satellites,
        velocity,
      } => {
        // `KO: invalid longitude value. Should be in [-180,+180] range`
        if !(-180.0..=180.0).contains(longitude) {
          return Err("longitude must be between -180 and 180 degrees".to_string());
        }
        // `KO: invalid latitude value. Should be in [-90,+90] range`
        if !(-90.0..=90.0).contains(latitude) {
          return Err("latitude must be between -90 and 90 degrees".to_string());
        }
        if let Some(altitude) = altitude {
          finite("altitude", *altitude)?;
        }
        if let Some(count) = satellites
          // `KO: invalid number of satellites. Must be an integer between 1 and 12`
          && !(1..=12).contains(count)
        {
          return Err("satellite count must be between 1 and 12".to_string());
        }
        if let Some(velocity) = velocity {
          finite("velocity", *velocity)?;
        }
        // The trailing arguments are positional, so a gap is unrepresentable
        // on the wire. Saying so beats silently inventing a value.
        if satellites.is_some() && altitude.is_none() {
          return Err("a satellite count also needs an altitude".to_string());
        }
        if velocity.is_some() && (altitude.is_none() || satellites.is_none()) {
          return Err("a velocity also needs an altitude and a satellite count".to_string());
        }
        Ok(())
      }
      Self::GeoNmea { sentence } => {
        token("NMEA sentence", sentence)?;
        // `<sentence> must begin with '$GP'. Only '$GPGGA' and '$GPRMC'
        // sentences are supported at the moment.`
        if !(sentence.starts_with("$GPGGA") || sentence.starts_with("$GPRMC")) {
          return Err("only $GPGGA and $GPRMC NMEA sentences are supported".to_string());
        }
        Ok(())
      }

      // `'capacity <percentage>' allows you to set battery capacity to a
      // value 0 - 100`
      Self::PowerCapacity { percent } => {
        if *percent > 100 {
          return Err("battery capacity must be between 0 and 100".to_string());
        }
        Ok(())
      }

      Self::NetworkDelay { delay } => delay.validate(),
      Self::NetworkCaptureStart { file } => token("capture file", file),

      // A recording path is free text on a command line, so it is refused for
      // the same reason every other free-text argument is: it must survive as
      // one console argument.
      Self::PhysicsRecordGroundTruth { path } => token("recording path", path),

      // `icebox track` with no pid answers `KO: pid required`, and 0 is not a
      // pid any process has.
      Self::IceboxTrack { pid, max_snapshots } => {
        if *pid == 0 {
          return Err(
            "a process id is required; icebox answers 'KO: pid required' without one".to_string(),
          );
        }
        if *max_snapshots == Some(0) {
          return Err("the snapshot limit must be at least 1".to_string());
        }
        Ok(())
      }

      // Neither CDMA verb has a range the emulator enforces: `cdma ssource` is
      // constrained by [`CdmaSource`] at the type level, and
      // `cdma prl_version abc` and `-1` both answer OK on the emulator's side,
      // so the `u32` is the whole check. `physics stop` takes no argument.
      Self::CdmaSubscriptionSource { .. } | Self::CdmaPrlVersion { .. } | Self::PhysicsStop => {
        Ok(())
      }

      Self::GsmCall { number }
      | Self::GsmAccept { number }
      | Self::GsmCancel { number }
      | Self::GsmBusy { number }
      | Self::GsmHold { number }
      | Self::PhoneNumber { number } => phone_number("phone number", number),

      Self::GsmSignal { rssi, ber } => {
        // `KO: invalid RSSI - must be 0..31 or 99`
        if !(*rssi <= 31 || *rssi == 99) {
          return Err("signal strength must be 0-31, or 99 for unknown".to_string());
        }
        // `KO: invalid BER - must be 0..7 or 99`
        if let Some(ber) = ber
          && !(*ber <= 7 || *ber == 99)
        {
          return Err("bit error rate must be 0-7, or 99 for unknown".to_string());
        }
        Ok(())
      }
      // `KO: invalid signal strength - must be 0..4`
      Self::GsmSignalProfile { strength } => {
        if *strength > 4 {
          return Err("signal profile must be between 0 and 4".to_string());
        }
        Ok(())
      }

      Self::SmsSend { sender, message } => {
        // Deliberately `token`, not `phone_number`: see the variant's docs for
        // the measurement. `place_call`, `end_call`, `respond_to_call` and
        // `set_phone_number` keep the strict rule, because those verbs really
        // do answer `KO: bad phone number format, use digits, # and + only`.
        token("sender", sender)?;
        text("message", message)
      }
      Self::SmsPdu { hex } => {
        token("PDU", hex)?;
        // `KO: badly formatted <hexstring>`
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
          return Err("a PDU must be hexadecimal".to_string());
        }
        if !hex.len().is_multiple_of(2) {
          return Err("a PDU must have an even number of hex digits".to_string());
        }
        Ok(())
      }

      Self::SensorGet { name } => token("sensor name", name),
      Self::SensorSet { name, values } => {
        token("sensor name", name)?;
        // `KO: Usage: "set <sensorname> <value-a>[:<value-b>[:<value-c>]]"`
        if values.is_empty() {
          return Err("a sensor needs at least one value".to_string());
        }
        for value in values {
          finite("sensor value", *value)?;
        }
        Ok(())
      }

      Self::RedirAdd {
        host_port,
        guest_port,
        ..
      } => {
        if *host_port == 0 || *guest_port == 0 {
          return Err("redirection ports must be between 1 and 65535".to_string());
        }
        Ok(())
      }
      Self::RedirDel { host_port, .. } => {
        if *host_port == 0 {
          return Err("a redirection port must be between 1 and 65535".to_string());
        }
        Ok(())
      }

      Self::SnapshotSave { name }
      | Self::SnapshotLoad { name }
      | Self::SnapshotDelete { name }
      | Self::SnapshotPath { name } => snapshot_name(name),

      // `KO: invalid fingerid` — the sensor is keyed from 1.
      Self::FingerTouch { finger_id } => {
        if *finger_id == 0 {
          return Err("a finger id must be 1 or greater".to_string());
        }
        Ok(())
      }

      Self::EventText { message } => text("text", message),
      Self::EventSend { events } => {
        if events.is_empty() {
          return Err("at least one event is required".to_string());
        }
        for event in events {
          event.validate()?;
        }
        Ok(())
      }
      Self::EventCodes { event_type } => token("event type", event_type),

      Self::ScreenrecordStart { file, options } => {
        token("recording file", file)?;
        // `KO: file must have a .webm extension`
        if !file.ends_with(".webm") {
          return Err("a recording file must end in .webm".to_string());
        }
        options.validate()
      }
      Self::ScreenrecordScreenshot { directory, .. } => token("screenshot directory", directory),
      Self::ScreenrecordWebrtc { fps, .. } => {
        if let Some(fps) = *fps
          && fps == 0
        {
          return Err("a webrtc frame rate must be greater than zero".to_string());
        }
        Ok(())
      }

      Self::WifiAdd { ssid, password } => {
        token("SSID", ssid)?;
        if let Some(password) = password {
          token("Wi-Fi password", password)?;
        }
        Ok(())
      }
      Self::WifiBlock { ssid } | Self::WifiUnblock { ssid } => token("SSID", ssid),

      Self::ProxySet { url } => token("proxy address", url),
    }
  }

  /// The exact line to put on the wire, without its terminator.
  ///
  /// Pure and total. Assumes [`Verb::validate`] has passed; a verb that has not
  /// been validated may render a line the emulator answers with `KO:`.
  pub fn render(&self) -> String {
    match self {
      Self::Ping => "ping".to_string(),
      Self::AvdName => "avd name".to_string(),
      Self::AvdStatus => "avd status".to_string(),
      Self::AvdId => "avd id".to_string(),
      Self::AvdPath => "avd path".to_string(),
      Self::AvdWindowType => "avd windowtype".to_string(),
      Self::AvdPause => "avd pause".to_string(),
      Self::AvdResume => "avd resume".to_string(),

      Self::GeoFix {
        longitude,
        latitude,
        altitude,
        satellites,
        velocity,
      } => {
        // Longitude first. This is the whole reason the type exists.
        let mut line = format!("geo fix {} {}", number(*longitude), number(*latitude));
        if let Some(altitude) = altitude {
          line.push(' ');
          line.push_str(&number(*altitude));
          if let Some(count) = satellites {
            line.push(' ');
            line.push_str(&count.to_string());
            if let Some(velocity) = velocity {
              line.push(' ');
              line.push_str(&number(*velocity));
            }
          }
        }
        line
      }
      Self::GeoNmea { sentence } => format!("geo nmea {sentence}"),

      Self::PowerDisplay => "power display".to_string(),
      Self::PowerAc { on } => format!("power ac {}", if *on { "on" } else { "off" }),
      Self::PowerStatus { status } => format!("power status {}", status.as_str()),
      Self::PowerPresent { present } => {
        format!("power present {}", if *present { "true" } else { "false" })
      }
      Self::PowerHealth { health } => format!("power health {}", health.as_str()),
      Self::PowerCapacity { percent } => format!("power capacity {percent}"),

      Self::NetworkStatus => "network status".to_string(),
      Self::NetworkSpeed { speed } => format!("network speed {}", speed.render()),
      Self::NetworkDelay { delay } => format!("network delay {}", delay.render()),
      Self::NetworkCaptureStart { file } => format!("network capture start {file}"),
      Self::NetworkCaptureStop => "network capture stop".to_string(),

      Self::GsmList => "gsm list".to_string(),
      Self::GsmCall { number } => format!("gsm call {number}"),
      Self::GsmAccept { number } => format!("gsm accept {number}"),
      Self::GsmCancel { number } => format!("gsm cancel {number}"),
      Self::GsmBusy { number } => format!("gsm busy {number}"),
      Self::GsmHold { number } => format!("gsm hold {number}"),
      Self::GsmData { state } => format!("gsm data {}", state.as_str()),
      Self::GsmVoice { state } => format!("gsm voice {}", state.as_str()),
      Self::GsmMeter { on } => format!("gsm meter {}", if *on { "on" } else { "off" }),
      Self::GsmSignal { rssi, ber } => match ber {
        Some(ber) => format!("gsm signal {rssi} {ber}"),
        None => format!("gsm signal {rssi}"),
      },
      Self::GsmSignalProfile { strength } => format!("gsm signal-profile {strength}"),
      Self::GsmStatus => "gsm status".to_string(),

      Self::SmsSend { sender, message } => format!("sms send {sender} {message}"),
      Self::SmsPdu { hex } => format!("sms pdu {hex}"),

      Self::SensorStatus => "sensor status".to_string(),
      Self::SensorGet { name } => format!("sensor get {name}"),
      Self::SensorSet { name, values } => {
        let joined = values
          .iter()
          .map(|value| number(*value))
          .collect::<Vec<_>>()
          .join(":");
        format!("sensor set {name} {joined}")
      }

      Self::Rotate => "rotate".to_string(),
      Self::Fold => "fold".to_string(),
      Self::Unfold => "unfold".to_string(),
      Self::SetPosture { posture } => format!("posture {}", posture.id()),

      Self::RedirList => "redir list".to_string(),
      Self::RedirAdd {
        family,
        protocol,
        host_port,
        guest_port,
      } => {
        let verb = match family {
          IpFamily::V4 => "add",
          IpFamily::V6 => "add-ipv6",
        };
        format!(
          "redir {verb} {}:{host_port}:{guest_port}",
          protocol.as_str()
        )
      }
      Self::RedirDel {
        family,
        protocol,
        host_port,
      } => {
        let verb = match family {
          IpFamily::V4 => "del",
          IpFamily::V6 => "del-ipv6",
        };
        format!("redir {verb} {}:{host_port}", protocol.as_str())
      }

      Self::SnapshotList => "avd snapshot list".to_string(),
      Self::SnapshotSave { name } => format!("avd snapshot save {name}"),
      Self::SnapshotLoad { name } => format!("avd snapshot load {name}"),
      Self::SnapshotDelete { name } => format!("avd snapshot del {name}"),
      Self::SnapshotGet => "avd snapshot get".to_string(),
      Self::SnapshotRemap { auto_save } => {
        format!("avd snapshot remap {}", u8::from(*auto_save))
      }
      Self::SnapshotsPath => "avd snapshotspath".to_string(),
      Self::SnapshotPath { name } => format!("avd snapshotpath {name}"),

      Self::FingerTouch { finger_id } => format!("finger touch {finger_id}"),
      Self::FingerRemove => "finger remove".to_string(),

      Self::EventText { message } => format!("event text {message}"),
      Self::EventSend { events } => {
        let joined = events
          .iter()
          .map(EventTriple::render)
          .collect::<Vec<_>>()
          .join(" ");
        format!("event send {joined}")
      }
      Self::EventMouse {
        x,
        y,
        device,
        button_state,
      } => format!("event mouse {x} {y} {} {button_state}", device.id()),
      Self::EventTypes => "event types".to_string(),
      Self::EventCodes { event_type } => format!("event codes {event_type}"),

      Self::ScreenrecordStart { file, options } => {
        let mut parts = vec!["screenrecord".to_string(), "start".to_string()];
        parts.extend(options.render());
        parts.push(file.clone());
        parts.join(" ")
      }
      Self::ScreenrecordStop => "screenrecord stop".to_string(),
      Self::ScreenrecordScreenshot { directory, display } => match display {
        Some(display) => format!("screenrecord screenshot --display {display} {directory}"),
        None => format!("screenrecord screenshot {directory}"),
      },
      Self::ScreenrecordWebrtc { start, fps } => {
        let action = if *start { "start" } else { "stop" };
        match fps {
          Some(fps) => format!("screenrecord webrtc {action} {fps}"),
          None => format!("screenrecord webrtc {action}"),
        }
      }

      Self::WifiAdd { ssid, password } => match password {
        Some(password) => format!("wifi add {ssid} {password}"),
        None => format!("wifi add {ssid}"),
      },
      Self::WifiBlock { ssid } => format!("wifi block {ssid}"),
      Self::WifiUnblock { ssid } => format!("wifi unblock {ssid}"),

      Self::ProxySet { url } => format!("proxy set {url}"),
      Self::ProxyClear => "proxy clear".to_string(),

      Self::CdmaSubscriptionSource { source } => format!("cdma ssource {}", source.as_str()),
      Self::CdmaPrlVersion { version } => format!("cdma prl_version {version}"),
      Self::PhysicsRecordGroundTruth { path } => format!("physics record-gt {path}"),
      Self::PhysicsStop => "physics stop".to_string(),
      Self::IceboxTrack { pid, max_snapshots } => match max_snapshots {
        Some(max) => format!("icebox track {pid} {max}"),
        None => format!("icebox track {pid}"),
      },
      Self::PhoneNumber { number } => format!("phonenumber {number}"),
    }
  }
}

#[cfg(test)]
pub(crate) mod tests {
  use super::{
    BatteryHealth, BatteryStatus, CdmaSource, DelayProfile, EventTriple, GsmState, IpFamily,
    NetworkDelay, NetworkProfile, NetworkSpeed, PointerDevice, Posture, RecordOptions,
    RedirProtocol, Verb,
  };

  // -- the argument order everybody gets wrong -------------------------------

  /// `'geo fix <longitude> <latitude> ...'`, straight out of the binary.
  /// London is 51.5 N, 0.13 W: longitude is the small one and it goes first.
  #[test]
  fn geo_fix_puts_longitude_before_latitude() {
    let verb = Verb::GeoFix {
      longitude: -0.1276,
      latitude: 51.5072,
      altitude: None,
      satellites: None,
      velocity: None,
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(verb.render(), "geo fix -0.1276 51.5072");
  }

  #[test]
  fn geo_fix_appends_optional_arguments_in_order() {
    let verb = Verb::GeoFix {
      longitude: 13.405,
      latitude: 52.52,
      altitude: Some(34.0),
      satellites: Some(9),
      velocity: Some(1.5),
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(verb.render(), "geo fix 13.405 52.52 34 9 1.5");
  }

  #[test]
  fn geo_fix_renders_only_the_altitude_when_that_is_all_there_is() {
    let verb = Verb::GeoFix {
      longitude: 0.0,
      latitude: 0.0,
      altitude: Some(12.5),
      satellites: None,
      velocity: None,
    };
    assert_eq!(verb.render(), "geo fix 0 0 12.5");
  }

  #[test]
  fn geo_fix_refuses_a_gap_in_its_positional_arguments() {
    // Satellites is the fourth positional argument; without an altitude the
    // emulator would read it *as* the altitude.
    let verb = Verb::GeoFix {
      longitude: 0.0,
      latitude: 0.0,
      altitude: None,
      satellites: Some(9),
      velocity: None,
    };
    assert!(verb.validate().is_err());

    let verb = Verb::GeoFix {
      longitude: 0.0,
      latitude: 0.0,
      altitude: Some(1.0),
      satellites: None,
      velocity: Some(2.0),
    };
    assert!(verb.validate().is_err());
  }

  #[test]
  fn geo_fix_enforces_the_emulators_own_ranges() {
    let out_of_range = Verb::GeoFix {
      longitude: 181.0,
      latitude: 0.0,
      altitude: None,
      satellites: None,
      velocity: None,
    };
    assert!(out_of_range.validate().is_err());

    let bad_latitude = Verb::GeoFix {
      longitude: 0.0,
      latitude: -90.5,
      altitude: None,
      satellites: None,
      velocity: None,
    };
    assert!(bad_latitude.validate().is_err());

    // `Must be an integer between 1 and 12`.
    let bad_satellites = Verb::GeoFix {
      longitude: 0.0,
      latitude: 0.0,
      altitude: Some(0.0),
      satellites: Some(13),
      velocity: None,
    };
    assert!(bad_satellites.validate().is_err());
  }

  #[test]
  fn a_nan_coordinate_is_rejected_rather_than_passing_a_range_check() {
    // Every comparison against NaN is false, so a naive range test would let
    // it through and render the literal "NaN".
    let verb = Verb::GeoFix {
      longitude: f64::NAN,
      latitude: 0.0,
      altitude: None,
      satellites: None,
      velocity: None,
    };
    assert!(verb.validate().is_err());

    let infinite_altitude = Verb::GeoFix {
      longitude: 0.0,
      latitude: 0.0,
      altitude: Some(f64::INFINITY),
      satellites: None,
      velocity: None,
    };
    assert!(infinite_altitude.validate().is_err());
  }

  #[test]
  fn geo_nmea_takes_only_the_two_supported_sentence_types() {
    let good = Verb::GeoNmea {
      sentence: "$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,".to_string(),
    };
    assert_eq!(good.validate(), Ok(()));
    assert!(good.render().starts_with("geo nmea $GPGGA,"));

    assert!(
      Verb::GeoNmea {
        sentence: "$GPGSV,3,1,11".to_string()
      }
      .validate()
      .is_err()
    );
  }

  // -- injection -------------------------------------------------------------

  /// The console is line based, so a newline in a body is a second command.
  #[test]
  fn a_newline_in_an_sms_body_is_refused() {
    let verb = Verb::SmsSend {
      sender: "+15555550100".to_string(),
      message: "hello\nkill".to_string(),
    };
    assert!(
      verb.validate().is_err(),
      "a newline in a body would smuggle a second console command"
    );
  }

  /// The console starts its line buffer again when it is full, so the tail of
  /// a long line would run as a second command.
  #[test]
  fn a_line_longer_than_the_console_buffer_is_refused() {
    let body = format!("{}kill", "a".repeat(super::MAX_LINE_BYTES));
    let sms = Verb::SmsSend {
      sender: "+15555550100".to_string(),
      message: body.clone(),
    };
    let error = sms.validate().expect_err("too long");
    assert!(error.contains("sms"), "{error}");
    assert!(Verb::EventText { message: body }.validate().is_err());

    let fits = Verb::EventText {
      message: "a".repeat(super::MAX_LINE_BYTES - "event text ".len()),
    };
    assert_eq!(fits.validate(), Ok(()));
  }

  #[test]
  fn a_carriage_return_in_typed_text_is_refused() {
    assert!(
      Verb::EventText {
        message: "one\r\npower ac off".to_string()
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn a_newline_is_refused_in_every_free_text_field() {
    let smuggled = "x\nkill";
    let cases: Vec<Verb> = vec![
      Verb::EventText {
        message: smuggled.to_string(),
      },
      Verb::SmsSend {
        sender: "+1555".to_string(),
        message: smuggled.to_string(),
      },
      Verb::SensorGet {
        name: smuggled.to_string(),
      },
      Verb::SensorSet {
        name: smuggled.to_string(),
        values: vec![1.0],
      },
      Verb::SnapshotSave {
        name: smuggled.to_string(),
      },
      Verb::SnapshotLoad {
        name: smuggled.to_string(),
      },
      Verb::SnapshotDelete {
        name: smuggled.to_string(),
      },
      Verb::SnapshotPath {
        name: smuggled.to_string(),
      },
      Verb::WifiAdd {
        ssid: smuggled.to_string(),
        password: None,
      },
      Verb::WifiBlock {
        ssid: smuggled.to_string(),
      },
      Verb::WifiUnblock {
        ssid: smuggled.to_string(),
      },
      Verb::ProxySet {
        url: smuggled.to_string(),
      },
      Verb::GeoNmea {
        sentence: format!("$GPGGA{smuggled}"),
      },
      Verb::NetworkCaptureStart {
        file: smuggled.to_string(),
      },
      Verb::ScreenrecordStart {
        file: format!("{smuggled}.webm"),
        options: RecordOptions::default(),
      },
      Verb::ScreenrecordScreenshot {
        directory: smuggled.to_string(),
        display: None,
      },
      Verb::EventCodes {
        event_type: smuggled.to_string(),
      },
      Verb::EventSend {
        events: vec![EventTriple {
          event_type: smuggled.to_string(),
          code: "BTN_A".to_string(),
          value: 1,
        }],
      },
    ];
    for verb in cases {
      assert!(
        verb.validate().is_err(),
        "{verb:?} let a newline through into a line-based protocol"
      );
    }
  }

  #[test]
  fn a_wifi_password_may_not_smuggle_a_command_either() {
    assert!(
      Verb::WifiAdd {
        ssid: "net".to_string(),
        password: Some("secret\nkill".to_string()),
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn a_phone_number_is_held_to_the_emulators_own_character_set() {
    // `KO: bad phone number format, use digits, # and + only`
    assert_eq!(
      Verb::GsmCall {
        number: "+15555550100".to_string()
      }
      .validate(),
      Ok(())
    );
    assert!(
      Verb::GsmCall {
        number: "555 0100".to_string()
      }
      .validate()
      .is_err()
    );
    assert!(
      Verb::GsmCall {
        number: "555-0100".to_string()
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn a_snapshot_name_may_not_escape_its_directory() {
    assert!(
      Verb::SnapshotSave {
        name: "../../etc".to_string()
      }
      .validate()
      .is_err()
    );
    assert!(
      Verb::SnapshotLoad {
        name: "a/b".to_string()
      }
      .validate()
      .is_err()
    );
    assert_eq!(
      Verb::SnapshotSave {
        name: "clean_boot".to_string()
      }
      .validate(),
      Ok(())
    );
  }

  #[test]
  fn an_argument_with_a_space_is_refused_where_the_console_would_split_it() {
    assert!(
      Verb::SensorGet {
        name: "acceleration sensor".to_string()
      }
      .validate()
      .is_err()
    );
    assert!(
      Verb::NetworkCaptureStart {
        file: "/tmp/my capture.pcap".to_string()
      }
      .validate()
      .is_err()
    );
  }

  // -- battery ---------------------------------------------------------------

  #[test]
  fn power_renders_every_documented_subcommand() {
    assert_eq!(Verb::PowerDisplay.render(), "power display");
    assert_eq!(Verb::PowerAc { on: true }.render(), "power ac on");
    assert_eq!(Verb::PowerAc { on: false }.render(), "power ac off");
    assert_eq!(
      Verb::PowerPresent { present: true }.render(),
      "power present true"
    );
    assert_eq!(
      Verb::PowerPresent { present: false }.render(),
      "power present false"
    );
    assert_eq!(
      Verb::PowerCapacity { percent: 42 }.render(),
      "power capacity 42"
    );
  }

  /// `status unknown|charging|discharging|not-charging|full`
  #[test]
  fn every_battery_status_matches_the_usage_string() {
    let expected = [
      (BatteryStatus::Unknown, "power status unknown"),
      (BatteryStatus::Charging, "power status charging"),
      (BatteryStatus::Discharging, "power status discharging"),
      (BatteryStatus::NotCharging, "power status not-charging"),
      (BatteryStatus::Full, "power status full"),
    ];
    for (status, line) in expected {
      assert_eq!(Verb::PowerStatus { status }.render(), line);
    }
  }

  /// `health unknown|good|overheat|dead|overvoltage|failure`
  #[test]
  fn every_battery_health_matches_the_usage_string() {
    let expected = [
      (BatteryHealth::Unknown, "power health unknown"),
      (BatteryHealth::Good, "power health good"),
      (BatteryHealth::Overheat, "power health overheat"),
      (BatteryHealth::Dead, "power health dead"),
      (BatteryHealth::Overvoltage, "power health overvoltage"),
      (BatteryHealth::Failure, "power health failure"),
    ];
    for (health, line) in expected {
      assert_eq!(Verb::PowerHealth { health }.render(), line);
    }
  }

  #[test]
  fn battery_capacity_is_bounded_at_a_hundred() {
    assert_eq!(Verb::PowerCapacity { percent: 100 }.validate(), Ok(()));
    assert_eq!(Verb::PowerCapacity { percent: 0 }.validate(), Ok(()));
    assert!(Verb::PowerCapacity { percent: 101 }.validate().is_err());
  }

  // -- network ---------------------------------------------------------------

  #[test]
  fn network_speed_renders_profiles_and_both_numeric_forms() {
    assert_eq!(
      Verb::NetworkSpeed {
        speed: NetworkSpeed::Profile {
          name: NetworkProfile::Lte
        }
      }
      .render(),
      "network speed lte"
    );
    assert_eq!(
      Verb::NetworkSpeed {
        speed: NetworkSpeed::Profile {
          name: NetworkProfile::FiveG
        }
      }
      .render(),
      "network speed 5g"
    );
    assert_eq!(
      Verb::NetworkSpeed {
        speed: NetworkSpeed::Symmetric { kbits: 512 }
      }
      .render(),
      "network speed 512"
    );
    assert_eq!(
      Verb::NetworkSpeed {
        speed: NetworkSpeed::Asymmetric {
          up: 128,
          down: 1024
        }
      }
      .render(),
      "network speed 128:1024"
    );
  }

  #[test]
  fn every_network_profile_name_is_the_one_in_the_binary() {
    let expected = [
      (NetworkProfile::Gsm, "gsm"),
      (NetworkProfile::Hscsd, "hscsd"),
      (NetworkProfile::Gprs, "gprs"),
      (NetworkProfile::Edge, "edge"),
      (NetworkProfile::Umts, "umts"),
      (NetworkProfile::Hsdpa, "hsdpa"),
      (NetworkProfile::Lte, "lte"),
      (NetworkProfile::FiveG, "5g"),
      (NetworkProfile::Evdo, "evdo"),
      (NetworkProfile::Full, "full"),
    ];
    for (profile, name) in expected {
      assert_eq!(
        Verb::NetworkSpeed {
          speed: NetworkSpeed::Profile { name: profile }
        }
        .render(),
        format!("network speed {name}")
      );
    }
  }

  /// The delay pair is `<min>:<max>`, which is not the speed pair.
  #[test]
  fn network_delay_renders_a_min_max_pair() {
    assert_eq!(
      Verb::NetworkDelay {
        delay: NetworkDelay::Range { min: 40, max: 200 }
      }
      .render(),
      "network delay 40:200"
    );
    assert_eq!(
      Verb::NetworkDelay {
        delay: NetworkDelay::Fixed { millis: 150 }
      }
      .render(),
      "network delay 150"
    );
    assert_eq!(
      Verb::NetworkDelay {
        delay: NetworkDelay::Profile {
          name: DelayProfile::None
        }
      }
      .render(),
      "network delay none"
    );
  }

  #[test]
  fn an_inverted_latency_range_is_refused() {
    assert!(
      Verb::NetworkDelay {
        delay: NetworkDelay::Range { min: 200, max: 40 }
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn network_capture_matches_its_help_text() {
    assert_eq!(
      Verb::NetworkCaptureStart {
        file: "/tmp/emufleet.pcap".to_string()
      }
      .render(),
      "network capture start /tmp/emufleet.pcap"
    );
    assert_eq!(Verb::NetworkCaptureStop.render(), "network capture stop");
    assert_eq!(Verb::NetworkStatus.render(), "network status");
  }

  // -- radio -----------------------------------------------------------------

  #[test]
  fn gsm_call_control_renders_each_verb() {
    let number = "+15555550100".to_string();
    assert_eq!(
      Verb::GsmCall {
        number: number.clone()
      }
      .render(),
      "gsm call +15555550100"
    );
    assert_eq!(
      Verb::GsmAccept {
        number: number.clone()
      }
      .render(),
      "gsm accept +15555550100"
    );
    assert_eq!(
      Verb::GsmCancel {
        number: number.clone()
      }
      .render(),
      "gsm cancel +15555550100"
    );
    assert_eq!(
      Verb::GsmBusy {
        number: number.clone()
      }
      .render(),
      "gsm busy +15555550100"
    );
    assert_eq!(Verb::GsmHold { number }.render(), "gsm hold +15555550100");
    assert_eq!(Verb::GsmList.render(), "gsm list");
    assert_eq!(Verb::GsmStatus.render(), "gsm status");
  }

  #[test]
  fn every_gsm_state_renders_for_both_data_and_voice() {
    let expected = [
      (GsmState::Unregistered, "unregistered"),
      (GsmState::Home, "home"),
      (GsmState::Roaming, "roaming"),
      (GsmState::Searching, "searching"),
      (GsmState::Denied, "denied"),
      (GsmState::Off, "off"),
      (GsmState::On, "on"),
    ];
    for (state, name) in expected {
      assert_eq!(Verb::GsmData { state }.render(), format!("gsm data {name}"));
      assert_eq!(
        Verb::GsmVoice { state }.render(),
        format!("gsm voice {name}")
      );
    }
  }

  /// `'gsm signal <rssi> [<ber>]'`, `rssi range is 0..31 and 99 for unknown`.
  #[test]
  fn gsm_signal_takes_an_optional_error_rate_and_enforces_both_ranges() {
    assert_eq!(
      Verb::GsmSignal {
        rssi: 20,
        ber: None
      }
      .render(),
      "gsm signal 20"
    );
    assert_eq!(
      Verb::GsmSignal {
        rssi: 20,
        ber: Some(3)
      }
      .render(),
      "gsm signal 20 3"
    );
    assert_eq!(
      Verb::GsmSignal {
        rssi: 99,
        ber: Some(99)
      }
      .validate(),
      Ok(()),
      "99 is the documented 'unknown' for both"
    );
    assert!(
      Verb::GsmSignal {
        rssi: 32,
        ber: None
      }
      .validate()
      .is_err()
    );
    assert!(
      Verb::GsmSignal {
        rssi: 0,
        ber: Some(8)
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn gsm_signal_profile_is_bounded_at_four() {
    assert_eq!(
      Verb::GsmSignalProfile { strength: 4 }.render(),
      "gsm signal-profile 4"
    );
    assert!(Verb::GsmSignalProfile { strength: 5 }.validate().is_err());
  }

  #[test]
  fn gsm_meter_renders_on_and_off() {
    assert_eq!(Verb::GsmMeter { on: true }.render(), "gsm meter on");
    assert_eq!(Verb::GsmMeter { on: false }.render(), "gsm meter off");
  }

  // -- messaging -------------------------------------------------------------

  #[test]
  fn sms_send_keeps_the_body_as_one_trailing_argument() {
    let verb = Verb::SmsSend {
      sender: "+15555550100".to_string(),
      message: "your code is 123456".to_string(),
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(
      verb.render(),
      "sms send +15555550100 your code is 123456",
      "the body is the last argument, so its spaces are unambiguous"
    );
  }

  #[test]
  fn an_sms_pdu_must_be_even_length_hex() {
    assert_eq!(
      Verb::SmsPdu {
        hex: "0011000B91".to_string()
      }
      .render(),
      "sms pdu 0011000B91"
    );
    assert!(
      Verb::SmsPdu {
        hex: "00110".to_string()
      }
      .validate()
      .is_err()
    );
    assert!(
      Verb::SmsPdu {
        hex: "zzzz".to_string()
      }
      .validate()
      .is_err()
    );
  }

  // -- sensors ---------------------------------------------------------------

  /// `'set <sensorname> <value-a>[:<value-b>[:<value-c>]]'`
  #[test]
  fn sensor_set_joins_its_values_with_colons() {
    let verb = Verb::SensorSet {
      name: "acceleration".to_string(),
      values: vec![0.0, 9.81, 0.0],
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(verb.render(), "sensor set acceleration 0:9.81:0");
  }

  #[test]
  fn sensor_set_needs_at_least_one_value() {
    assert!(
      Verb::SensorSet {
        name: "acceleration".to_string(),
        values: vec![],
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn sensor_reads_render_plainly() {
    assert_eq!(Verb::SensorStatus.render(), "sensor status");
    assert_eq!(
      Verb::SensorGet {
        name: "magnetic-field".to_string()
      }
      .render(),
      "sensor get magnetic-field"
    );
  }

  // -- screen ----------------------------------------------------------------

  #[test]
  fn screen_verbs_take_no_arguments_they_do_not_have() {
    assert_eq!(Verb::Rotate.render(), "rotate");
    assert_eq!(Verb::Fold.render(), "fold");
    assert_eq!(Verb::Unfold.render(), "unfold");
  }

  /// `1: closed 2: half-opened 3: opened 4: flipped 5: tent`
  #[test]
  fn every_posture_renders_its_documented_id() {
    let expected = [
      (Posture::Closed, 1),
      (Posture::HalfOpened, 2),
      (Posture::Opened, 3),
      (Posture::Flipped, 4),
      (Posture::Tent, 5),
    ];
    for (posture, id) in expected {
      assert_eq!(
        Verb::SetPosture { posture }.render(),
        format!("posture {id}")
      );
    }
  }

  // -- redirection -----------------------------------------------------------

  /// `redir add <protocol>:<host-port>:<guest-port>`
  #[test]
  fn redir_renders_the_colon_separated_triple_and_pair() {
    assert_eq!(
      Verb::RedirAdd {
        family: IpFamily::V4,
        protocol: RedirProtocol::Tcp,
        host_port: 5000,
        guest_port: 6000,
      }
      .render(),
      "redir add tcp:5000:6000"
    );
    assert_eq!(
      Verb::RedirDel {
        family: IpFamily::V4,
        protocol: RedirProtocol::Udp,
        host_port: 5000,
      }
      .render(),
      "redir del udp:5000"
    );
    assert_eq!(Verb::RedirList.render(), "redir list");
  }

  #[test]
  fn the_ipv6_redirection_verbs_are_separate_subcommands() {
    assert_eq!(
      Verb::RedirAdd {
        family: IpFamily::V6,
        protocol: RedirProtocol::Tcp,
        host_port: 5000,
        guest_port: 6000,
      }
      .render(),
      "redir add-ipv6 tcp:5000:6000"
    );
    assert_eq!(
      Verb::RedirDel {
        family: IpFamily::V6,
        protocol: RedirProtocol::Tcp,
        host_port: 5000,
      }
      .render(),
      "redir del-ipv6 tcp:5000"
    );
  }

  #[test]
  fn port_zero_is_not_a_redirection() {
    assert!(
      Verb::RedirAdd {
        family: IpFamily::V4,
        protocol: RedirProtocol::Tcp,
        host_port: 0,
        guest_port: 6000,
      }
      .validate()
      .is_err()
    );
  }

  // -- snapshots -------------------------------------------------------------

  #[test]
  fn every_snapshot_verb_renders_under_avd_snapshot() {
    assert_eq!(Verb::SnapshotList.render(), "avd snapshot list");
    assert_eq!(
      Verb::SnapshotSave {
        name: "clean".to_string()
      }
      .render(),
      "avd snapshot save clean"
    );
    assert_eq!(
      Verb::SnapshotLoad {
        name: "clean".to_string()
      }
      .render(),
      "avd snapshot load clean"
    );
    assert_eq!(
      Verb::SnapshotDelete {
        name: "clean".to_string()
      }
      .render(),
      "avd snapshot del clean"
    );
    assert_eq!(Verb::SnapshotGet.render(), "avd snapshot get");
    assert_eq!(Verb::SnapshotsPath.render(), "avd snapshotspath");
    assert_eq!(
      Verb::SnapshotPath {
        name: "default_boot".to_string()
      }
      .render(),
      "avd snapshotpath default_boot"
    );
  }

  /// `<auto-save> value of 0: deactivate auto-save`, `1: activate`.
  #[test]
  fn snapshot_remap_renders_a_zero_or_one_not_a_boolean_word() {
    assert_eq!(
      Verb::SnapshotRemap { auto_save: false }.render(),
      "avd snapshot remap 0"
    );
    assert_eq!(
      Verb::SnapshotRemap { auto_save: true }.render(),
      "avd snapshot remap 1"
    );
  }

  #[test]
  fn avd_identity_verbs_render() {
    assert_eq!(Verb::AvdName.render(), "avd name");
    assert_eq!(Verb::AvdStatus.render(), "avd status");
    assert_eq!(Verb::AvdId.render(), "avd id");
    assert_eq!(Verb::AvdPath.render(), "avd path");
    assert_eq!(Verb::AvdWindowType.render(), "avd windowtype");
    assert_eq!(Verb::AvdPause.render(), "avd pause");
    assert_eq!(Verb::AvdResume.render(), "avd resume");
  }

  // -- fingerprint -----------------------------------------------------------

  #[test]
  fn finger_verbs_render() {
    assert_eq!(
      Verb::FingerTouch { finger_id: 1 }.render(),
      "finger touch 1"
    );
    assert_eq!(Verb::FingerRemove.render(), "finger remove");
    assert!(Verb::FingerTouch { finger_id: 0 }.validate().is_err());
  }

  // -- input -----------------------------------------------------------------

  /// `'event mouse <x> <y> <device> <buttonstate>'`, `0 = touch screen`.
  #[test]
  fn event_mouse_renders_four_integers_in_order() {
    assert_eq!(
      Verb::EventMouse {
        x: 540,
        y: 1200,
        device: PointerDevice::TouchScreen,
        button_state: 1,
      }
      .render(),
      "event mouse 540 1200 0 1"
    );
    assert_eq!(
      Verb::EventMouse {
        x: 0,
        y: 0,
        device: PointerDevice::Trackball,
        button_state: 16,
      }
      .render(),
      "event mouse 0 0 1 16"
    );
  }

  #[test]
  fn event_send_joins_triples_with_spaces() {
    let verb = Verb::EventSend {
      events: vec![
        EventTriple {
          event_type: "EV_KEY".to_string(),
          code: "KEY_A".to_string(),
          value: 1,
        },
        EventTriple {
          event_type: "EV_KEY".to_string(),
          code: "KEY_A".to_string(),
          value: 0,
        },
      ],
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(verb.render(), "event send EV_KEY:KEY_A:1 EV_KEY:KEY_A:0");
  }

  #[test]
  fn event_send_needs_at_least_one_triple() {
    assert!(Verb::EventSend { events: vec![] }.validate().is_err());
  }

  #[test]
  fn a_colon_inside_a_triple_field_is_refused() {
    assert!(
      Verb::EventSend {
        events: vec![EventTriple {
          event_type: "EV:KEY".to_string(),
          code: "KEY_A".to_string(),
          value: 1,
        }],
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn event_text_keeps_its_message_whole_and_allows_literal_escapes() {
    // A literal backslash-n is the escape the console documents; a *real*
    // newline is the one that would end the command.
    let verb = Verb::EventText {
      message: r"hello\nworld".to_string(),
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(verb.render(), r"event text hello\nworld");
  }

  #[test]
  fn event_discovery_verbs_render() {
    assert_eq!(Verb::EventTypes.render(), "event types");
    assert_eq!(
      Verb::EventCodes {
        event_type: "EV_KEY".to_string()
      }
      .render(),
      "event codes EV_KEY"
    );
  }

  // -- recording -------------------------------------------------------------

  #[test]
  fn screenrecord_start_puts_options_before_the_filename() {
    let verb = Verb::ScreenrecordStart {
      file: "/tmp/run.webm".to_string(),
      options: RecordOptions {
        width: Some(1280),
        height: Some(720),
        bit_rate: Some(4_000_000),
        time_limit: Some(60),
        fps: Some(30),
        display: Some(0),
      },
    };
    assert_eq!(verb.validate(), Ok(()));
    assert_eq!(
      verb.render(),
      "screenrecord start --size 1280x720 --bit-rate 4000000 --time-limit 60 --fps 30 --display 0 /tmp/run.webm"
    );
  }

  #[test]
  fn screenrecord_start_with_no_options_is_just_the_filename() {
    assert_eq!(
      Verb::ScreenrecordStart {
        file: "/tmp/run.webm".to_string(),
        options: RecordOptions::default(),
      }
      .render(),
      "screenrecord start /tmp/run.webm"
    );
  }

  /// `KO: file must have a .webm extension`
  #[test]
  fn a_recording_file_must_be_webm() {
    assert!(
      Verb::ScreenrecordStart {
        file: "/tmp/run.mp4".to_string(),
        options: RecordOptions::default(),
      }
      .validate()
      .is_err()
    );
  }

  #[test]
  fn recording_options_are_held_to_their_documented_ranges() {
    let with = |options| Verb::ScreenrecordStart {
      file: "/tmp/run.webm".to_string(),
      options,
    };
    // `Default/maximum is 180.`
    assert!(
      with(RecordOptions {
        time_limit: Some(181),
        ..RecordOptions::default()
      })
      .validate()
      .is_err()
    );
    // `maximum is 60 fps`
    assert!(
      with(RecordOptions {
        fps: Some(61),
        ..RecordOptions::default()
      })
      .validate()
      .is_err()
    );
    // `KO: Invalid size %ux%u, width and height may not be zero`
    assert!(
      with(RecordOptions {
        width: Some(0),
        height: Some(720),
        ..RecordOptions::default()
      })
      .validate()
      .is_err()
    );
    // `--size WIDTHxHEIGHT` is one flag; half of it cannot be rendered.
    assert!(
      with(RecordOptions {
        width: Some(1280),
        height: None,
        ..RecordOptions::default()
      })
      .validate()
      .is_err()
    );
  }

  #[test]
  fn screenrecord_stop_screenshot_and_webrtc_render() {
    assert_eq!(Verb::ScreenrecordStop.render(), "screenrecord stop");
    assert_eq!(
      Verb::ScreenrecordScreenshot {
        directory: "/tmp/shots".to_string(),
        display: None,
      }
      .render(),
      "screenrecord screenshot /tmp/shots"
    );
    assert_eq!(
      Verb::ScreenrecordScreenshot {
        directory: "/tmp/shots".to_string(),
        display: Some(1),
      }
      .render(),
      "screenrecord screenshot --display 1 /tmp/shots"
    );
    assert_eq!(
      Verb::ScreenrecordWebrtc {
        start: true,
        fps: Some(30)
      }
      .render(),
      "screenrecord webrtc start 30"
    );
    assert_eq!(
      Verb::ScreenrecordWebrtc {
        start: false,
        fps: None
      }
      .render(),
      "screenrecord webrtc stop"
    );
  }

  // -- wifi, proxy, phone number ---------------------------------------------

  #[test]
  fn wifi_renders_with_and_without_a_password() {
    assert_eq!(
      Verb::WifiAdd {
        ssid: "AndroidWifi".to_string(),
        password: None,
      }
      .render(),
      "wifi add AndroidWifi"
    );
    assert_eq!(
      Verb::WifiAdd {
        ssid: "AndroidWifi".to_string(),
        password: Some("hunter2".to_string()),
      }
      .render(),
      "wifi add AndroidWifi hunter2"
    );
    assert_eq!(
      Verb::WifiBlock {
        ssid: "AndroidWifi".to_string()
      }
      .render(),
      "wifi block AndroidWifi"
    );
    assert_eq!(
      Verb::WifiUnblock {
        ssid: "AndroidWifi".to_string()
      }
      .render(),
      "wifi unblock AndroidWifi"
    );
  }

  #[test]
  fn proxy_renders_set_and_clear() {
    assert_eq!(
      Verb::ProxySet {
        url: "http://user:pass@10.0.0.5:8080".to_string()
      }
      .render(),
      "proxy set http://user:pass@10.0.0.5:8080"
    );
    assert_eq!(Verb::ProxyClear.render(), "proxy clear");
  }

  #[test]
  fn phonenumber_renders_and_is_format_checked() {
    assert_eq!(
      Verb::PhoneNumber {
        number: "15555550100".to_string()
      }
      .render(),
      "phonenumber 15555550100"
    );
    assert!(
      Verb::PhoneNumber {
        number: "not a number".to_string()
      }
      .validate()
      .is_err()
    );
  }

  /// The exact JSON the frontend sends. This is the contract mirrored in
  /// `src/types/console.ts`; a serde rename on either side breaks a feature at
  /// runtime with a deserialize error the user sees as "invalid args", so the
  /// shapes are pinned here rather than trusted.
  #[test]
  fn the_wire_shape_is_the_one_the_frontend_types_mirror() {
    let cases: Vec<(Verb, &str)> = vec![
      (Verb::Ping, r#"{"kind":"ping"}"#),
      (
        Verb::PowerStatus {
          status: BatteryStatus::NotCharging,
        },
        r#"{"kind":"powerStatus","status":"not-charging"}"#,
      ),
      (
        Verb::EventMouse {
          x: 1,
          y: 2,
          device: PointerDevice::TouchScreen,
          button_state: 4,
        },
        r#"{"kind":"eventMouse","x":1,"y":2,"device":"touchScreen","buttonState":4}"#,
      ),
      (
        Verb::RedirAdd {
          family: IpFamily::V6,
          protocol: RedirProtocol::Udp,
          host_port: 1,
          guest_port: 2,
        },
        r#"{"kind":"redirAdd","family":"v6","protocol":"udp","hostPort":1,"guestPort":2}"#,
      ),
      (
        Verb::SnapshotRemap { auto_save: true },
        r#"{"kind":"snapshotRemap","autoSave":true}"#,
      ),
      (
        Verb::NetworkSpeed {
          speed: NetworkSpeed::Asymmetric { up: 1, down: 2 },
        },
        r#"{"kind":"networkSpeed","speed":{"kind":"asymmetric","up":1,"down":2}}"#,
      ),
      (
        Verb::NetworkSpeed {
          speed: NetworkSpeed::Profile {
            name: NetworkProfile::FiveG,
          },
        },
        r#"{"kind":"networkSpeed","speed":{"kind":"profile","name":"5g"}}"#,
      ),
      (
        Verb::SetPosture {
          posture: Posture::HalfOpened,
        },
        r#"{"kind":"setPosture","posture":"half-opened"}"#,
      ),
      (
        Verb::EventSend {
          events: vec![EventTriple {
            event_type: "EV_KEY".to_string(),
            code: "KEY_A".to_string(),
            value: 1,
          }],
        },
        r#"{"kind":"eventSend","events":[{"eventType":"EV_KEY","code":"KEY_A","value":1}]}"#,
      ),
      (
        Verb::EventCodes {
          event_type: "EV_KEY".to_string(),
        },
        r#"{"kind":"eventCodes","eventType":"EV_KEY"}"#,
      ),
      (
        Verb::FingerTouch { finger_id: 2 },
        r#"{"kind":"fingerTouch","fingerId":2}"#,
      ),
    ];
    for (verb, expected) in cases {
      assert_eq!(
        serde_json::to_string(&verb).expect("serialize"),
        expected,
        "the wire shape of {verb:?} changed"
      );
    }
  }

  #[test]
  fn ping_renders() {
    assert_eq!(Verb::Ping.render(), "ping");
  }

  // -- cross-cutting ---------------------------------------------------------

  /// Every rendered line must be exactly one line, or the framing breaks.
  #[test]
  fn no_verb_ever_renders_more_than_one_line() {
    for verb in sample_of_every_area() {
      let rendered = verb.render();
      assert!(
        !rendered.contains('\n') && !rendered.contains('\r'),
        "{verb:?} rendered a multi-line command: {rendered:?}"
      );
      assert!(
        !rendered.is_empty(),
        "{verb:?} rendered an empty command line"
      );
    }
  }

  /// The first word of every rendered line has to be the word capability
  /// discovery will look for, or a supported verb reads as unsupported.
  #[test]
  fn top_level_always_matches_the_first_rendered_word() {
    for verb in sample_of_every_area() {
      let rendered = verb.render();
      let first = rendered.split(' ').next().unwrap_or_default();
      assert_eq!(
        first,
        verb.top_level(),
        "{verb:?} reports a top-level verb its rendering does not start with"
      );
    }
  }

  #[test]
  fn every_sample_verb_validates() {
    for verb in sample_of_every_area() {
      assert_eq!(
        verb.validate(),
        Ok(()),
        "{verb:?} failed its own validation"
      );
    }
  }

  /// A verb round-trips through the wire format the frontend sends, so a
  /// rename on either side is caught here rather than at runtime.
  #[test]
  fn a_verb_round_trips_through_its_tagged_json() {
    let verb = Verb::GeoFix {
      longitude: -0.1276,
      latitude: 51.5072,
      altitude: Some(11.0),
      satellites: Some(8),
      velocity: None,
    };
    let json = serde_json::to_string(&verb).expect("serialize");
    assert!(
      json.contains("\"kind\":\"geoFix\""),
      "unexpected tag in {json}"
    );
    let back: Verb = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, verb);
  }

  #[test]
  fn recording_options_default_when_the_frontend_omits_them() {
    let verb: Verb =
      serde_json::from_str(r#"{"kind":"screenrecordStart","file":"/tmp/a.webm"}"#).expect("parse");
    assert_eq!(verb.render(), "screenrecord start /tmp/a.webm");
  }

  /// One verb from every top-level area, used by the cross-cutting tests.
  pub(crate) fn sample_of_every_area() -> Vec<Verb> {
    vec![
      Verb::Ping,
      Verb::AvdName,
      Verb::AvdStatus,
      Verb::AvdId,
      Verb::AvdPath,
      Verb::AvdWindowType,
      Verb::AvdPause,
      Verb::AvdResume,
      Verb::GeoFix {
        longitude: 1.0,
        latitude: 2.0,
        altitude: None,
        satellites: None,
        velocity: None,
      },
      Verb::GeoNmea {
        sentence: "$GPRMC,081836,A,3751.65,S,14507.36,E".to_string(),
      },
      Verb::PowerDisplay,
      Verb::PowerAc { on: true },
      Verb::PowerStatus {
        status: BatteryStatus::Full,
      },
      Verb::PowerPresent { present: true },
      Verb::PowerHealth {
        health: BatteryHealth::Good,
      },
      Verb::PowerCapacity { percent: 55 },
      Verb::NetworkStatus,
      Verb::NetworkSpeed {
        speed: NetworkSpeed::Profile {
          name: NetworkProfile::Lte,
        },
      },
      Verb::NetworkDelay {
        delay: NetworkDelay::Profile {
          name: DelayProfile::None,
        },
      },
      Verb::NetworkCaptureStart {
        file: "/tmp/a.pcap".to_string(),
      },
      Verb::NetworkCaptureStop,
      Verb::GsmList,
      Verb::GsmCall {
        number: "+15555550100".to_string(),
      },
      Verb::GsmAccept {
        number: "+15555550100".to_string(),
      },
      Verb::GsmCancel {
        number: "+15555550100".to_string(),
      },
      Verb::GsmBusy {
        number: "+15555550100".to_string(),
      },
      Verb::GsmHold {
        number: "+15555550100".to_string(),
      },
      Verb::GsmData {
        state: GsmState::Home,
      },
      Verb::GsmVoice {
        state: GsmState::Roaming,
      },
      Verb::GsmMeter { on: false },
      Verb::GsmSignal {
        rssi: 20,
        ber: Some(0),
      },
      Verb::GsmSignalProfile { strength: 3 },
      Verb::GsmStatus,
      Verb::SmsSend {
        sender: "+15555550100".to_string(),
        message: "hello there".to_string(),
      },
      Verb::SmsPdu {
        hex: "0011000B91".to_string(),
      },
      Verb::SensorStatus,
      Verb::SensorGet {
        name: "acceleration".to_string(),
      },
      Verb::SensorSet {
        name: "acceleration".to_string(),
        values: vec![0.0, 9.81, 0.0],
      },
      Verb::Rotate,
      Verb::Fold,
      Verb::Unfold,
      Verb::SetPosture {
        posture: Posture::Opened,
      },
      Verb::RedirList,
      Verb::RedirAdd {
        family: IpFamily::V4,
        protocol: RedirProtocol::Tcp,
        host_port: 5000,
        guest_port: 6000,
      },
      Verb::RedirDel {
        family: IpFamily::V6,
        protocol: RedirProtocol::Udp,
        host_port: 5000,
      },
      Verb::SnapshotList,
      Verb::SnapshotSave {
        name: "clean".to_string(),
      },
      Verb::SnapshotLoad {
        name: "clean".to_string(),
      },
      Verb::SnapshotDelete {
        name: "clean".to_string(),
      },
      Verb::SnapshotGet,
      Verb::SnapshotRemap { auto_save: false },
      Verb::SnapshotsPath,
      Verb::SnapshotPath {
        name: "default_boot".to_string(),
      },
      Verb::FingerTouch { finger_id: 1 },
      Verb::FingerRemove,
      Verb::EventText {
        message: "hello".to_string(),
      },
      Verb::EventSend {
        events: vec![EventTriple {
          event_type: "EV_KEY".to_string(),
          code: "KEY_A".to_string(),
          value: 1,
        }],
      },
      Verb::EventMouse {
        x: 1,
        y: 2,
        device: PointerDevice::TouchScreen,
        button_state: 0,
      },
      Verb::EventTypes,
      Verb::EventCodes {
        event_type: "EV_KEY".to_string(),
      },
      Verb::ScreenrecordStart {
        file: "/tmp/a.webm".to_string(),
        options: RecordOptions::default(),
      },
      Verb::ScreenrecordStop,
      Verb::ScreenrecordScreenshot {
        directory: "/tmp".to_string(),
        display: None,
      },
      Verb::ScreenrecordWebrtc {
        start: true,
        fps: None,
      },
      Verb::WifiAdd {
        ssid: "AndroidWifi".to_string(),
        password: None,
      },
      Verb::WifiBlock {
        ssid: "AndroidWifi".to_string(),
      },
      Verb::WifiUnblock {
        ssid: "AndroidWifi".to_string(),
      },
      Verb::ProxySet {
        url: "10.0.0.5:8080".to_string(),
      },
      Verb::ProxyClear,
      // `cdma`, `physics` and `icebox` were absent from this fixture, so the
      // cross-cutting tests that walk it — the top-level-word check here and
      // `the_assumed_set_covers_every_verb_the_typed_surface_can_render` in
      // `capability.rs` — never touched them, and the assumed capability set
      // was missing all three without any test noticing.
      Verb::CdmaSubscriptionSource {
        source: CdmaSource::Nv,
      },
      Verb::CdmaPrlVersion { version: 5 },
      Verb::PhysicsRecordGroundTruth {
        path: "/tmp/ground-truth.txt".to_string(),
      },
      Verb::PhysicsStop,
      Verb::IceboxTrack {
        pid: 931,
        max_snapshots: None,
      },
      Verb::PhoneNumber {
        number: "15555550100".to_string(),
      },
    ]
  }
}
