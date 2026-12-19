//! Networking tools: port mappings, proxy, DNS and packet capture.
//!
//! Everything here was checked against the binaries on the machine that built
//! it — emulator **36.2.12.0** and **platform-tools 36.0.0** — against a live
//! emulator, not against documentation. Where a check contradicted what this
//! module was originally asked to assume, the check won and the contradiction
//! is written down beside the code.
//!
//! # The four things this module does, and when each takes effect
//!
//! | | how it reaches the device | takes effect |
//! |---|---|---|
//! | [`redirect`] | `redir` on the console, or `adb forward` / `adb reverse` | at once |
//! | proxy ([`proxy`]) | `proxy set` on the console, `-http-proxy` at launch | at once, and again at launch |
//!
//! The proxy row is now [`crate::egress`]'s: a routed device gets its local
//! gateway as its proxy. This module keeps the grammar ([`proxy::ProxyConfig`])
//! and reads the old per-device proxy once, so it can move into the routes.
//! | DNS ([`proxy::DnsServers`]) | `-dns-server` at launch | **next start only** |
//! | capture ([`capture`]) | `network capture` on the console, or `-tcpdump` at launch | at once, or next start |
//!
//! Two of those rows correct the brief this module was written from.
//!
//! * **Packet capture is not launch-only.** `emulator -help-tcpdump` points at
//!   `network capture start`/`stop`, the verbs are in this build's command
//!   table, and a live capture taken through them produced a real libpcap file
//!   with no restart. `-tcpdump` still matters, because it is the only way to
//!   capture the boot itself, but telling a user they must restart to capture
//!   anything would be wrong. See [`capture`].
//! * **DNS really is launch-only.** There is no console verb for it, so a
//!   saved DNS setting genuinely cannot apply until the device restarts, and
//!   the UI copy says so rather than appearing to succeed.
//!
//! # Wi-Fi, measured rather than assumed
//!
//! The brief warned that an earlier reader got the `advancedFeatures.ini`
//! flags wrong "in both directions". They are therefore read at runtime
//! through [`crate::hostcheck::features`], which hardcodes no default, and the
//! relationship between a flag and a console verb was established by
//! experiment rather than by inference. See [`WifiSupport`].
//!
//! # Host ports are checked before anything is asked to bind one
//!
//! The emulator's refusals are unhelpful and, in one case, actively
//! misleading: `redir add tcp:80:8080` answers "port probably used by another
//! program on host" when nothing is using port 80. [`classify_host_port`] and
//! [`probe_host_port`] run first so the user gets a sentence naming the port
//! and the real reason.

pub mod capture;
pub mod proxy;
pub mod redirect;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use crate::adb::AdbError;
use crate::console::verb::{IpFamily, RedirProtocol};
use crate::console::{ConsoleError, ConsoleErrorKind};
use crate::hostcheck::features::EmulatorFeatures;
use crate::runtime::port_pool;

use capture::{CaptureFile, LiveCapture};
use proxy::{DnsServers, ProxyConfig};
use redirect::MappingKind;

/// The file the per-device network settings live in, under the config dir.
pub const SETTINGS_FILE: &str = "network.json";

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// What went wrong, in a form the UI can branch on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NetErrorKind {
  /// The request was refused here, before any tool was run.
  Invalid,
  /// A host port cannot be used. `port` names it.
  PortConflict,
  /// The device is not in the catalog, or is not running.
  DeviceUnavailable,
  /// The emulator console refused, or could not be reached.
  Console,
  /// `adb` refused.
  Adb,
  /// The thing asked for does not exist on this emulator build.
  Unsupported,
  /// The mapping or setting being removed was not there.
  NotFound,
  /// The setting could not be saved.
  Storage,
}

/// A failure with a sentence worth showing.
///
/// Every message names what was attempted, which port or device it concerned,
/// and what the tool said. "Failed" is never one of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetError {
  pub kind: NetErrorKind,
  pub message: String,
  /// The host port at issue, when the failure was about one. Structured so the
  /// UI can highlight the field instead of parsing the sentence.
  #[serde(skip_serializing_if = "Option::is_none")]
  pub port: Option<u16>,
}

impl NetError {
  pub fn new(kind: NetErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
      port: None,
    }
  }

  /// A host port failure, carrying the port for the UI.
  pub fn conflict(port: u16, message: impl Into<String>) -> Self {
    Self {
      kind: NetErrorKind::PortConflict,
      message: message.into(),
      port: Some(port),
    }
  }

  /// Carry a console failure through, keeping the emulator's own words.
  ///
  /// A missing verb becomes [`NetErrorKind::Unsupported`] rather than a bare
  /// refusal, because that is the one a UI should answer by disabling a
  /// control instead of showing an error.
  pub fn from_console(error: ConsoleError) -> Self {
    let kind = match error.kind {
      ConsoleErrorKind::Unsupported => NetErrorKind::Unsupported,
      ConsoleErrorKind::Invalid => NetErrorKind::Invalid,
      _ => NetErrorKind::Console,
    };
    Self::new(kind, error.message)
  }
}

impl From<AdbError> for NetError {
  fn from(error: AdbError) -> Self {
    Self::new(NetErrorKind::Adb, error.to_string())
  }
}

impl From<ConsoleError> for NetError {
  fn from(error: ConsoleError) -> Self {
    Self::from_console(error)
  }
}

impl std::fmt::Display for NetError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for NetError {}

// ---------------------------------------------------------------------------
// Host port rules
// ---------------------------------------------------------------------------

/// Why a host port cannot be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PortIssue {
  /// Port 0. The emulator accepts it and binds nothing.
  NotARealPort,
  /// Below 1024, which needs privileges the emulator does not have.
  Privileged,
  /// Inside the range this app hands out to emulators. Free right now, and
  /// taken by the next device that starts.
  FleetReserved,
  /// Something is listening on it.
  InUse,
}

