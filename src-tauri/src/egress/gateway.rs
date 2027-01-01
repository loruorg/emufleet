//! The local gateway: one HTTP proxy on 127.0.0.1 for each app with a route.
//!
//! BareAPK sends every connection of the app to it, and it carries each one
//! through the route with a [`Dialer`](super::upstream::Dialer):
//!
//! - `CONNECT host:port`: dial, answer 200, then copy bytes both ways;
//! - absolute-form requests (`GET http://host/path`): each request goes to
//!   its own origin over a client connection kept per origin, so a keep-alive
//!   connection that moves between hosts still reaches the right one.
//!
//! Each gateway has random Basic credentials and answers 407 without them,
//! so another program on this computer cannot use the route of an app.
//!
//! The gateway holds at most [`MAX_CONNECTIONS`] client connections, and
//! closes a connection that carries no byte for [`IDLE_TIMEOUT`].
//!
//! A dial that fails answers 502. There is no direct fallback: the gateway
//! holds no socket of its own to the internet.
//!
//! A route change swaps the dialer and closes every connection the old one
//! opened, so no connection outlives the route it was made through.

use super::dial::target_for;
use super::upstream::{BoxStream, DialError, DialErrorKind, SharedDialer, Target};
use base64::Engine as _;
use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri, Version};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf, copy_bidirectional};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, watch};

/// Longest wait for a route to open one connection.
pub const DIAL_BUDGET: Duration = Duration::from_secs(25);
/// Client connections one gateway serves at once. More wait in the listen
/// queue.
pub const MAX_CONNECTIONS: usize = 512;
/// A connection with no byte in either direction for this long is closed.
/// Long, because push services send a heartbeat only every 28 minutes.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(45 * 60);
const IDLE_LOOK_EVERY: Duration = Duration::from_secs(60);
/// Origin connections one client connection keeps open.
const ORIGINS_PER_CONNECTION: usize = 8;

type Body = BoxBody<Bytes, hyper::Error>;

pub struct Gateway {
  addr: SocketAddr,
  user: String,
  pass: String,
  shared: Arc<Shared>,
  accept: tokio::task::JoinHandle<()>,
}

struct Shared {
  /// The base64 part of the accepted `Proxy-Authorization: Basic ...`.
  token: String,
  slot: Mutex<Slot>,
}

struct Slot {
  route_id: String,
  dialer: SharedDialer,
  /// Every connection opened through `dialer` watches this. Dropping it
  /// closes them all.
  closer: watch::Sender<()>,
}

impl Gateway {
  /// Listen on an ephemeral port of 127.0.0.1 and carry connections through
  /// `dialer`.
  pub async fn start(route_id: &str, dialer: SharedDialer) -> io::Result<Self> {
    let socket = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let addr = socket.local_addr()?;
    let (user, pass) = credentials()?;
    let (closer, _) = watch::channel(());
    let shared = Arc::new(Shared {
      token: basic_token(&user, &pass),
      slot: Mutex::new(Slot {
        route_id: route_id.to_string(),
        dialer,
        closer,
      }),
    });
    let accept = tokio::spawn(accept_loop(socket, shared.clone()));
    Ok(Self {
      addr,
      user,
      pass,
      shared,
      accept,
    })
  }

  /// The address of the proxy, credentials included.
  pub fn url(&self) -> String {
    format!("http://{}:{}@{}", self.user, self.pass, self.addr)
  }

  pub fn route_id(&self) -> String {
    self.shared.slot().route_id.clone()
  }

  /// Carry new connections through another route, and close every connection
  /// the old one opened.
  pub fn swap(&self, route_id: &str, dialer: SharedDialer) {
    let (closer, _) = watch::channel(());
    let old = std::mem::replace(
      &mut *self.shared.slot(),
      Slot {
        route_id: route_id.to_string(),
        dialer,
        closer,
      },
    );
    drop(old);
  }

  /// Stop listening and close every connection. Idempotent.
  pub fn shutdown(&self) {
    self.accept.abort();
    let old = {
      let mut slot = self.shared.slot();
      let (closer, _) = watch::channel(());
      std::mem::replace(&mut slot.closer, closer)
    };
    drop(old);
  }
}

impl Drop for Gateway {
  fn drop(&mut self) {
    self.shutdown();
  }
}

