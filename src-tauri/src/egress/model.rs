//! What crosses IPC. Mirrors `src/types/egress.ts` field for field.
//!
//! No type here carries a password, a key or a share link. The stored forms
//! with secrets are in [`super::library`], and only their `entry()` views
//! leave this crate.

use serde::{Deserialize, Deserializer, Serialize};
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyProtocol {
  Http,
  Https,
  Socks4,
  Socks5,
  Shadowsocks,
  Vless,
  Vmess,
  Trojan,
}

impl ProxyProtocol {
  /// True for the protocols the downloaded Xray core runs.
  pub fn needs_core(self) -> bool {
    matches!(self, Self::Vless | Self::Vmess | Self::Trojan)
  }

  /// The URL scheme of an export line.
  pub fn scheme(self) -> &'static str {
    match self {
      Self::Http => "http",
      Self::Https => "https",
      Self::Socks4 => "socks4",
      Self::Socks5 => "socks5",
      Self::Shadowsocks => "ss",
      Self::Vless => "vless",
      Self::Vmess => "vmess",
      Self::Trojan => "trojan",
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VpnProtocol {
  Wireguard,
}

/// The protocol of an import item, which can be either kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum AnyProtocol {
  Proxy(ProxyProtocol),
  Vpn(VpnProtocol),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteCheck {
  /// RFC 3339.
  pub at: String,
  pub ok: bool,
  pub exit_ip: Option<String>,
  /// ISO 3166-1 alpha-2, upper case.
  pub country: Option<String>,
  pub latency_ms: Option<u64>,
  /// True when TCP port 853 answered through the route.
  pub dns_reachable: Option<bool>,
  pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteKind {
  Proxy,
  Vpn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyEntry {
  /// Always [`RouteKind::Proxy`].
  pub kind: RouteKind,
  pub id: String,
  pub name: String,
  pub tags: Vec<String>,
  pub created_at: String,
  pub updated_at: String,
  pub last_check: Option<RouteCheck>,
  pub protocol: ProxyProtocol,
  pub host: String,
  pub port: u16,
  pub username: Option<String>,
  pub has_secret: bool,
  pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VpnEntry {
  /// Always [`RouteKind::Vpn`].
  pub kind: RouteKind,
  pub id: String,
  pub name: String,
  pub tags: Vec<String>,
  pub created_at: String,
  pub updated_at: String,
  pub last_check: Option<RouteCheck>,
  pub protocol: VpnProtocol,
  pub endpoint: String,
  pub addresses: Vec<String>,
  pub dns: Vec<String>,
}

/// Either entry. Each carries its own `kind`, so no outer tag is needed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum RouteEntry {
  Proxy(ProxyEntry),
  Vpn(VpnEntry),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Assignment {
  pub device_id: String,
  pub route_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressLibrary {
  pub proxies: Vec<ProxyEntry>,
  pub vpns: Vec<VpnEntry>,
  pub assignments: Vec<Assignment>,
}

/// Create (no `id`) or update (with `id`) a proxy, from a link or from fields.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyInput {
  #[serde(default)]
  pub id: Option<String>,
  #[serde(default)]
  pub name: Option<String>,
  #[serde(default)]
  pub tags: Option<Vec<String>>,
  #[serde(default)]
  pub link: Option<String>,
  #[serde(default)]
  pub protocol: Option<ProxyProtocol>,
  #[serde(default)]
  pub host: Option<String>,
  #[serde(default)]
  pub port: Option<u16>,
  /// Omitted keeps the stored value on update; `null` clears it.
  #[serde(default, deserialize_with = "present")]
  pub username: Option<Option<String>>,
  /// Omitted keeps the stored secret on update; `null` clears it.
  #[serde(default, deserialize_with = "present")]
  pub password: Option<Option<String>>,
  #[serde(default)]
  pub cipher: Option<String>,
}

impl fmt::Debug for ProxyInput {
  /// No secret in a log line or a panic message.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.debug_struct("ProxyInput")
      .field("id", &self.id)
      .field("name", &self.name)
      .field("link", &self.link.as_ref().map(|_| "…"))
      .field("protocol", &self.protocol)
      .field("host", &self.host)
      .field("port", &self.port)
      .field("username", &self.username)
      .field(
        "password",
        &self.password.as_ref().map(|p| p.as_ref().map(|_| "…")),
      )
      .finish()
  }
}

/// A field that is present in the JSON, even as `null`, becomes `Some`.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
  D: Deserializer<'de>,
  T: Deserialize<'de>,
{
  T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportItem {
  pub line: usize,
  pub kind: RouteKind,
  pub ok: bool,
  pub name: Option<String>,
  pub protocol: Option<AnyProtocol>,
  pub address: Option<String>,
  pub duplicate_of: Option<String>,
  pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportFormat {
  Lines,
  Json,
  Wireguard,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPreview {
  pub format: ImportFormat,
  pub items: Vec<ImportItem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
  pub added: usize,
  pub skipped: usize,
  pub ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExportFormat {
  Txt,
  Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TcpCoverage {
  Route,
  Direct,
}

/// Where a guest's DNS goes. Each value that is not `Route` says why: the
/// host resolver of this computer answers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DnsCoverage {
  /// As encrypted DNS through the route.
  Route,
  /// The device has no route.
  Direct,
  /// The route was never checked, and encrypted DNS goes on only after a
  /// check reached port 853.
  Unchecked,
  /// The route's last check did not reach port 853.
  NoEncryptedDns,
  /// The guard is not on yet: from the start until the boot is complete.
  NotYet,
}

/// Where a guest's UDP (other than DNS) and IPv6 go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UdpCoverage {
  /// Blocked inside the guest.
  Blocked,
  /// The device has no route.
  Direct,
  /// Direct: the image has no `su`, so no firewall rule can block it.
  NoRoot,
  /// Direct until the guard is on: from the start until the boot is
  /// complete.
  NotYet,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteCoverage {
  pub tcp: TcpCoverage,
  pub dns: DnsCoverage,
  pub udp: UdpCoverage,
}

impl RouteCoverage {
  /// No route: everything leaves this computer directly.
  pub const DIRECT: Self = Self {
    tcp: TcpCoverage::Direct,
    dns: DnsCoverage::Direct,
    udp: UdpCoverage::Direct,
  };

  /// TCP through the gateway, before any guard is in place.
  pub const TCP_ONLY: Self = Self {
    tcp: TcpCoverage::Route,
    dns: DnsCoverage::NotYet,
    udp: UdpCoverage::NotYet,
  };

  /// True when a guard in the guest is on: a reboot or a snapshot load can
  /// take it away.
  pub fn guarded(self) -> bool {
    self.dns == DnsCoverage::Route || self.udp == UdpCoverage::Blocked
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteState {
  Direct,
  Pending,
  Active,
  Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRoute {
  pub device_id: String,
  pub route_id: Option<String>,
  pub state: RouteState,
  pub coverage: RouteCoverage,
  pub error: Option<String>,
  pub bytes_up: u64,
  pub bytes_down: u64,
}

impl DeviceRoute {
  pub fn direct(device_id: &str) -> Self {
    Self {
      device_id: device_id.to_string(),
      route_id: None,
      state: RouteState::Direct,
      coverage: RouteCoverage::DIRECT,
      error: None,
      bytes_up: 0,
      bytes_down: 0,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreStatus {
  pub installed: bool,
  pub version: Option<String>,
  pub needed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoreProgress {
  pub received: u64,
  pub total: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum EgressErrorKind {
  Invalid,
  NotFound,
  Assigned,
  Unreachable,
  Storage,
  Core,
}

/// Every command error. `message` is a sentence and never holds a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EgressError {
  pub kind: EgressErrorKind,
  pub message: String,
}

impl EgressError {
  pub fn new(kind: EgressErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }

  pub fn invalid(message: impl Into<String>) -> Self {
    Self::new(EgressErrorKind::Invalid, message)
  }

  pub fn not_found() -> Self {
    Self::new(
      EgressErrorKind::NotFound,
      "No saved route has this id. It may have been deleted.",
    )
  }

  pub fn storage(message: impl Into<String>) -> Self {
    Self::new(EgressErrorKind::Storage, message)
  }
}

impl fmt::Display for EgressError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for EgressError {}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  /// Every name the interface reads, pinned against `src/types/egress.ts`.
  #[test]
  fn the_wire_shape_matches_the_typescript_contract() {
    let proxy = ProxyEntry {
      kind: RouteKind::Proxy,
      id: "p".into(),
      name: "n".into(),
      tags: vec![],
      created_at: "t".into(),
      updated_at: "t".into(),
      last_check: None,
      protocol: ProxyProtocol::Socks5,
      host: "h".into(),
      port: 1,
      username: None,
      has_secret: true,
      detail: None,
    };
    let value = serde_json::to_value(RouteEntry::Proxy(proxy)).expect("json");
    let mut keys: Vec<&str> = value
      .as_object()
      .expect("object")
      .keys()
      .map(String::as_str)
      .collect();
    keys.sort_unstable();
    assert_eq!(
      keys,
      vec![
        "createdAt",
        "detail",
        "hasSecret",
        "host",
        "id",
        "kind",
        "lastCheck",
        "name",
        "port",
        "protocol",
        "tags",
        "updatedAt",
        "username"
      ]
    );
    assert_eq!(value["kind"], "proxy");
    assert_eq!(value["protocol"], "socks5");

    let route = serde_json::to_value(DeviceRoute::direct("d")).expect("json");
    assert_eq!(
      route,
      json!({
        "deviceId": "d",
        "routeId": null,
        "state": "direct",
        "coverage": { "tcp": "direct", "dns": "direct", "udp": "direct" },
        "error": null,
        "bytesUp": 0,
        "bytesDown": 0,
      })
    );
    let error = serde_json::to_value(EgressError::not_found()).expect("json");
    assert_eq!(error["kind"], "notFound");
    assert_eq!(
      serde_json::to_value(AnyProtocol::Vpn(VpnProtocol::Wireguard)).expect("json"),
      json!("wireguard")
    );
    assert_eq!(
      serde_json::to_value(ImportFormat::Wireguard).expect("json"),
      json!("wireguard")
    );
  }

  #[test]
  fn an_omitted_password_differs_from_a_null_one() {
    let omitted: ProxyInput = serde_json::from_value(json!({ "id": "a" })).expect("parse");
    assert_eq!(omitted.password, None);
    let cleared: ProxyInput =
      serde_json::from_value(json!({ "id": "a", "password": null })).expect("parse");
    assert_eq!(cleared.password, Some(None));
    let set: ProxyInput = serde_json::from_value(json!({ "password": "hunter2" })).expect("parse");
    assert_eq!(set.password, Some(Some("hunter2".into())));
    assert!(!format!("{set:?}").contains("hunter2"));
  }
}
