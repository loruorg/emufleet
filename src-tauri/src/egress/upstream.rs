//! What a route is once parsed, and how a connection is opened through it.
//!
//! The gateway knows nothing about protocols. It asks a [`Dialer`] for a byte
//! stream to a [`Target`] and copies bytes. Each protocol supplies a dialer:
//! HTTP and SOCKS here in `egress`, the rest in [`crate::tunnel`].

use serde::{Deserialize, Serialize};
use std::fmt;
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};

/// A parsed route, secrets included. Never serialized to the interface.
#[derive(Clone, PartialEq, Eq)]
pub enum Upstream {
  /// HTTP proxy with CONNECT. `tls` is an HTTPS proxy: TLS to the proxy itself.
  Http {
    host: String,
    port: u16,
    tls: bool,
    username: Option<String>,
    password: Option<String>,
  },
  /// SOCKS4, or SOCKS4a when the target is a domain.
  Socks4 {
    host: String,
    port: u16,
    user_id: Option<String>,
  },
  Socks5 {
    host: String,
    port: u16,
    username: Option<String>,
    password: Option<String>,
  },
  Shadowsocks {
    host: String,
    port: u16,
    /// Cipher name as in a share link, such as `chacha20-ietf-poly1305`.
    method: String,
    password: String,
  },
  /// A `vless://`, `vmess://` or `trojan://` share link, run by the Xray core.
  Xray {
    link: String,
  },
  WireGuard(WireGuardConfig),
}

impl fmt::Debug for Upstream {
  /// No secret in a log line or a panic message.
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Http {
        host, port, tls, ..
      } => {
        write!(f, "{}://{host}:{port}", if *tls { "https" } else { "http" })
      }
      Self::Socks4 { host, port, .. } => write!(f, "socks4://{host}:{port}"),
      Self::Socks5 { host, port, .. } => write!(f, "socks5://{host}:{port}"),
      Self::Shadowsocks {
        host, port, method, ..
      } => write!(f, "ss://{method}@{host}:{port}"),
      Self::Xray { link } => write!(f, "{}://…", link.split("://").next().unwrap_or("xray")),
      Self::WireGuard(config) => write!(f, "wireguard://{}", config.endpoint),
    }
  }
}

/// A WireGuard `[Interface]` with one `[Peer]`. Keys are base64, as in a
/// `.conf` file.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WireGuardConfig {
  pub private_key: String,
  /// CIDR, such as `10.64.0.2/32` and `fd00::2/128`.
  pub addresses: Vec<String>,
  /// Resolvers inside the tunnel.
  pub dns: Vec<String>,
  pub mtu: Option<u16>,
  pub peer_public_key: String,
  pub preshared_key: Option<String>,
  /// `host:port` of the peer.
  pub endpoint: String,
  pub allowed_ips: Vec<String>,
  pub persistent_keepalive: Option<u16>,
}

/// Where a connection should go.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
  Ip(SocketAddr),
  /// Resolved by the route, never by this computer.
  Domain(String, u16),
}

impl fmt::Display for Target {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      Self::Ip(addr) => write!(f, "{addr}"),
      Self::Domain(host, port) => write!(f, "{host}:{port}"),
    }
  }
}

/// A connected byte stream through a route.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}
pub type BoxStream = Box<dyn Stream>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DialErrorKind {
  /// The route itself does not answer.
  Unreachable,
  /// The route refused the credentials.
  Auth,
  /// The route answered but refused or could not reach the target.
  Refused,
  Timeout,
  /// The route answered with something that is not its protocol.
  Protocol,
  /// This build cannot run the route, or a part it needs is not installed.
  Unsupported,
}

/// A failure with a sentence worth showing. Never contains a secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DialError {
  pub kind: DialErrorKind,
  pub message: String,
}

impl DialError {
  pub fn new(kind: DialErrorKind, message: impl Into<String>) -> Self {
    Self {
      kind,
      message: message.into(),
    }
  }
}

impl fmt::Display for DialError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    f.write_str(&self.message)
  }
}

impl std::error::Error for DialError {}

pub type DialFuture<'a> = Pin<Box<dyn Future<Output = Result<BoxStream, DialError>> + Send + 'a>>;

/// Opens connections through one route. Shared by every device on that route.
pub trait Dialer: Send + Sync {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a>;

  /// Stop background work: a tunnel, a child process. Idempotent. Called
  /// when the last device leaves the route.
  fn close(&self) {}
}

pub type SharedDialer = Arc<dyn Dialer>;
