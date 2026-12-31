//! In-process fake servers for the dialer and gateway tests: an echo server,
//! an HTTP origin, and SOCKS4, SOCKS5 and HTTP CONNECT proxies. Every one
//! listens on 127.0.0.1 and resolves any `*.test` name to 127.0.0.1.

use base64::Engine as _;
use bytes::Bytes;
use http_body_util::Full;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};

#[derive(Clone)]
pub struct Login {
  pub user: String,
  pub pass: String,
}

impl Login {
  pub fn new(user: &str, pass: &str) -> Self {
    Self {
      user: user.into(),
      pass: pass.into(),
    }
  }
}

/// A running fake proxy.
pub struct FakeProxy {
  pub addr: SocketAddr,
  pub accepted: Arc<AtomicUsize>,
  targets: Arc<Mutex<Vec<String>>>,
}

impl FakeProxy {
  /// The target of the last request, as the client wrote it.
  pub fn last_target(&self) -> Option<String> {
    self.targets().pop()
  }

  /// The targets of all requests, the oldest first.
  pub fn targets(&self) -> Vec<String> {
    self
      .targets
      .lock()
      .map_or_else(|_| Vec::new(), |all| all.clone())
  }

  pub fn accepted(&self) -> usize {
    self.accepted.load(Ordering::SeqCst)
  }
}

/// A port nothing listens on.
pub fn closed_port() -> SocketAddr {
  let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
  listener.local_addr().expect("addr")
}

fn resolve(host: &str, port: u16) -> SocketAddr {
  match host.parse::<IpAddr>() {
    Ok(ip) => SocketAddr::new(ip, port),
    Err(_) => SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
  }
}

async fn listen() -> (TcpListener, SocketAddr) {
  let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
  let addr = listener.local_addr().expect("addr");
  (listener, addr)
}

/// Sends back every byte it receives.
pub async fn echo() -> SocketAddr {
  let (listener, addr) = listen().await;
  tokio::spawn(async move {
    while let Ok((mut stream, _)) = listener.accept().await {
      tokio::spawn(async move {
        let (mut read, mut write) = stream.split();
        let _ = tokio::io::copy(&mut read, &mut write).await;
      });
    }
  });
  addr
}

/// One request an origin received.
#[derive(Debug, Clone)]
pub struct Seen {
  pub host: String,
  pub path: String,
  pub proxy_headers: bool,
}

pub struct FakeOrigin {
  pub addr: SocketAddr,
  pub connections: Arc<AtomicUsize>,
  pub seen: Arc<Mutex<Vec<Seen>>>,
}

impl FakeOrigin {
  pub fn connections(&self) -> usize {
    self.connections.load(Ordering::SeqCst)
  }
}

/// An HTTP/1.1 server that answers `<name> <path>` with keep-alive.
pub async fn origin(name: &'static str) -> FakeOrigin {
  let (listener, addr) = listen().await;
  let connections = Arc::new(AtomicUsize::new(0));
  let seen = Arc::new(Mutex::new(Vec::new()));
  let (count, log) = (connections.clone(), seen.clone());
  tokio::spawn(async move {
    while let Ok((stream, _)) = listener.accept().await {
      count.fetch_add(1, Ordering::SeqCst);
      let log = log.clone();
      tokio::spawn(async move {
        let service = service_fn(move |request: Request<hyper::body::Incoming>| {
          let log = log.clone();
          async move {
            let headers = request.headers();
            let entry = Seen {
              host: headers
                .get("host")
                .and_then(|h| h.to_str().ok())
                .unwrap_or_default()
                .to_string(),
              path: request.uri().to_string(),
              proxy_headers: headers.contains_key("proxy-authorization")
                || headers.contains_key("proxy-connection"),
            };
            let body = format!("{name} {}", entry.path);
            if let Ok(mut log) = log.lock() {
              log.push(entry);
            }
            Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(body))))
          }
        });
        let _ = hyper::server::conn::http1::Builder::new()
          .serve_connection(TokioIo::new(stream), service)
          .await;
      });
    }
  });
  FakeOrigin {
    addr,
    connections,
    seen,
  }
}

async fn splice(mut client: TcpStream, target: SocketAddr) {
  if let Ok(mut upstream) = TcpStream::connect(target).await {
    let _ = copy_bidirectional(&mut client, &mut upstream).await;
  }
}

/// A SOCKS5 server, with user and password login when `login` is set.
pub async fn socks5(login: Option<Login>) -> FakeProxy {
  let (listener, addr) = listen().await;
  let accepted = Arc::new(AtomicUsize::new(0));
  let targets = Arc::new(Mutex::new(Vec::new()));
  let (count, log) = (accepted.clone(), targets.clone());
  tokio::spawn(async move {
    while let Ok((stream, _)) = listener.accept().await {
      count.fetch_add(1, Ordering::SeqCst);
      let (login, log) = (login.clone(), log.clone());
      tokio::spawn(async move {
        let _ = socks5_session(stream, login, log).await;
      });
    }
  });
  FakeProxy {
    addr,
    accepted,
    targets,
  }
}

