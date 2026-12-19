//! Shadowsocks with the AEAD and AEAD-2022 ciphers. A domain target goes to
//! the server as a domain, so the server resolves it.

use crate::egress::upstream::{
  BoxStream, DialError, DialErrorKind, DialFuture, Dialer, SharedDialer, Target,
};
use shadowsocks::ProxyClientStream;
use shadowsocks::config::{ServerAddr, ServerConfig, ServerType};
use shadowsocks::context::{Context, SharedContext};
use shadowsocks::crypto::CipherKind;
use shadowsocks::relay::socks5::Address;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::Sleep;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The request header goes out with the caller's first bytes, so the first
/// packet has no fixed size. A protocol where the server speaks first never
/// writes first; after this wait the header goes out alone.
const FIRST_WRITE_WAIT: Duration = Duration::from_millis(100);
const MAX_DOMAIN_LEN: usize = 255;

pub fn dialer(
  host: &str,
  port: u16,
  method: &str,
  password: &str,
) -> Result<SharedDialer, DialError> {
  let host = host
    .trim()
    .trim_start_matches('[')
    .trim_end_matches(']')
    .to_string();
  let addr = match host.parse::<IpAddr>() {
    Ok(ip) => ServerAddr::SocketAddr((ip, port).into()),
    Err(_) => ServerAddr::DomainName(host.clone(), port),
  };
  Ok(Arc::new(ShadowsocksDialer {
    context: Context::new_shared(ServerType::Local),
    config: config(addr, method, password)?,
    host,
    port,
  }))
}

/// Refuse a cipher or a key this build cannot use.
pub fn check(method: &str, password: &str) -> Result<(), DialError> {
  let addr = ServerAddr::SocketAddr((IpAddr::from([127, 0, 0, 1]), 1).into());
  config(addr, method, password).map(|_| ())
}

fn config(addr: ServerAddr, method: &str, password: &str) -> Result<ServerConfig, DialError> {
  let method = method.trim().to_ascii_lowercase();
  let name = match method.as_str() {
    "chacha20-poly1305" => "chacha20-ietf-poly1305",
    other => other,
  };
  let kind = name
    .parse::<CipherKind>()
    .ok()
    .filter(|kind| kind.is_aead() || kind.is_aead_2022())
    .ok_or_else(|| {
      DialError::new(
        DialErrorKind::Unsupported,
        format!(
          "The Shadowsocks cipher {method} is not supported. Use an AEAD cipher such as chacha20-ietf-poly1305 or 2022-blake3-aes-256-gcm."
        ),
      )
    })?;
  ServerConfig::new(addr, password, kind).map_err(|_| {
    DialError::new(
      DialErrorKind::Auth,
      format!("The Shadowsocks password is not a valid {name} key."),
    )
  })
}

struct ShadowsocksDialer {
  context: SharedContext,
  config: ServerConfig,
  host: String,
  port: u16,
}

impl ShadowsocksDialer {
  fn server(&self) -> String {
    if self.host.contains(':') {
      format!("[{}]:{}", self.host, self.port)
    } else {
      format!("{}:{}", self.host, self.port)
    }
  }

  async fn open(&self, target: &Target) -> Result<BoxStream, DialError> {
    let address = match target {
      Target::Ip(addr) => Address::SocketAddress(*addr),
      Target::Domain(host, _) if host.len() > MAX_DOMAIN_LEN => {
        return Err(DialError::new(
          DialErrorKind::Refused,
          "The host name is longer than 255 bytes.",
        ));
      }
      Target::Domain(host, port) => Address::DomainNameAddress(host.clone(), *port),
    };
    let tcp = tokio::time::timeout(
      CONNECT_TIMEOUT,
      TcpStream::connect((self.host.as_str(), self.port)),
    )
    .await
    .map_err(|_| {
      DialError::new(
        DialErrorKind::Timeout,
        format!(
          "The Shadowsocks server at {} did not answer in time.",
          self.server()
        ),
      )
    })?
    .map_err(|e| {
      DialError::new(
        DialErrorKind::Unreachable,
        format!(
          "The Shadowsocks server at {} does not answer: {e}.",
          self.server()
        ),
      )
    })?;
    let _ = tcp.set_nodelay(true);
    let inner = ProxyClientStream::from_stream(self.context.clone(), tcp, &self.config, address);
    Ok(Box::new(ClientStream {
      inner,
      header_timer: Some(Box::pin(tokio::time::sleep(FIRST_WRITE_WAIT))),
    }))
  }
}

