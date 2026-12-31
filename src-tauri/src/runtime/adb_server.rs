//! EmuFleet's own adb server.
//!
//! The stock adb server on port 5037 is shared with every other Android tool
//! on the machine. Such a server can have another key, a narrower emulator
//! port range, or be restarted by another tool at any time: a Play Store
//! device then stays `unauthorized`, and running devices drop off. Every
//! `adb` and `emulator` this app starts gets [`SERVER_PORT`] through
//! `ANDROID_ADB_SERVER_PORT` (see [`crate::runtime::proc::ManagedEnv`]), so
//! they use a server that only this app starts and stops.
//!
//! The watcher reads the transport list from the server socket directly, so
//! a poll starts no process.

use crate::runtime::proc;
use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The port of EmuFleet's adb server. Not 5037 (the shared default), not in
/// the emulator console range (5554 to 5683), and not the local API port.
pub const SERVER_PORT: u16 = 5137;

/// Deadline for one question on the server socket, once connected.
const QUERY_TIMEOUT: Duration = Duration::from_secs(2);
/// Deadline for the connect alone. Windows refuses a connect to a closed
/// loopback port only after about two seconds of SYN retries, so a connect
/// under [`QUERY_TIMEOUT`] took "no server" for "a foreign server".
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Deadline for `adb start-server`. A first start creates the key pair.
const START_TIMEOUT: Duration = Duration::from_secs(15);
/// Deadline for `adb kill-server` at exit.
const KILL_TIMEOUT: Duration = Duration::from_secs(5);

/// What the server says about one transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Transport {
  /// Online and authorised.
  Device,
  /// Known, but the guest has not accepted the host key.
  Unauthorized,
  /// Known, but not answering yet: a boot, a reboot or an adbd restart.
  Offline,
  /// Any other state adb reports (`recovery`, `sideload`, `bootloader`).
  Other(String),
}

impl Transport {
  fn parse(state: &str) -> Self {
    match state {
      "device" => Self::Device,
      "unauthorized" => Self::Unauthorized,
      "offline" | "connecting" | "authorizing" => Self::Offline,
      other => Self::Other(other.to_string()),
    }
  }
}

/// Parse the body of a `host:devices` reply: one `serial<TAB>state` per line.
/// Pure.
pub fn parse_devices(body: &str) -> HashMap<String, Transport> {
  body
    .lines()
    .filter_map(|line| {
      let (serial, state) = line.split_once('\t')?;
      Some((serial.trim().to_string(), Transport::parse(state.trim())))
    })
    .collect()
}

/// One host request in the adb wire format: four hex digits of length, then
/// the request.
fn request(service: &str) -> String {
  format!("{:04x}{service}", service.len())
}

/// Ask the server one host question and return the length-prefixed reply.
async fn query(service: &str) -> std::io::Result<String> {
  query_on(SERVER_PORT, service).await
}

/// [`query`] on any port, so a test can name a closed one. A connect that
/// nothing accepts in time counts as refused: no server is there.
async fn query_on(port: u16, service: &str) -> std::io::Result<String> {
  let connect = TcpStream::connect(("127.0.0.1", port));
  let mut stream = match tokio::time::timeout(CONNECT_TIMEOUT, connect).await {
    Ok(connected) => connected?,
    Err(_) => {
      return Err(std::io::Error::new(
        std::io::ErrorKind::ConnectionRefused,
        "nothing accepted a connection",
      ));
    }
  };
  let run = async {
    stream.write_all(request(service).as_bytes()).await?;
    let mut status = [0u8; 4];
    stream.read_exact(&mut status).await?;
    let mut length = [0u8; 4];
    stream.read_exact(&mut length).await?;
    let length = std::str::from_utf8(&length)
      .ok()
      .and_then(|hex| usize::from_str_radix(hex, 16).ok())
      .ok_or_else(|| std::io::Error::other("the adb server sent a bad length"))?;
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await?;
    let body = String::from_utf8_lossy(&body).into_owned();
    if &status == b"OKAY" {
      Ok(body)
    } else {
      Err(std::io::Error::other(format!(
        "the adb server refused: {body}"
      )))
    }
  };
  tokio::time::timeout(QUERY_TIMEOUT, run)
    .await
    .unwrap_or_else(|_| Err(std::io::Error::other("the adb server did not answer")))
}

/// Every transport the server knows, by serial. `None` when the server does
/// not answer.
pub async fn transports() -> Option<HashMap<String, Transport>> {
  query("host:devices")
    .await
    .ok()
    .map(|body| parse_devices(&body))
}

