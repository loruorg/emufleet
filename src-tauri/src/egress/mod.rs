//! Routes: saved proxies and VPNs, and the local gateway that carries the
//! traffic of an app through one.
//!
//! [`upstream`] is the seam between this module and [`crate::tunnel`]: a
//! parsed route ([`upstream::Upstream`]) goes in, a [`upstream::Dialer`]
//! comes out.
//!
//! - [`model`]: what crosses IPC, field for field `src/types/egress.ts`.
//! - [`formats`]: proxy lines, share links, WireGuard text, the exports.
//! - [`library`]: the saved routes, in one owner-only file.
//! - [`dial`]: HTTP CONNECT, SOCKS4/4a and SOCKS5 dialers.
//! - [`gateway`]: the HTTP proxy of an app on 127.0.0.1. It fails closed.
//! - [`runtime`]: which app has which gateway, one dialer per route.
//! - [`check`]: exit address and latency of a route. [`locate`]: the country
//!   and the area of its exit. [`https`]: the request of both.
//! - [`service`]: what the commands and the API call.

pub mod check;
pub mod dial;
pub mod events;
pub mod formats;
pub mod gateway;
pub mod https;
pub mod library;
pub mod locate;
pub mod model;
pub mod runtime;
pub mod service;
pub mod upstream;

#[cfg(test)]
pub mod testing;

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
