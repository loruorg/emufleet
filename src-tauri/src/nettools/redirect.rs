//! Three different port mappings that people constantly confuse.
//!
//! They are not variations on one idea. They are implemented by three
//! different pieces of software, they survive different events, and two of
//! them point in opposite directions. Getting this wrong is the single most
//! common way a user ends up with "the port is open and nothing answers", so
//! the API keeps them apart rather than papering over the difference, and
//! [`MappingKind`] carries the one-line explanation the UI shows.
//!
//! | | direction | implemented by | dies when |
//! |---|---|---|---|
//! | [`MappingKind::EmulatorRedirect`] | host → guest | the emulator's own NAT | the emulator stops |
//! | [`MappingKind::AdbForward`] | host → guest | the adb **server** | the device disconnects |
//! | [`MappingKind::AdbReverse`] | guest → host | the adb daemon **on the device** | the device disconnects |
//!
//! The one most people actually want is the last: [`MappingKind::AdbReverse`]
//! is what lets an app inside the emulator reach a dev server running on the
//! host. The other two cannot do it at all, whatever port they are given,
//! because they both point the other way.
//!
//! # Verified against the running emulator
//!
//! Every string this module parses or produces was taken from
//! `emulator 36.2.12.0` and `platform-tools 36.0.0` on this machine.
//!
//! ```text
//! $ adb -s emulator-5554 emu help redir add
//!   redir add <protocol>:<host-port>:<guest-port>
//!   where:   <protocol>     is either 'tcp' or 'udp'
//!
//! $ adb -s emulator-5554 emu redir add tcp:15999:8080
//! OK
//! $ adb -s emulator-5554 emu redir list
//! ipv4 tcp:15999 => 8080
//! OK
//! $ lsof -nP -iTCP:15999
//! qemu-syst 99448 user  109u  IPv4 ...  TCP 127.0.0.1:15999 (LISTEN)
//! ```
//!
//! Note the last line: a redirection binds on **loopback only**. It is not
//! reachable from another machine, and the UI should not imply it is.
//!
//! The list also carries an address family, and both families share one list:
//!
//! ```text
//! $ adb -s emulator-5554 emu redir add-ipv6 tcp:15995:8080
//! OK
//! $ adb -s emulator-5554 emu redir list
//! ipv6 tcp:15995 => 8080
//! OK
//! ```
//!
//! Refusals, verbatim, all four of them:
//!
//! ```text
//! host port taken by a previous redirect:
//!   KO: host port already active, use 'redir del' to remove first
//! host port taken by anything else, AND a port this process may not bind:
//!   KO: can't setup redirection, port probably used by another program on host
//! removing one that is not there:
//!   KO: can't remove unknown redirection (tcp:15999)
//! a malformed rule:
//!   KO: bad redirection format, try (tcp|udp):hostport:guestport
//! ```
//!
//! # The emulator does not check its own port numbers
//!
//! Measured, and the reason [`super::classify_host_port`] runs first:
//!
//! ```text
//! $ adb -s emulator-5554 emu redir add tcp:99999:2000
//! OK
//! $ adb -s emulator-5554 emu redir list
//! ipv4 tcp:99999 => 2000
//! ```
//!
//! 99999 is not a port. The emulator accepted it, listed it, and bound
//! nothing. `tcp:0:8080` is accepted the same way. Both produce a rule that
//! looks real in the UI and can never carry a packet. The typed
//! [`crate::console::Verb`] takes a `u16`, which stops the first case at the
//! type level; port 0 is stopped by validation.
//!
//! Worse, the second refusal above is *misleading*: `redir add tcp:80:8080`
//! answers "port probably used by another program on host" when nothing is
//! using port 80 at all — the real reason is that binding below 1024 needs
//! privileges the emulator does not have. Passing that sentence through to a
//! user would send them hunting for a process that does not exist, so
//! [`super::PortIssue::Privileged`] is detected first and explained properly.

use serde::{Deserialize, Serialize};