impl PortIssue {
  /// The sentence to show, naming the port and the real reason.
  pub fn message(self, port: u16, protocol: Option<RedirProtocol>) -> String {
    let proto = match protocol {
      Some(RedirProtocol::Tcp) => "TCP ",
      Some(RedirProtocol::Udp) => "UDP ",
      None => "",
    };
    match self {
      Self::NotARealPort => {
        "Port 0 is not a real port. Pick a port between 1024 and 65535, for example 8080."
          .to_string()
      }
      Self::Privileged => format!(
        "Port {port} is below 1024, and only programs running as an administrator may open those. \
         The emulator does not, so pick a port between 1024 and 65535 — 8080 instead of 80, or \
         8443 instead of 443."
      ),
      Self::FleetReserved => format!(
        "Port {port} is inside the range {}-{} that this app reserves for emulator consoles. It \
         is free now, but the next device to start would take it. Pick a port outside that range.",
        port_pool::CONSOLE_PORT_MIN,
        port_pool::CONSOLE_PORT_MAX + 1
      ),
      Self::InUse => format!(
        "Another program on this computer is already listening on {proto}port {port}. Stop it, or \
         pick a different host port."
      ),
    }
  }

  /// Package the issue as the error a command returns.
  pub fn into_error(self, port: u16, protocol: Option<RedirProtocol>) -> NetError {
    NetError::conflict(port, self.message(port, protocol))
  }
}

/// Everything that can be decided about a host port without touching a socket.
/// Pure.
///
/// The rules differ by what the port is for, which is why the kind is a
/// parameter rather than assumed:
///
/// * Port 0 is meaningless for an emulator redirect — measured, the emulator
///   accepts `tcp:0:8080`, lists it, and binds nothing — but it is `adb`'s
///   documented way of asking the kernel for a free port, so a forward must
///   allow it.
/// * A reverse mapping listens on the *device*, so no host rule applies to it
///   at all and this returns `None` for every port.
pub fn classify_host_port(port: u16, kind: MappingKind) -> Option<PortIssue> {
  if !kind.binds_host_port() {
    return None;
  }
  if port == 0 {
    return match kind {
      // `adb forward tcp:0 tcp:9090` prints the port it picked. Deliberate.
      MappingKind::AdbForward => None,
      _ => Some(PortIssue::NotARealPort),
    };
  }
  if port < 1024 {
    return Some(PortIssue::Privileged);
  }
  if is_fleet_reserved(port) {
    return Some(PortIssue::FleetReserved);
  }
  None
}

/// Whether a port is inside the block this app allocates emulator ports from.
///
/// The pool hands out console/adb pairs across
/// `CONSOLE_PORT_MIN..=CONSOLE_PORT_MAX`, and each console port `n` implies an
/// adb port `n + 1`, so the whole block through `CONSOLE_PORT_MAX + 1` is
/// spoken for. A redirect placed inside it binds successfully today and makes
/// the next device fail to start, with nothing connecting the two events.
pub fn is_fleet_reserved(port: u16) -> bool {
  (port_pool::CONSOLE_PORT_MIN..=port_pool::CONSOLE_PORT_MAX + 1).contains(&port)
}

/// Prove a host port can actually be bound, right now.
///
/// Binds and immediately releases, on the socket the emulator is going to
/// open: the same protocol **and** the same address family. Both matter, and
/// getting either wrong makes the check useless in a way that is invisible:
///
/// * A UDP redirect tested with a TCP bind passes a port that then fails.
/// * An IPv6 redirect binds `::1`, not `127.0.0.1`, and the two are separate
///   sockets — a port busy on one is routinely free on the other.
///
/// # This is a moment-in-time answer
///
/// The socket is released before the emulator or adb binds its own, so
/// something else can still take the port in between. The race cannot be
/// closed from here, because the binding is done by another process. The check
/// is here to turn the common case into a clear sentence; the tool's own
/// refusal is still surfaced when the race is lost.
pub async fn probe_host_port(
  family: IpFamily,
  protocol: RedirProtocol,
  port: u16,
) -> Result<(), NetError> {
  let result = tokio::task::spawn_blocking(move || bind_probe(family, protocol, port))
    .await
    .map_err(|e| {
      NetError::new(
        NetErrorKind::PortConflict,
        format!("Could not check whether port {port} is free: {e}"),
      )
    })?;
  match result {
    Ok(()) => Ok(()),
    Err(issue) => Err(issue.into_error(port, Some(protocol))),
  }
}

/// The blocking half of [`probe_host_port`].
///
/// A host with IPv6 disabled answers `AddrNotAvailable` for `::1`, which is
/// not "something is using this port". Treating it as a conflict would refuse
/// every IPv6 redirect on such a host with a sentence about a program that is
/// not there, so it is allowed through and the emulator gets to give its own
/// answer.
fn bind_probe(family: IpFamily, protocol: RedirProtocol, port: u16) -> Result<(), PortIssue> {
  use std::io::ErrorKind;
  use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener, UdpSocket};

  let address = match family {
    IpFamily::V4 => IpAddr::V4(Ipv4Addr::LOCALHOST),
    IpFamily::V6 => IpAddr::V6(Ipv6Addr::LOCALHOST),
  };
  let error = match protocol {
    RedirProtocol::Tcp => TcpListener::bind((address, port)).err(),
    RedirProtocol::Udp => UdpSocket::bind((address, port)).err(),
  };
  match error {
    None => Ok(()),
    Some(e) if e.kind() == ErrorKind::PermissionDenied => Err(PortIssue::Privileged),
    Some(e) if e.kind() == ErrorKind::AddrNotAvailable => Ok(()),
    Some(_) => Err(PortIssue::InUse),
  }
}

// ---------------------------------------------------------------------------
// Wi-Fi capability
// ---------------------------------------------------------------------------

