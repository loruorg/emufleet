//! WireGuard in user space. boringtun runs the noise protocol and smoltcp is
//! the TCP/IP stack inside the tunnel, so the tunnel needs no network adapter
//! and no privileges. One task owns the UDP socket to the peer, the stack and
//! every connection. A dial is a TCP socket in that stack, handed to the
//! caller through an in-memory pipe that the task drives.

use super::dns;
use crate::egress::upstream::{
  BoxStream, DialError, DialErrorKind, DialFuture, Dialer, SharedDialer, Target, WireGuardConfig,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{self, DeviceCapabilities, Medium};
use smoltcp::socket::{tcp, udp};
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr, IpEndpoint};
use std::collections::VecDeque;
use std::future::{Future, poll_fn};
use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite, DuplexStream, ReadBuf};
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::MissedTickBehavior;

const DEFAULT_MTU: u16 = 1420;
/// The smallest packet every IPv4 host must accept.
const MIN_MTU: u16 = 576;
/// The first handshake must finish in this time, or the route counts as down.
pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// One TCP connect inside the tunnel.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// One DNS question to one server.
const DNS_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(3);
/// One name, every server and both address types.
const DNS_TIMEOUT: Duration = Duration::from_secs(8);
const ENDPOINT_LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);
/// boringtun expects its timers to run every 250 ms.
const TIMER_INTERVAL: Duration = Duration::from_millis(250);
/// After this long without a handshake the peer counts as gone.
const SESSION_LIFETIME: Duration = Duration::from_secs(180);
const FALLBACK_DNS_V4: IpAddr = IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1));
const FALLBACK_DNS_V6: IpAddr =
  IpAddr::V6(Ipv6Addr::new(0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111));
const PIPE_BYTES: usize = 64 * 1024;
const TCP_RX_BYTES: usize = 256 * 1024;
const TCP_TX_BYTES: usize = 128 * 1024;
/// Decrypted packets waiting for the stack. A longer queue means the stack
/// has fallen behind, and dropping is the signal TCP understands.
const MAX_QUEUED_PACKETS: usize = 4096;
const MAX_DATAGRAM: usize = 65_535;
/// boringtun needs 32 bytes over the packet, and 148 for a handshake.
const OUT_BUFFER: usize = MAX_DATAGRAM + 148;
/// Datagrams read in one go before the stack runs again.
const MAX_DATAGRAM_BATCH: usize = 64;
const FIRST_LOCAL_PORT: u16 = 49_152;
const NO_FREE_PORT: &str = "No local port is free in the WireGuard tunnel.";

/// Bring up the tunnel and wait for the first handshake.
pub async fn start(config: &WireGuardConfig) -> Result<SharedDialer, DialError> {
  start_with(config, HANDSHAKE_TIMEOUT).await
}

async fn start_with(
  config: &WireGuardConfig,
  handshake_timeout: Duration,
) -> Result<SharedDialer, DialError> {
  let settings = Settings::parse(config)?;
  let endpoint = settings.endpoint.clone();
  let peer = resolve_endpoint(&endpoint).await?;
  let local: SocketAddr = if peer.is_ipv4() {
    (Ipv4Addr::UNSPECIFIED, 0).into()
  } else {
    (Ipv6Addr::UNSPECIFIED, 0).into()
  };
  let socket_error = |e: io::Error| {
    DialError::new(
      DialErrorKind::Unreachable,
      format!("Could not open a UDP socket to the WireGuard peer at {endpoint}: {e}."),
    )
  };
  let udp = UdpSocket::bind(local).await.map_err(socket_error)?;
  udp.connect(peer).await.map_err(socket_error)?;

  let (requests, inbox) = mpsc::channel(256);
  let (up_tx, up_rx) = oneshot::channel();
  let stack = Stack::new(settings, udp, up_tx);
  let dialer = WireGuardDialer {
    requests,
    task: Mutex::new(Some(tokio::spawn(stack.run(inbox)))),
    endpoint: endpoint.clone(),
  };
  match tokio::time::timeout(handshake_timeout, up_rx).await {
    Ok(Ok(())) => Ok(Arc::new(dialer)),
    _ => {
      dialer.close();
      Err(DialError::new(
        DialErrorKind::Unreachable,
        format!(
          "The WireGuard peer at {endpoint} did not answer the handshake. Check the endpoint and the keys."
        ),
      ))
    }
  }
}

