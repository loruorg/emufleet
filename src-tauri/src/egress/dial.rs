//! Dialers for the routes that need only a socket: HTTP CONNECT (plain or
//! over TLS), SOCKS4 and 4a, and SOCKS5. The other protocols come from
//! [`crate::tunnel`].
//!
//! A target domain always travels to the route as a name, so the route
//! resolves it. Only the route's own server name is resolved here.
//!
//! Every failure is a [`DialError`] whose sentence names the route's server
//! and never holds a user name, password or key.

use super::formats::address;
use super::upstream::{
  BoxStream, DialError, DialErrorKind, DialFuture, Dialer, SharedDialer, Target, Upstream,
};
use base64::Engine as _;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;

/// Time to open the TCP connection to a route's server.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Time for the proxy handshake once connected.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest response head an HTTP proxy may send to CONNECT.
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// The dialer for a route. HTTP and SOCKS are built here at once; the other
/// protocols start their engine in [`crate::tunnel`], which can take a while
/// and can fail.
pub async fn build(upstream: &Upstream, data_root: &Path) -> Result<SharedDialer, DialError> {
  match upstream {
    Upstream::Http {
      host,
      port,
      tls,
      username,
      password,
    } => Ok(Arc::new(HttpDialer::new(
      host,
      *port,
      *tls,
      username.as_deref(),
      password.as_deref(),
    )?)),
    Upstream::Socks4 {
      host,
      port,
      user_id,
    } => Ok(Arc::new(Socks4Dialer {
      host: host.clone(),
      port: *port,
      user_id: user_id.clone().unwrap_or_default(),
    })),
    Upstream::Socks5 {
      host,
      port,
      username,
      password,
    } => Ok(Arc::new(Socks5Dialer::new(
      host,
      *port,
      username
        .as_ref()
        .map(|user| (user.clone(), password.clone().unwrap_or_default())),
    ))),
    Upstream::Shadowsocks {
      host,
      port,
      method,
      password,
    } => crate::tunnel::shadowsocks(host, *port, method, password).await,
    Upstream::Xray { link } => crate::tunnel::xray(link, data_root).await,
    Upstream::WireGuard(config) => crate::tunnel::wireguard(config).await,
  }
}

/// Open TCP to a route's own server. Its name is resolved by this computer.
pub async fn connect_server(host: &str, port: u16) -> Result<TcpStream, DialError> {
  let shown = address(host, port);
  match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host, port))).await {
    Err(_) => Err(DialError::new(
      DialErrorKind::Timeout,
      format!(
        "The route server {shown} did not answer within {} seconds.",
        CONNECT_TIMEOUT.as_secs()
      ),
    )),
    Ok(Err(error)) => Err(connect_error(host, &shown, &error)),
    Ok(Ok(stream)) => {
      let _ = stream.set_nodelay(true);
      Ok(stream)
    }
  }
}

fn connect_error(host: &str, shown: &str, error: &io::Error) -> DialError {
  let message = match error.kind() {
    io::ErrorKind::ConnectionRefused => {
      format!("The route server {shown} refused the connection.")
    }
    _ if host.parse::<IpAddr>().is_err() && error.to_string().contains("lookup") => {
      format!("The route server name {host} could not be resolved.")
    }
    _ => format!("Could not connect to the route server {shown}: {error}."),
  };
  DialError::new(DialErrorKind::Unreachable, message)
}

/// `host:port` of a target, with brackets around IPv6.
pub fn authority(target: &Target) -> String {
  match target {
    Target::Ip(addr) => addr.to_string(),
    Target::Domain(host, port) => address(host, *port),
  }
}

/// A target from a host and port as a client wrote them. An IP literal stays
/// an address; anything else is a name the route resolves.
pub fn target_for(host: &str, port: u16) -> Target {
  let bare = host
    .strip_prefix('[')
    .and_then(|h| h.strip_suffix(']'))
    .unwrap_or(host);
  match bare.parse::<IpAddr>() {
    Ok(ip) => Target::Ip(SocketAddr::new(ip, port)),
    Err(_) => Target::Domain(bare.to_string(), port),
  }
}