/// What Wi-Fi this emulator build actually offers.
///
/// # Measured, not assumed
///
/// The shipped `advancedFeatures.ini` on this machine, quoted with its own
/// line numbers:
///
/// ```text
/// 127: Wifi = on
/// 226: WifiConfigurable = off
/// 335: VirtioWifi = on
/// 477: WiFiPacketStream = off
/// ```
///
/// With those defaults the `wifi` console verb **does not exist**: it is
/// absent from the command list that `help` prints, and `wifi add` answers
/// `KO: unknown command`.
///
/// That the gate is `WifiConfigurable` was then proved by experiment rather
/// than inferred from the correlation. The same emulator binary was launched
/// twice, changing one thing:
///
/// ```text
/// $ emulator -avd hoooh -ports 5620,5621 -no-window -read-only \
///     -feature WifiConfigurable
/// INFO | Feature 'WifiConfigurable' (63) is overridden to 'enabled'
///
/// $ adb -s emulator-5620 emu help
/// ... network / grpc / wifi / power ...     <- the verb appeared
/// $ adb -s emulator-5620 emu help wifi
///    wifi add              add new WiFi SSID
///    wifi block            block network access on SSID
///    wifi unblock          unblock network access on SSID
/// $ adb -s emulator-5620 emu wifi add EmuFleetTest testpass123
/// OK
/// ```
///
/// Two conclusions worth keeping. `WifiConfigurable` is the gate, and it is
/// `off` by default on this revision — so the honest default answer to "can I
/// manage Wi-Fi?" is no, with a reason. And **`wifi` has no capture
/// sub-command**: `wifi capture` answers `KO:  bad sub-command`. Live packet
/// capture is `network capture`, which is not gated by any of these flags.
///
/// Every value below is `Option<bool>` for the same reason
/// [`EmulatorFeatures::is_on`] is: `None` means the file did not mention the
/// flag, and must never be shown as "off".
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WifiSupport {
  /// `Wifi` — whether the image and emulator support Wi-Fi at all.
  pub wifi: Option<bool>,
  /// `WifiConfigurable` — the gate on the `wifi` console verb.
  pub configurable: Option<bool>,
  /// `VirtioWifi` — which Wi-Fi driver the guest is told to use.
  pub virtio: Option<bool>,
  /// `WiFiPacketStream` — the netsim Wi-Fi packet streamer. Unrelated to
  /// `network capture`, which needs none of these flags.
  pub packet_stream: Option<bool>,
  /// Whether the `wifi add` / `block` / `unblock` verbs are expected to exist.
  /// `None` when the flag file could not answer, which must be shown as
  /// "unknown" rather than as "no".
  pub console_verbs_expected: Option<bool>,
  /// Always false. `wifi` has no capture sub-command; the field exists so the
  /// UI does not have to encode that as a comment.
  pub offers_packet_capture: bool,
  /// True when the flag file was found and read.
  pub flags_loaded: bool,
  /// Where the flags were read from.
  pub source_path: Option<String>,
  /// Why the flags could not be read, when they could not.
  pub error: Option<String>,
}

impl WifiSupport {
  /// Read the answer out of the flags the emulator ships with. Pure.
  pub fn from_features(features: &EmulatorFeatures) -> Self {
    Self {
      wifi: features.is_on("Wifi"),
      configurable: features.is_on("WifiConfigurable"),
      virtio: features.is_on("VirtioWifi"),
      packet_stream: features.is_on("WiFiPacketStream"),
      console_verbs_expected: features.is_on("WifiConfigurable"),
      offers_packet_capture: false,
      flags_loaded: features.loaded,
      source_path: features.source_path.clone(),
      error: features.error.clone(),
    }
  }
}

// ---------------------------------------------------------------------------
// Per-device settings
// ---------------------------------------------------------------------------

/// The network settings this app holds for one device.
///
/// These exist because two of the four settings are launch flags, and because
/// the console can be *told* a proxy but never *asked* for one. Without a
/// record there would be nothing to reapply at the next start and nothing to
/// show in the UI.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkSettings {
  /// An HTTP proxy saved for this device before routes existed. Never a
  /// launch flag now: [`crate::egress::migrate_legacy`] moves it into the
  /// route library at startup and clears it.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub proxy: Option<ProxyConfig>,
  /// Passed as `-dns-server` at the next start. Nothing can apply it live.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dns: Option<DnsServers>,
  /// Passed as `-tcpdump` at the next start, to capture the boot.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub capture_from_boot: Option<CaptureFile>,
  /// A live capture believed to be running. Reconciled against the running
  /// instance before it is shown; see [`capture::CaptureStatus::assemble`].
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub live_capture: Option<LiveCapture>,
  /// What was actually put on the command line the last time this device
  /// started. See [`AppliedLaunch`].
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub applied: Option<AppliedLaunch>,
  /// The instance whose boot capture the user stopped while it ran.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub boot_capture_stopped: Option<String>,
}

/// The launch-time settings a running instance was actually started with.
///
/// Saving a launch flag and *having* a launch flag are different things, and
/// only this record can tell them apart. Without it, "capture the boot" would
/// be saved, the device would keep running exactly as before, and the UI would
/// show the feature as on — the silent no-op this module was explicitly told
/// not to ship.
///
/// It is written by the launch path through [`record_launch`]. Until that call
/// is wired in, it stays `None`, and the status honestly reports that a saved
/// launch setting is not in effect yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppliedLaunch {
  /// The instance these flags belong to. A device that has restarted has a
  /// different one, which is what makes a stale record detectable.
  pub instance_id: String,
  /// The `-tcpdump` destination the instance was started with, if any.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub capture_from_boot: Option<CaptureFile>,
  /// The `-dns-server` value the instance was started with, if any.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub dns: Option<String>,
}

impl AppliedLaunch {
  /// Snapshot what a launch is about to apply. Pure.
  pub fn of(instance_id: &str, settings: &NetworkSettings) -> Self {
    Self {
      instance_id: instance_id.to_string(),
      capture_from_boot: settings.capture_from_boot.clone(),
      dns: settings.dns.as_ref().map(DnsServers::render),
    }
  }

  /// True when the instance was started with none of these flags.
  ///
  /// Such a record carries no information — "not started with anything" is
  /// also what a missing record means — so it is not stored, which stops the
  /// settings file growing a row for every device that ever ran.
  pub fn is_trivial(&self) -> bool {
    self.capture_from_boot.is_none() && self.dns.is_none()
  }

  /// Whether restarting would actually change anything. Pure.
  ///
  /// Compares the flags only, never the instance id: the question is "would a
  /// restart apply something different", and the instance is guaranteed to
  /// differ across one. The route proxy is not here: a route change applies
  /// to a running device at once.
  pub fn differs_from(&self, other: &Self) -> bool {
    self.capture_from_boot != other.capture_from_boot || self.dns != other.dns
  }
}

/// The process-wide settings store.
///
/// A global rather than Tauri managed state, for the same reason
/// [`crate::console::pool`] is one: the launch path in
/// [`crate::emulator`] has to reach it from code that holds no `AppHandle`.
pub fn settings() -> &'static NetSettingsStore {
  static STORE: std::sync::OnceLock<NetSettingsStore> = std::sync::OnceLock::new();
  STORE.get_or_init(NetSettingsStore::default)
}

