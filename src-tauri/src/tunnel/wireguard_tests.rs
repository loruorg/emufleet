//! A fake WireGuard peer in process: a second boringtun tunnel on a loopback
//! UDP socket, with a small stack that runs a TCP echo service on port 7 and
//! a DNS server on 10.0.0.53.

use super::*;
use std::net::Ipv6Addr;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const ECHO_V4: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 1);
const ECHO_V6: Ipv6Addr = Ipv6Addr::new(0xfd00, 0, 0, 0, 0, 0, 0, 1);
const DNS_SERVER: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 53);
const ECHO_PORT: u16 = 7;
const ECHO_SOCKETS: usize = 8;
const ECHO_NAME: &str = "echo.test";

const CLIENT_KEY: [u8; 32] = [0x11; 32];
const PEER_KEY: [u8; 32] = [0x22; 32];

fn public_of(secret: [u8; 32]) -> String {
  BASE64.encode(PublicKey::from(&StaticSecret::from(secret)).as_bytes())
}

struct FakePeer {
  endpoint: SocketAddr,
  task: JoinHandle<()>,
}

impl Drop for FakePeer {
  fn drop(&mut self) {
    self.task.abort();
  }
}

async fn fake_peer() -> FakePeer {
  let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
  let endpoint = udp.local_addr().unwrap();
  let client_public = PublicKey::from(&StaticSecret::from(CLIENT_KEY));
  let tunn = Tunn::new(
    StaticSecret::from(PEER_KEY),
    client_public,
    None,
    None,
    7,
    None,
  );
  let task = tokio::spawn(serve(udp, tunn));
  FakePeer { endpoint, task }
}

async fn serve(udp: UdpSocket, mut tunn: Tunn) {
  let mut device = VirtualDevice::new(1420);
  let addresses = [
    IpCidr::new(IpAddress::from(ECHO_V4), 24),
    IpCidr::new(IpAddress::from(DNS_SERVER), 24),
    IpCidr::new(IpAddress::from(ECHO_V6), 64),
  ];
  let mut iface = interface(&addresses, &mut device);
  let mut sockets = SocketSet::new(Vec::new());
  let mut echo = Vec::new();
  for _ in 0..ECHO_SOCKETS {
    let mut socket = tcp::Socket::new(
      tcp::SocketBuffer::new(vec![0; 65_536]),
      tcp::SocketBuffer::new(vec![0; 65_536]),
    );
    socket.listen(ECHO_PORT).unwrap();
    echo.push(sockets.add(socket));
  }
  let mut resolver = udp::Socket::new(
    udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 8], vec![0; 4096]),
    udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 8], vec![0; 4096]),
  );
  resolver.bind((IpAddress::from(DNS_SERVER), 53)).unwrap();
  let resolver = sockets.add(resolver);

  let mut client: Option<SocketAddr> = None;
  let mut datagram = vec![0u8; MAX_DATAGRAM];
  let mut out = vec![0u8; OUT_BUFFER];
  loop {
    if let Ok(Ok((len, from))) =
      tokio::time::timeout(Duration::from_millis(5), udp.recv_from(&mut datagram)).await
    {
      client = Some(from);
      match tunn.decapsulate(None, &datagram[..len], &mut out) {
        TunnResult::WriteToNetwork(data) => {
          let _ = udp.send_to(data, from).await;
          while let TunnResult::WriteToNetwork(data) = tunn.decapsulate(None, &[], &mut out) {
            let _ = udp.send_to(data, from).await;
          }
        }
        TunnResult::WriteToTunnelV4(packet, _) | TunnResult::WriteToTunnelV6(packet, _) => {
          device.deliver(packet);
        }
        _ => {}
      }
    }
    if let (TunnResult::WriteToNetwork(data), Some(to)) = (tunn.update_timers(&mut out), client) {
      let _ = udp.send_to(data, to).await;
    }

    let now = smoltcp::time::Instant::now();
    iface.poll(now, &mut device, &mut sockets);
    for handle in &echo {
      let socket = sockets.get_mut::<tcp::Socket>(*handle);
      let room = socket.send_capacity() - socket.send_queue();
      if socket.can_recv() && room > 0 {
        let data = socket
          .recv(|data| {
            let n = data.len().min(room);
            (n, data[..n].to_vec())
          })
          .unwrap();
        socket.send_slice(&data).unwrap();
      }
      match socket.state() {
        tcp::State::CloseWait if !socket.can_recv() && socket.send_queue() == 0 => socket.close(),
        tcp::State::Closed | tcp::State::TimeWait => {
          socket.abort();
          socket.listen(ECHO_PORT).unwrap();
        }
        _ => {}
      }
    }
    let socket = sockets.get_mut::<udp::Socket>(resolver);
    while let Ok((query, meta)) = socket.recv() {
      let query = query.to_vec();
      let (_, name, _) = dns::parse_query(&query).unwrap();
      let known = [IpAddr::V4(ECHO_V4), IpAddr::V6(ECHO_V6)];
      let reply = dns::response(&query, (name == ECHO_NAME).then_some(&known[..]));
      socket.send_slice(&reply, meta.endpoint).unwrap();
    }
    iface.poll(now, &mut device, &mut sockets);

    while let Some(packet) = device.tx.pop_front() {
      if let (TunnResult::WriteToNetwork(data), Some(to)) =
        (tunn.encapsulate(&packet, &mut out), client)
      {
        let _ = udp.send_to(data, to).await;
      }
    }
  }
}