use crate::adb::forward::{self, Direction, ForwardCreated, SocketSpec};
use crate::adb::parse::ForwardEntry;
use crate::adb::serial::Serial;
use crate::adb::{Adb, AdbError};
use crate::console::verb::{IpFamily, RedirProtocol};
use crate::console::{ConsoleTarget, Verb, pool};

use super::{NetError, NetErrorKind, classify_host_port};

/// The reply `redir list` gives when there is nothing to list.
const NO_REDIRECTIONS: &str = "no active redirections";

// ---------------------------------------------------------------------------
// The three kinds
// ---------------------------------------------------------------------------

/// Which of the three port mappings is meant.
///
/// Carried in every result so a combined list can be rendered without the UI
/// having to remember which call produced which row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MappingKind {
  /// `redir add` on the emulator console. Host → guest, inside the emulator's
  /// own network stack.
  EmulatorRedirect,
  /// `adb forward`. Host → guest, through the adb server.
  AdbForward,
  /// `adb reverse`. Guest → host, through the adb daemon on the device. The
  /// only one of the three that lets the device reach the host.
  AdbReverse,
}

impl MappingKind {
  /// True when traffic flows from the host into the device.
  pub fn is_host_to_guest(self) -> bool {
    matches!(self, Self::EmulatorRedirect | Self::AdbForward)
  }

  /// The side that opens a listening socket on the **host**.
  ///
  /// This decides whether a host port conflict is even possible: a reverse
  /// mapping listens on the device, so it cannot collide with anything on the
  /// host.
  pub fn binds_host_port(self) -> bool {
    self.is_host_to_guest()
  }
}

// ---------------------------------------------------------------------------
// Emulator redirections
// ---------------------------------------------------------------------------

/// One row of `redir list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedirectRule {
  pub family: IpFamily,
  pub protocol: RedirProtocol,
  /// Port opened on the host, on loopback only.
  pub host_port: u16,
  /// Port the traffic arrives on inside the device.
  pub guest_port: u16,
}

