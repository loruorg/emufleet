use super::*;

const UUID: &str = "6d6e21a1-4829-4d2b-bc7f-1b25707b61e4";
const PBK: &str = "Xc4p0_DsSWkq3Ku2tKuKu8VZnuLX9Q6bLR3ZXgItsE4";

fn stream_of(link: &str) -> Value {
  parse(link).unwrap().outbound()["streamSettings"].clone()
}

/// Transport query, network, settings key.
const TRANSPORTS: [(&str, &str, Option<&str>); 6] = [
  ("type=tcp", "tcp", None),
  (
    "type=tcp&headerType=http&host=a.example.com,b.example.com&path=%2Fx",
    "tcp",
    Some("tcpSettings"),
  ),
  (
    "type=ws&host=cdn.example.com&path=%2Fray%3Fed%3D2048",
    "ws",
    Some("wsSettings"),
  ),
  (
    "type=grpc&serviceName=gun-svc&mode=multi&authority=grpc.example.com",
    "grpc",
    Some("grpcSettings"),
  ),
  (
    "type=httpupgrade&host=cdn.example.com&path=%2Fup",
    "httpupgrade",
    Some("httpupgradeSettings"),
  ),
  (
    "type=xhttp&host=cdn.example.com&path=%2Fxh&mode=packet-up&extra=%7B%22xPaddingBytes%22%3A%22100-1000%22%7D",
    "xhttp",
    Some("xhttpSettings"),
  ),
];