async fn resolve_endpoint(endpoint: &str) -> Result<SocketAddr, DialError> {
  let unresolved = || {
    DialError::new(
      DialErrorKind::Unreachable,
      format!("The WireGuard endpoint {endpoint} does not resolve to an address."),
    )
  };
  let lookup = tokio::time::timeout(ENDPOINT_LOOKUP_TIMEOUT, tokio::net::lookup_host(endpoint))
    .await
    .map_err(|_| unresolved())?
    .map_err(|_| unresolved())?;
  let addresses: Vec<SocketAddr> = lookup.collect();
  addresses
    .iter()
    .find(|a| a.is_ipv4())
    .or_else(|| addresses.first())
    .copied()
    .ok_or_else(unresolved)
}

/// A [`WireGuardConfig`] checked and decoded.
struct Settings {
  private_key: StaticSecret,
  peer_public_key: PublicKey,
  preshared_key: Option<[u8; 32]>,
  addresses: Vec<IpCidr>,
  dns: Vec<IpAddr>,
  allowed: Vec<(IpAddr, u8)>,
  mtu: usize,
  keepalive: Option<u16>,
  endpoint: String,
}

impl Settings {
  fn parse(config: &WireGuardConfig) -> Result<Self, DialError> {
    let key = |value: &str, what: &str| {
      decode_key(value).ok_or_else(|| {
        DialError::new(
          DialErrorKind::Auth,
          format!("The WireGuard {what} is not a valid key."),
        )
      })
    };
    let private_key = StaticSecret::from(key(&config.private_key, "private key")?);
    let peer_public_key = PublicKey::from(key(&config.peer_public_key, "peer public key")?);
    let preshared_key = match config.preshared_key.as_deref().map(str::trim) {
      None | Some("") => None,
      Some(value) => Some(key(value, "preshared key")?),
    };

    let mut addresses = Vec::new();
    for value in &config.addresses {
      let (ip, prefix) = parse_cidr(value).ok_or_else(|| {
        DialError::new(
          DialErrorKind::Unsupported,
          format!("The WireGuard address {value} is not an IP address."),
        )
      })?;
      addresses.push(IpCidr::new(ip.into(), prefix));
    }
    if addresses.is_empty() {
      return Err(DialError::new(
        DialErrorKind::Unsupported,
        "The WireGuard configuration has no interface address.",
      ));
    }
    let has_v4 = addresses.iter().any(|a| matches!(a, IpCidr::Ipv4(_)));
    let has_v6 = addresses.iter().any(|a| matches!(a, IpCidr::Ipv6(_)));

    // `DNS =` may also list search domains. Only addresses are servers.
    let mut dns: Vec<IpAddr> = config
      .dns
      .iter()
      .filter_map(|value| value.trim().parse::<IpAddr>().ok())
      .filter(|ip| (ip.is_ipv4() && has_v4) || (ip.is_ipv6() && has_v6))
      .collect();
    if dns.is_empty() {
      dns.push(if has_v4 {
        FALLBACK_DNS_V4
      } else {
        FALLBACK_DNS_V6
      });
    }

    let mut allowed = Vec::new();
    for value in &config.allowed_ips {
      let cidr = parse_cidr(value).ok_or_else(|| {
        DialError::new(
          DialErrorKind::Unsupported,
          format!("The WireGuard allowed IP {value} is not an IP range."),
        )
      })?;
      allowed.push(cidr);
    }
    // No list means the peer takes everything: this route has one peer.
    if allowed.is_empty() {
      allowed.push((IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0));
      allowed.push((IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0));
    }

    let mtu = config.mtu.unwrap_or(DEFAULT_MTU).max(MIN_MTU);
    Ok(Self {
      private_key,
      peer_public_key,
      preshared_key,
      addresses,
      dns,
      allowed,
      mtu: usize::from(mtu),
      keepalive: config.persistent_keepalive.filter(|s| *s > 0),
      endpoint: config.endpoint.trim().to_string(),
    })
  }
}

fn decode_key(value: &str) -> Option<[u8; 32]> {
  BASE64.decode(value.trim()).ok()?.try_into().ok()
}