/// Parse the body of a `redir list` reply. Pure.
///
/// The real grammar, from the captured bytes:
/// `ipv4 tcp:15997 => 53  \r\n`, with the guest port padded on the right. The
/// empty reply is the sentence `no active redirections`.
///
/// A row whose host port does not fit in a `u16` is skipped rather than
/// clamped: the emulator will happily list `tcp:99999`, and reporting that as
/// some other port would be worse than not reporting it.
pub fn parse_redirect_list(lines: &[String]) -> Vec<RedirectRule> {
  let mut rules = Vec::new();
  for line in lines {
    let trimmed = line.trim();
    if trimmed.is_empty() || trimmed == NO_REDIRECTIONS {
      continue;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    // `<family> <proto>:<host> => <guest>`
    if tokens.len() != 4 || tokens[2] != "=>" {
      continue;
    }
    let family = match tokens[0] {
      "ipv4" => IpFamily::V4,
      "ipv6" => IpFamily::V6,
      _ => continue,
    };
    let Some((proto, host_port)) = tokens[1].split_once(':') else {
      continue;
    };
    let protocol = match proto {
      "tcp" => RedirProtocol::Tcp,
      "udp" => RedirProtocol::Udp,
      _ => continue,
    };
    let (Ok(host_port), Ok(guest_port)) = (host_port.parse::<u16>(), tokens[3].parse::<u16>())
    else {
      continue;
    };
    rules.push(RedirectRule {
      family,
      protocol,
      host_port,
      guest_port,
    });
  }
  rules
}

/// Whether a host port is already redirected. Pure.
///
/// The emulator keys a redirection on protocol and host port; the family is
/// carried separately, and `add` and `add-ipv6` maintain independent bindings
/// on the same number. So a match needs all three to agree.
pub fn existing_rule(
  rules: &[RedirectRule],
  family: IpFamily,
  protocol: RedirProtocol,
  host_port: u16,
) -> Option<&RedirectRule> {
  rules
    .iter()
    .find(|rule| rule.family == family && rule.protocol == protocol && rule.host_port == host_port)
}

/// Every redirection the emulator currently holds.
pub async fn list_redirects(target: &ConsoleTarget) -> Result<Vec<RedirectRule>, NetError> {
  let reply = pool()
    .execute(target, &Verb::RedirList)
    .await
    .map_err(NetError::from_console)?;
  Ok(parse_redirect_list(&reply.lines))
}

/// Add a redirection, after proving the host port can carry it.
///
/// The checks run in this order on purpose, cheapest and most certain first:
///
/// 1. `guest_port` is a real port.
/// 2. The host port is usable at all — not 0, not privileged, not one the
///    fleet's own port pool is going to want.
/// 3. Nothing has already redirected it.
/// 4. Nothing else on the host is listening on it.
///
/// Only then is the emulator asked. Step 4 is inherently a moment-in-time
/// answer: the port is probed by binding it and letting it go, so something
/// else can still take it in the gap before the emulator binds. That race
/// cannot be closed from here — the emulator does its own binding — so the
/// emulator's own refusal is still passed through if it happens. The check
/// exists to turn the *common* case into a sentence naming the port instead of
/// "can't setup redirection".
pub async fn add_redirect(
  target: &ConsoleTarget,
  family: IpFamily,
  protocol: RedirProtocol,
  host_port: u16,
  guest_port: u16,
) -> Result<RedirectRule, NetError> {
  if guest_port == 0 {
    return Err(NetError::new(
      NetErrorKind::Invalid,
      "The port inside the device cannot be 0. Give the port your app is listening on, for example 8080.",
    ));
  }
  if let Some(issue) = classify_host_port(host_port, MappingKind::EmulatorRedirect) {
    return Err(issue.into_error(host_port, Some(protocol)));
  }

  let existing = list_redirects(target).await?;
  if let Some(rule) = existing_rule(&existing, family, protocol, host_port) {
    return Err(NetError::conflict(
      host_port,
      format!(
        "Host port {host_port} is already sent to port {} inside this device. Remove that redirect first, or pick another host port.",
        rule.guest_port
      ),
    ));
  }

  super::probe_host_port(family, protocol, host_port).await?;

  pool()
    .execute(
      target,
      &Verb::RedirAdd {
        family,
        protocol,
        host_port,
        guest_port,
      },
    )
    .await
    .map_err(NetError::from_console)?;

  Ok(RedirectRule {
    family,
    protocol,
    host_port,
    guest_port,
  })
}

/// Remove a redirection.
///
/// The emulator answers `KO: can't remove unknown redirection (tcp:15999)` for
/// one that is not there. That is turned into a sentence that says what the
/// user should do instead of quoting a parenthesised tuple at them.
pub async fn remove_redirect(
  target: &ConsoleTarget,
  family: IpFamily,
  protocol: RedirProtocol,
  host_port: u16,
) -> Result<(), NetError> {
  let verb = Verb::RedirDel {
    family,
    protocol,
    host_port,
  };
  match pool().execute(target, &verb).await {
    Ok(_) => Ok(()),
    Err(error) => {
      if error.message.contains("unknown redirection") {
        Err(NetError::new(
          NetErrorKind::NotFound,
          format!(
            "There is no {} redirect on host port {host_port} to remove. It may already be gone.",
            protocol_name(protocol)
          ),
        ))
      } else {
        Err(NetError::from_console(error))
      }
    }
  }
}

fn protocol_name(protocol: RedirProtocol) -> &'static str {
  match protocol {
    RedirProtocol::Tcp => "TCP",
    RedirProtocol::Udp => "UDP",
  }
}

// ---------------------------------------------------------------------------
// adb forward / reverse
// ---------------------------------------------------------------------------

/// One `adb forward` or `adb reverse` mapping.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbMapping {
  pub kind: MappingKind,
  /// The socket that listens. On the host for a forward, on the device for a
  /// reverse.
  pub listen: String,
  /// Where the traffic is sent.
  pub connect: String,
  /// The host port adb actually bound, when there is one. Differs from the
  /// requested port exactly when `tcp:0` asked adb to pick.
  pub bound_port: Option<u16>,
}