/// "The proxy at host:port": the subject of a handshake error sentence.
fn proxy_at(host: &str, port: u16) -> String {
  format!("The proxy at {}", address(host, port))
}

/// Run a handshake under [`HANDSHAKE_TIMEOUT`] and map socket errors. `who`
/// starts each error sentence.
async fn handshake<T>(
  who: &str,
  work: impl Future<Output = Result<T, DialError>>,
) -> Result<T, DialError> {
  tokio::time::timeout(HANDSHAKE_TIMEOUT, work)
    .await
    .unwrap_or_else(|_| {
      Err(DialError::new(
        DialErrorKind::Timeout,
        format!(
          "{who} did not finish its handshake within {} seconds.",
          HANDSHAKE_TIMEOUT.as_secs()
        ),
      ))
    })
}

fn io_failure(who: &str) -> impl Fn(io::Error) -> DialError + '_ {
  move |error| {
    if error.kind() == io::ErrorKind::UnexpectedEof {
      DialError::new(
        DialErrorKind::Protocol,
        format!("{who} closed the connection during the handshake."),
      )
    } else {
      DialError::new(
        DialErrorKind::Unreachable,
        format!("{who} failed during the handshake: {error}."),
      )
    }
  }
}

// ---------------------------------------------------------------------------
// HTTP CONNECT
// ---------------------------------------------------------------------------

pub struct HttpDialer {
  host: String,
  port: u16,
  tls: Option<tokio_native_tls::TlsConnector>,
  /// `Basic <base64>`. Sent on the wire only.
  authorization: Option<String>,
}

impl HttpDialer {
  pub fn new(
    host: &str,
    port: u16,
    tls: bool,
    username: Option<&str>,
    password: Option<&str>,
  ) -> Result<Self, DialError> {
    let tls = match tls {
      false => None,
      true => Some(tls_connector()?),
    };
    let authorization = username.map(|user| {
      let pair = format!("{user}:{}", password.unwrap_or_default());
      format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
      )
    });
    Ok(Self {
      host: host.to_string(),
      port,
      tls,
      authorization,
    })
  }

  async fn open(&self, target: &Target) -> Result<BoxStream, DialError> {
    let shown = address(&self.host, self.port);
    let who = proxy_at(&self.host, self.port);
    let tcp = connect_server(&self.host, self.port).await?;
    handshake(&who, async {
      let mut stream: BoxStream = match &self.tls {
        None => Box::new(tcp),
        Some(tls) => Box::new(tls.connect(&self.host, tcp).await.map_err(|e| {
          DialError::new(
            DialErrorKind::Protocol,
            format!("The TLS handshake with the proxy at {shown} failed: {e}."),
          )
        })?),
      };
      let target_text = authority(target);
      let mut request = format!("CONNECT {target_text} HTTP/1.1\r\nHost: {target_text}\r\n");
      if let Some(authorization) = &self.authorization {
        request.push_str("Proxy-Authorization: ");
        request.push_str(authorization);
        request.push_str("\r\n");
      }
      request.push_str("\r\n");
      stream
        .write_all(request.as_bytes())
        .await
        .map_err(io_failure(&who))?;
      let (head, rest) = read_head(&mut stream).await.map_err(io_failure(&who))?;
      let status = status_code(&head).ok_or_else(|| {
        DialError::new(
          DialErrorKind::Protocol,
          format!("The server at {shown} did not answer as an HTTP proxy."),
        )
      })?;
      match status {
        200..=299 => Ok(prefixed(stream, rest)),
        407 if self.authorization.is_some() => Err(DialError::new(
          DialErrorKind::Auth,
          format!("The proxy at {shown} refused the user name or password."),
        )),
        407 => Err(DialError::new(
          DialErrorKind::Auth,
          format!("The proxy at {shown} needs a user name and password."),
        )),
        other => Err(DialError::new(
          DialErrorKind::Refused,
          format!("The proxy at {shown} could not open {target_text} (HTTP {other})."),
        )),
      }
    })
    .await
  }
}

impl Dialer for HttpDialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(self.open(target))
  }
}