/// The launch flags a device's saved settings imply, and a record that they
/// were applied.
///
/// Called by the launch path with the instance id it is about to start. The
/// returned flags go on the command line; the record is what later lets
/// [`capture::CaptureStatus`] say whether a saved setting is actually in
/// effect or still waiting for a restart.
pub fn record_launch(device_id: &str, instance_id: &str) -> Vec<String> {
  let saved = settings().get(device_id);
  let flags = saved.launch_flags();
  let applied = AppliedLaunch::of(instance_id, &saved);
  // A failure to persist must not stop a device from starting: the flags are
  // already decided, and the only loss is the UI's knowledge of them.
  let _ = settings().update(device_id, |current| {
    current.applied = if applied.is_trivial() {
      None
    } else {
      Some(applied)
    };
    // A previous instance's live capture is not running any more.
    current.live_capture = None;
  });
  flags
}

impl NetworkSettings {
  /// True when nothing is set, so the record can be dropped rather than
  /// written back as an empty object.
  /// `applied` counts. A device whose boot capture was cleared *while it was
  /// running* has no settings left but is still capturing, and dropping the
  /// record would lose the only evidence that a restart is needed.
  pub fn is_empty(&self) -> bool {
    self.proxy.is_none()
      && self.dns.is_none()
      && self.capture_from_boot.is_none()
      && self.live_capture.is_none()
      && self.applied.is_none()
      && self.boot_capture_stopped.is_none()
  }

  /// The emulator command-line flags these settings imply. Pure.
  ///
  /// This is the whole launch-time contribution of this module, in the order
  /// the emulator's help lists them. `live_capture` contributes nothing: it is
  /// a console capture on a device that has already started. The legacy
  /// `proxy` contributes nothing either: `-http-proxy` comes from
  /// [`crate::egress::prepare_launch`].
  ///
  /// Every value is its own argv entry, so a path is never re-split by a
  /// shell.
  pub fn launch_flags(&self) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(dns) = &self.dns {
      flags.extend(dns.launch_flags());
    }
    if let Some(file) = &self.capture_from_boot {
      flags.extend(file.launch_flags());
    }
    flags
  }
}

/// What starting a device now would apply, and whether that differs from what
/// is already running.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
  /// The emulator flags a start would add, **with the proxy password
  /// removed**. Safe to show and to log; it is not the argv.
  pub flags: Vec<String>,
  /// The name of the device's route, when it has one. The emulator's proxy
  /// is then the route's local gateway.
  pub proxy: Option<String>,
  /// The DNS servers that would be applied.
  pub dns: Option<String>,
  /// The `-tcpdump` destination that would be applied.
  pub capture_from_boot: Option<String>,
  /// True when a device is running and these settings are not the ones it was
  /// started with, so a restart is needed before they mean anything.
  pub restart_required: bool,
  /// Why the saved settings could not be read, when they could not. A plan
  /// built on unreadable settings is incomplete, and saying nothing would let
  /// a user think their proxy is about to be applied when it is gone.
  pub settings_warning: Option<String>,
}

/// What a start would apply for one device. Pure apart from reading the store.
///
/// `running_instance` is the instance that is up, when one is, so the plan can
/// say whether a restart would change anything.
pub fn launch_plan(device_id: &str, running_instance: Option<&str>) -> LaunchPlan {
  let saved = settings().get(device_id);
  let would_apply = AppliedLaunch::of(running_instance.unwrap_or_default(), &saved);
  let restart_required = match (running_instance, &saved.applied) {
    // Nothing running: nothing to restart.
    (None, _) => false,
    // Running, and we know what it started with.
    (Some(instance), Some(applied)) if applied.instance_id == instance => {
      applied.differs_from(&would_apply)
    }
    // Running, and we have no record for this instance — so it started with
    // none of these flags. A restart matters exactly when there is something
    // to apply.
    (Some(_), _) => !would_apply.is_trivial(),
  };
  let route = crate::egress::launch_route(device_id);
  let mut flags = saved.launch_flags();
  if let Some(route) = &route {
    let gateway = route
      .gateway
      .clone()
      .unwrap_or_else(|| "http://127.0.0.1 (local gateway)".to_string());
    flags.splice(0..0, ["-http-proxy".to_string(), gateway]);
  }
  LaunchPlan {
    flags,
    proxy: route.map(|route| route.name),
    dns: would_apply.dns,
    capture_from_boot: would_apply.capture_from_boot.map(|file| file.as_str()),
    restart_required,
    settings_warning: settings().load_warning().map(str::to_string),
  }
}

/// Per-device network settings, persisted to `network.json`.
///
/// # No lock is ever held across an await
///
/// Every method here is a plain `fn`. The guard is taken and dropped inside
/// one synchronous body, so there is no way for a caller to hold it over a
/// console round trip. Callers read what they need, await, then write.
pub struct NetSettingsStore {
  path: PathBuf,
  settings: Mutex<BTreeMap<String, NetworkSettings>>,
  /// Set when the file existed but could not be read cleanly. Surfaced rather
  /// than swallowed, so a user is not silently given empty settings.
  load_warning: Option<String>,
}

impl NetSettingsStore {
  /// Open the store at a path, reading whatever is there.
  ///
  /// A missing file is the normal first-run state and is not a warning. A
  /// corrupt one is quarantined by [`crate::store::atomic_json`] and reported.
  pub fn new(path: PathBuf) -> Self {
    let stamp = crate::store::atomic_json::now_stamp();
    let (loaded, warning) =
      crate::store::atomic_json::load_json::<BTreeMap<String, NetworkSettings>>(&path, &stamp)
        .into_parts();
    Self {
      path,
      settings: Mutex::new(loaded.unwrap_or_default()),
      load_warning: warning,
    }
  }

  /// The store in this app's config directory.
  pub fn default_path() -> PathBuf {
    crate::paths::config_dir().join(SETTINGS_FILE)
  }

  /// Why the settings file could not be read, if it could not.
  pub fn load_warning(&self) -> Option<&str> {
    self.load_warning.as_deref()
  }

  /// One device's settings, or the default when it has none.
  pub fn get(&self, device_id: &str) -> NetworkSettings {
    self
      .settings
      .lock()
      .map(|map| map.get(device_id).cloned().unwrap_or_default())
      .unwrap_or_default()
  }

