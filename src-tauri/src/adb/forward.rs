//! Port forwarding, in both directions.
//!
//! `forward` maps a socket on the **host** to one on the **device**;
//! `reverse` maps a socket on the **device** to one on the host. Both are
//! per-device state held by the adb *server*, not by this app, so they outlive
//! the process that created them and have to be cleaned up deliberately.
//!
//! # `--list` ignores `-s`
//!
//! Verified on this machine, and it is a trap worth naming:
//!
//! ```text
//! $ adb -s emulator-5554 forward tcp:0 tcp:9090
//! 58015
//! $ adb forward --list
//! emulator-5554 tcp:58015 tcp:9090
//! $ adb -s emulator-5554 forward --list
//! emulator-5554 tcp:58015 tcp:9090
//! $ adb -s emulator-9999 forward --list      # no such device
//! emulator-5554 tcp:58015 tcp:9090
//! exit=0
//! ```
//!
//! `forward --list` returns **every device's** forwards whatever `-s` says, and
//! succeeds for a serial that does not exist. Anything that trusts `-s` here
//! will show one device the forwards of another. [`list`] filters by serial in
//! this process instead. (`reverse --list` really is per-device, because it has
//! to reach the device to ask.)
//!
//! # `tcp:0`
//!
//! `adb forward tcp:0 tcp:9090` lets the host kernel pick a free port and
//! prints the number it picked — `58015` above — on stdout. That is the only
//! way to get a forward without racing another process for a fixed port, so
//! [`add`] returns it.

use super::parse::{self, ForwardEntry};
use super::{Adb, AdbError, QUICK_TIMEOUT};
use crate::adb::serial::Serial;
use std::fmt;

/// The socket-spec schemes adb accepts, quoted from `adb --help` on
/// platform-tools 36.0.0:
///
/// ```text
/// tcp:<port> (<local> may be "tcp:0" to pick any open port)
/// localabstract:<unix domain socket name>
/// localreserved:<unix domain socket name>
/// localfilesystem:<unix domain socket name>
/// dev:<character device name>
/// dev-raw:<character device name> (open device in raw mode)
/// jdwp:<process pid> (remote only)
/// vsock:<CID>:<port> (remote only)
/// acceptfd:<fd> (listen only)
/// ```
pub const SOCKET_SCHEMES: &[&str] = &[
  "tcp",
  "localabstract",
  "localreserved",
  "localfilesystem",
  "dev",
  "dev-raw",
  "jdwp",
  "vsock",
  "acceptfd",
];

/// A validated `adb` socket specification.
///
/// A newtype so a spec cannot be assembled by string concatenation at a call
/// site and reach adb unchecked. adb's own error for a bad one is
/// `adb: error: cannot bind listener: …`, which says nothing about which half
/// was wrong.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SocketSpec(String);

impl SocketSpec {
  /// Validate a spec such as `tcp:8080` or `localabstract:chrome_devtools_remote`.
  pub fn parse(text: &str) -> Result<Self, AdbError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
      return Err(AdbError::Rejected("No socket was given.".to_string()));
    }
    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
      return Err(AdbError::Rejected(format!(
        "{trimmed:?} is not a socket specification: it contains whitespace."
      )));
    }
    let Some((scheme, rest)) = trimmed.split_once(':') else {
      return Err(AdbError::Rejected(format!(
        "{trimmed:?} is missing its scheme. Use one of: {}.",
        SOCKET_SCHEMES.join(", ")
      )));
    };
    if !SOCKET_SCHEMES.contains(&scheme) {
      return Err(AdbError::Rejected(format!(
        "{scheme:?} is not a socket scheme adb knows. Use one of: {}.",
        SOCKET_SCHEMES.join(", ")
      )));
    }
    if rest.is_empty() {
      return Err(AdbError::Rejected(format!(
        "{trimmed:?} has a scheme but no value after it."
      )));
    }
    if scheme == "tcp" && rest.parse::<u16>().is_err() {
      return Err(AdbError::Rejected(format!(
        "{rest:?} is not a TCP port. Use 1-65535, or 0 to let the host pick one."
      )));
    }
    Ok(Self(trimmed.to_string()))
  }

  /// A `tcp:<port>` spec.
  pub fn tcp(port: u16) -> Self {
    Self(format!("tcp:{port}"))
  }

  pub fn as_str(&self) -> &str {
    &self.0
  }

  /// The port, for a `tcp:` spec.
  pub fn tcp_port(&self) -> Option<u16> {
    self.0.strip_prefix("tcp:")?.parse().ok()
  }

  /// True for `tcp:0`, which asks the host kernel to pick a free port.
  pub fn is_ephemeral(&self) -> bool {
    self.tcp_port() == Some(0)
  }
}