pub fn tls_connector() -> Result<tokio_native_tls::TlsConnector, DialError> {
  tokio_native_tls::native_tls::TlsConnector::new()
    .map(tokio_native_tls::TlsConnector::from)
    .map_err(|e| {
      DialError::new(
        DialErrorKind::Unsupported,
        format!("TLS is not available on this computer: {e}."),
      )
    })
}

/// Read an HTTP response head. Returns the head and any bytes after it.
async fn read_head<S: AsyncRead + Unpin + ?Sized>(
  stream: &mut S,
) -> io::Result<(Vec<u8>, Vec<u8>)> {
  let mut buffer = Vec::with_capacity(512);
  let mut chunk = [0u8; 1024];
  loop {
    let read = stream.read(&mut chunk).await?;
    if read == 0 {
      return Err(io::ErrorKind::UnexpectedEof.into());
    }
    buffer.extend_from_slice(&chunk[..read]);
    if let Some(end) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
      let rest = buffer.split_off(end + 4);
      return Ok((buffer, rest));
    }
    if buffer.len() > MAX_HEAD_BYTES {
      return Err(io::Error::new(
        io::ErrorKind::InvalidData,
        "the response head is too long",
      ));
    }
  }
}

/// The status code of `HTTP/1.x 200 ...`.
fn status_code(head: &[u8]) -> Option<u16> {
  let line = head.split(|b| *b == b'\n').next()?;
  let line = std::str::from_utf8(line).ok()?;
  let mut parts = line.split_whitespace();
  if !parts.next()?.starts_with("HTTP/") {
    return None;
  }
  parts.next()?.parse().ok()
}

/// A stream that first yields bytes already read past a handshake.
struct Prefixed {
  prefix: Vec<u8>,
  offset: usize,
  inner: BoxStream,
}

fn prefixed(inner: BoxStream, prefix: Vec<u8>) -> BoxStream {
  if prefix.is_empty() {
    inner
  } else {
    Box::new(Prefixed {
      prefix,
      offset: 0,
      inner,
    })
  }
}

impl AsyncRead for Prefixed {
  fn poll_read(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    buf: &mut ReadBuf<'_>,
  ) -> Poll<io::Result<()>> {
    if self.offset < self.prefix.len() {
      let left = &self.prefix[self.offset..];
      let take = left.len().min(buf.remaining());
      buf.put_slice(&left[..take]);
      self.offset += take;
      return Poll::Ready(Ok(()));
    }
    Pin::new(&mut self.inner).poll_read(cx, buf)
  }
}

impl AsyncWrite for Prefixed {
  fn poll_write(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    buf: &[u8],
  ) -> Poll<io::Result<usize>> {
    Pin::new(&mut self.inner).poll_write(cx, buf)
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.inner).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}

// ---------------------------------------------------------------------------
// SOCKS4 and 4a
// ---------------------------------------------------------------------------

pub struct Socks4Dialer {
  host: String,
  port: u16,
  user_id: String,
}

impl Socks4Dialer {
  async fn open(&self, target: &Target) -> Result<BoxStream, DialError> {
    let shown = address(&self.host, self.port);
    let (ip, port, domain) = match target {
      Target::Ip(SocketAddr::V4(addr)) => (addr.ip().octets(), addr.port(), None),
      Target::Ip(SocketAddr::V6(_)) => {
        return Err(DialError::new(
          DialErrorKind::Refused,
          format!("The SOCKS4 proxy at {shown} cannot reach IPv6 addresses."),
        ));
      }
      // SOCKS4a: an address of 0.0.0.x asks the proxy to resolve the name.
      Target::Domain(host, port) => ([0, 0, 0, 1], *port, Some(host.as_str())),
    };
    let who = proxy_at(&self.host, self.port);
    let mut stream = connect_server(&self.host, self.port).await?;
    handshake(&who, async {
      let mut request = vec![4, 1];
      request.extend_from_slice(&port.to_be_bytes());
      request.extend_from_slice(&ip);
      request.extend_from_slice(self.user_id.as_bytes());
      request.push(0);
      if let Some(domain) = domain {
        request.extend_from_slice(domain.as_bytes());
        request.push(0);
      }
      stream.write_all(&request).await.map_err(io_failure(&who))?;
      let mut reply = [0u8; 8];
      stream
        .read_exact(&mut reply)
        .await
        .map_err(io_failure(&who))?;
      match reply[1] {
        0x5a => Ok(Box::new(stream) as BoxStream),
        0x5b => Err(DialError::new(
          DialErrorKind::Refused,
          format!("The proxy at {shown} could not open {}.", authority(target)),
        )),
        0x5c | 0x5d => Err(DialError::new(
          DialErrorKind::Auth,
          format!("The proxy at {shown} refused the user id."),
        )),
        _ => Err(DialError::new(
          DialErrorKind::Protocol,
          format!("The server at {shown} does not speak SOCKS4."),
        )),
      }
    })
    .await
  }
}