  /// Change one device's settings and persist the whole file.
  ///
  /// The edit and the write both run inside the lock, so two concurrent
  /// edits cannot land on disk in the wrong order. The file and its backup
  /// are readable by the owner only: an old file can hold a proxy password.
  pub fn update<F>(&self, device_id: &str, edit: F) -> Result<NetworkSettings, NetError>
  where
    F: FnOnce(&mut NetworkSettings),
  {
    let mut map = self.settings.lock().map_err(|e| {
      NetError::new(
        NetErrorKind::Storage,
        format!("The network settings are locked by a failed earlier change: {e}"),
      )
    })?;
    let entry = map.entry(device_id.to_string()).or_default();
    edit(entry);
    let updated = entry.clone();
    if updated.is_empty() {
      map.remove(device_id);
    }
    let written = serde_json::to_vec_pretty(&*map)
      .map_err(std::io::Error::other)
      .and_then(|bytes| crate::egress::library::write_private(&self.path, &bytes));
    written.map_err(|e| {
      NetError::new(
        NetErrorKind::Storage,
        format!(
          "The setting was applied but could not be saved to {}: {e}. It will be lost when this \
           app restarts.",
          self.path.display()
        ),
      )
    })?;
    Ok(updated)
  }

  /// Every device that still has a proxy saved the old way.
  pub fn legacy_proxies(&self) -> Vec<(String, ProxyConfig)> {
    self
      .settings
      .lock()
      .map(|map| {
        map
          .iter()
          .filter_map(|(device, settings)| Some((device.clone(), settings.proxy.clone()?)))
          .collect()
      })
      .unwrap_or_default()
  }

  /// Clear a device's old-style proxy once it lives in the route library.
  /// When none is left, the backup copy goes too: it still holds the
  /// password.
  pub fn clear_legacy_proxy(&self, device_id: &str) -> Result<(), NetError> {
    self.update(device_id, |settings| settings.proxy = None)?;
    if self.legacy_proxies().is_empty() {
      let _ = std::fs::remove_file(crate::store::atomic_json::backup_path(&self.path));
    }
    Ok(())
  }

  /// Drop everything remembered about a device.
  ///
  /// For a device that no longer exists. Distinct from clearing the settings a
  /// user chose ([`crate::commands::nettools::reset_network_settings`]), which
  /// deliberately keeps the record of what the *running* instance was started
  /// with so the status stays truthful.
  ///
  /// It matters that this is called on deletion: a proxy password saved for a
  /// device that is gone would otherwise sit in the settings file forever.
  pub fn forget(&self, device_id: &str) -> Result<(), NetError> {
    self.update(device_id, |settings| *settings = NetworkSettings::default())?;
    Ok(())
  }
}