impl fmt::Display for SocketSpec {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.0)
  }
}

/// Which direction a mapping runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
  /// Host socket → device socket.
  Forward,
  /// Device socket → host socket.
  Reverse,
}

impl Direction {
  fn verb(self) -> &'static str {
    match self {
      Self::Forward => "forward",
      Self::Reverse => "reverse",
    }
  }
}

/// What a successful [`add`] produced.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ForwardCreated {
  pub local: String,
  pub remote: String,
  /// The port adb actually bound. Differs from the requested one exactly when
  /// `tcp:0` was asked for, in which case adb prints the number it picked.
  pub bound_port: Option<u16>,
}

/// Build the argv for adding a mapping. Pure.
///
/// The order is adb's: `forward [--no-rebind] LOCAL REMOTE`, and
/// `reverse [--no-rebind] REMOTE LOCAL` — note the operands swap with the
/// direction, because both verbs name the *listening* side first.
pub fn add_args(
  direction: Direction,
  listen: &SocketSpec,
  connect: &SocketSpec,
  no_rebind: bool,
) -> Vec<String> {
  let mut args = vec![direction.verb().to_string()];
  if no_rebind {
    args.push("--no-rebind".to_string());
  }
  args.push(listen.as_str().to_string());
  args.push(connect.as_str().to_string());
  args
}

/// Read the port adb printed for a `tcp:0` request.
///
/// Real captured output: `adb -s emulator-5554 forward tcp:0 tcp:9090` printed
/// `58015` on stdout and nothing else. A fixed-port request prints nothing.
pub fn parse_bound_port(stdout: &str) -> Option<u16> {
  stdout.trim().lines().next()?.trim().parse().ok()
}

/// Create a mapping.
///
/// `listen` is the side that binds — the host for [`Direction::Forward`], the
/// device for [`Direction::Reverse`] — and `connect` is where traffic is sent.
pub async fn add(
  adb: &Adb,
  serial: &Serial,
  direction: Direction,
  listen: &SocketSpec,
  connect: &SocketSpec,
  no_rebind: bool,
) -> Result<ForwardCreated, AdbError> {
  let args = add_args(direction, listen, connect, no_rebind);
  let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
  let captured = adb
    .run(serial, &borrowed, QUICK_TIMEOUT)
    .await?
    .require(direction.verb())?;
  // For a fixed port the request *is* the answer, so falling back to the
  // requested port is right. For `tcp:0` it is not: adb printing nothing means
  // the port is unknown, and falling back would report the literal 0 as a
  // bound port — a number nothing is listening on, shown to the user as though
  // something were.
  let bound_port = parse_bound_port(&captured.stdout_text()).or_else(|| {
    if listen.is_ephemeral() {
      None
    } else {
      listen.tcp_port()
    }
  });
  Ok(ForwardCreated {
    local: listen.as_str().to_string(),
    remote: connect.as_str().to_string(),
    bound_port,
  })
}

/// Remove one mapping, by the socket that is listening.
pub async fn remove(
  adb: &Adb,
  serial: &Serial,
  direction: Direction,
  listen: &SocketSpec,
) -> Result<(), AdbError> {
  adb
    .run(
      serial,
      &[direction.verb(), "--remove", listen.as_str()],
      QUICK_TIMEOUT,
    )
    .await?
    .require(direction.verb())?;
  Ok(())
}