/// `10.0.0.2/32`, or a bare address as a single host.
fn parse_cidr(value: &str) -> Option<(IpAddr, u8)> {
  let value = value.trim();
  let (ip, prefix) = match value.split_once('/') {
    Some((ip, prefix)) => (ip.parse::<IpAddr>().ok()?, Some(prefix.parse::<u8>().ok()?)),
    None => (value.parse::<IpAddr>().ok()?, None),
  };
  let max = if ip.is_ipv4() { 32 } else { 128 };
  let prefix = prefix.unwrap_or(max);
  (prefix <= max).then_some((ip, prefix))
}

fn allows(allowed: &[(IpAddr, u8)], ip: IpAddr) -> bool {
  allowed.iter().any(|&(net, prefix)| match (net, ip) {
    (IpAddr::V4(net), IpAddr::V4(ip)) => {
      let mask = u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0);
      u32::from(net) & mask == u32::from(ip) & mask
    }
    (IpAddr::V6(net), IpAddr::V6(ip)) => {
      let mask = u128::MAX.checked_shl(128 - u32::from(prefix)).unwrap_or(0);
      u128::from(net) & mask == u128::from(ip) & mask
    }
    _ => false,
  })
}

type Reply<T> = oneshot::Sender<Result<T, DialError>>;

enum Request {
  Connect {
    addr: SocketAddr,
    reply: Reply<DuplexStream>,
  },
  Resolve {
    host: String,
    reply: Reply<IpAddr>,
  },
}

struct WireGuardDialer {
  requests: mpsc::Sender<Request>,
  task: Mutex<Option<JoinHandle<()>>>,
  endpoint: String,
}

impl WireGuardDialer {
  async fn open(&self, target: &Target) -> Result<BoxStream, DialError> {
    let addr = match target {
      Target::Ip(addr) => *addr,
      Target::Domain(host, port) => {
        let bare = host.trim_start_matches('[').trim_end_matches(']');
        let ip = match bare.parse::<IpAddr>() {
          Ok(ip) => ip,
          Err(_) => {
            let host = host.clone();
            self.ask(|reply| Request::Resolve { host, reply }).await?
          }
        };
        SocketAddr::new(ip, *port)
      }
    };
    let stream = self.ask(|reply| Request::Connect { addr, reply }).await?;
    Ok(Box::new(stream))
  }

  async fn ask<T>(&self, request: impl FnOnce(Reply<T>) -> Request) -> Result<T, DialError> {
    let (reply, answer) = oneshot::channel();
    self
      .requests
      .send(request(reply))
      .await
      .map_err(|_| self.closed())?;
    answer.await.map_err(|_| self.closed())?
  }

  fn closed(&self) -> DialError {
    DialError::new(
      DialErrorKind::Unreachable,
      format!("The WireGuard tunnel to {} is closed.", self.endpoint),
    )
  }
}

impl Dialer for WireGuardDialer {
  fn dial<'a>(&'a self, target: &'a Target) -> DialFuture<'a> {
    Box::pin(self.open(target))
  }

  fn close(&self) {
    if let Some(task) = self.task.lock().unwrap_or_else(|e| e.into_inner()).take() {
      task.abort();
    }
  }
}

impl Drop for WireGuardDialer {
  fn drop(&mut self) {
    self.close();
  }
}

/// The link between the stack and the tunnel: packets the stack sends wait
/// in `tx` for encryption, decrypted packets wait in `rx` for the stack.
struct VirtualDevice {
  rx: VecDeque<Vec<u8>>,
  tx: VecDeque<Vec<u8>>,
  mtu: usize,
}

impl VirtualDevice {
  fn new(mtu: usize) -> Self {
    Self {
      rx: VecDeque::new(),
      tx: VecDeque::new(),
      mtu,
    }
  }

  fn deliver(&mut self, packet: &[u8]) {
    if self.rx.len() < MAX_QUEUED_PACKETS {
      self.rx.push_back(packet.to_vec());
    }
  }
}

impl phy::Device for VirtualDevice {
  type RxToken<'a> = RxToken;
  type TxToken<'a> = TxToken<'a>;

