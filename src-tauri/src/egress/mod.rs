//! Routes: saved proxies and VPNs, and the local gateway that carries a
//! device's traffic through one.
//!
//! [`upstream`] is the seam between this module and [`crate::tunnel`]: a
//! parsed route ([`upstream::Upstream`]) goes in, a [`upstream::Dialer`]
//! comes out.
//!
//! - [`model`]: what crosses IPC, field for field `src/types/egress.ts`.
//! - [`formats`]: proxy lines, share links, WireGuard text, the exports.
//! - [`library`]: the saved routes, in one owner-only file.
//! - [`dial`]: HTTP CONNECT, SOCKS4/4a and SOCKS5 dialers.
//! - [`gateway`]: the per-device HTTP proxy on 127.0.0.1. It fails closed.
//! - [`runtime`]: which device has which gateway, one dialer per route.
//! - [`check`]: exit address, latency and encrypted DNS through a route.
//! - [`guard`]: encrypted DNS and UDP/IPv6 blocking inside the guest.
//! - [`guest`]: keeps each routed guest's guards in line with its route.
//! - [`watch`]: the route timer.
//! - [`service`]: what the commands, the API and the device lifecycle call.

pub mod check;
pub mod dial;
pub mod events;
pub mod formats;
pub mod gateway;
pub mod guard;
pub mod guest;
pub mod library;
pub mod model;
pub mod runtime;
pub mod service;
pub mod upstream;
pub mod watch;

#[cfg(test)]
pub mod testing;

pub use service::{
  device_ready, forget_device, launch_route, migrate_legacy, prepare_launch, release_all,
  release_instance, resume_adopted,
};

use std::sync::OnceLock;

/// The saved routes, read from the data root on first use.
pub fn library() -> &'static library::LibraryStore {
  static STORE: OnceLock<library::LibraryStore> = OnceLock::new();
  STORE.get_or_init(|| {
    library::LibraryStore::open(crate::paths::config_dir().join(library::LIBRARY_FILE))
  })
}

/// The live gateways and dialers. In memory only.
pub fn runtime() -> &'static runtime::Runtime {
  static RUNTIME: OnceLock<runtime::Runtime> = OnceLock::new();
  RUNTIME.get_or_init(runtime::Runtime::new)
}