impl AdbMapping {
  /// Build a row from an `adb ... --list` entry. Pure.
  pub fn from_entry(kind: MappingKind, entry: &ForwardEntry) -> Self {
    Self {
      kind,
      listen: entry.local.clone(),
      connect: entry.remote.clone(),
      bound_port: SocketSpec::parse(&entry.local)
        .ok()
        .and_then(|spec| spec.tcp_port()),
    }
  }
}

/// `adb forward --list` for one device, filtered to that device.
///
/// The filtering is the existing service layer's, and it is right for this
/// direction: `forward --list` returns every device's rows whatever `-s` says.
pub async fn list_forwards(adb: &Adb, serial: &Serial) -> Result<Vec<AdbMapping>, NetError> {
  let entries = forward::list(adb, serial, Direction::Forward).await?;
  Ok(
    entries
      .iter()
      .map(|entry| AdbMapping::from_entry(MappingKind::AdbForward, entry))
      .collect(),
  )
}

/// `adb reverse --list` for one device.
///
/// This used to run its own `reverse --list` rather than call
/// [`crate::adb::forward::list`], because that function filtered every row by
/// serial and a `reverse --list` row starts with a transport label
/// (`host-16 tcp:9091 tcp:9092`), not a serial — so it returned an empty list
/// for every device that had reverses. That is fixed at the source now, and
/// this is a thin mapping over it again.
pub async fn list_reverses(adb: &Adb, serial: &Serial) -> Result<Vec<AdbMapping>, NetError> {
  let entries = forward::list(adb, serial, Direction::Reverse).await?;
  Ok(
    entries
      .iter()
      .map(|entry| AdbMapping::from_entry(MappingKind::AdbReverse, entry))
      .collect(),
  )
}

/// Create an `adb forward`: a host port that reaches into the device.
///
/// `host_port` may be 0, which is adb's documented way of asking the kernel
/// for a free port; the number it picked comes back in
/// [`AdbMapping::bound_port`]. That is the only race-free way to get a
/// forward, so it is not treated as an error the way a redirect's port 0 is.
pub async fn add_forward(
  adb: &Adb,
  serial: &Serial,
  host_port: u16,
  guest_port: u16,
) -> Result<AdbMapping, NetError> {
  if guest_port == 0 {
    return Err(NetError::new(
      NetErrorKind::Invalid,
      "The port inside the device cannot be 0. Give the port your app is listening on, for example 8080.",
    ));
  }
  if let Some(issue) = classify_host_port(host_port, MappingKind::AdbForward) {
    return Err(issue.into_error(host_port, Some(RedirProtocol::Tcp)));
  }
  if host_port != 0 {
    super::probe_host_port(IpFamily::V4, RedirProtocol::Tcp, host_port).await?;
  }
  let created: ForwardCreated = forward::add(
    adb,
    serial,
    Direction::Forward,
    &SocketSpec::tcp(host_port),
    &SocketSpec::tcp(guest_port),
    false,
  )
  .await?;
  Ok(AdbMapping {
    kind: MappingKind::AdbForward,
    listen: created.local,
    connect: created.remote,
    bound_port: created.bound_port,
  })
}

/// Create an `adb reverse`: a port inside the device that reaches the host.
///
/// This is the one that makes a dev server on the host reachable from the app
/// under test. Nothing binds on the host, so there is no host port conflict to
/// check — the listening socket is opened on the device.
pub async fn add_reverse(
  adb: &Adb,
  serial: &Serial,
  guest_port: u16,
  host_port: u16,
) -> Result<AdbMapping, NetError> {
  if guest_port == 0 {
    return Err(NetError::new(
      NetErrorKind::Invalid,
      "The port inside the device cannot be 0. Pick the port the app should connect to, for example 8080.",
    ));
  }
  if host_port == 0 {
    return Err(NetError::new(
      NetErrorKind::Invalid,
      "Give the port your server on this computer is listening on. 0 is not a real port.",
    ));
  }
  let created = forward::add(
    adb,
    serial,
    Direction::Reverse,
    &SocketSpec::tcp(guest_port),
    &SocketSpec::tcp(host_port),
    false,
  )
  .await?;
  Ok(AdbMapping {
    kind: MappingKind::AdbReverse,
    listen: created.local,
    connect: created.remote,
    bound_port: created.bound_port,
  })
}