  fn receive(
    &mut self,
    _timestamp: smoltcp::time::Instant,
  ) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
    let packet = self.rx.pop_front()?;
    Some((RxToken(packet), TxToken(&mut self.tx)))
  }

  fn transmit(&mut self, _timestamp: smoltcp::time::Instant) -> Option<Self::TxToken<'_>> {
    Some(TxToken(&mut self.tx))
  }

  fn capabilities(&self) -> DeviceCapabilities {
    let mut capabilities = DeviceCapabilities::default();
    capabilities.medium = Medium::Ip;
    capabilities.max_transmission_unit = self.mtu;
    capabilities
  }
}

struct RxToken(Vec<u8>);

impl phy::RxToken for RxToken {
  fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
    f(&self.0)
  }
}

struct TxToken<'a>(&'a mut VecDeque<Vec<u8>>);

impl phy::TxToken for TxToken<'_> {
  fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
    let mut packet = vec![0; len];
    let result = f(&mut packet);
    self.0.push_back(packet);
    result
  }
}

/// An interface with `addresses` and a default route for each family, so
/// every destination goes out through the device.
fn interface(addresses: &[IpCidr], device: &mut VirtualDevice) -> Interface {
  let mut config = Config::new(HardwareAddress::Ip);
  let mut seed = [0u8; 8];
  // The seed spreads TCP sequence numbers and ports. A fixed one still works.
  let _ = getrandom::fill(&mut seed);
  config.random_seed = u64::from_le_bytes(seed);
  let mut iface = Interface::new(config, device, smoltcp::time::Instant::now());
  iface.update_ip_addrs(|list| {
    for cidr in addresses {
      let _ = list.push(*cidr);
    }
  });
  if let Some(v4) = iface.ipv4_addr() {
    let _ = iface.routes_mut().add_default_ipv4_route(v4);
  }
  if let Some(v6) = iface.ipv6_addr() {
    let _ = iface.routes_mut().add_default_ipv6_route(v6);
  }
  iface
}

struct PendingConnect {
  reply: Reply<DuplexStream>,
  stream: DuplexStream,
  deadline: Instant,
}

/// One TCP connection in the stack and the task's end of its pipe.
struct Conn {
  handle: SocketHandle,
  port: u16,
  target: SocketAddr,
  io: DuplexStream,
  /// Until the handshake ends, the caller's end waits here.
  pending: Option<PendingConnect>,
  /// The caller closed its sending side; the stack sent FIN.
  read_done: bool,
  /// The peer closed its sending side; the caller saw end of stream.
  write_done: bool,
  /// The caller went away or the connection failed.
  dead: bool,
}

/// One name being resolved through the tunnel.
struct Lookup {
  host: String,
  reply: Option<Reply<IpAddr>>,
  handle: SocketHandle,
  port: u16,
  id: u16,
  /// Address types still to ask for, the current one first.
  qtypes: Vec<u16>,
  server: usize,
  attempt_deadline: Instant,
  deadline: Instant,
}

struct Stack {
  tunn: Tunn,
  udp: UdpSocket,
  iface: Interface,
  device: VirtualDevice,
  sockets: SocketSet<'static>,
  conns: Vec<Conn>,
  lookups: Vec<Lookup>,
  next_port: u16,
  dns: Vec<IpAddr>,
  allowed: Vec<(IpAddr, u8)>,
  endpoint: String,
  up: Option<oneshot::Sender<()>>,
  out: Vec<u8>,
}

impl Stack {
  fn new(settings: Settings, udp: UdpSocket, up: oneshot::Sender<()>) -> Self {
    let mut index = [0u8; 4];
    let _ = getrandom::fill(&mut index);
    let tunn = Tunn::new(
      settings.private_key,
      settings.peer_public_key,
      settings.preshared_key,
      settings.keepalive,
      // boringtun keeps the low 24 bits.
      u32::from_le_bytes(index) >> 8,
      None,
    );
    let mut device = VirtualDevice::new(settings.mtu);
    let iface = interface(&settings.addresses, &mut device);
    let mut port = [0u8; 2];
    let _ = getrandom::fill(&mut port);
    Self {
      tunn,
      udp,
      iface,
      device,
      sockets: SocketSet::new(Vec::new()),
      conns: Vec::new(),
      lookups: Vec::new(),
      next_port: FIRST_LOCAL_PORT + u16::from_le_bytes(port) % (u16::MAX - FIRST_LOCAL_PORT),
      dns: settings.dns,
      allowed: settings.allowed,
      endpoint: settings.endpoint,
      up: Some(up),
      out: vec![0; OUT_BUFFER],
    }
  }

