//! Route engines that need more than a socket: WireGuard in user space,
//! Shadowsocks, and the Xray core for VLESS, VMess and Trojan.
//!
//! Each engine turns an [`Upstream`] into a [`SharedDialer`].
//! [`crate::egress`] decides when to start and close one.
//!
//! [`Upstream`]: crate::egress::upstream::Upstream

mod dns;
mod shadowsocks;
mod wireguard;
mod xray;
mod xray_core;
pub mod xray_link;

use crate::egress::upstream::{DialError, SharedDialer, WireGuardConfig};
use std::path::Path;

/// Bring up a user-space WireGuard tunnel and dial TCP through it.
pub async fn wireguard(config: &WireGuardConfig) -> Result<SharedDialer, DialError> {
  wireguard::start(config).await
}

/// Dial through a Shadowsocks server.
pub async fn shadowsocks(
  host: &str,
  port: u16,
  method: &str,
  password: &str,
) -> Result<SharedDialer, DialError> {
  shadowsocks::dialer(host, port, method, password)
}

/// Refuse a Shadowsocks cipher or key this build cannot use, before a route
/// with it is saved.
pub fn check_shadowsocks(method: &str, password: &str) -> Result<(), DialError> {
  shadowsocks::check(method, password)
}

/// Run the Xray core for one share link and dial through it. `data_root` is
/// the app's data folder, where the core is installed.
pub async fn xray(link: &str, data_root: &Path) -> Result<SharedDialer, DialError> {
  xray::start(link, data_root).await
}

/// Version of the installed Xray core under `data_root`, if any.
pub fn core_version(data_root: &Path) -> Option<String> {
  xray_core::installed(data_root).map(|(version, _)| version)
}

/// Download, verify and install the pinned Xray core under `data_root`.
/// Calls `progress(received, total)` while it downloads. Returns the
/// installed version.
pub async fn install_core(
  data_root: &Path,
  progress: impl Fn(u64, Option<u64>) + Send + Sync,
) -> Result<String, DialError> {
  xray_core::install(data_root, progress).await
}
