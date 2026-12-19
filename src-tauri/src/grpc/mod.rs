//! The emulator's gRPC control service: screen frames pushed when the screen
//! changes, and touch input.
//!
//! Each emulator this app starts gets `-grpc <port> -grpc-use-token`
//! ([`launch_args`]). The port follows from the console port ([`port_for`]),
//! so it needs no pool of its own and two starts cannot take the same one. The
//! emulator writes the port and a random token to its discovery file
//! ([`discovery`]); every call sends the token as `authorization: Bearer`.
//! The service listens on loopback only.
//!
//! An emulator can have no service: an adopted one started without `-grpc`,
//! an older emulator, or a port that another program holds (the emulator then
//! starts without the service). [`link::Link`] then has no controller, and the
//! callers use adb and the console.
//!
//! Measured on emulator 36.2.12 with an Android 36 image at 1080x2400:
//!
//! - `streamScreenshot` at 288x640 RGBA during a drag: 40 frames a second,
//!   frames 1.3 ms old when they arrive. Full size: 43 frames a second, 8 ms.
//!   A still screen sends nothing.
//! - Touch coordinates are touch-panel pixels: a touch at (300, 200) gave
//!   `ABS_MT_POSITION` (9101, 2730) of 32767 in every rotation.
//! - The image turns with the emulator's own rotation (the console `rotate`)
//!   and says so in `format.rotation`. The rows are top first.
//! - `sendKey` does nothing on an AVD with `hw.keyboard=no`: the guest has no
//!   keyboard device to receive it.
//!
//! The client is generated from a subset of the emulator's
//! `emulator_controller.proto` (Apache-2.0, in [`proto`]): `protox` and
//! `tonic-prost-build` 0.14, server and transport code off. The generated file
//! is in the repository, so the build needs no `protoc`.

pub mod client;
pub mod discovery;
pub mod link;

use crate::runtime::port_pool;

/// The generated messages and client.
#[allow(clippy::all, clippy::pedantic, missing_docs, unreachable_pub)]
pub mod control {
  include!("proto/android.emulation.control.rs");
}

/// The gRPC port is the console port plus this. The console pool is
/// 5554..=5682, so gRPC ports are 17554..=17682: clear of the console and
/// adb ports, the private adb server and the local API.
pub const PORT_OFFSET: u16 = 12_000;

/// The gRPC port for an emulator on this console port. `None` for a port
/// outside the console pool.
pub fn port_for(console: u16) -> Option<u16> {
  port_pool::is_console_port(console)
    .then(|| console.checked_add(PORT_OFFSET))
    .flatten()
}

/// The flags that start the gRPC service with a token. Empty for a console
/// port outside the pool.
pub fn launch_args(console: u16) -> Vec<String> {
  port_for(console)
    .map(|port| {
      vec![
        "-grpc".to_string(),
        port.to_string(),
        "-grpc-use-token".to_string(),
      ]
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::runtime::adb_server;

  #[test]
  fn every_console_port_has_its_own_grpc_port_outside_the_other_ranges() {
    let mut seen = std::collections::HashSet::new();
    for console in port_pool::console_ports() {
      let port = port_for(console).expect("a pool port has a gRPC port");
      assert!(seen.insert(port), "{port} is used twice");
      assert!(
        !(port_pool::CONSOLE_PORT_MIN..=port_pool::CONSOLE_PORT_MAX + 1).contains(&port),
        "{port} is in the console range"
      );
      assert_ne!(port, adb_server::SERVER_PORT);
      // The local API listens on 47321 by default.
      assert!(port < 47_000, "{port} is near the local API");
    }
  }

  #[test]
  fn a_port_outside_the_pool_gets_no_service() {
    assert_eq!(port_for(5555), None);
    assert_eq!(port_for(5960), None);
    assert!(launch_args(5555).is_empty());
  }

  #[test]
  fn the_flags_ask_for_a_token() {
    assert_eq!(launch_args(5554), vec!["-grpc", "17554", "-grpc-use-token"]);
  }
}