  async fn run(mut self, mut inbox: mpsc::Receiver<Request>) {
    if let TunnResult::WriteToNetwork(packet) =
      self.tunn.format_handshake_initiation(&mut self.out, false)
    {
      let _ = self.udp.send(packet).await;
    }
    let mut timer = tokio::time::interval(TIMER_INTERVAL);
    timer.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut datagram = vec![0u8; MAX_DATAGRAM];
    loop {
      self.process();
      self.flush().await;

      let delay = self
        .iface
        .poll_delay(smoltcp::time::Instant::now(), &self.sockets)
        .map_or(TIMER_INTERVAL, Duration::from)
        .min(TIMER_INTERVAL);
      let sleep = tokio::time::sleep(delay);
      tokio::pin!(sleep);
      let mut received = None;
      let mut request = None;
      let mut tick = false;
      poll_fn(|cx| {
        let mut ready = pump_all(cx, &mut self.conns, &mut self.sockets);
        let mut buf = ReadBuf::new(&mut datagram);
        if let Poll::Ready(result) = self.udp.poll_recv(cx, &mut buf) {
          received = Some(result.map(|()| buf.filled().len()));
          ready = true;
        }
        if let Poll::Ready(next) = inbox.poll_recv(cx) {
          request = Some(next);
          ready = true;
        }
        if timer.poll_tick(cx).is_ready() {
          tick = true;
          ready = true;
        }
        if sleep.as_mut().poll(cx).is_ready() {
          ready = true;
        }
        if ready {
          Poll::Ready(())
        } else {
          Poll::Pending
        }
      })
      .await;

      if let Some(Ok(len)) = received {
        self.receive(&datagram[..len]).await;
        for _ in 1..MAX_DATAGRAM_BATCH {
          match self.udp.try_recv(&mut datagram) {
            Ok(len) => self.receive(&datagram[..len]).await,
            Err(_) => break,
          }
        }
      }
      match request {
        Some(Some(request)) => self.request(request),
        // Every dialer is gone.
        Some(None) => return,
        None => {}
      }
      if tick {
        self.tick().await;
      }
    }
  }

  /// Run the stack, then settle what its new state decides.
  fn process(&mut self) {
    let now = smoltcp::time::Instant::now();
    self.iface.poll(now, &mut self.device, &mut self.sockets);
    self.settle_connects();
    self.settle_lookups();
    self.reap();
    self.iface.poll(now, &mut self.device, &mut self.sockets);
  }

  /// Encrypt what the stack sent and put it on the wire.
  async fn flush(&mut self) {
    while let Some(packet) = self.device.tx.pop_front() {
      match self.tunn.encapsulate(&packet, &mut self.out) {
        TunnResult::WriteToNetwork(data) => {
          let _ = self.udp.send(data).await;
        }
        TunnResult::Err(e) => log::debug!("wireguard: encapsulate: {e:?}"),
        // Queued in boringtun until the handshake ends.
        _ => {}
      }
    }
  }

  async fn receive(&mut self, datagram: &[u8]) {
    match self.tunn.decapsulate(None, datagram, &mut self.out) {
      TunnResult::WriteToNetwork(data) => {
        let _ = self.udp.send(data).await;
        // Packets that waited for this handshake.
        while let TunnResult::WriteToNetwork(data) = self.tunn.decapsulate(None, &[], &mut self.out)
        {
          let _ = self.udp.send(data).await;
        }
      }
      TunnResult::WriteToTunnelV4(packet, source) => {
        if allows(&self.allowed, source.into()) {
          self.device.deliver(packet);
        }
      }
      TunnResult::WriteToTunnelV6(packet, source) => {
        if allows(&self.allowed, source.into()) {
          self.device.deliver(packet);
        }
      }
      TunnResult::Err(e) => log::debug!("wireguard: decapsulate: {e:?}"),
      TunnResult::Done => {}
    }
    if self.tunn.time_since_last_handshake().is_some()
      && let Some(up) = self.up.take()
    {
      let _ = up.send(());
    }
  }