fn config(peer: &FakePeer) -> WireGuardConfig {
  WireGuardConfig {
    private_key: BASE64.encode(CLIENT_KEY),
    addresses: vec!["10.0.0.2/32".into(), "fd00::2/128".into()],
    dns: vec![DNS_SERVER.to_string(), "corp.example".into()],
    mtu: None,
    peer_public_key: public_of(PEER_KEY),
    preshared_key: None,
    endpoint: peer.endpoint.to_string(),
    allowed_ips: vec!["0.0.0.0/0".into(), "::/0".into()],
    persistent_keepalive: Some(25),
  }
}

async fn echo_round_trip(stream: &mut BoxStream, payload: &[u8]) {
  let (mut reader, mut writer) = tokio::io::split(stream);
  let write = async {
    writer.write_all(payload).await.unwrap();
    writer.flush().await.unwrap();
  };
  let read = async {
    let mut received = vec![0u8; payload.len()];
    reader.read_exact(&mut received).await.unwrap();
    received
  };
  let ((), received) = tokio::join!(write, read);
  assert!(received == payload, "echo differs");
}

#[tokio::test]
async fn dial_write_read_through_the_tunnel() {
  let peer = fake_peer().await;
  let dialer = start(&config(&peer)).await.unwrap();

  let mut stream = dialer
    .dial(&Target::Ip((ECHO_V4, ECHO_PORT).into()))
    .await
    .unwrap();
  echo_round_trip(&mut stream, b"hello through the tunnel").await;
  // More than every buffer on the way, so flow control has to work.
  let large: Vec<u8> = (0..600_000u32).map(|i| (i % 251) as u8).collect();
  echo_round_trip(&mut stream, &large).await;
  drop(stream);

  let mut v6 = dialer
    .dial(&Target::Ip((ECHO_V6, ECHO_PORT).into()))
    .await
    .unwrap();
  echo_round_trip(&mut v6, b"over IPv6").await;

  dialer.close();
}

#[tokio::test]
async fn domain_targets_resolve_inside_the_tunnel() {
  let peer = fake_peer().await;
  let dialer = start(&config(&peer)).await.unwrap();

  let mut stream = dialer
    .dial(&Target::Domain(ECHO_NAME.into(), ECHO_PORT))
    .await
    .unwrap();
  echo_round_trip(&mut stream, b"resolved by the peer").await;

  let error = dialer
    .dial(&Target::Domain("missing.test".into(), ECHO_PORT))
    .await
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Refused);
  assert!(error.message.contains("missing.test"), "{}", error.message);
}