impl Dialer for ShadowsocksDialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(self.open(target))
  }
}

/// A Shadowsocks stream that sends its request header on its own when the
/// caller reads before it writes.
struct ClientStream {
  inner: ProxyClientStream<TcpStream>,
  /// Runs until the header is out.
  header_timer: Option<Pin<Box<Sleep>>>,
}

impl AsyncRead for ClientStream {
  fn poll_read(
    self: Pin<&mut Self>,
    cx: &mut TaskContext<'_>,
    buf: &mut ReadBuf<'_>,
  ) -> Poll<io::Result<()>> {
    let this = self.get_mut();
    if let Some(timer) = this.header_timer.as_mut()
      && timer.as_mut().poll(cx).is_ready()
    {
      // An empty write sends the header alone.
      match Pin::new(&mut this.inner).poll_write(cx, &[]) {
        Poll::Ready(Ok(_)) => this.header_timer = None,
        Poll::Ready(Err(e)) => return Poll::Ready(Err(e)),
        Poll::Pending => return Poll::Pending,
      }
    }
    Pin::new(&mut this.inner).poll_read(cx, buf)
  }
}

impl AsyncWrite for ClientStream {
  fn poll_write(
    self: Pin<&mut Self>,
    cx: &mut TaskContext<'_>,
    buf: &[u8],
  ) -> Poll<io::Result<usize>> {
    let this = self.get_mut();
    let written = Pin::new(&mut this.inner).poll_write(cx, buf);
    if matches!(written, Poll::Ready(Ok(_))) {
      this.header_timer = None;
    }
    written
  }