impl Dialer for Socks4Dialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(self.open(target))
  }
}

// ---------------------------------------------------------------------------
// SOCKS5
// ---------------------------------------------------------------------------

pub struct Socks5Dialer {
  host: String,
  port: u16,
  credentials: Option<(String, String)>,
  /// Starts each error sentence: "The proxy at host:port" by default.
  who: String,
}

const SOCKS5_NO_AUTH: u8 = 0x00;
const SOCKS5_USER_PASS: u8 = 0x02;
const SOCKS5_NO_METHOD: u8 = 0xff;

impl Socks5Dialer {
  pub fn new(host: &str, port: u16, credentials: Option<(String, String)>) -> Self {
    Self {
      host: host.to_string(),
      port,
      credentials,
      who: proxy_at(host, port),
    }
  }

  /// The same dialer with `who` as the subject of its error sentences, for a
  /// local proxy that is not the user's route.
  pub fn named(mut self, who: &str) -> Self {
    who.clone_into(&mut self.who);
    self
  }

  async fn open(&self, target: &Target) -> Result<BoxStream, DialError> {
    let who = self.who.as_str();
    let mut stream = connect_server(&self.host, self.port).await?;
    handshake(who, async {
      let io = io_failure(who);
      let not_socks = || {
        DialError::new(
          DialErrorKind::Protocol,
          format!("{who} does not speak SOCKS5."),
        )
      };
      let greeting: &[u8] = match self.credentials {
        Some(_) => &[5, 2, SOCKS5_NO_AUTH, SOCKS5_USER_PASS],
        None => &[5, 1, SOCKS5_NO_AUTH],
      };
      stream.write_all(greeting).await.map_err(&io)?;
      let mut choice = [0u8; 2];
      stream.read_exact(&mut choice).await.map_err(&io)?;
      if choice[0] != 5 {
        return Err(not_socks());
      }
      match (choice[1], &self.credentials) {
        (SOCKS5_NO_AUTH, _) => {}
        (SOCKS5_USER_PASS, Some((user, pass))) => {
          if user.len() > 255 || pass.len() > 255 {
            return Err(DialError::new(
              DialErrorKind::Auth,
              "A SOCKS5 user name and password can each be at most 255 bytes.",
            ));
          }
          let mut login = vec![1, user.len() as u8];
          login.extend_from_slice(user.as_bytes());
          login.push(pass.len() as u8);
          login.extend_from_slice(pass.as_bytes());
          stream.write_all(&login).await.map_err(&io)?;
          let mut status = [0u8; 2];
          stream.read_exact(&mut status).await.map_err(&io)?;
          if status[1] != 0 {
            return Err(DialError::new(
              DialErrorKind::Auth,
              format!("{who} refused the user name or password."),
            ));
          }
        }
        (SOCKS5_USER_PASS, None) | (SOCKS5_NO_METHOD, None) => {
          return Err(DialError::new(
            DialErrorKind::Auth,
            format!("{who} needs a user name and password."),
          ));
        }
        (SOCKS5_NO_METHOD, Some(_)) => {
          return Err(DialError::new(
            DialErrorKind::Auth,
            format!("{who} refused every login method offered."),
          ));
        }
        _ => {
          return Err(DialError::new(
            DialErrorKind::Protocol,
            format!("{who} asked for a login method this app does not support."),
          ));
        }
      }

      let mut request = vec![5, 1, 0];
      match target {
        Target::Ip(SocketAddr::V4(addr)) => {
          request.push(1);
          request.extend_from_slice(&addr.ip().octets());
          request.extend_from_slice(&addr.port().to_be_bytes());
        }
        Target::Ip(SocketAddr::V6(addr)) => {
          request.push(4);
          request.extend_from_slice(&addr.ip().octets());
          request.extend_from_slice(&addr.port().to_be_bytes());
        }
        Target::Domain(host, port) => {
          if host.len() > 255 {
            return Err(DialError::new(
              DialErrorKind::Refused,
              "A host name longer than 255 bytes cannot be sent through SOCKS5.",
            ));
          }
          request.push(3);
          request.push(host.len() as u8);
          request.extend_from_slice(host.as_bytes());
          request.extend_from_slice(&port.to_be_bytes());
        }
      }
      stream.write_all(&request).await.map_err(&io)?;
      let mut reply = [0u8; 4];
      stream.read_exact(&mut reply).await.map_err(&io)?;
      if reply[0] != 5 {
        return Err(not_socks());
      }
      if reply[1] != 0 {
        return Err(DialError::new(
          DialErrorKind::Refused,
          format!(
            "{who} could not open {}: {}.",
            authority(target),
            socks5_reply(reply[1])
          ),
        ));
      }
      let bound = match reply[3] {
        1 => 4,
        4 => 16,
        3 => {
          let mut length = [0u8; 1];
          stream.read_exact(&mut length).await.map_err(&io)?;
          usize::from(length[0])
        }
        _ => return Err(not_socks()),
      };
      let mut skip = vec![0u8; bound + 2];
      stream.read_exact(&mut skip).await.map_err(&io)?;
      Ok(Box::new(stream) as BoxStream)
    })
    .await
  }
}