/// The mappings that belong to this device.
///
/// **The two directions are filtered differently, and the difference is not
/// cosmetic.**
///
/// For [`Direction::Forward`] the serial filter is applied here rather than by
/// adb: `adb -s <serial> forward --list` returns every device's forwards
/// regardless of `-s`, and succeeds for a serial that does not exist. See the
/// module docs for the captured proof.
///
/// For [`Direction::Reverse`] the rows are taken unfiltered, because the first
/// token of a `reverse --list` row is a **transport label, not a serial**.
/// Captured on this machine:
///
/// ```text
/// $ adb -s emulator-5554 reverse tcp:9091 tcp:9092
/// 9091
/// $ adb -s emulator-5554 reverse --list
/// host-16 tcp:9091 tcp:9092
/// ```
///
/// Filtering those by serial dropped every row, so this returned an empty list
/// for every device with reverses, always. No filtering is needed anyway:
/// unlike `forward --list`, `reverse --list` has to reach the device to answer,
/// so it is already per-device.
pub async fn list(
  adb: &Adb,
  serial: &Serial,
  direction: Direction,
) -> Result<Vec<ForwardEntry>, AdbError> {
  let captured = adb
    .run(serial, &[direction.verb(), "--list"], QUICK_TIMEOUT)
    .await?
    .require(direction.verb())?;
  let entries = parse::parse_forward_list(&captured.stdout_text());
  Ok(match direction {
    Direction::Forward => filter_by_serial(entries, serial),
    Direction::Reverse => entries,
  })
}