impl Default for NetSettingsStore {
  fn default() -> Self {
    Self::new(Self::default_path())
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::hostcheck::features::parse_advanced_features;

  // -- the wire contract ----------------------------------------------------

  /// Every name the frontend reads, pinned.
  ///
  /// `src/types/nettools.ts` is written from these exact strings. A rename on
  /// the Rust side is invisible to the compiler but silently breaks the UI —
  /// a field that no longer arrives reads as `undefined`, not as an error — so
  /// it fails here instead.
  /// A unix test path as a full path on this OS: Windows needs a drive.
  fn full(path: &str) -> String {
    if cfg!(windows) {
      format!("C:{path}")
    } else {
      path.to_string()
    }
  }

  #[test]
  fn the_wire_shape_is_the_one_the_frontend_types_mirror() {
    let name = |value: &dyn erased::Ser| value.to_json();

    // Enums the UI branches on.
    assert_eq!(name(&NetErrorKind::PortConflict), "\"portConflict\"");
    assert_eq!(
      name(&NetErrorKind::DeviceUnavailable),
      "\"deviceUnavailable\""
    );
    assert_eq!(name(&NetErrorKind::NotFound), "\"notFound\"");
    assert_eq!(name(&NetErrorKind::Unsupported), "\"unsupported\"");
    assert_eq!(name(&NetErrorKind::Storage), "\"storage\"");
    assert_eq!(name(&NetErrorKind::Invalid), "\"invalid\"");
    assert_eq!(name(&NetErrorKind::Console), "\"console\"");
    assert_eq!(name(&NetErrorKind::Adb), "\"adb\"");

    assert_eq!(name(&PortIssue::NotARealPort), "\"notARealPort\"");
    assert_eq!(name(&PortIssue::Privileged), "\"privileged\"");
    assert_eq!(name(&PortIssue::FleetReserved), "\"fleetReserved\"");
    assert_eq!(name(&PortIssue::InUse), "\"inUse\"");

    // Structs, by their key sets.
    let plan = serde_json::to_value(LaunchPlan {
      flags: vec!["-dns-server".to_string(), "1.1.1.1".to_string()],
      proxy: None,
      dns: Some("1.1.1.1".to_string()),
      capture_from_boot: None,
      restart_required: true,
      settings_warning: None,
    })
    .expect("serialize");
    let mut keys: Vec<&str> = plan
      .as_object()
      .expect("object")
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();
    assert_eq!(
      keys,
      vec![
        "captureFromBoot",
        "dns",
        "flags",
        "proxy",
        "restartRequired",
        "settingsWarning",
      ]
    );

    let applied = serde_json::to_value(AppliedLaunch {
      instance_id: "Pixel_9a#1".to_string(),
      capture_from_boot: Some(CaptureFile::new(full("/tmp/x.pcap")).expect("file")),
      dns: Some("1.1.1.1".to_string()),
    })
    .expect("serialize");
    let mut keys: Vec<&str> = applied
      .as_object()
      .expect("object")
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();
    assert_eq!(keys, vec!["captureFromBoot", "dns", "instanceId"]);

    let wifi = serde_json::to_value(WifiSupport::from_features(&EmulatorFeatures::default()))
      .expect("serialize");
    let mut keys: Vec<&str> = wifi
      .as_object()
      .expect("object")
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();
    assert_eq!(
      keys,
      vec![
        "configurable",
        "consoleVerbsExpected",
        "error",
        "flagsLoaded",
        "offersPacketCapture",
        "packetStream",
        "sourcePath",
        "virtio",
        "wifi",
      ]
    );
  }

  /// A tiny helper so the assertions above read as one line each.
  mod erased {
    pub trait Ser {
      fn to_json(&self) -> String;
    }
    impl<T: serde::Serialize> Ser for T {
      fn to_json(&self) -> String {
        serde_json::to_string(self).expect("serialize")
      }
    }
  }

  // -- errors ---------------------------------------------------------------

  #[test]
  fn a_port_conflict_carries_the_port_for_the_ui() {
    let error = NetError::conflict(8080, "Port 8080 is busy.");
    let json = serde_json::to_string(&error).expect("serialize");
    assert!(json.contains("\"port\":8080"), "{json}");
    assert!(json.contains("\"kind\":\"portConflict\""), "{json}");
  }

  #[test]
  fn an_error_without_a_port_omits_the_field() {
    let json =
      serde_json::to_string(&NetError::new(NetErrorKind::Invalid, "no")).expect("serialize");
    assert!(!json.contains("port"), "{json}");
  }

  /// A missing verb has to become `Unsupported`, because that is the one a UI
  /// answers by disabling a control rather than by showing an error.
  #[test]
  fn a_missing_console_verb_becomes_unsupported() {
    let error = NetError::from_console(ConsoleError::new(
      ConsoleErrorKind::Unsupported,
      "this emulator has no 'wifi' command",
    ));
    assert_eq!(error.kind, NetErrorKind::Unsupported);
    assert!(error.message.contains("wifi"), "{}", error.message);
  }

  #[test]
  fn a_console_refusal_keeps_the_emulators_own_words() {
    let error = NetError::from_console(ConsoleError::new(
      ConsoleErrorKind::Refused,
      "KO: host port already active, use 'redir del' to remove first",
    ));
    assert_eq!(error.kind, NetErrorKind::Console);
    assert!(error.message.contains("redir del"), "{}", error.message);
  }

  #[test]
  fn an_adb_failure_keeps_adbs_own_words() {
    let error = NetError::from(AdbError::Failed {
      verb: "forward".to_string(),
      code: Some(1),
      message: "cannot bind listener".to_string(),
    });
    assert_eq!(error.kind, NetErrorKind::Adb);
    assert!(error.message.contains("cannot bind"), "{}", error.message);
  }

  // -- host port rules ------------------------------------------------------

  #[test]
  fn an_ordinary_high_port_is_accepted_for_every_host_binding_kind() {
    for kind in [MappingKind::EmulatorRedirect, MappingKind::AdbForward] {
      assert_eq!(classify_host_port(8080, kind), None, "{kind:?}");
      assert_eq!(classify_host_port(65535, kind), None, "{kind:?}");
    }
  }

  /// The emulator's own answer for port 80 blames another program. It is
  /// wrong, and a user sent to look for that program wastes their time.
  #[test]
  fn a_privileged_port_is_explained_as_privilege_not_as_a_busy_port() {
    let issue = classify_host_port(80, MappingKind::EmulatorRedirect).expect("refused");
    assert_eq!(issue, PortIssue::Privileged);
    let message = issue.message(80, Some(RedirProtocol::Tcp));
    assert!(message.contains("80"), "{message}");
    assert!(message.contains("1024"), "{message}");
    assert!(
      message.contains("8080"),
      "the message should suggest a way out: {message}"
    );
    assert!(
      !message.contains("another program"),
      "must not repeat the emulator's misleading reason: {message}"
    );
  }

  #[test]
  fn port_1023_is_privileged_and_1024_is_not() {
    assert_eq!(
      classify_host_port(1023, MappingKind::EmulatorRedirect),
      Some(PortIssue::Privileged)
    );
    assert_eq!(
      classify_host_port(1024, MappingKind::EmulatorRedirect),
      None
    );
  }

  /// A redirect inside the fleet's own range binds today and breaks the next
  /// launch, with nothing to connect the two events.
  #[test]
  fn a_port_the_fleet_will_want_is_refused_with_the_range_named() {
    let issue =
      classify_host_port(port_pool::CONSOLE_PORT_MIN, MappingKind::EmulatorRedirect).expect("no");
    assert_eq!(issue, PortIssue::FleetReserved);
    let message = issue.message(port_pool::CONSOLE_PORT_MIN, None);
    assert!(message.contains("5554"), "{message}");
    assert!(message.contains("5683"), "the adb half too: {message}");
  }

  #[test]
  fn the_fleet_range_covers_both_halves_of_the_last_pair() {
    assert!(!is_fleet_reserved(port_pool::CONSOLE_PORT_MIN - 1));
    assert!(is_fleet_reserved(port_pool::CONSOLE_PORT_MIN));
    assert!(is_fleet_reserved(port_pool::CONSOLE_PORT_MAX));
    // The adb port of the highest console port.
    assert!(is_fleet_reserved(port_pool::CONSOLE_PORT_MAX + 1));
    assert!(!is_fleet_reserved(port_pool::CONSOLE_PORT_MAX + 2));
  }

  /// A reverse listens on the device, so no host rule can apply to it.
  #[test]
  fn no_host_rule_applies_to_a_reverse_mapping() {
    for port in [0, 80, 5554, 8080] {
      assert_eq!(
        classify_host_port(port, MappingKind::AdbReverse),
        None,
        "port {port}"
      );
    }
  }

  #[test]
  fn the_port_zero_message_does_not_pretend_a_program_is_using_it() {
    let message = PortIssue::NotARealPort.message(0, None);
    assert!(message.contains("not a real port"), "{message}");
  }

  #[test]
  fn the_in_use_message_names_the_protocol_and_the_port() {
    let message = PortIssue::InUse.message(8080, Some(RedirProtocol::Udp));
    assert!(message.contains("UDP"), "{message}");
    assert!(message.contains("8080"), "{message}");
  }

  #[test]
  fn an_issue_becomes_an_error_that_carries_its_port() {
    let error = PortIssue::InUse.into_error(8080, Some(RedirProtocol::Tcp));
    assert_eq!(error.kind, NetErrorKind::PortConflict);
    assert_eq!(error.port, Some(8080));
  }

  // -- the bind probe -------------------------------------------------------

  /// The probe has to bind the protocol it was asked about: a UDP redirect
  /// tested with a TCP bind would pass a port that then fails.
  #[test]
  fn the_probe_tests_the_protocol_it_was_given() {
    use std::net::{Ipv4Addr, TcpListener};
    // Windows reserves some port ranges per protocol, and a UDP bind there
    // reads as privileged. Such a port says nothing about this rule, so the
    // test takes another one.
    for _ in 0..20 {
      let held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
      let port = held.local_addr().expect("addr").port();

      assert_eq!(
        bind_probe(IpFamily::V4, RedirProtocol::Tcp, port),
        Err(PortIssue::InUse)
      );
      // The same number is free on UDP, and saying otherwise would refuse a
      // redirect that would have worked.
      match bind_probe(IpFamily::V4, RedirProtocol::Udp, port) {
        Err(PortIssue::Privileged) if cfg!(windows) => continue,
        udp => {
          assert_eq!(udp, Ok(()));
          return;
        }
      }
    }
    panic!("every UDP port tried was reserved");
  }

  #[test]
  fn a_free_port_probes_clean_on_both_protocols() {
    use std::net::{Ipv4Addr, TcpListener, UdpSocket};
    let port = {
      let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
      let port = tcp.local_addr().expect("addr").port();
      drop(tcp);
      port
    };
    // Only meaningful if nothing raced in to take it; both probes agreeing is
    // the assertion.
    if UdpSocket::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
      assert_eq!(bind_probe(IpFamily::V4, RedirProtocol::Tcp, port), Ok(()));
      assert_eq!(bind_probe(IpFamily::V4, RedirProtocol::Udp, port), Ok(()));
    }
  }