impl Shared {
  fn slot(&self) -> std::sync::MutexGuard<'_, Slot> {
    self.slot.lock().unwrap_or_else(|p| p.into_inner())
  }

  fn current(&self) -> (SharedDialer, watch::Receiver<()>) {
    let slot = self.slot();
    (slot.dialer.clone(), slot.closer.subscribe())
  }

  fn authorized(&self, headers: &HeaderMap) -> bool {
    let Some(value) = headers
      .get(header::PROXY_AUTHORIZATION)
      .and_then(|v| v.to_str().ok())
    else {
      return false;
    };
    let Some((scheme, token)) = value.trim().split_once(' ') else {
      return false;
    };
    if !scheme.eq_ignore_ascii_case("basic") {
      return false;
    }
    crate::api::auth::constant_time_eq(token.trim().as_bytes(), self.token.as_bytes())
  }
}

/// A random user name and password.
fn credentials() -> io::Result<(String, String)> {
  Ok((random_hex(6)?, random_hex(16)?))
}

fn basic_token(user: &str, pass: &str) -> String {
  base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"))
}

fn random_hex(bytes: usize) -> io::Result<String> {
  let mut buffer = vec![0u8; bytes];
  getrandom::fill(&mut buffer).map_err(|e| io::Error::other(e.to_string()))?;
  Ok(buffer.iter().map(|b| format!("{b:02x}")).collect())
}

async fn accept_loop(socket: TcpListener, shared: Arc<Shared>) {
  let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
  loop {
    let Ok(slot) = slots.clone().acquire_owned().await else {
      return;
    };
    match socket.accept().await {
      Ok((stream, _)) => {
        let (dialer, closed) = shared.current();
        tokio::spawn(serve(
          stream,
          shared.clone(),
          dialer,
          closed,
          Arc::new(slot),
        ));
      }
      // Out of descriptors or similar. Wait rather than spin.
      Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
    }
  }
}

/// When a stream last carried a byte.
#[derive(Default)]
struct Activity(AtomicU64);

impl Activity {
  fn epoch() -> Instant {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    *EPOCH.get_or_init(Instant::now)
  }

  fn now_ms() -> u64 {
    u64::try_from(Self::epoch().elapsed().as_millis()).unwrap_or(u64::MAX)
  }

  fn new() -> Arc<Self> {
    Arc::new(Self(AtomicU64::new(Self::now_ms())))
  }

  fn touch(&self) {
    self.0.store(Self::now_ms(), Ordering::Relaxed);
  }

  fn idle_for(&self) -> Duration {
    Duration::from_millis(Self::now_ms().saturating_sub(self.0.load(Ordering::Relaxed)))
  }

  /// Resolves once the stream has been idle for [`IDLE_TIMEOUT`].
  async fn expired(&self) {
    loop {
      tokio::time::sleep(IDLE_LOOK_EVERY).await;
      if self.idle_for() >= IDLE_TIMEOUT {
        return;
      }
    }
  }
}

/// One client connection, and the route it was accepted under.
struct Connection {
  shared: Arc<Shared>,
  dialer: SharedDialer,
  closed: watch::Receiver<()>,
  origins: tokio::sync::Mutex<Vec<((String, u16), OriginSender)>>,
  /// Holds one of the gateway's [`MAX_CONNECTIONS`] places, also for the
  /// tunnel the connection becomes.
  slot: Arc<OwnedSemaphorePermit>,
}

type OriginSender = hyper::client::conn::http1::SendRequest<Incoming>;

async fn serve(
  stream: TcpStream,
  shared: Arc<Shared>,
  dialer: SharedDialer,
  closed: watch::Receiver<()>,
  slot: Arc<OwnedSemaphorePermit>,
) {
  let _ = stream.set_nodelay(true);
  let mut watch = closed.clone();
  let activity = Activity::new();
  let stream = Watched {
    inner: Box::new(stream),
    activity: activity.clone(),
  };
  let connection = Arc::new(Connection {
    shared,
    dialer,
    closed,
    origins: tokio::sync::Mutex::new(Vec::new()),
    slot,
  });
  let service = service_fn(move |request| {
    let connection = connection.clone();
    async move { Ok::<_, Infallible>(connection.handle(request).await) }
  });
  let served = hyper::server::conn::http1::Builder::new()
    .preserve_header_case(true)
    .title_case_headers(true)
    .serve_connection(TokioIo::new(stream), service)
    .with_upgrades();
  tokio::select! {
    _ = served => {}
    _ = watch.changed() => {}
    () = activity.expired() => {}
  }
}