#[tokio::test]
async fn closed_port_and_disallowed_targets_are_refused() {
  let peer = fake_peer().await;
  let mut config = config(&peer);
  config.allowed_ips = vec!["10.0.0.0/24".into()];
  let dialer = start(&config).await.unwrap();

  let error = dialer
    .dial(&Target::Ip((ECHO_V4, 9).into()))
    .await
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Refused, "{}", error.message);

  let error = dialer
    .dial(&Target::Ip(([192, 0, 2, 1], 80).into()))
    .await
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Refused);
  assert!(error.message.contains("allowed IPs"), "{}", error.message);
}

#[tokio::test]
async fn wrong_peer_key_is_unreachable_in_time() {
  let peer = fake_peer().await;
  let mut config = config(&peer);
  config.peer_public_key = public_of([0x33; 32]);
  let started = Instant::now();
  let error = start_with(&config, Duration::from_secs(2))
    .await
    .err()
    .unwrap();
  assert!(started.elapsed() < Duration::from_secs(4));
  assert_eq!(error.kind, DialErrorKind::Unreachable);
  assert!(
    error.message.contains(&peer.endpoint.to_string()),
    "{}",
    error.message
  );
}

#[test]
fn handshake_limit_is_about_ten_seconds() {
  assert!(HANDSHAKE_TIMEOUT <= Duration::from_secs(10));
}

#[tokio::test]
async fn close_stops_the_tunnel() {
  let peer = fake_peer().await;
  let dialer = start(&config(&peer)).await.unwrap();
  dialer.close();
  dialer.close();
  let error = dialer
    .dial(&Target::Ip((ECHO_V4, ECHO_PORT).into()))
    .await
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Unreachable);
}

#[test]
fn settings_check_keys_addresses_and_dns() {
  let peer_config = |edit: &dyn Fn(&mut WireGuardConfig)| {
    let mut config = WireGuardConfig {
      private_key: BASE64.encode(CLIENT_KEY),
      addresses: vec!["10.0.0.2".into()],
      dns: vec![],
      mtu: Some(100),
      peer_public_key: public_of(PEER_KEY),
      preshared_key: Some(" ".into()),
      endpoint: " vpn.example.com:51820 ".into(),
      allowed_ips: vec![],
      persistent_keepalive: Some(0),
    };
    edit(&mut config);
    Settings::parse(&config)
  };

  let settings = peer_config(&|_| {}).unwrap();
  assert_eq!(
    settings.addresses,
    vec![IpCidr::new(IpAddress::from(Ipv4Addr::new(10, 0, 0, 2)), 32)]
  );
  assert_eq!(settings.dns, vec![FALLBACK_DNS_V4]);
  assert_eq!(settings.mtu, usize::from(MIN_MTU));
  assert_eq!(settings.preshared_key, None);
  assert_eq!(settings.keepalive, None);
  assert_eq!(settings.endpoint, "vpn.example.com:51820");
  assert!(allows(&settings.allowed, "203.0.113.9".parse().unwrap()));
  assert!(allows(&settings.allowed, "2001:db8::9".parse().unwrap()));

  let v6_only = peer_config(&|c| {
    c.addresses = vec!["fd00::2/128".into()];
    c.dns = vec!["10.0.0.53".into()];
  })
  .unwrap();
  assert_eq!(v6_only.dns, vec![FALLBACK_DNS_V6]);

  let error = peer_config(&|c| c.private_key = "short".into())
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Auth);
  assert!(!error.message.contains("short"));
  assert!(peer_config(&|c| c.addresses = vec![]).is_err());
  assert!(peer_config(&|c| c.addresses = vec!["10.0.0.2/40".into()]).is_err());
  assert!(peer_config(&|c| c.allowed_ips = vec!["nowhere".into()]).is_err());
}

#[test]
fn allowed_ips_match_by_prefix() {
  let allowed = vec![
    (IpAddr::V4(Ipv4Addr::new(10, 0, 0, 0)), 8),
    ("fd00::".parse().unwrap(), 16),
  ];
  assert!(allows(&allowed, "10.200.1.1".parse().unwrap()));
  assert!(!allows(&allowed, "11.0.0.1".parse().unwrap()));
  assert!(allows(&allowed, "fd00:1::5".parse().unwrap()));
  assert!(!allows(&allowed, "fd01::5".parse().unwrap()));
  assert!(!allows(&allowed, "::ffff:10.0.0.1".parse().unwrap()));
}