fn securities() -> [(String, &'static str); 3] {
  [
    ("security=none".into(), "none"),
    (
      "security=tls&sni=sni.example.com&alpn=h2%2Chttp%2F1.1&fp=firefox".into(),
      "tls",
    ),
    (
      format!("security=reality&sni=www.example.com&pbk={PBK}&sid=0123abcd&fp=chrome&spx=%2F"),
      "reality",
    ),
  ]
}

fn check_transport(stream: &Value, network: &str, key: Option<&str>) {
  assert_eq!(stream["network"], network);
  match key {
    Some("tcpSettings") => {
      let request = &stream["tcpSettings"]["header"]["request"];
      assert_eq!(stream["tcpSettings"]["header"]["type"], "http");
      assert_eq!(request["path"], json!(["/x"]));
      assert_eq!(
        request["headers"]["Host"],
        json!(["a.example.com", "b.example.com"])
      );
    }
    Some("wsSettings") => {
      assert_eq!(stream["wsSettings"]["path"], "/ray?ed=2048");
      assert_eq!(stream["wsSettings"]["host"], "cdn.example.com");
    }
    Some("grpcSettings") => {
      assert_eq!(stream["grpcSettings"]["serviceName"], "gun-svc");
      assert_eq!(stream["grpcSettings"]["multiMode"], true);
      assert_eq!(stream["grpcSettings"]["authority"], "grpc.example.com");
    }
    Some("httpupgradeSettings") => {
      assert_eq!(stream["httpupgradeSettings"]["path"], "/up");
      assert_eq!(stream["httpupgradeSettings"]["host"], "cdn.example.com");
    }
    Some("xhttpSettings") => {
      assert_eq!(stream["xhttpSettings"]["path"], "/xh");
      assert_eq!(stream["xhttpSettings"]["mode"], "packet-up");
      assert_eq!(
        stream["xhttpSettings"]["extra"]["xPaddingBytes"],
        "100-1000"
      );
    }
    None => {
      for key in [
        "tcpSettings",
        "wsSettings",
        "grpcSettings",
        "httpupgradeSettings",
        "xhttpSettings",
      ] {
        assert!(stream.get(key).is_none(), "{key}");
      }
    }
    Some(other) => panic!("no check for {other}"),
  }
}

fn check_security(stream: &Value, security: &str) {
  assert_eq!(stream["security"], security);
  match security {
    "none" => {
      assert!(stream.get("tlsSettings").is_none());
      assert!(stream.get("realitySettings").is_none());
    }
    "tls" => {
      let tls = &stream["tlsSettings"];
      assert_eq!(tls["serverName"], "sni.example.com");
      assert_eq!(tls["alpn"], json!(["h2", "http/1.1"]));
      assert_eq!(tls["fingerprint"], "firefox");
      assert!(tls.get("allowInsecure").is_none());
    }
    "reality" => {
      let reality = &stream["realitySettings"];
      assert_eq!(reality["serverName"], "www.example.com");
      assert_eq!(reality["publicKey"], PBK);
      assert_eq!(reality["shortId"], "0123abcd");
      assert_eq!(reality["fingerprint"], "chrome");
      assert_eq!(reality["spiderX"], "/");
    }
    _ => unreachable!(),
  }
}

fn reality_allowed(network: &str, key: Option<&str>) -> bool {
  matches!((network, key), ("tcp", None) | ("grpc", _) | ("xhttp", _))
}

#[test]
fn vless_and_trojan_links_build_every_transport_and_security() {
  for (scheme, secret) in [("vless", UUID), ("trojan", "pa%40ss")] {
    for (transport, network, key) in TRANSPORTS {
      for (security, name) in securities() {
        let link = format!("{scheme}://{secret}@vpn.example.com:443?{transport}&{security}#Edge");
        let parsed = parse(&link);
        if name == "reality" && !reality_allowed(network, key) {
          let error = parsed.err().unwrap();
          assert_eq!(error.kind, DialErrorKind::Unsupported, "{link}");
          continue;
        }
        let parsed = parsed.unwrap_or_else(|e| panic!("{link}: {}", e.message));
        assert_eq!(parsed.address, "vpn.example.com");
        assert_eq!(parsed.port, 443);
        assert_eq!(parsed.name.as_deref(), Some("Edge"));
        let outbound = parsed.outbound();
        assert_eq!(outbound["protocol"], scheme);
        assert_eq!(outbound["tag"], "proxy");
        if scheme == "vless" {
          let user = &outbound["settings"]["vnext"][0]["users"][0];
          assert_eq!(user["id"], UUID);
          assert_eq!(user["encryption"], "none");
          assert!(user.get("flow").is_none());
          assert_eq!(
            outbound["settings"]["vnext"][0]["address"],
            "vpn.example.com"
          );
          assert_eq!(outbound["settings"]["vnext"][0]["port"], 443);
        } else {
          let server = &outbound["settings"]["servers"][0];
          assert_eq!(server["password"], "pa@ss");
          assert_eq!(server["address"], "vpn.example.com");
          assert_eq!(server["port"], 443);
        }
        let stream = &outbound["streamSettings"];
        check_transport(stream, network, key);
        check_security(stream, name);
        let detail = if name == "none" {
          network.to_string()
        } else {
          format!("{network} · {name}")
        };
        assert_eq!(parsed.detail(), detail);
      }
    }
  }
}

fn vmess_link(fields: Value) -> String {
  format!("vmess://{}", STANDARD.encode(fields.to_string()))
}

#[test]
fn vmess_links_build_every_transport_and_security() {
  let cases = [
    (json!({ "net": "tcp" }), "tcp", None),
    (
      json!({ "net": "tcp", "type": "http", "host": "a.example.com,b.example.com", "path": "/x" }),
      "tcp",
      Some("tcpSettings"),
    ),
    (
      json!({ "net": "ws", "host": "cdn.example.com", "path": "/ray?ed=2048" }),
      "ws",
      Some("wsSettings"),
    ),
    (
      json!({ "net": "grpc", "path": "gun-svc", "type": "multi", "host": "grpc.example.com" }),
      "grpc",
      Some("grpcSettings"),
    ),
    (
      json!({ "net": "httpupgrade", "host": "cdn.example.com", "path": "/up" }),
      "httpupgrade",
      Some("httpupgradeSettings"),
    ),
    (
      json!({ "net": "xhttp", "host": "cdn.example.com", "path": "/xh", "type": "packet-up" }),
      "xhttp",
      None,
    ),
  ];
  for (transport, network, key) in cases {
    for tls in ["", "tls"] {
      let mut fields = json!({
        "v": "2", "ps": "Office", "add": "vpn.example.com", "port": 8443, "id": UUID,
        "aid": "0", "scy": "chacha20-poly1305", "tls": tls,
        "sni": "sni.example.com", "alpn": "h2,http/1.1", "fp": "firefox"
      });
      for (k, v) in transport.as_object().unwrap() {
        fields[k] = v.clone();
      }
      let parsed = parse(&vmess_link(fields)).unwrap();
      assert_eq!(parsed.name.as_deref(), Some("Office"));
      assert_eq!(parsed.port, 8443);
      let outbound = parsed.outbound();
      assert_eq!(outbound["protocol"], "vmess");
      let user = &outbound["settings"]["vnext"][0]["users"][0];
      assert_eq!(user["id"], UUID);
      assert_eq!(user["security"], "chacha20-poly1305");
      let stream = &outbound["streamSettings"];
      if network == "xhttp" {
        assert_eq!(stream["network"], "xhttp");
        assert_eq!(stream["xhttpSettings"]["mode"], "packet-up");
        assert_eq!(stream["xhttpSettings"]["path"], "/xh");
      } else {
        check_transport(stream, network, key);
      }
      check_security(stream, if tls.is_empty() { "none" } else { "tls" });
    }
  }
}

#[test]
fn vmess_links_accept_loose_base64_and_the_url_form() {
  let fields = json!({ "add": "a.example.com", "port": "443", "id": UUID, "net": "ws" });
  let url_safe = format!("vmess://{}", URL_SAFE_NO_PAD.encode(fields.to_string()));
  assert_eq!(parse(&url_safe).unwrap().port, 443);
  let wrapped = vmess_link(fields).replacen("vmess://", "vmess://\n", 1);
  assert_eq!(parse(&wrapped).unwrap().address, "a.example.com");

  let url = format!("vmess://{UUID}@b.example.com:80?type=ws&path=%2Fv&encryption=aes-128-gcm");
  let outbound = parse(&url).unwrap().outbound();
  assert_eq!(
    outbound["settings"]["vnext"][0]["users"][0]["security"],
    "aes-128-gcm"
  );
  assert_eq!(outbound["streamSettings"]["wsSettings"]["path"], "/v");
}

#[test]
fn vision_flow_needs_tcp_with_tls_or_reality() {
  let ok = [
    format!("vless://{UUID}@a.example.com:443?flow=xtls-rprx-vision&security=tls"),
    format!(
      "vless://{UUID}@a.example.com:443?flow=xtls-rprx-vision-udp443&security=reality&pbk={PBK}&sni=b.example.com"
    ),
  ];
  for link in ok {
    let outbound = parse(&link).unwrap().outbound();
    let flow = &outbound["settings"]["vnext"][0]["users"][0]["flow"];
    assert!(
      flow.as_str().unwrap().starts_with("xtls-rprx-vision"),
      "{link}"
    );
  }
  for link in [
    format!("vless://{UUID}@a.example.com:443?flow=xtls-rprx-vision&security=none"),
    format!("vless://{UUID}@a.example.com:443?flow=xtls-rprx-vision&security=tls&type=ws"),
    format!("vless://{UUID}@a.example.com:443?flow=xtls-rprx-direct&security=tls"),
  ] {
    assert_eq!(
      parse(&link).err().unwrap().kind,
      DialErrorKind::Unsupported,
      "{link}"
    );
  }
}

#[test]
fn defaults_follow_each_protocol() {
  let vless = stream_of(&format!("vless://{UUID}@a.example.com:443"));
  assert_eq!(vless["network"], "tcp");
  assert_eq!(vless["security"], "none");

  let trojan = stream_of("trojan://secret@a.example.com:443");
  assert_eq!(trojan["security"], "tls");
  assert!(trojan["tlsSettings"].get("serverName").is_none());

  // A CDN-fronted link without sni uses its Host header as the server name.
  let fronted = stream_of("trojan://secret@203.0.113.8:443?type=ws&host=cdn.example.com");
  assert_eq!(fronted["tlsSettings"]["serverName"], "cdn.example.com");
  assert_eq!(fronted["wsSettings"]["path"], "/");

  // REALITY without sni falls back to the server's own name.
  let reality = stream_of(&format!(
    "vless://{UUID}@a.example.com:443?security=reality&pbk={PBK}"
  ));
  assert_eq!(reality["realitySettings"]["serverName"], "a.example.com");
  assert_eq!(reality["realitySettings"]["fingerprint"], "chrome");
  assert_eq!(reality["realitySettings"]["shortId"], "");
  assert!(reality["realitySettings"].get("spiderX").is_none());
}

#[test]
fn addresses_secrets_and_names_are_decoded() {
  let link = parse("trojan://pa:ss%23word@[2001:db8::1]:8443#My%20Server").unwrap();
  assert_eq!(link.address, "2001:db8::1");
  assert_eq!(link.port, 8443);
  assert_eq!(link.secret(), "pa:ss#word");
  assert_eq!(link.name.as_deref(), Some("My Server"));
  assert!(!format!("{link:?}").contains("word"));
}

#[test]
fn broken_and_unsupported_links_are_refused_without_their_secret() {
  for link in [
    "vless://secret-id@a.example.com",
    "vless://@a.example.com:443",
    "vless://secret-id@:443",
    "trojan://secret-id@a.example.com:443?type=kcp",
    "trojan://secret-id@a.example.com:443?security=xtls",
    "vless://secret-id@a.example.com:443?security=reality&sni=b.example.com",
    "vless://secret-id@a.example.com:443?security=reality&pbk=k&sid=xyz",
    "vless://secret-id@a.example.com:443?type=xhttp&mode=fast",
    "vless://secret-id@a.example.com:443?type=xhttp&extra=%5B1%5D",
    "vless://secret-id@a.example.com:443?type=tcp&headerType=srtp",
    "vmess://e30",
    "hysteria2://secret-id@a.example.com:443",
    "secret-id",
  ] {
    let error = parse(link).err().unwrap_or_else(|| panic!("{link}"));
    assert_eq!(error.kind, DialErrorKind::Unsupported, "{link}");
    assert!(!error.message.contains("secret-id"), "{}", error.message);
  }
}

#[test]
fn client_config_has_one_password_inbound_and_one_outbound() {
  let link = parse(&format!("vless://{UUID}@a.example.com:443?security=tls")).unwrap();
  let inbound = Inbound {
    port: 41_234,
    username: "u1",
    password: "p1",
  };
  let log = Path::new("/tmp/xray/error.log");
  let config = client_config(&link, &inbound, Some(log));
  assert_eq!(config["log"]["loglevel"], "warning");
  assert_eq!(config["log"]["access"], "none");
  assert_eq!(config["log"]["error"], "/tmp/xray/error.log");
  let inbounds = config["inbounds"].as_array().unwrap();
  assert_eq!(inbounds.len(), 1);
  assert_eq!(inbounds[0]["listen"], "127.0.0.1");
  assert_eq!(inbounds[0]["port"], 41_234);
  assert_eq!(inbounds[0]["protocol"], "socks");
  assert_eq!(inbounds[0]["settings"]["auth"], "password");
  assert_eq!(
    inbounds[0]["settings"]["accounts"],
    json!([{ "user": "u1", "pass": "p1" }])
  );
  assert_eq!(inbounds[0]["settings"]["udp"], false);
  assert!(inbounds[0].get("sniffing").is_none());
  let outbounds = config["outbounds"].as_array().unwrap();
  assert_eq!(outbounds.len(), 1);
  assert_eq!(outbounds[0]["protocol"], "vless");

  let quiet = client_config(&link, &inbound, None);
  assert_eq!(quiet["log"]["loglevel"], "none");
}