/// Keep only the rows belonging to one serial. Pure.
pub fn filter_by_serial(entries: Vec<ForwardEntry>, serial: &Serial) -> Vec<ForwardEntry> {
  entries
    .into_iter()
    .filter(|entry| entry.serial == serial.as_str())
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;

  fn spec(text: &str) -> SocketSpec {
    SocketSpec::parse(text).expect(text)
  }

  #[test]
  fn every_scheme_adb_documents_is_accepted() {
    for text in [
      "tcp:8080",
      "localabstract:chrome_devtools_remote",
      "localreserved:name",
      "localfilesystem:/data/local/tmp/sock",
      "dev:/dev/ttyS0",
      "dev-raw:/dev/ttyS0",
      "jdwp:1234",
      "vsock:3:9000",
      "acceptfd:7",
    ] {
      assert!(SocketSpec::parse(text).is_ok(), "{text} must be accepted");
    }
  }

  #[test]
  fn a_scheme_adb_does_not_know_is_refused_with_the_list() {
    let error = SocketSpec::parse("udp:53").expect_err("no udp");
    let message = error.to_string();
    assert!(message.contains("udp"), "{message}");
    assert!(message.contains("localabstract"), "{message}");
  }

  #[test]
  fn a_spec_with_no_scheme_is_refused() {
    assert!(SocketSpec::parse("8080").is_err());
    assert!(SocketSpec::parse("tcp:").is_err());
    assert!(SocketSpec::parse("").is_err());
    assert!(SocketSpec::parse("   ").is_err());
  }

  #[test]
  fn a_tcp_port_that_is_not_a_port_is_refused_before_adb_sees_it() {
    let error = SocketSpec::parse("tcp:notaport").expect_err("must refuse");
    assert!(error.to_string().contains("65535"), "{error}");
    assert!(SocketSpec::parse("tcp:70000").is_err(), "past a u16");
    assert!(SocketSpec::parse("tcp:-1").is_err());
  }

  #[test]
  fn whitespace_inside_a_spec_is_refused() {
    assert!(SocketSpec::parse("tcp:80 80").is_err());
    assert!(SocketSpec::parse("localabstract:a\nb").is_err());
  }

  /// `tcp:0` is the only way to get a forward without racing another process
  /// for a fixed port.
  #[test]
  fn tcp_zero_is_recognised_as_an_ephemeral_request() {
    assert!(spec("tcp:0").is_ephemeral());
    assert!(!spec("tcp:8080").is_ephemeral());
    assert!(!spec("localabstract:x").is_ephemeral());
    assert_eq!(SocketSpec::tcp(5037).as_str(), "tcp:5037");
    assert_eq!(spec("tcp:8080").tcp_port(), Some(8080));
    assert_eq!(spec("localabstract:x").tcp_port(), None);
  }

  /// The fallback in [`add`] must not answer an ephemeral request with the
  /// literal 0. `tcp:0` means "adb, pick one", so if adb printed no number the
  /// port is genuinely unknown; reporting 0 would show the user a port nothing
  /// is listening on as though something were.
  #[test]
  fn an_ephemeral_request_with_no_answer_reports_no_port_rather_than_zero() {
    let fallback = |listen: &SocketSpec, stdout: &str| -> Option<u16> {
      parse_bound_port(stdout).or_else(|| {
        if listen.is_ephemeral() {
          None
        } else {
          listen.tcp_port()
        }
      })
    };
    assert_eq!(fallback(&spec("tcp:0"), "58015\n"), Some(58015));
    assert_eq!(
      fallback(&spec("tcp:0"), ""),
      None,
      "0 is a request, never a bound port"
    );
    assert_eq!(
      fallback(&spec("tcp:8080"), ""),
      Some(8080),
      "a fixed request is its own answer"
    );
  }

  /// Both verbs name the listening side first, so the operands swap with the
  /// direction: `forward LOCAL REMOTE`, `reverse REMOTE LOCAL`.
  #[test]
  fn the_listening_side_is_always_the_first_operand() {
    assert_eq!(
      add_args(
        Direction::Forward,
        &spec("tcp:8080"),
        &spec("tcp:9090"),
        false
      ),
      vec!["forward", "tcp:8080", "tcp:9090"]
    );
    assert_eq!(
      add_args(
        Direction::Reverse,
        &spec("tcp:9090"),
        &spec("tcp:8080"),
        false
      ),
      vec!["reverse", "tcp:9090", "tcp:8080"]
    );
  }

  #[test]
  fn no_rebind_goes_before_the_operands() {
    assert_eq!(
      add_args(
        Direction::Forward,
        &spec("tcp:8080"),
        &spec("tcp:9090"),
        true
      ),
      vec!["forward", "--no-rebind", "tcp:8080", "tcp:9090"]
    );
  }

  /// Captured verbatim: the ephemeral request printed `58015` and nothing else.
  #[test]
  fn the_port_adb_picked_is_read_from_its_stdout() {
    assert_eq!(parse_bound_port("58015\n"), Some(58015));
    assert_eq!(parse_bound_port("  57283  "), Some(57283));
    assert_eq!(
      parse_bound_port(""),
      None,
      "a fixed-port request prints nothing"
    );
    assert_eq!(parse_bound_port("not a port"), None);
  }

  /// The trap this module exists to close: `forward --list` ignores `-s` and
  /// returns every device's rows, so one device would be shown another's.
  #[test]
  fn the_serial_filter_is_applied_here_because_adb_ignores_it() {
    let entries = parse::parse_forward_list(
      "emulator-5554 tcp:58015 tcp:9090\nemulator-5556 tcp:41001 tcp:8080\nemulator-5554 tcp:41002 localabstract:x\n",
    );
    assert_eq!(entries.len(), 3, "adb returned every device's rows");
    let mine = filter_by_serial(entries, &Serial::for_console_port(5554));
    assert_eq!(mine.len(), 2);
    assert!(mine.iter().all(|e| e.serial == "emulator-5554"));
    assert_eq!(mine[1].remote, "localabstract:x");
  }

  #[test]
  fn filtering_a_serial_with_no_rows_yields_nothing() {
    let entries = parse::parse_forward_list("emulator-5554 tcp:58015 tcp:9090\n");
    assert!(filter_by_serial(entries, &Serial::for_console_port(5600)).is_empty());
  }

  /// The regression this direction split exists for. A `reverse --list` row
  /// begins with a **transport label**, not a serial, so running it through
  /// [`filter_by_serial`] dropped every row — `list` returned an empty vector
  /// for every device that had reverses, always.
  ///
  /// Captured on this machine:
  ///
  /// ```text
  /// $ adb -s emulator-5554 reverse tcp:9091 tcp:9092
  /// 9091
  /// $ adb -s emulator-5554 reverse --list
  /// host-16 tcp:9091 tcp:9092
  /// ```
  #[test]
  fn a_reverse_row_is_labelled_by_transport_so_it_must_not_be_filtered_by_serial() {
    let entries =
      parse::parse_forward_list("host-16 tcp:9091 tcp:9092\nhost-17 tcp:9093 tcp:9094\n");
    assert_eq!(entries.len(), 2, "both reverses parsed");
    assert_eq!(
      entries[0].serial, "host-16",
      "a transport label, not a serial"
    );
    assert!(
      filter_by_serial(entries, &Serial::for_console_port(5554)).is_empty(),
      "which is exactly why `list` must not filter the reverse direction"
    );
  }

  #[test]
  fn a_direction_round_trips_as_snake_case() {
    let direction: Direction = serde_json::from_str("\"reverse\"").expect("parse");
    assert_eq!(direction, Direction::Reverse);
    assert_eq!(direction.verb(), "reverse");
    assert_eq!(Direction::Forward.verb(), "forward");
  }
}