impl Connection {
  async fn handle(&self, request: Request<Incoming>) -> Response<Body> {
    if !self.shared.authorized(request.headers()) {
      return proxy_auth_required();
    }
    if request.method() == Method::CONNECT {
      self.tunnel(request).await
    } else {
      self.forward(request).await
    }
  }

  async fn dial(&self, target: &Target) -> Result<Watched, DialError> {
    let opened = tokio::time::timeout(DIAL_BUDGET, self.dialer.dial(target)).await;
    let inner = opened.unwrap_or_else(|_| {
      Err(DialError::new(
        DialErrorKind::Timeout,
        format!(
          "The route did not open a connection within {} seconds.",
          DIAL_BUDGET.as_secs()
        ),
      ))
    })?;
    Ok(Watched {
      inner,
      activity: Activity::new(),
    })
  }

  async fn tunnel(&self, request: Request<Incoming>) -> Response<Body> {
    let Some(authority) = request.uri().authority() else {
      return text(StatusCode::BAD_REQUEST, "CONNECT needs host:port.");
    };
    let target = target_for(authority.host(), authority.port_u16().unwrap_or(443));
    let upstream = match self.dial(&target).await {
      Ok(stream) => stream,
      Err(error) => return text(StatusCode::BAD_GATEWAY, &error.message),
    };
    let mut closed = self.closed.clone();
    let slot = self.slot.clone();
    tokio::spawn(async move {
      let _slot = slot;
      let Ok(upgraded) = hyper::upgrade::on(request).await else {
        return;
      };
      let activity = upstream.activity.clone();
      let mut client = TokioIo::new(upgraded);
      let mut upstream = upstream;
      tokio::select! {
        _ = copy_bidirectional(&mut client, &mut upstream) => {}
        _ = closed.changed() => {}
        () = activity.expired() => {}
      }
    });
    Response::new(Empty::new().map_err(|never| match never {}).boxed())
  }

  async fn forward(&self, mut request: Request<Incoming>) -> Response<Body> {
    let uri = request.uri().clone();
    let Some(authority) = uri.authority().filter(|_| uri.scheme_str() == Some("http")) else {
      return text(
        StatusCode::BAD_REQUEST,
        "This proxy takes absolute http:// URLs, and CONNECT for everything else.",
      );
    };
    let host = authority.host().to_string();
    let port = authority.port_u16().unwrap_or(80);
    let path = uri.path_and_query().map_or("/", |p| p.as_str());
    *request.uri_mut() = Uri::try_from(path).unwrap_or_else(|_| Uri::from_static("/"));
    *request.version_mut() = Version::HTTP_11;
    strip_hop_by_hop(request.headers_mut());
    if !request.headers().contains_key(header::HOST)
      && let Ok(value) = HeaderValue::from_str(authority.as_str())
    {
      request.headers_mut().insert(header::HOST, value);
    }

    let key = (host.to_ascii_lowercase(), port);
    let mut sender = match self.reuse(&key).await {
      Some(sender) => sender,
      None => match self.open_origin(&host, port).await {
        Ok(sender) => sender,
        Err(error) => return text(StatusCode::BAD_GATEWAY, &error.message),
      },
    };
    match sender.send_request(request).await {
      Ok(response) => {
        self.keep(key, sender).await;
        let mut response = response.map(BodyExt::boxed);
        strip_hop_by_hop(response.headers_mut());
        response
      }
      Err(error) => text(
        StatusCode::BAD_GATEWAY,
        &format!("The site at {authority} closed the connection: {error}."),
      ),
    }
  }

  /// A kept connection to this origin that can take another request.
  async fn reuse(&self, key: &(String, u16)) -> Option<OriginSender> {
    let mut sender = {
      let mut origins = self.origins.lock().await;
      let index = origins.iter().position(|(k, _)| k == key)?;
      origins.remove(index).1
    };
    if sender.is_closed() {
      return None;
    }
    sender.ready().await.ok()?;
    Some(sender)
  }