impl Dialer for Socks5Dialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(self.open(target))
  }
}

/// RFC 1928 section 6, in words.
fn socks5_reply(code: u8) -> &'static str {
  match code {
    1 => "general failure",
    2 => "not allowed by its rules",
    3 => "network unreachable",
    4 => "host unreachable",
    5 => "connection refused",
    6 => "time to live expired",
    7 => "command not supported",
    8 => "address type not supported",
    _ => "unknown error",
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::egress::testing::{self, Login};

  async fn echo_through(dialer: &dyn Dialer, target: &Target) -> Result<Vec<u8>, DialError> {
    let mut stream = dialer.dial(target).await?;
    stream.write_all(b"ping").await.expect("write");
    let mut back = [0u8; 4];
    stream.read_exact(&mut back).await.expect("read");
    Ok(back.to_vec())
  }

  #[tokio::test]
  async fn socks5_carries_a_domain_and_an_address() {
    let echo = testing::echo().await;
    let proxy = testing::socks5(None).await;
    let dialer = Socks5Dialer::new("127.0.0.1", proxy.addr.port(), None);
    let by_name = Target::Domain("echo.test".into(), echo.port());
    assert_eq!(
      echo_through(&dialer, &by_name).await.expect("dial"),
      b"ping"
    );
    assert_eq!(
      proxy.last_target().as_deref(),
      Some(format!("echo.test:{}", echo.port()).as_str()),
      "the name travels to the proxy unresolved"
    );
    let by_ip = Target::Ip(echo);
    assert_eq!(echo_through(&dialer, &by_ip).await.expect("dial"), b"ping");
  }

  #[tokio::test]
  async fn socks5_logs_in_and_a_wrong_password_is_an_auth_error() {
    let echo = testing::echo().await;
    let proxy = testing::socks5(Some(Login::new("bob", "hunter2"))).await;
    let dialer = |pass: &str| {
      Socks5Dialer::new(
        "127.0.0.1",
        proxy.addr.port(),
        Some(("bob".into(), pass.into())),
      )
    };
    let target = Target::Ip(echo);
    assert!(echo_through(&dialer("hunter2"), &target).await.is_ok());
    let error = echo_through(&dialer("wrong-secret"), &target)
      .await
      .expect_err("refused");
    assert_eq!(error.kind, DialErrorKind::Auth);
    assert!(!error.message.contains("wrong-secret"), "{}", error.message);
    assert!(error.message.contains("127.0.0.1"), "{}", error.message);
    let anonymous = Socks5Dialer::new("127.0.0.1", proxy.addr.port(), None);
    let error = echo_through(&anonymous, &target)
      .await
      .expect_err("needs login");
    assert_eq!(error.kind, DialErrorKind::Auth);
  }

  #[tokio::test]
  async fn socks5_reports_a_refused_target() {
    let proxy = testing::socks5(None).await;
    let closed = testing::closed_port();
    let dialer = Socks5Dialer::new("127.0.0.1", proxy.addr.port(), None);
    let error = dialer
      .dial(&Target::Ip(closed))
      .await
      .err()
      .expect("refused");
    assert_eq!(error.kind, DialErrorKind::Refused);
  }

  #[tokio::test]
  async fn socks4_uses_4a_for_names() {
    let echo = testing::echo().await;
    let proxy = testing::socks4(Some("ident")).await;
    let dialer = |user: &str| Socks4Dialer {
      host: "127.0.0.1".into(),
      port: proxy.addr.port(),
      user_id: user.into(),
    };
    let by_name = Target::Domain("echo.test".into(), echo.port());
    assert_eq!(
      echo_through(&dialer("ident"), &by_name).await.expect("4a"),
      b"ping"
    );
    assert_eq!(
      echo_through(&dialer("ident"), &Target::Ip(echo))
        .await
        .expect("4"),
      b"ping"
    );
    let error = echo_through(&dialer("someone"), &by_name)
      .await
      .expect_err("user id");
    assert_eq!(error.kind, DialErrorKind::Auth);
    let v6 = Target::Ip("[::1]:80".parse().expect("addr"));
    assert_eq!(
      dialer("ident").dial(&v6).await.err().expect("v6").kind,
      DialErrorKind::Refused
    );
  }

  #[tokio::test]
  async fn http_connect_tunnels_and_maps_a_407() {
    let echo = testing::echo().await;
    let proxy = testing::http_connect(Some(Login::new("bob", "hunter2"))).await;
    let dialer = |pass: Option<&str>| {
      HttpDialer::new(
        "127.0.0.1",
        proxy.addr.port(),
        false,
        pass.map(|_| "bob"),
        pass,
      )
      .expect("dialer")
    };
    let target = Target::Domain("echo.test".into(), echo.port());
    assert_eq!(
      echo_through(&dialer(Some("hunter2")), &target)
        .await
        .expect("dial"),
      b"ping"
    );
    let error = echo_through(&dialer(Some("nope-secret")), &target)
      .await
      .expect_err("407");
    assert_eq!(error.kind, DialErrorKind::Auth);
    assert!(!error.message.contains("nope-secret"));
    let error = echo_through(&dialer(None), &target).await.expect_err("407");
    assert!(
      error.message.contains("needs a user name"),
      "{}",
      error.message
    );
  }

  #[tokio::test]
  async fn a_server_that_is_down_is_unreachable() {
    let closed = testing::closed_port();
    let dialer = Socks5Dialer::new(
      "127.0.0.1",
      closed.port(),
      Some(("bob".into(), "hunter2".into())),
    );
    let error = dialer
      .dial(&Target::Domain("example.com".into(), 443))
      .await
      .err()
      .expect("down");
    assert_eq!(error.kind, DialErrorKind::Unreachable);
    assert!(!error.message.contains("hunter2"));
  }

  #[test]
  fn targets_keep_names_and_parse_addresses() {
    assert_eq!(
      target_for("example.com", 443),
      Target::Domain("example.com".into(), 443)
    );
    assert_eq!(
      target_for("[2001:db8::1]", 443),
      Target::Ip("[2001:db8::1]:443".parse().expect("addr"))
    );
    assert_eq!(authority(&target_for("::1", 80)), "[::1]:80");
    assert_eq!(status_code(b"HTTP/1.1 407 Proxy Auth\r\n\r\n"), Some(407));
    assert_eq!(status_code(b"SSH-2.0\r\n\r\n"), None);
  }
}