  /// Keepalives and handshake retries. An expired session starts a new
  /// handshake with the next packet.
  async fn tick(&mut self) {
    if let TunnResult::WriteToNetwork(data) = self.tunn.update_timers(&mut self.out) {
      let _ = self.udp.send(data).await;
    }
  }

  fn peer_alive(&self) -> bool {
    self
      .tunn
      .time_since_last_handshake()
      .is_some_and(|age| age < SESSION_LIFETIME)
  }

  fn has_family(&self, ip: IpAddr) -> bool {
    match ip {
      IpAddr::V4(_) => self.iface.ipv4_addr().is_some(),
      IpAddr::V6(_) => self.iface.ipv6_addr().is_some(),
    }
  }

  /// A local port no connection or lookup uses. `None` when all are taken.
  fn free_port(&mut self) -> Option<u16> {
    for _ in FIRST_LOCAL_PORT..=u16::MAX {
      let port = self.next_port;
      self.next_port = if port == u16::MAX {
        FIRST_LOCAL_PORT
      } else {
        port + 1
      };
      let used =
        self.conns.iter().any(|c| c.port == port) || self.lookups.iter().any(|l| l.port == port);
      if !used {
        return Some(port);
      }
    }
    None
  }

  fn request(&mut self, request: Request) {
    match request {
      Request::Connect { addr, reply } => self.connect(addr, reply),
      Request::Resolve { host, reply } => self.resolve(host, reply),
    }
  }

  fn connect(&mut self, addr: SocketAddr, reply: Reply<DuplexStream>) {
    let refuse = |reply: Reply<DuplexStream>, message: String| {
      let _ = reply.send(Err(DialError::new(DialErrorKind::Refused, message)));
    };
    if !self.has_family(addr.ip()) {
      let family = if addr.is_ipv4() { "IPv4" } else { "IPv6" };
      return refuse(
        reply,
        format!("The WireGuard interface has no {family} address, so it cannot reach {addr}."),
      );
    }
    if !allows(&self.allowed, addr.ip()) {
      return refuse(
        reply,
        format!("{addr} is outside the allowed IPs of this WireGuard route."),
      );
    }
    let Some(port) = self.free_port() else {
      return refuse(reply, NO_FREE_PORT.to_string());
    };
    let mut socket = tcp::Socket::new(
      tcp::SocketBuffer::new(vec![0; TCP_RX_BYTES]),
      tcp::SocketBuffer::new(vec![0; TCP_TX_BYTES]),
    );
    // The caller already sends in large writes; Nagle only adds delay.
    socket.set_nagle_enabled(false);
    if socket
      .connect(self.iface.context(), IpEndpoint::from(addr), port)
      .is_err()
    {
      return refuse(
        reply,
        format!("{addr} is not an address the tunnel can reach."),
      );
    }
    let handle = self.sockets.add(socket);
    let (theirs, ours) = tokio::io::duplex(PIPE_BYTES);
    self.conns.push(Conn {
      handle,
      port,
      target: addr,
      io: ours,
      pending: Some(PendingConnect {
        reply,
        stream: theirs,
        deadline: Instant::now() + CONNECT_TIMEOUT,
      }),
      read_done: false,
      write_done: false,
      dead: false,
    });
  }

  fn settle_connects(&mut self) {
    let now = Instant::now();
    let peer_alive = self.peer_alive();
    for conn in &mut self.conns {
      let Some(pending) = conn.pending.take() else {
        continue;
      };
      let socket = self.sockets.get_mut::<tcp::Socket>(conn.handle);
      if pending.reply.is_closed() {
        socket.abort();
        conn.dead = true;
        continue;
      }
      let outcome = match socket.state() {
        tcp::State::Established | tcp::State::CloseWait => Ok(()),
        tcp::State::Closed | tcp::State::TimeWait => Err(DialError::new(
          DialErrorKind::Refused,
          format!("{} refused the connection.", conn.target),
        )),
        _ if now >= pending.deadline => {
          socket.abort();
          Err(if peer_alive {
            DialError::new(
              DialErrorKind::Timeout,
              format!(
                "{} did not answer through the WireGuard tunnel.",
                conn.target
              ),
            )
          } else {
            DialError::new(
              DialErrorKind::Unreachable,
              format!("The WireGuard peer at {} does not answer.", self.endpoint),
            )
          })
        }
        _ => {
          conn.pending = Some(pending);
          continue;
        }
      };
      match outcome {
        Ok(()) => {
          if pending.reply.send(Ok(pending.stream)).is_err() {
            socket.abort();
            conn.dead = true;
          }
        }
        Err(error) => {
          let _ = pending.reply.send(Err(error));
          conn.dead = true;
        }
      }
    }
  }