async fn socks5_session(
  mut stream: TcpStream,
  login: Option<Login>,
  log: Arc<Mutex<Vec<String>>>,
) -> std::io::Result<()> {
  let mut head = [0u8; 2];
  stream.read_exact(&mut head).await?;
  let mut methods = vec![0u8; usize::from(head[1])];
  stream.read_exact(&mut methods).await?;
  match &login {
    None => stream.write_all(&[5, 0]).await?,
    Some(_) if !methods.contains(&2) => {
      stream.write_all(&[5, 0xff]).await?;
      return Ok(());
    }
    Some(expected) => {
      stream.write_all(&[5, 2]).await?;
      let mut version_and_length = [0u8; 2];
      stream.read_exact(&mut version_and_length).await?;
      let mut user = vec![0u8; usize::from(version_and_length[1])];
      stream.read_exact(&mut user).await?;
      let mut length = [0u8; 1];
      stream.read_exact(&mut length).await?;
      let mut pass = vec![0u8; usize::from(length[0])];
      stream.read_exact(&mut pass).await?;
      if user != expected.user.as_bytes() || pass != expected.pass.as_bytes() {
        stream.write_all(&[1, 1]).await?;
        return Ok(());
      }
      stream.write_all(&[1, 0]).await?;
    }
  }
  let mut request = [0u8; 4];
  stream.read_exact(&mut request).await?;
  let (host, port) = match request[3] {
    1 => {
      let mut ip = [0u8; 4];
      stream.read_exact(&mut ip).await?;
      (Ipv4Addr::from(ip).to_string(), stream.read_u16().await?)
    }
    4 => {
      let mut ip = [0u8; 16];
      stream.read_exact(&mut ip).await?;
      (
        std::net::Ipv6Addr::from(ip).to_string(),
        stream.read_u16().await?,
      )
    }
    _ => {
      let length = stream.read_u8().await?;
      let mut name = vec![0u8; usize::from(length)];
      stream.read_exact(&mut name).await?;
      (
        String::from_utf8_lossy(&name).to_string(),
        stream.read_u16().await?,
      )
    }
  };
  if let Ok(mut log) = log.lock() {
    log.push(format!("{host}:{port}"));
  }
  match TcpStream::connect(resolve(&host, port)).await {
    Ok(mut upstream) => {
      stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
      let _ = copy_bidirectional(&mut stream, &mut upstream).await;
    }
    Err(_) => stream.write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0]).await?,
  }
  Ok(())
}

/// A SOCKS4/4a server. When `user_id` is set, any other id is refused.
pub async fn socks4(user_id: Option<&'static str>) -> FakeProxy {
  let (listener, addr) = listen().await;
  let accepted = Arc::new(AtomicUsize::new(0));
  let targets = Arc::new(Mutex::new(Vec::new()));
  let (count, log) = (accepted.clone(), targets.clone());
  tokio::spawn(async move {
    while let Ok((mut stream, _)) = listener.accept().await {
      count.fetch_add(1, Ordering::SeqCst);
      let log = log.clone();
      tokio::spawn(async move {
        let mut head = [0u8; 8];
        if stream.read_exact(&mut head).await.is_err() {
          return;
        }
        let port = u16::from_be_bytes([head[2], head[3]]);
        let id = read_c_string(&mut stream).await;
        let host = if head[4..7] == [0, 0, 0] && head[7] != 0 {
          read_c_string(&mut stream).await
        } else {
          Ipv4Addr::new(head[4], head[5], head[6], head[7]).to_string()
        };
        if let Ok(mut log) = log.lock() {
          log.push(format!("{host}:{port}"));
        }
        if user_id.is_some_and(|expected| expected != id) {
          let _ = stream.write_all(&[0, 0x5d, 0, 0, 0, 0, 0, 0]).await;
          return;
        }
        let _ = stream.write_all(&[0, 0x5a, 0, 0, 0, 0, 0, 0]).await;
        splice(stream, resolve(&host, port)).await;
      });
    }
  });
  FakeProxy {
    addr,
    accepted,
    targets,
  }
}

async fn read_c_string(stream: &mut TcpStream) -> String {
  let mut text = Vec::new();
  while let Ok(byte) = stream.read_u8().await {
    if byte == 0 {
      break;
    }
    text.push(byte);
  }
  String::from_utf8_lossy(&text).to_string()
}

/// An HTTP proxy that answers CONNECT only.
pub async fn http_connect(login: Option<Login>) -> FakeProxy {
  let (listener, addr) = listen().await;
  let accepted = Arc::new(AtomicUsize::new(0));
  let targets = Arc::new(Mutex::new(Vec::new()));
  let (count, log) = (accepted.clone(), targets.clone());
  tokio::spawn(async move {
    while let Ok((mut stream, _)) = listener.accept().await {
      count.fetch_add(1, Ordering::SeqCst);
      let (login, log) = (login.clone(), log.clone());
      tokio::spawn(async move {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
          if stream.read_exact(&mut byte).await.is_err() {
            return;
          }
          head.push(byte[0]);
        }
        let text = String::from_utf8_lossy(&head).to_string();
        let target = text
          .split_whitespace()
          .nth(1)
          .unwrap_or_default()
          .to_string();
        if let Ok(mut log) = log.lock() {
          log.push(target.clone());
        }
        if let Some(login) = login {
          let expected = format!(
            "proxy-authorization: basic {}",
            base64::engine::general_purpose::STANDARD
              .encode(format!("{}:{}", login.user, login.pass))
              .to_lowercase()
          );
          if !text.to_lowercase().contains(&expected) {
            let _ = stream
              .write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\n\r\n")
              .await;
            return;
          }
        }
        let (host, port) = target.rsplit_once(':').unwrap_or_default();
        let port: u16 = port.parse().unwrap_or(80);
        let _ = stream
          .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
          .await;
        splice(stream, resolve(host, port)).await;
      });
    }
  });
  FakeProxy {
    addr,
    accepted,
    targets,
  }
}