  fn poll_flush(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.get_mut().inner).poll_flush(cx)
  }

  fn poll_shutdown(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.get_mut().inner).poll_shutdown(cx)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use base64::Engine as _;
  use base64::engine::general_purpose::STANDARD as BASE64;
  use shadowsocks::ProxyListener;
  use std::net::{Ipv4Addr, SocketAddr};
  use tokio::io::{AsyncReadExt, AsyncWriteExt};
  use tokio::net::TcpListener;
  use tokio::sync::mpsc;

  /// A Shadowsocks server from the same crate. Reports each requested
  /// address, then relays to it.
  async fn server(method: &str, password: &str) -> (u16, mpsc::UnboundedReceiver<Address>) {
    let config = ServerConfig::new(
      ServerAddr::SocketAddr((Ipv4Addr::LOCALHOST, 0).into()),
      password,
      method.parse().unwrap(),
    )
    .unwrap();
    let listener = ProxyListener::bind(Context::new_shared(ServerType::Server), &config)
      .await
      .unwrap();
    let port = listener.local_addr().unwrap().port();
    let (seen, requests) = mpsc::unbounded_channel();
    tokio::spawn(async move {
      while let Ok((mut stream, _)) = listener.accept().await {
        let seen = seen.clone();
        tokio::spawn(async move {
          let Ok(address) = stream.handshake().await else {
            return;
          };
          let _ = seen.send(address.clone());
          let target = match address {
            Address::SocketAddress(addr) => TcpStream::connect(addr).await,
            Address::DomainNameAddress(host, port) => {
              TcpStream::connect((host.as_str(), port)).await
            }
          };
          if let Ok(mut target) = target {
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut target).await;
          }
        });
      }
    });
    (port, requests)
  }

  /// Echoes every connection. With a greeting, says it first.
  async fn echo(greeting: Option<&'static [u8]>) -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
      while let Ok((mut stream, _)) = listener.accept().await {
        tokio::spawn(async move {
          if let Some(greeting) = greeting {
            let _ = stream.write_all(greeting).await;
          }
          let (mut reader, mut writer) = stream.split();
          let _ = tokio::io::copy(&mut reader, &mut writer).await;
        });
      }
    });
    addr
  }

  async fn round_trip(stream: &mut BoxStream, payload: &[u8]) {
    stream.write_all(payload).await.unwrap();
    let mut received = vec![0u8; payload.len()];
    stream.read_exact(&mut received).await.unwrap();
    assert_eq!(received, payload);
  }

  #[tokio::test]
  async fn every_cipher_carries_a_connection() {
    let target = echo(None).await;
    let key16 = BASE64.encode([5u8; 16]);
    let key32 = BASE64.encode([6u8; 32]);
    for (method, password) in [
      ("aes-128-gcm", "secret one"),
      ("aes-256-gcm", "secret two"),
      ("chacha20-ietf-poly1305", "secret three"),
      ("2022-blake3-aes-128-gcm", key16.as_str()),
      ("2022-blake3-aes-256-gcm", key32.as_str()),
      ("2022-blake3-chacha20-poly1305", key32.as_str()),
    ] {
      let (port, mut requests) = server(method, password).await;
      let dialer = dialer("127.0.0.1", port, method, password).unwrap();
      let mut stream = dialer.dial(&Target::Ip(target)).await.unwrap();
      round_trip(&mut stream, method.as_bytes()).await;
      assert_eq!(
        requests.recv().await.unwrap(),
        Address::SocketAddress(target)
      );
    }
  }

  #[tokio::test]
  async fn domain_targets_go_to_the_server_as_domains() {
    let target = echo(None).await;
    let (port, mut requests) = server("aes-256-gcm", "pw").await;
    let dialer = dialer("localhost", port, "AES-256-GCM", "pw").unwrap();
    let mut stream = dialer
      .dial(&Target::Domain("localhost".into(), target.port()))
      .await
      .unwrap();
    round_trip(&mut stream, b"by name").await;
    assert_eq!(
      requests.recv().await.unwrap(),
      Address::DomainNameAddress("localhost".into(), target.port())
    );
  }

  #[tokio::test]
  async fn a_server_that_speaks_first_is_heard() {
    let target = echo(Some(b"220 ready\r\n")).await;
    let (port, _requests) = server("chacha20-ietf-poly1305", "pw").await;
    let dialer = dialer("127.0.0.1", port, "chacha20-poly1305", "pw").unwrap();
    let mut stream = dialer.dial(&Target::Ip(target)).await.unwrap();
    let mut greeting = [0u8; 11];
    tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut greeting))
      .await
      .unwrap()
      .unwrap();
    assert_eq!(&greeting, b"220 ready\r\n");
  }

  #[tokio::test]
  async fn a_wrong_password_gets_no_data() {
    let target = echo(None).await;
    let (port, _requests) = server("aes-128-gcm", "right").await;
    let dialer = dialer("127.0.0.1", port, "aes-128-gcm", "wrong").unwrap();
    let mut stream = dialer.dial(&Target::Ip(target)).await.unwrap();
    stream.write_all(b"hello").await.unwrap();
    let mut buf = [0u8; 5];
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf)).await;
    assert!(!matches!(read, Ok(Ok(n)) if n > 0));
  }

  #[tokio::test]
  async fn bad_settings_and_dead_servers_are_reported() {
    for method in ["rc4-md5", "none", "aes-256-cfb", ""] {
      let error = dialer("127.0.0.1", 1, method, "pw").err().unwrap();
      assert_eq!(error.kind, DialErrorKind::Unsupported, "{method}");
    }
    let error = dialer("127.0.0.1", 1, "2022-blake3-aes-256-gcm", "not a key")
      .err()
      .unwrap();
    assert_eq!(error.kind, DialErrorKind::Auth);
    assert!(!error.message.contains("not a key"));

    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let port = closed.local_addr().unwrap().port();
    drop(closed);
    let dialer = dialer("127.0.0.1", port, "aes-128-gcm", "pw").unwrap();
    let error = dialer
      .dial(&Target::Ip(([127, 0, 0, 1], 80).into()))
      .await
      .err()
      .unwrap();
    assert_eq!(error.kind, DialErrorKind::Unreachable);
    assert!(error.message.contains(&format!("127.0.0.1:{port}")));
  }
}