  fn reap(&mut self) {
    let sockets = &mut self.sockets;
    self.conns.retain(|conn| {
      let socket = sockets.get::<tcp::Socket>(conn.handle);
      let finished = conn.pending.is_none()
        && conn.write_done
        && matches!(socket.state(), tcp::State::Closed | tcp::State::TimeWait);
      if conn.dead || finished {
        sockets.remove(conn.handle);
        false
      } else {
        true
      }
    });
  }

  fn resolve(&mut self, host: String, reply: Reply<IpAddr>) {
    let mut qtypes = Vec::new();
    if self.iface.ipv4_addr().is_some() {
      qtypes.push(dns::TYPE_A);
    }
    if self.iface.ipv6_addr().is_some() {
      qtypes.push(dns::TYPE_AAAA);
    }
    if dns::query(0, &host, dns::TYPE_A).is_none() {
      let _ = reply.send(Err(DialError::new(
        DialErrorKind::Refused,
        format!("{host} is not a valid host name."),
      )));
      return;
    }
    let mut socket = udp::Socket::new(
      udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0; 4096]),
      udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0; 1024]),
    );
    let bound = self.free_port().filter(|port| socket.bind(*port).is_ok());
    let Some(port) = bound else {
      let _ = reply.send(Err(DialError::new(DialErrorKind::Refused, NO_FREE_PORT)));
      return;
    };
    let handle = self.sockets.add(socket);
    let now = Instant::now();
    let mut lookup = Lookup {
      host,
      reply: Some(reply),
      handle,
      port,
      id: 0,
      qtypes,
      server: 0,
      attempt_deadline: now,
      deadline: now + DNS_TIMEOUT,
    };
    self.ask_dns(&mut lookup);
    self.lookups.push(lookup);
  }

  /// Send the current question of `lookup` to its current server.
  fn ask_dns(&mut self, lookup: &mut Lookup) {
    let Some(&qtype) = lookup.qtypes.first() else {
      return;
    };
    let mut id = [0u8; 2];
    let _ = getrandom::fill(&mut id);
    lookup.id = u16::from_le_bytes(id);
    lookup.attempt_deadline = Instant::now() + DNS_ATTEMPT_TIMEOUT;
    let server = self.dns[lookup.server % self.dns.len()];
    if let Some(message) = dns::query(lookup.id, &lookup.host, qtype) {
      let socket = self.sockets.get_mut::<udp::Socket>(lookup.handle);
      let _ = socket.send_slice(&message, IpEndpoint::new(IpAddress::from(server), 53));
    }
  }

  fn settle_lookups(&mut self) {
    let now = Instant::now();
    let mut lookups = std::mem::take(&mut self.lookups);
    for lookup in &mut lookups {
      let Some(&qtype) = lookup.qtypes.first() else {
        continue;
      };
      let mut answer = None;
      {
        let socket = self.sockets.get_mut::<udp::Socket>(lookup.handle);
        while let Ok((message, _)) = socket.recv() {
          if let Some(parsed) = dns::parse_response(lookup.id, qtype, message) {
            answer = Some(parsed);
            break;
          }
        }
      }
      let host = lookup.host.clone();
      let outcome: Option<Result<IpAddr, DialError>> = match answer {
        Some(dns::Answer::Addresses(addresses)) => {
          match addresses.into_iter().find(|ip| self.has_family(*ip)) {
            Some(ip) => Some(Ok(ip)),
            None => self.next_type(lookup, &host),
          }
        }
        Some(dns::Answer::NoRecords) => self.next_type(lookup, &host),
        Some(dns::Answer::NoSuchName) => Some(Err(DialError::new(
          DialErrorKind::Refused,
          format!("The DNS server in the WireGuard tunnel does not know {host}."),
        ))),
        Some(dns::Answer::Failed) => self.next_server(lookup, &host),
        None if now >= lookup.deadline => Some(Err(DialError::new(
          DialErrorKind::Timeout,
          format!("The DNS server in the WireGuard tunnel did not answer for {host}."),
        ))),
        None if now >= lookup.attempt_deadline => self.next_server(lookup, &host),
        None => None,
      };
      if let Some(outcome) = outcome {
        if let Some(reply) = lookup.reply.take() {
          let _ = reply.send(outcome);
        }
        lookup.qtypes.clear();
      }
    }
    lookups.retain(|lookup| {
      let open = !lookup.qtypes.is_empty() && lookup.reply.as_ref().is_some_and(|r| !r.is_closed());
      if !open {
        self.sockets.remove(lookup.handle);
      }
      open
    });
    self.lookups = lookups;
  }

  /// Ask for the next address type, or give up when none is left.
  fn next_type(&mut self, lookup: &mut Lookup, host: &str) -> Option<Result<IpAddr, DialError>> {
    lookup.qtypes.remove(0);
    if lookup.qtypes.is_empty() {
      return Some(Err(DialError::new(
        DialErrorKind::Refused,
        format!("{host} has no address this WireGuard tunnel can reach."),
      )));
    }
    lookup.server = 0;
    self.ask_dns(lookup);
    None
  }

  /// Ask the next server, or the first one again after the last.
  fn next_server(&mut self, lookup: &mut Lookup, host: &str) -> Option<Result<IpAddr, DialError>> {
    if Instant::now() >= lookup.deadline {
      return Some(Err(DialError::new(
        DialErrorKind::Timeout,
        format!("The DNS server in the WireGuard tunnel did not answer for {host}."),
      )));
    }
    lookup.server += 1;
    self.ask_dns(lookup);
    None
  }
}