/// Remove an `adb forward`, by the host port it listens on.
pub async fn remove_forward(adb: &Adb, serial: &Serial, host_port: u16) -> Result<(), NetError> {
  forward::remove(adb, serial, Direction::Forward, &SocketSpec::tcp(host_port))
    .await
    .map_err(|error| map_remove_error(error, MappingKind::AdbForward, host_port))
}

/// Remove an `adb reverse`, by the device port it listens on.
pub async fn remove_reverse(adb: &Adb, serial: &Serial, guest_port: u16) -> Result<(), NetError> {
  forward::remove(
    adb,
    serial,
    Direction::Reverse,
    &SocketSpec::tcp(guest_port),
  )
  .await
  .map_err(|error| map_remove_error(error, MappingKind::AdbReverse, guest_port))
}

/// Turn adb's removal failure into something worth reading. Pure.
fn map_remove_error(error: AdbError, kind: MappingKind, port: u16) -> NetError {
  let text = error.to_string();
  if text.contains("not found") || text.contains("cannot remove") || text.contains("listener") {
    let where_ = if kind.binds_host_port() {
      "on this computer"
    } else {
      "inside the device"
    };
    return NetError::new(
      NetErrorKind::NotFound,
      format!("There is no mapping on port {port} {where_} to remove. It may already be gone."),
    );
  }
  NetError::from(error)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::nettools::PortIssue;

  fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
  }

  // -- the three kinds ------------------------------------------------------

  /// The distinction the whole module exists for.
  #[test]
  fn only_reverse_lets_the_device_reach_the_host() {
    assert!(MappingKind::EmulatorRedirect.is_host_to_guest());
    assert!(MappingKind::AdbForward.is_host_to_guest());
    assert!(!MappingKind::AdbReverse.is_host_to_guest());
  }

  /// A reverse listens on the device, so it can never collide with a host
  /// port and must not be made to wait on a host port probe.
  #[test]
  fn a_reverse_binds_nothing_on_the_host() {
    assert!(MappingKind::EmulatorRedirect.binds_host_port());
    assert!(MappingKind::AdbForward.binds_host_port());
    assert!(!MappingKind::AdbReverse.binds_host_port());
  }

  /// The serialised names are also the i18n keys the UI looks the
  /// explanations up by, so they have to be distinct and stable.
  #[test]
  fn each_kind_serialises_to_its_own_stable_name() {
    let names: Vec<String> = [
      MappingKind::EmulatorRedirect,
      MappingKind::AdbForward,
      MappingKind::AdbReverse,
    ]
    .iter()
    .map(|kind| serde_json::to_string(kind).expect("serialize"))
    .collect();
    assert_eq!(
      names,
      vec![
        "\"emulatorRedirect\"".to_string(),
        "\"adbForward\"".to_string(),
        "\"adbReverse\"".to_string(),
      ]
    );
  }

  // -- redir list parsing ---------------------------------------------------

  /// The exact line the running emulator produced.
  #[test]
  fn the_real_list_line_parses() {
    let rules = parse_redirect_list(&lines("ipv4 tcp:15999 => 8080 "));
    assert_eq!(
      rules,
      vec![RedirectRule {
        family: IpFamily::V4,
        protocol: RedirProtocol::Tcp,
        host_port: 15999,
        guest_port: 8080,
      }]
    );
  }

  /// The captured bytes showed the guest port padded on the right with
  /// spaces, so the parser must not be column sensitive.
  #[test]
  fn padding_between_the_columns_is_ignored() {
    let rules = parse_redirect_list(&lines("ipv4 udp:15997      =>     53      "));
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].protocol, RedirProtocol::Udp);
    assert_eq!(rules[0].guest_port, 53);
  }

  #[test]
  fn a_carriage_return_left_on_a_line_is_ignored() {
    let rules = parse_redirect_list(&["ipv4 tcp:15999 => 8080 \r".to_string()]);
    assert_eq!(rules.len(), 1);
  }

  /// Both families share one list, which is how the emulator really answers.
  #[test]
  fn ipv6_rows_are_parsed_and_kept_apart_from_ipv4() {
    let rules = parse_redirect_list(&lines("ipv4 tcp:15996 => 80 \nipv6 tcp:15995 => 8080 "));
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].family, IpFamily::V4);
    assert_eq!(rules[1].family, IpFamily::V6);
  }

  #[test]
  fn the_empty_reply_sentence_parses_as_no_rules() {
    assert!(parse_redirect_list(&lines(NO_REDIRECTIONS)).is_empty());
  }

  #[test]
  fn an_empty_reply_parses_as_no_rules() {
    assert!(parse_redirect_list(&[]).is_empty());
    assert!(parse_redirect_list(&lines("   \n\n")).is_empty());
  }

  /// The emulator will list `tcp:99999`, which is not a port. Clamping it to
  /// 65535 would show the user a rule for a port that has nothing to do with
  /// what they typed, so the row is dropped instead.
  #[test]
  fn a_row_whose_port_is_not_a_real_port_is_dropped_not_clamped() {
    let rules = parse_redirect_list(&lines("ipv4 tcp:99999 => 2000 "));
    assert!(rules.is_empty(), "got {rules:?}");
  }

  #[test]
  fn a_row_in_an_unknown_family_or_protocol_is_dropped() {
    assert!(parse_redirect_list(&lines("ipx tcp:100 => 200")).is_empty());
    assert!(parse_redirect_list(&lines("ipv4 sctp:100 => 200")).is_empty());
  }

  #[test]
  fn a_line_without_the_arrow_is_dropped() {
    assert!(parse_redirect_list(&lines("ipv4 tcp:100 200")).is_empty());
    assert!(parse_redirect_list(&lines("something else entirely")).is_empty());
  }

  #[test]
  fn a_row_missing_its_protocol_separator_is_dropped() {
    assert!(parse_redirect_list(&lines("ipv4 tcp15999 => 8080")).is_empty());
  }

  #[test]
  fn good_rows_survive_a_bad_one_beside_them() {
    let rules = parse_redirect_list(&lines(
      "ipv4 tcp:99999 => 2000 \nipv4 tcp:15996 => 80 \ngarbage",
    ));
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].host_port, 15996);
  }

  // -- existing rule lookup -------------------------------------------------

  fn rule(family: IpFamily, protocol: RedirProtocol, host: u16) -> RedirectRule {
    RedirectRule {
      family,
      protocol,
      host_port: host,
      guest_port: 8080,
    }
  }

  #[test]
  fn an_identical_rule_is_found() {
    let rules = vec![rule(IpFamily::V4, RedirProtocol::Tcp, 15999)];
    assert!(existing_rule(&rules, IpFamily::V4, RedirProtocol::Tcp, 15999).is_some());
  }

  /// `add` and `add-ipv6` keep independent bindings on the same number, so the
  /// same port in the other family is not a clash.
  #[test]
  fn the_same_port_in_the_other_family_is_not_a_clash() {
    let rules = vec![rule(IpFamily::V4, RedirProtocol::Tcp, 15999)];
    assert!(existing_rule(&rules, IpFamily::V6, RedirProtocol::Tcp, 15999).is_none());
  }

  #[test]
  fn the_same_port_on_the_other_protocol_is_not_a_clash() {
    let rules = vec![rule(IpFamily::V4, RedirProtocol::Tcp, 15999)];
    assert!(existing_rule(&rules, IpFamily::V4, RedirProtocol::Udp, 15999).is_none());
  }

  #[test]
  fn a_port_with_no_rule_is_not_found() {
    let rules = vec![rule(IpFamily::V4, RedirProtocol::Tcp, 15999)];
    assert!(existing_rule(&rules, IpFamily::V4, RedirProtocol::Tcp, 15998).is_none());
  }

  // -- adb rows -------------------------------------------------------------

  #[test]
  fn a_forward_row_keeps_the_host_port_it_bound() {
    let entry = ForwardEntry {
      serial: "emulator-5554".to_string(),
      local: "tcp:63388".to_string(),
      remote: "tcp:9090".to_string(),
    };
    let mapping = AdbMapping::from_entry(MappingKind::AdbForward, &entry);
    assert_eq!(mapping.bound_port, Some(63388));
    assert_eq!(mapping.connect, "tcp:9090");
  }

  /// The captured `reverse --list` row, whose first token is a transport
  /// label rather than a serial. The row itself still has to parse.
  #[test]
  fn the_real_reverse_row_parses_despite_its_host_label() {
    let entry = ForwardEntry {
      serial: "host-16".to_string(),
      local: "tcp:9091".to_string(),
      remote: "tcp:9092".to_string(),
    };
    let mapping = AdbMapping::from_entry(MappingKind::AdbReverse, &entry);
    assert_eq!(mapping.kind, MappingKind::AdbReverse);
    assert_eq!(mapping.bound_port, Some(9091));
  }

  /// A non-TCP socket spec has no port, and must not be invented.
  #[test]
  fn a_non_tcp_mapping_reports_no_port() {
    let entry = ForwardEntry {
      serial: "emulator-5554".to_string(),
      local: "localabstract:mysock".to_string(),
      remote: "tcp:9090".to_string(),
    };
    let mapping = AdbMapping::from_entry(MappingKind::AdbForward, &entry);
    assert_eq!(mapping.bound_port, None);
  }

  #[test]
  fn a_mapping_serialises_with_the_keys_the_ui_reads() {
    let entry = ForwardEntry {
      serial: "host-16".to_string(),
      local: "tcp:9091".to_string(),
      remote: "tcp:9092".to_string(),
    };
    let json = serde_json::to_string(&AdbMapping::from_entry(MappingKind::AdbReverse, &entry))
      .expect("serialize");
    assert!(json.contains("\"kind\":\"adbReverse\""), "{json}");
    assert!(json.contains("\"boundPort\":9091"), "{json}");
  }

  // -- removal errors -------------------------------------------------------

  #[test]
  fn a_missing_forward_is_reported_as_missing_and_names_the_host() {
    let error = map_remove_error(
      AdbError::Failed {
        verb: "forward".to_string(),
        message: "listener 'tcp:9090' not found".to_string(),
        code: Some(1),
      },
      MappingKind::AdbForward,
      9090,
    );
    assert_eq!(error.kind, NetErrorKind::NotFound);
    assert!(error.message.contains("9090"), "{}", error.message);
    assert!(
      error.message.contains("this computer"),
      "a forward listens on the host: {}",
      error.message
    );
  }

  #[test]
  fn a_missing_reverse_says_the_port_was_inside_the_device() {
    let error = map_remove_error(
      AdbError::Failed {
        verb: "reverse".to_string(),
        message: "listener 'tcp:9091' not found".to_string(),
        code: Some(1),
      },
      MappingKind::AdbReverse,
      9091,
    );
    assert!(
      error.message.contains("inside the device"),
      "{}",
      error.message
    );
  }

  /// An unrelated adb failure must keep adb's own words rather than being
  /// relabelled "not found".
  #[test]
  fn an_unrelated_failure_keeps_its_own_message() {
    let error = map_remove_error(
      AdbError::Failed {
        verb: "forward".to_string(),
        message: "device offline".to_string(),
        code: Some(1),
      },
      MappingKind::AdbForward,
      9090,
    );
    assert_ne!(error.kind, NetErrorKind::NotFound);
    assert!(error.message.contains("offline"), "{}", error.message);
  }

  // -- host port rules, applied through this module's entry points ----------

  /// Proven against the emulator: it accepts `tcp:0:8080` and binds nothing.
  #[test]
  fn port_zero_is_refused_for_a_redirect() {
    let issue = classify_host_port(0, MappingKind::EmulatorRedirect);
    assert_eq!(issue, Some(PortIssue::NotARealPort));
  }

  /// But it is adb's documented way of asking for a free port, so a forward
  /// must allow it.
  #[test]
  fn port_zero_is_allowed_for_an_adb_forward() {
    assert_eq!(classify_host_port(0, MappingKind::AdbForward), None);
  }
}