  async fn keep(&self, key: (String, u16), sender: OriginSender) {
    let mut origins = self.origins.lock().await;
    if origins.len() >= ORIGINS_PER_CONNECTION {
      origins.remove(0);
    }
    origins.push((key, sender));
  }

  async fn open_origin(&self, host: &str, port: u16) -> Result<OriginSender, DialError> {
    let stream = self.dial(&target_for(host, port)).await?;
    let activity = stream.activity.clone();
    let (sender, connection) = hyper::client::conn::http1::Builder::new()
      .preserve_header_case(true)
      .title_case_headers(true)
      .handshake(TokioIo::new(stream))
      .await
      .map_err(|e| {
        DialError::new(
          DialErrorKind::Protocol,
          format!("The connection to {host} failed: {e}."),
        )
      })?;
    let mut closed = self.closed.clone();
    tokio::spawn(async move {
      tokio::select! {
        _ = connection => {}
        _ = closed.changed() => {}
        () = activity.expired() => {}
      }
    });
    Ok(sender)
  }
}

/// Remove the headers that belong to one hop, and the ones the `Connection`
/// header names.
fn strip_hop_by_hop(headers: &mut HeaderMap) {
  let named: Vec<HeaderName> = headers
    .get_all(header::CONNECTION)
    .iter()
    .filter_map(|value| value.to_str().ok())
    .flat_map(|value| value.split(','))
    .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
    .filter(|name| *name != header::CONTENT_LENGTH && *name != header::TRANSFER_ENCODING)
    .collect();
  for name in named {
    headers.remove(name);
  }
  for name in [
    header::CONNECTION,
    header::PROXY_AUTHORIZATION,
    header::PROXY_AUTHENTICATE,
    header::TE,
    header::TRAILER,
    header::UPGRADE,
  ] {
    headers.remove(name);
  }
  headers.remove("proxy-connection");
  headers.remove("keep-alive");
}

fn text(status: StatusCode, message: &str) -> Response<Body> {
  let mut response = Response::new(
    Full::new(Bytes::from(format!("{message}\n")))
      .map_err(|never| match never {})
      .boxed(),
  );
  *response.status_mut() = status;
  response.headers_mut().insert(
    header::CONTENT_TYPE,
    HeaderValue::from_static("text/plain; charset=utf-8"),
  );
  response
}

fn proxy_auth_required() -> Response<Body> {
  let mut response = text(
    StatusCode::PROXY_AUTHENTICATION_REQUIRED,
    "This gateway needs the credentials of its app.",
  );
  response.headers_mut().insert(
    header::PROXY_AUTHENTICATE,
    HeaderValue::from_static("Basic realm=\"EmuFleet\""),
  );
  response
}

/// A stream that notes when it last moved a byte.
struct Watched {
  inner: BoxStream,
  activity: Arc<Activity>,
}

impl AsyncRead for Watched {
  fn poll_read(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    buf: &mut ReadBuf<'_>,
  ) -> Poll<io::Result<()>> {
    let before = buf.filled().len();
    let poll = Pin::new(&mut self.inner).poll_read(cx, buf);
    if buf.filled().len() > before {
      self.activity.touch();
    }
    poll
  }
}

impl AsyncWrite for Watched {
  fn poll_write(
    mut self: Pin<&mut Self>,
    cx: &mut Context<'_>,
    buf: &[u8],
  ) -> Poll<io::Result<usize>> {
    let poll = Pin::new(&mut self.inner).poll_write(cx, buf);
    if matches!(poll, Poll::Ready(Ok(written)) if written > 0) {
      self.activity.touch();
    }
    poll
  }

  fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.inner).poll_flush(cx)
  }

  fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
    Pin::new(&mut self.inner).poll_shutdown(cx)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::egress::testing::{self, FakeProxy};
  use crate::egress::upstream::Upstream;
  use tokio::io::{AsyncReadExt, AsyncWriteExt};

  async fn socks5_dialer(proxy_port: u16) -> SharedDialer {
    crate::egress::dial::build(
      &Upstream::Socks5 {
        host: "127.0.0.1".into(),
        port: proxy_port,
        username: None,
        password: None,
      },
      std::path::Path::new("/nonexistent"),
    )
    .await
    .expect("dialer")
  }

  struct Harness {
    gateway: Gateway,
  }

  impl Harness {
    async fn new(dialer: SharedDialer) -> Self {
      let gateway = Gateway::start("route-a", dialer).await.expect("start");
      Self { gateway }
    }

    fn auth(&self) -> String {
      format!(
        "Proxy-Authorization: Basic {}\r\n",
        self.gateway.shared.token
      )
    }

    async fn client(&self) -> TcpStream {
      TcpStream::connect(("127.0.0.1", self.gateway.addr.port()))
        .await
        .expect("connect")
    }
  }

  /// Read one response: status and body (by Content-Length; none for a
  /// CONNECT answer).
  async fn response(stream: &mut TcpStream, connect: bool) -> (u16, String) {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
      stream.read_exact(&mut byte).await.expect("head");
      head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_string();
    let status = head
      .split_whitespace()
      .nth(1)
      .and_then(|s| s.parse().ok())
      .expect("status");
    if connect && status == 200 {
      return (status, String::new());
    }
    let length = head
      .lines()
      .find_map(|line| {
        let (name, value) = line.split_once(':')?;
        name
          .eq_ignore_ascii_case("content-length")
          .then(|| value.trim().parse::<usize>().ok())?
      })
      .unwrap_or(0);
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).await.expect("body");
    (status, String::from_utf8_lossy(&body).to_string())
  }

  #[tokio::test]
  async fn connect_goes_through_the_route() {
    let echo = testing::echo().await;
    let socks: FakeProxy = testing::socks5(None).await;
    let harness = Harness::new(socks5_dialer(socks.addr.port()).await).await;
    let mut client = harness.client().await;
    let target = format!("echo.test:{}", echo.port());
    client
      .write_all(
        format!(
          "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{}\r\n",
          harness.auth()
        )
        .as_bytes(),
      )
      .await
      .expect("write");
    assert_eq!(response(&mut client, true).await.0, 200);
    client.write_all(b"ping").await.expect("ping");
    let mut back = [0u8; 4];
    client.read_exact(&mut back).await.expect("pong");
    assert_eq!(&back, b"ping");
    assert_eq!(socks.last_target().as_deref(), Some(target.as_str()));
  }

  #[tokio::test]
  async fn absolute_form_requests_keep_alive_across_two_hosts() {
    let a = testing::origin("a").await;
    let b = testing::origin("b").await;
    let socks = testing::socks5(None).await;
    let harness = Harness::new(socks5_dialer(socks.addr.port()).await).await;
    let mut client = harness.client().await;
    let auth = harness.auth();
    let ask = |host: String, path: &'static str| {
      format!(
        "GET http://{host}{path} HTTP/1.1\r\nHost: {host}\r\n{auth}Proxy-Connection: keep-alive\r\n\r\n"
      )
    };
    let host_a = format!("a.test:{}", a.addr.port());
    let host_b = format!("b.test:{}", b.addr.port());
    for (request, expected) in [
      (ask(host_a.clone(), "/one?x=1"), "a /one?x=1"),
      (ask(host_b.clone(), "/two"), "b /two"),
      (ask(host_a.clone(), "/three"), "a /three"),
    ] {
      client.write_all(request.as_bytes()).await.expect("write");
      let (status, body) = response(&mut client, false).await;
      assert_eq!(status, 200, "{body}");
      assert_eq!(body, expected);
    }
    assert_eq!(
      a.connections(),
      1,
      "origin a is reused on the kept connection"
    );
    assert_eq!(b.connections(), 1);
    let seen = a.seen.lock().expect("seen").clone();
    assert_eq!(seen[0].path, "/one?x=1", "origin-form on the origin side");
    assert_eq!(seen[0].host, host_a);
    assert!(seen.iter().all(|s| !s.proxy_headers), "{seen:?}");
  }

  #[test]
  fn activity_measures_the_time_since_the_last_byte() {
    let activity = Activity::new();
    assert!(activity.idle_for() < Duration::from_secs(1));
    activity.0.store(0, Ordering::Relaxed);
    std::thread::sleep(Duration::from_millis(5));
    assert!(activity.idle_for() >= Duration::from_millis(5));
    activity.touch();
    assert!(activity.idle_for() < Duration::from_secs(1));
  }

  #[tokio::test]
  async fn a_request_without_the_credentials_gets_407() {
    let origin = testing::origin("o").await;
    let socks = testing::socks5(None).await;
    let harness = Harness::new(socks5_dialer(socks.addr.port()).await).await;
    for auth in [
      String::new(),
      "Proxy-Authorization: Basic d3Jvbmc6d3Jvbmc=\r\n".to_string(),
    ] {
      let mut client = harness.client().await;
      let host = format!("o.test:{}", origin.addr.port());
      client
        .write_all(format!("GET http://{host}/ HTTP/1.1\r\nHost: {host}\r\n{auth}\r\n").as_bytes())
        .await
        .expect("write");
      assert_eq!(response(&mut client, false).await.0, 407);
    }
    assert_eq!(socks.accepted(), 0);
    assert_eq!(origin.connections(), 0);
  }

  #[tokio::test]
  async fn a_dead_route_answers_502_and_never_connects_directly() {
    let origin = testing::origin("o").await;
    let dead = testing::closed_port();
    let harness = Harness::new(socks5_dialer(dead.port()).await).await;
    let host = format!("127.0.0.1:{}", origin.addr.port());
    for _ in 0..2 {
      let mut client = harness.client().await;
      client
        .write_all(
          format!(
            "CONNECT {host} HTTP/1.1\r\nHost: {host}\r\n{}\r\n",
            harness.auth()
          )
          .as_bytes(),
        )
        .await
        .expect("write");
      let (status, body) = response(&mut client, true).await;
      assert_eq!(status, 502);
      assert!(body.contains("refused"), "{body}");
      let mut client = harness.client().await;
      client
        .write_all(
          format!(
            "GET http://{host}/ HTTP/1.1\r\nHost: {host}\r\n{}\r\n",
            harness.auth()
          )
          .as_bytes(),
        )
        .await
        .expect("write");
      assert_eq!(response(&mut client, false).await.0, 502);
    }
    assert_eq!(origin.connections(), 0, "nothing went around the route");
  }

  #[tokio::test]
  async fn a_route_swap_closes_the_old_connections() {
    let echo = testing::echo().await;
    let first = testing::socks5(None).await;
    let second = testing::socks5(None).await;
    let harness = Harness::new(socks5_dialer(first.addr.port()).await).await;
    let target = format!("echo.test:{}", echo.port());
    let connect = format!(
      "CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{}\r\n",
      harness.auth()
    );
    let mut old = harness.client().await;
    old.write_all(connect.as_bytes()).await.expect("write");
    assert_eq!(response(&mut old, true).await.0, 200);

    harness
      .gateway
      .swap("route-b", socks5_dialer(second.addr.port()).await);
    let mut buffer = [0u8; 8];
    let read = tokio::time::timeout(Duration::from_secs(5), old.read(&mut buffer))
      .await
      .expect("the old tunnel closes");
    assert!(matches!(read, Ok(0) | Err(_)), "{read:?}");

    let mut new = harness.client().await;
    new.write_all(connect.as_bytes()).await.expect("write");
    assert_eq!(response(&mut new, true).await.0, 200);
    assert_eq!(first.accepted(), 1);
    assert_eq!(second.accepted(), 1);
    assert_eq!(harness.gateway.route_id(), "route-b");
  }

  #[tokio::test]
  async fn shutdown_stops_the_listener() {
    let socks = testing::socks5(None).await;
    let harness = Harness::new(socks5_dialer(socks.addr.port()).await).await;
    let port = harness.gateway.addr.port();
    harness.gateway.shutdown();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
  }

  #[test]
  fn hop_by_hop_headers_are_removed() {
    let mut headers = HeaderMap::new();
    headers.insert(
      header::CONNECTION,
      HeaderValue::from_static("keep-alive, x-secret"),
    );
    headers.insert("x-secret", HeaderValue::from_static("1"));
    headers.insert("proxy-connection", HeaderValue::from_static("keep-alive"));
    headers.insert(
      header::PROXY_AUTHORIZATION,
      HeaderValue::from_static("Basic x"),
    );
    headers.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
    strip_hop_by_hop(&mut headers);
    assert_eq!(headers.len(), 1);
    assert!(headers.contains_key(header::ACCEPT));
  }

  #[test]
  fn a_target_from_an_ip_literal_stays_an_address() {
    assert!(matches!(target_for("10.0.0.1", 80), Target::Ip(_)));
    assert!(matches!(target_for("example.com", 80), Target::Domain(..)));
  }
}