/// Move bytes between every open connection and its pipe. Registers the
/// task's waker on each pipe that has nothing to move. True when bytes moved.
fn pump_all(cx: &mut Context<'_>, conns: &mut [Conn], sockets: &mut SocketSet<'_>) -> bool {
  let mut progress = false;
  for conn in conns.iter_mut() {
    if conn.pending.is_some() || conn.dead {
      continue;
    }
    progress |= pump(cx, conn, sockets.get_mut::<tcp::Socket>(conn.handle));
  }
  progress
}

fn pump(cx: &mut Context<'_>, conn: &mut Conn, socket: &mut tcp::Socket<'_>) -> bool {
  let mut progress = false;

  // Tunnel to caller.
  while !conn.write_done && socket.can_recv() {
    let io = &mut conn.io;
    let written = socket.recv(|data| match Pin::new(&mut *io).poll_write(cx, data) {
      Poll::Ready(Ok(n)) => (n, Poll::Ready(Ok(n))),
      Poll::Ready(Err(e)) => (0, Poll::Ready(Err(e))),
      Poll::Pending => (0, Poll::Pending),
    });
    match written {
      Ok(Poll::Ready(Ok(n))) if n > 0 => progress = true,
      Ok(Poll::Pending) => break,
      // The caller dropped its end.
      _ => {
        socket.abort();
        conn.dead = true;
        return true;
      }
    }
  }
  if !conn.write_done
    && !socket.may_recv()
    && !socket.can_recv()
    && Pin::new(&mut conn.io).poll_shutdown(cx).is_ready()
  {
    conn.write_done = true;
    progress = true;
  }

  // Caller to tunnel.
  while !conn.read_done && socket.can_send() {
    let io = &mut conn.io;
    let read = socket.send(|space| {
      let mut buf = ReadBuf::new(space);
      match Pin::new(&mut *io).poll_read(cx, &mut buf) {
        Poll::Ready(Ok(())) => {
          let n = buf.filled().len();
          (n, Poll::Ready(Ok(n)))
        }
        Poll::Ready(Err(e)) => (0, Poll::Ready(Err(e))),
        Poll::Pending => (0, Poll::Pending),
      }
    });
    match read {
      Ok(Poll::Ready(Ok(0))) => {
        conn.read_done = true;
        socket.close();
        progress = true;
      }
      Ok(Poll::Ready(Ok(_))) => progress = true,
      Ok(Poll::Pending) => break,
      Ok(Poll::Ready(Err(_))) | Err(_) => {
        socket.abort();
        conn.dead = true;
        return true;
      }
    }
  }
  progress
}

#[cfg(test)]
#[path = "wireguard_tests.rs"]
mod tests;
