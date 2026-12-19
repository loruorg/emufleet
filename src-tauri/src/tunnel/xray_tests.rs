use super::*;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const UUID: &str = "6d6e21a1-4829-4d2b-bc7f-1b25707b61e4";

#[tokio::test]
async fn a_missing_core_says_where_to_install_it() {
  let data = tempfile::tempdir().unwrap();
  let error = start(&format!("vless://{UUID}@a.example.com:443"), data.path())
    .await
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Unsupported);
  assert_eq!(error.message, MISSING_CORE);
}

#[tokio::test]
async fn a_broken_link_fails_before_the_core_is_looked_for() {
  let data = tempfile::tempdir().unwrap();
  let error = start("vless://only-an-id", data.path())
    .await
    .err()
    .unwrap();
  assert_ne!(error.message, MISSING_CORE);
}

/// A stand-in core that rejects every config and quotes the user ID back.
#[cfg(unix)]
#[tokio::test]
async fn a_core_that_stops_is_reported_without_the_secret() {
  use std::os::unix::fs::PermissionsExt;
  let data = tempfile::tempdir().unwrap();
  let dir = data
    .path()
    .join("cores")
    .join("xray")
    .join(xray_core::VERSION);
  std::fs::create_dir_all(&dir).unwrap();
  let exe = dir.join("xray");
  std::fs::write(
    &exe,
    format!(
      "#!/bin/sh\ncat > /dev/null\necho 'Xray {} (Xray, Penetrates Everything.)'\necho 'Failed to start: main: failed to load config files: [stdin:] > infra/conf: user {UUID} is not valid' >&2\nexit 23\n",
      xray_core::VERSION
    ),
  )
  .unwrap();
  std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();

  // The first run of a new file can wait long for the macOS malware check.
  let link = format!("vless://{UUID}@a.example.com:443");
  let error = start_with(&link, data.path(), Duration::from_secs(120))
    .await
    .err()
    .unwrap();
  assert_eq!(error.kind, DialErrorKind::Unsupported, "{}", error.message);
  assert_eq!(
    error.message,
    "The Xray core stopped at start: user … is not valid."
  );
}

// The tests below download the pinned core from GitHub into the system
// temporary folder and run it. Run them by hand:
// `cargo test --lib tunnel::xray::tests -- --ignored`.

fn by_hand_data_root() -> PathBuf {
  std::env::temp_dir().join("emufleet-xray-by-hand")
}

async fn installed_core() -> PathBuf {
  let data = by_hand_data_root();
  let version = crate::tunnel::install_core(&data, |_, _| {}).await.unwrap();
  assert_eq!(crate::tunnel::core_version(&data), Some(version));
  xray_core::installed(&data).unwrap().1
}

/// Stops the process when the test ends, also when it fails.
struct Running(Child);

impl Drop for Running {
  fn drop(&mut self) {
    kill_and_reap(&mut self.0);
  }
}

/// Run the core with `config` on stdin. With `test`, only check the config.
fn run_core(exe: &Path, config: &serde_json::Value, test: bool) -> Child {
  let mut command = hidden_command(exe);
  command.arg("run");
  if test {
    command.arg("-test");
  }
  let output = || if test { Stdio::piped() } else { Stdio::null() };
  command
    .args(["-config", "stdin:", "-format", "json"])
    .stdin(Stdio::piped())
    .stdout(output())
    .stderr(output());
  let mut child = command.spawn().unwrap();
  child
    .stdin
    .take()
    .unwrap()
    .write_all(config.to_string().as_bytes())
    .unwrap();
  child
}

fn sample_links() -> Vec<String> {
  let pbk = "Xc4p0_DsSWkq3Ku2tKuKu8VZnuLX9Q6bLR3ZXgItsE4";
  let vmess = |fields: serde_json::Value| {
    use base64::Engine as _;
    format!(
      "vmess://{}",
      base64::engine::general_purpose::STANDARD.encode(fields.to_string())
    )
  };
  let transports = [
    "type=tcp",
    "type=tcp&headerType=http&host=a.example.com&path=%2Fx",
    "type=ws&host=cdn.example.com&path=%2Fray",
    "type=grpc&serviceName=gun&mode=multi&authority=g.example.com",
    "type=httpupgrade&host=cdn.example.com&path=%2Fup",
    "type=xhttp&host=cdn.example.com&path=%2Fxh&mode=packet-up",
  ];
  let mut links = Vec::new();
  for transport in transports {
    for security in [
      "security=none".to_string(),
      "security=tls&sni=sni.example.com&alpn=h2&fp=chrome".to_string(),
      format!("security=reality&sni=www.example.com&pbk={pbk}&sid=0123abcd&spx=%2F"),
    ] {
      for scheme in ["vless", "trojan"] {
        let secret = if scheme == "vless" { UUID } else { "secret" };
        let link = format!("{scheme}://{secret}@10.20.30.40:443?{transport}&{security}");
        if xray_link::parse(&link).is_ok() {
          links.push(link);
        }
      }
    }
  }
  links.push(format!(
    "vless://{UUID}@10.20.30.40:443?security=reality&flow=xtls-rprx-vision&pbk={pbk}&sni=www.example.com"
  ));
  for net in ["tcp", "ws", "grpc", "httpupgrade", "xhttp"] {
    for tls in ["", "tls"] {
      links.push(vmess(json!({
        "v": "2", "add": "10.20.30.40", "port": 443, "id": UUID, "net": net,
        "path": "/v", "host": "cdn.example.com", "tls": tls, "sni": "sni.example.com"
      })));
    }
  }
  links
}