  #[test]
  fn a_udp_port_in_use_is_detected() {
    use std::net::{Ipv4Addr, UdpSocket};
    let held = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let port = held.local_addr().expect("addr").port();
    assert_eq!(
      bind_probe(IpFamily::V4, RedirProtocol::Udp, port),
      Err(PortIssue::InUse)
    );
  }

  /// `127.0.0.1` and `::1` are separate sockets. An IPv6 redirect binds the
  /// second, so probing the first would refuse a port that is free for it.
  #[test]
  fn the_probe_tests_the_address_family_it_was_given() {
    use std::net::{Ipv4Addr, TcpListener};
    let held = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let port = held.local_addr().expect("addr").port();

    assert_eq!(
      bind_probe(IpFamily::V4, RedirProtocol::Tcp, port),
      Err(PortIssue::InUse)
    );
    // Busy on IPv4 loopback says nothing about IPv6 loopback. On a host with
    // IPv6 switched off the bind reports the address as unavailable, which is
    // also not a conflict, so either way this must not be `InUse`.
    assert_eq!(bind_probe(IpFamily::V6, RedirProtocol::Tcp, port), Ok(()));
  }

  /// When IPv6 does work, a held IPv6 port still has to read as in use.
  #[test]
  fn a_held_ipv6_port_is_detected_where_ipv6_is_available() {
    use std::net::{Ipv6Addr, TcpListener};
    let Ok(held) = TcpListener::bind((Ipv6Addr::LOCALHOST, 0)) else {
      // No IPv6 on this host; the other test covers that direction.
      return;
    };
    let port = held.local_addr().expect("addr").port();
    assert_eq!(
      bind_probe(IpFamily::V6, RedirProtocol::Tcp, port),
      Err(PortIssue::InUse)
    );
  }

  // -- wifi -----------------------------------------------------------------

  /// The flags exactly as the shipped file has them on this machine.
  fn shipped_features() -> EmulatorFeatures {
    EmulatorFeatures {
      source_path: Some("/sdk/emulator/lib/advancedFeatures.ini".to_string()),
      loaded: true,
      flags: parse_advanced_features(
        "Wifi = on\nWifiConfigurable = off\nVirtioWifi = on\nWiFiPacketStream = off\n",
      ),
      error: None,
    }
  }

  /// With the shipped defaults the `wifi` verb is absent, and this must say so
  /// rather than offering a control that answers `KO: unknown command`.
  #[test]
  fn the_shipped_defaults_report_no_wifi_console_verbs() {
    let wifi = WifiSupport::from_features(&shipped_features());
    assert_eq!(wifi.wifi, Some(true), "the image supports Wi-Fi");
    assert_eq!(wifi.configurable, Some(false));
    assert_eq!(
      wifi.console_verbs_expected,
      Some(false),
      "WifiConfigurable is off, so `wifi add` does not exist"
    );
    assert_eq!(wifi.packet_stream, Some(false));
    assert_eq!(wifi.virtio, Some(true));
  }

  /// Proved by launching the emulator with `-feature WifiConfigurable`.
  #[test]
  fn turning_the_gate_on_reports_the_verbs_as_available() {
    let mut features = shipped_features();
    features
      .flags
      .insert("WifiConfigurable".to_string(), "on".to_string());
    let wifi = WifiSupport::from_features(&features);
    assert_eq!(wifi.console_verbs_expected, Some(true));
  }

  /// The exact mistake the brief warned about: a flag that is absent must
  /// never be reported as "off".
  #[test]
  fn an_absent_flag_is_unknown_and_never_off() {
    let wifi = WifiSupport::from_features(&EmulatorFeatures::default());
    assert_eq!(wifi.configurable, None);
    assert_eq!(wifi.console_verbs_expected, None);
    assert_eq!(wifi.packet_stream, None);
    assert!(!wifi.flags_loaded);
    let json = serde_json::to_string(&wifi).expect("serialize");
    assert!(json.contains("\"configurable\":null"), "{json}");
  }

  /// `wifi capture` answers `KO:  bad sub-command`. Live capture is
  /// `network capture`, and nothing here should suggest otherwise.
  #[test]
  fn wifi_never_claims_to_offer_packet_capture() {
    for features in [shipped_features(), EmulatorFeatures::default()] {
      assert!(!WifiSupport::from_features(&features).offers_packet_capture);
    }
  }

  #[test]
  fn a_failure_to_read_the_flags_is_carried_through() {
    let features = EmulatorFeatures {
      source_path: Some("/nope".to_string()),
      loaded: false,
      flags: Default::default(),
      error: Some("could not read /nope".to_string()),
    };
    let wifi = WifiSupport::from_features(&features);
    assert!(!wifi.flags_loaded);
    assert!(wifi.error.is_some());
  }

  // -- launch flags ---------------------------------------------------------

  fn legacy_proxy(host: &str, password: Option<&str>) -> ProxyConfig {
    ProxyConfig {
      host: host.to_string(),
      port: 3128,
      username: password.map(|_| "bob".to_string()),
      password: password.map(str::to_string),
    }
  }