/// The state of EmuFleet's server, for the start preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerState {
  Running,
  /// Nothing listens on the port.
  Down,
  /// Something listens on the port and it is not an adb server.
  Foreign(String),
}

/// Ask the server for its version.
pub async fn state() -> ServerState {
  state_on(SERVER_PORT).await
}

async fn state_on(port: u16) -> ServerState {
  match query_on(port, "host:version").await {
    Ok(_) => ServerState::Running,
    Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => ServerState::Down,
    Err(error) => ServerState::Foreign(error.to_string()),
  }
}

/// Make sure the server runs, and start it if it does not.
pub async fn ensure_running(sdk_path: &Path) -> Result<(), String> {
  // Two devices that start together must not both start the server: the
  // second `start-server` finds the port taken and fails.
  static STARTING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
  let _turn = STARTING.lock().await;
  match state().await {
    ServerState::Running => return Ok(()),
    ServerState::Foreign(reason) => {
      return Err(format!(
        "Port {SERVER_PORT} is used by a program that is not EmuFleet's adb server ({reason}). \
         Stop that program and try again."
      ));
    }
    ServerState::Down => {}
  }
  let mut command = proc::hidden_command(crate::sdk::get_adb_path(sdk_path));
  command.arg("start-server");
  let output = proc::run_async(command, START_TIMEOUT)
    .await
    .map_err(|e| format!("Could not start the adb server: {e}"))?;
  if !output.success {
    return Err(format!(
      "Could not start the adb server on port {SERVER_PORT}: {}",
      output.stdout
    ));
  }
  Ok(())
}

/// Stop the server, at app exit. Blocking, because the exit handler has no
/// runtime left.
pub fn kill(sdk_path: &Path) {
  let mut command = proc::hidden_command(crate::sdk::get_adb_path(sdk_path));
  command.arg("kill-server");
  if let Err(error) = proc::run(command, KILL_TIMEOUT) {
    log::warn!("could not stop the adb server: {error}");
  }
}

#[cfg(test)]
mod tests {
  use super::{SERVER_PORT, ServerState, Transport, parse_devices, request, state_on};
  use crate::runtime::port_pool;

  /// A closed port is no server. On Windows the refusal takes about two
  /// seconds, as long as the old whole-query deadline, and the first start
  /// on a new machine failed with "Port 5137 is used by a program that is
  /// not EmuFleet's adb server".
  #[tokio::test]
  async fn a_closed_port_is_down_not_foreign() {
    let port = {
      let held = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("bind");
      held.local_addr().expect("addr").port()
    };
    assert_eq!(state_on(port).await, ServerState::Down);
  }

  /// Something that accepts and never answers is not an adb server.
  #[tokio::test]
  async fn a_silent_listener_is_foreign() {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
      .await
      .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let held = tokio::spawn(async move {
      let accepted = listener.accept().await;
      tokio::time::sleep(std::time::Duration::from_secs(5)).await;
      drop(accepted);
    });
    assert!(matches!(state_on(port).await, ServerState::Foreign(_)));
    held.abort();
  }

  #[test]
  fn the_server_port_collides_with_nothing_the_app_uses() {
    assert_ne!(SERVER_PORT, 5037, "the shared default is the problem");
    assert_ne!(SERVER_PORT, 47321, "the local API's default port");
    for console in port_pool::console_ports() {
      assert_ne!(SERVER_PORT, console);
      assert_ne!(Some(SERVER_PORT), port_pool::adb_port(console));
    }
  }

  #[test]
  fn a_request_is_prefixed_with_its_hex_length() {
    assert_eq!(request("host:devices"), "000chost:devices");
    assert_eq!(request("host:version"), "000chost:version");
  }

  #[test]
  fn the_device_list_is_parsed_by_serial() {
    let parsed = parse_devices(
      "emulator-5554\tdevice\nemulator-5556\tunauthorized\nemulator-5558\toffline\n\
       emulator-5560\trecovery\n",
    );
    assert_eq!(parsed["emulator-5554"], Transport::Device);
    assert_eq!(parsed["emulator-5556"], Transport::Unauthorized);
    assert_eq!(parsed["emulator-5558"], Transport::Offline);
    assert_eq!(
      parsed["emulator-5560"],
      Transport::Other("recovery".to_string())
    );
    assert!(parse_devices("").is_empty());
  }
}