#[tokio::test]
#[ignore = "downloads the pinned Xray core"]
async fn by_hand_every_sample_config_passes_the_core_check() {
  let exe = installed_core().await;
  let inbound = xray_link::Inbound {
    port: 10_808,
    username: "u",
    password: "p",
  };
  for link in sample_links() {
    let parsed = xray_link::parse(&link).unwrap();
    let config = xray_link::client_config(&parsed, &inbound, None);
    let output = run_core(&exe, &config, true).wait_with_output().unwrap();
    assert!(
      output.status.success(),
      "{link}\n{}\n{}",
      String::from_utf8_lossy(&output.stdout),
      String::from_utf8_lossy(&output.stderr)
    );
  }

  // The core refuses plain VLESS to a public server, and says why.
  let error = start(&format!("vless://{UUID}@1.2.3.4:443"), &by_hand_data_root())
    .await
    .err()
    .unwrap();
  assert!(
    error
      .message
      .starts_with("The Xray core stopped at start: vless without TLS"),
    "{}",
    error.message
  );
}

#[tokio::test]
#[ignore = "downloads the pinned Xray core"]
async fn by_hand_the_core_carries_vless_and_guards_its_inbound() {
  let exe = installed_core().await;

  // An echo service, and a VLESS server from the same core in front of it.
  let echo = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
  let echo_addr = echo.local_addr().unwrap();
  tokio::spawn(async move {
    while let Ok((mut stream, _)) = echo.accept().await {
      tokio::spawn(async move {
        let (mut r, mut w) = stream.split();
        let _ = tokio::io::copy(&mut r, &mut w).await;
      });
    }
  });
  let server_port = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
    .unwrap()
    .local_addr()
    .unwrap()
    .port();
  let server_config = json!({
    "log": { "loglevel": "warning" },
    "inbounds": [{
      "listen": "127.0.0.1", "port": server_port, "protocol": "vless",
      "settings": { "clients": [{ "id": UUID }], "decryption": "none" }
    }],
    // The core's direct outbound refuses loopback targets unless allowed.
    // The echo service listens on IPv4 only, so the server resolves names to
    // IPv4.
    "outbounds": [{
      "protocol": "freedom",
      "settings": {
        "domainStrategy": "UseIPv4",
        "finalRules": [{ "action": "allow", "ip": ["127.0.0.0/8"] }]
      }
    }]
  });
  let _server = Running(run_core(&exe, &server_config, false));
  let deadline = Instant::now() + START_TIMEOUT;
  while TcpStream::connect((Ipv4Addr::LOCALHOST, server_port))
    .await
    .is_err()
  {
    assert!(Instant::now() < deadline, "the VLESS server did not start");
    tokio::time::sleep(START_POLL).await;
  }

  let link = format!("vless://{UUID}@127.0.0.1:{server_port}?type=tcp&security=none");
  let data = by_hand_data_root();
  let dialer = start(&link, &data).await.unwrap();
  for target in [
    Target::Ip(echo_addr),
    Target::Domain("localhost".into(), echo_addr.port()),
  ] {
    let mut stream = dialer.dial(&target).await.unwrap();
    stream.write_all(b"through xray").await.unwrap();
    let mut back = [0u8; 12];
    stream.read_exact(&mut back).await.unwrap();
    assert_eq!(&back, b"through xray");
  }

  // The inbound takes only its own credentials.
  let parsed = xray_link::parse(&link).unwrap();
  let core = match Core::spawn(&exe, &parsed, START_TIMEOUT).await {
    Ok(core) => core,
    Err(_) => panic!("the core did not start"),
  };
  let target = Target::Ip(echo_addr);
  core.socks().dial(&target).await.unwrap();
  let wrong = Socks5Dialer::new(
    "127.0.0.1",
    core.proxy.port(),
    Some((core.username.clone(), "wrong".into())),
  );
  let error = wrong.dial(&target).await.err().unwrap();
  assert_eq!(error.kind, DialErrorKind::Auth);
  let proxy = core.proxy;
  drop(core);
  assert!(TcpStream::connect(proxy).await.is_err());

  dialer.close();
  let error = dialer.dial(&target).await.err().unwrap();
  assert_eq!(error.kind, DialErrorKind::Unreachable);
}