  /// The old per-device proxy is read for the move into the routes, and is
  /// never a launch flag again.
  #[test]
  fn a_legacy_proxy_is_listed_and_adds_no_flag() {
    let (store, _dir) = store();
    store
      .update("dev-1", |s| {
        s.proxy = Some(legacy_proxy("10.0.0.9", Some("hunter2")))
      })
      .expect("update");
    assert!(
      !store
        .get("dev-1")
        .launch_flags()
        .contains(&"-http-proxy".to_string())
    );
    let legacy = store.legacy_proxies();
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].0, "dev-1");
    store.clear_legacy_proxy("dev-1").expect("clear");
    assert!(store.legacy_proxies().is_empty());
    assert!(store.get("dev-1").is_empty());
  }

  fn settings_with_everything() -> NetworkSettings {
    NetworkSettings {
      proxy: Some(legacy_proxy("10.0.0.9", Some("hunter2"))),
      dns: Some(DnsServers::parse("1.1.1.1,8.8.8.8").expect("dns")),
      capture_from_boot: Some(CaptureFile::new(full("/tmp/boot.pcap")).expect("file")),
      live_capture: None,
      applied: None,
      boot_capture_stopped: None,
    }
  }

  #[test]
  fn every_setting_becomes_the_flag_the_emulator_documents() {
    assert_eq!(
      settings_with_everything().launch_flags(),
      vec![
        "-dns-server".to_string(),
        "1.1.1.1,8.8.8.8".to_string(),
        "-tcpdump".to_string(),
        full("/tmp/boot.pcap"),
      ]
    );
  }

  #[test]
  fn empty_settings_add_no_flags() {
    assert!(NetworkSettings::default().launch_flags().is_empty());
  }

  /// A live capture is a console capture on an already-running device; it has
  /// no launch-time meaning and must not silently become a `-tcpdump`.
  #[test]
  fn a_live_capture_contributes_no_launch_flag() {
    let settings = NetworkSettings {
      live_capture: Some(LiveCapture {
        file: CaptureFile::new(full("/tmp/live.pcap")).expect("file"),
        started_at: "2026-08-29T05:00:00Z".to_string(),
        instance_id: "Pixel_9a#1".to_string(),
      }),
      ..Default::default()
    };
    assert!(settings.launch_flags().is_empty());
  }

  #[test]
  fn each_flag_value_stays_one_argv_entry() {
    for value in settings_with_everything().launch_flags() {
      assert!(
        !value.contains(' '),
        "a value that is re-split by a shell is a broken flag: {value}"
      );
    }
  }

  #[test]
  fn the_flags_never_carry_the_legacy_password() {
    let joined = settings_with_everything().launch_flags().join(" ");
    assert!(!joined.contains("hunter2"), "the password leaked: {joined}");
    assert!(joined.contains("1.1.1.1,8.8.8.8"), "{joined}");
    assert!(joined.contains(&full("/tmp/boot.pcap")), "{joined}");
  }

  // -- the settings store ---------------------------------------------------

  fn store() -> (NetSettingsStore, tempfile::TempDir) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = NetSettingsStore::new(dir.path().join(SETTINGS_FILE));
    (store, dir)
  }

  #[test]
  fn a_device_with_no_settings_reads_as_empty() {
    let (store, _dir) = store();
    assert!(store.get("dev-1").is_empty());
    assert!(store.load_warning().is_none());
  }

  #[test]
  fn a_saved_setting_is_read_back() {
    let (store, _dir) = store();
    store
      .update("dev-1", |settings| {
        settings.dns = Some(DnsServers::parse("8.8.8.8").expect("dns"));
      })
      .expect("update");
    assert_eq!(
      store.get("dev-1").dns.expect("dns").servers,
      vec!["8.8.8.8".to_string()]
    );
  }

  #[test]
  fn settings_survive_a_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(SETTINGS_FILE);
    {
      let store = NetSettingsStore::new(path.clone());
      store
        .update("dev-1", |settings| {
          settings.proxy = Some(legacy_proxy("10.0.0.9", None));
        })
        .expect("update");
    }
    let reopened = NetSettingsStore::new(path);
    assert_eq!(reopened.get("dev-1").proxy.expect("proxy").host, "10.0.0.9");
  }

  /// A legacy password has to survive a restart until it moves into the
  /// route library.
  #[test]
  fn a_legacy_proxy_password_survives_a_reopen() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(SETTINGS_FILE);
    {
      let store = NetSettingsStore::new(path.clone());
      store
        .update("dev-1", |settings| {
          settings.proxy = Some(legacy_proxy("h", Some("hunter2")));
        })
        .expect("update");
    }
    let reopened = NetSettingsStore::new(path);
    assert_eq!(
      reopened
        .get("dev-1")
        .proxy
        .expect("proxy")
        .password
        .as_deref(),
      Some("hunter2")
    );
  }

  #[test]
  fn one_devices_settings_never_disturb_another_device() {
    let (store, _dir) = store();
    store
      .update("dev-1", |s| {
        s.dns = Some(DnsServers::parse("1.1.1.1").expect("dns"));
      })
      .expect("update");
    store
      .update("dev-2", |s| {
        s.dns = Some(DnsServers::parse("8.8.8.8").expect("dns"));
      })
      .expect("update");
    assert_eq!(store.get("dev-1").dns.expect("dns").render(), "1.1.1.1");
    assert_eq!(store.get("dev-2").dns.expect("dns").render(), "8.8.8.8");
  }

  /// An emptied record is dropped rather than written back as `{}`, so the
  /// file does not grow a row for every device ever configured.
  #[test]
  fn clearing_every_setting_removes_the_record() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(SETTINGS_FILE);
    let store = NetSettingsStore::new(path.clone());
    store
      .update("dev-1", |s| {
        s.dns = Some(DnsServers::parse("1.1.1.1").expect("dns"));
      })
      .expect("update");
    store.update("dev-1", |s| s.dns = None).expect("clear");
    let text = std::fs::read_to_string(&path).expect("read");
    assert!(!text.contains("dev-1"), "the record should be gone: {text}");
  }

  #[test]
  fn forgetting_a_device_removes_everything_it_had() {
    let (store, _dir) = store();
    store
      .update("dev-1", |s| {
        s.proxy = Some(legacy_proxy("h", None));
        s.dns = Some(DnsServers::parse("1.1.1.1").expect("dns"));
      })
      .expect("update");
    store.forget("dev-1").expect("forget");
    assert!(store.get("dev-1").is_empty());
  }

  #[test]
  fn an_unreadable_settings_file_is_reported_rather_than_silently_empty() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(SETTINGS_FILE);
    std::fs::write(&path, b"{ this is not json").expect("write");
    let store = NetSettingsStore::new(path);
    assert!(
      store.load_warning().is_some(),
      "a corrupt file must not read as 'no settings'"
    );
  }

  #[test]
  fn settings_round_trip_through_json_unchanged() {
    let settings = settings_with_everything();
    let json = serde_json::to_string(&settings).expect("serialize");
    let back: NetworkSettings = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(settings, back);
  }

  #[test]
  fn an_empty_record_serialises_without_null_fields() {
    let json = serde_json::to_string(&NetworkSettings::default()).expect("serialize");
    assert_eq!(json, "{}");
  }
}
