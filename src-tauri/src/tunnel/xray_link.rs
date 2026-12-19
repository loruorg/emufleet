//! Share links the Xray core runs (`vless://`, `vmess://`, `trojan://`), and
//! the client configuration that puts one of them behind a local SOCKS5
//! inbound with password authentication.

use crate::egress::upstream::{DialError, DialErrorKind};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};
use std::path::Path;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
  Vless,
  Vmess,
  Trojan,
}

impl Protocol {
  fn name(self) -> &'static str {
    match self {
      Self::Vless => "vless",
      Self::Vmess => "vmess",
      Self::Trojan => "trojan",
    }
  }
}

/// A parsed share link. `Debug` leaves the secret out.
#[derive(Clone, PartialEq, Eq)]
pub struct ShareLink {
  pub protocol: Protocol,
  pub address: String,
  pub port: u16,
  /// The link's fragment, if any.
  pub name: Option<String>,
  /// UUID for VLESS and VMess, password for Trojan.
  secret: String,
  /// VLESS `encryption` or VMess `security`.
  cipher: String,
  flow: Option<String>,
  transport: Transport,
  security: Security,
}

impl std::fmt::Debug for ShareLink {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "{}://{}:{} ({})",
      self.protocol.name(),
      self.address,
      self.port,
      self.detail()
    )
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Transport {
  Tcp {
    /// `headerType=http`: the HTTP/1.1 request disguise.
    http: Option<HttpHeader>,
  },
  Ws {
    host: Option<String>,
    path: String,
  },
  Grpc {
    service_name: String,
    authority: Option<String>,
    multi: bool,
  },
  HttpUpgrade {
    host: Option<String>,
    path: String,
  },
  Xhttp {
    host: Option<String>,
    path: String,
    mode: String,
    extra: Option<Map<String, Value>>,
  },
}

impl Transport {
  fn network(&self) -> &'static str {
    match self {
      Self::Tcp { .. } => "tcp",
      Self::Ws { .. } => "ws",
      Self::Grpc { .. } => "grpc",
      Self::HttpUpgrade { .. } => "httpupgrade",
      Self::Xhttp { .. } => "xhttp",
    }
  }

  /// The Host header, which a CDN-fronted link also expects as the TLS
  /// server name when it gives none.
  fn host(&self) -> Option<&str> {
    match self {
      Self::Ws { host, .. } | Self::HttpUpgrade { host, .. } | Self::Xhttp { host, .. } => {
        host.as_deref()
      }
      Self::Tcp { http } => http
        .as_ref()
        .and_then(|h| h.hosts.first().map(String::as_str)),
      Self::Grpc { authority, .. } => authority.as_deref(),
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct HttpHeader {
  hosts: Vec<String>,
  paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Security {
  None,
  Tls {
    server_name: Option<String>,
    alpn: Vec<String>,
    fingerprint: Option<String>,
  },
  Reality {
    server_name: String,
    public_key: String,
    short_id: String,
    fingerprint: String,
    spider_x: Option<String>,
  },
}

impl Security {
  fn name(&self) -> &'static str {
    match self {
      Self::None => "none",
      Self::Tls { .. } => "tls",
      Self::Reality { .. } => "reality",
    }
  }
}

const VISION_FLOWS: [&str; 2] = ["xtls-rprx-vision", "xtls-rprx-vision-udp443"];

fn invalid(reason: impl std::fmt::Display) -> DialError {
  DialError::new(
    DialErrorKind::Unsupported,
    format!("The share link is not valid: {reason}."),
  )
}

/// Query parameters with empty values dropped.
struct Params(Vec<(String, String)>);

impl Params {
  fn get(&self, key: &str) -> Option<&str> {
    self
      .0
      .iter()
      .find(|(k, v)| k == key && !v.trim().is_empty())
      .map(|(_, v)| v.trim())
  }

  fn owned(&self, key: &str) -> Option<String> {
    self.get(key).map(str::to_string)
  }
}

impl ShareLink {
  /// The transport and the security, for display: `ws · tls`, or `tcp`
  /// when there is no transport security.
  pub fn detail(&self) -> String {
    match self.security {
      Security::None => self.transport.network().to_string(),
      _ => format!("{} · {}", self.transport.network(), self.security.name()),
    }
  }

  /// The secret, so an error sentence can be cleaned of it.
  pub(super) fn secret(&self) -> &str {
    &self.secret
  }

  /// The one outbound that carries the link.
  fn outbound(&self) -> Value {
    let settings = match self.protocol {
      Protocol::Vless => {
        let mut user = json!({ "id": self.secret, "encryption": self.cipher });
        if let Some(flow) = &self.flow {
          user["flow"] = json!(flow);
        }
        json!({ "vnext": [{ "address": self.address, "port": self.port, "users": [user] }] })
      }
      Protocol::Vmess => json!({
        "vnext": [{
          "address": self.address,
          "port": self.port,
          "users": [{ "id": self.secret, "security": self.cipher }]
        }]
      }),
      Protocol::Trojan => json!({
        "servers": [{ "address": self.address, "port": self.port, "password": self.secret }]
      }),
    };
    json!({
      "tag": "proxy",
      "protocol": self.protocol.name(),
      "settings": settings,
      "streamSettings": self.stream_settings(),
    })
  }

  fn stream_settings(&self) -> Value {
    let mut stream = json!({
      "network": self.transport.network(),
      "security": self.security.name(),
    });
    let with_host = |path: &str, host: &Option<String>| {
      let mut value = json!({ "path": path });
      if let Some(host) = host {
        value["host"] = json!(host);
      }
      value
    };
    match &self.transport {
      Transport::Tcp { http: None } => {}
      Transport::Tcp { http: Some(http) } => {
        let mut request = json!({ "path": http.paths });
        if !http.hosts.is_empty() {
          request["headers"] = json!({ "Host": http.hosts });
        }
        stream["tcpSettings"] = json!({ "header": { "type": "http", "request": request } });
      }
      Transport::Ws { host, path } => stream["wsSettings"] = with_host(path, host),
      Transport::HttpUpgrade { host, path } => {
        stream["httpupgradeSettings"] = with_host(path, host);
      }
      Transport::Grpc {
        service_name,
        authority,
        multi,
      } => {
        let mut grpc = json!({ "serviceName": service_name, "multiMode": multi });
        if let Some(authority) = authority {
          grpc["authority"] = json!(authority);
        }
        stream["grpcSettings"] = grpc;
      }
      Transport::Xhttp {
        host,
        path,
        mode,
        extra,
      } => {
        let mut xhttp = with_host(path, host);
        xhttp["mode"] = json!(mode);
        if let Some(extra) = extra {
          xhttp["extra"] = Value::Object(extra.clone());
        }
        stream["xhttpSettings"] = xhttp;
      }
    }
    match &self.security {
      Security::None => {}
      Security::Tls {
        server_name,
        alpn,
        fingerprint,
      } => {
        let mut tls = json!({});
        if let Some(name) = server_name.as_deref().or(self.transport.host()) {
          tls["serverName"] = json!(name);
        }
        if !alpn.is_empty() {
          tls["alpn"] = json!(alpn);
        }
        if let Some(fingerprint) = fingerprint {
          tls["fingerprint"] = json!(fingerprint);
        }
        stream["tlsSettings"] = tls;
      }
      Security::Reality {
        server_name,
        public_key,
        short_id,
        fingerprint,
        spider_x,
      } => {
        let mut reality = json!({
          "serverName": server_name,
          "fingerprint": fingerprint,
          "publicKey": public_key,
          "shortId": short_id,
        });
        if let Some(spider_x) = spider_x {
          reality["spiderX"] = json!(spider_x);
        }
        stream["realitySettings"] = reality;
      }
    }
    stream
  }
}

/// The SOCKS5 inbound the client config listens on.
pub(super) struct Inbound<'a> {
  pub port: u16,
  pub username: &'a str,
  pub password: &'a str,
}

/// A complete Xray client config: the SOCKS5 inbound on 127.0.0.1, the
/// link's outbound, and warnings to `error_log` when given.
pub(super) fn client_config(
  link: &ShareLink,
  inbound: &Inbound<'_>,
  error_log: Option<&Path>,
) -> Value {
  let log = match error_log {
    Some(path) => json!({ "loglevel": "warning", "access": "none", "error": path }),
    None => json!({ "loglevel": "none", "access": "none" }),
  };
  json!({
    "log": log,
    "inbounds": [{
      "tag": "socks-in",
      "listen": "127.0.0.1",
      "port": inbound.port,
      "protocol": "socks",
      "settings": {
        "auth": "password",
        "accounts": [{ "user": inbound.username, "pass": inbound.password }],
        "udp": false
      }
    }],
    "outbounds": [link.outbound()]
  })
}

/// Parse a `vless://`, `vmess://` or `trojan://` link.
pub fn parse(link: &str) -> Result<ShareLink, DialError> {
  let link = link.trim();
  let (scheme, rest) = link
    .split_once("://")
    .ok_or_else(|| invalid("it has no scheme"))?;
  match scheme.to_ascii_lowercase().as_str() {
    "vless" => parse_url(Protocol::Vless, &format!("vless://{rest}")),
    "trojan" => parse_url(Protocol::Trojan, &format!("trojan://{rest}")),
    "vmess" => {
      let body = rest.split('#').next().unwrap_or_default();
      match decode_base64(body) {
        Some(json) => parse_vmess_json(&json),
        // A newer VMess link has the same form as a VLESS link.
        None => parse_url(Protocol::Vmess, &format!("vmess://{rest}")),
      }
    }
    other => Err(DialError::new(
      DialErrorKind::Unsupported,
      format!("The Xray core does not run {other} links. Use vless, vmess or trojan."),
    )),
  }
}

fn parse_url(protocol: Protocol, link: &str) -> Result<ShareLink, DialError> {
  let url = Url::parse(link).map_err(|_| invalid("it is not a URL"))?;
  let address = url
    .host_str()
    .map(|host| {
      host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_string()
    })
    .filter(|host| !host.is_empty())
    .ok_or_else(|| invalid("it has no server address"))?;
  let port = url
    .port()
    .filter(|port| *port > 0)
    .ok_or_else(|| invalid("it has no server port"))?;
  let user = percent_decode(url.username());
  let secret = match url.password() {
    Some(rest) => format!("{user}:{}", percent_decode(rest)),
    None => user,
  };
  if secret.is_empty() {
    return Err(invalid(match protocol {
      Protocol::Trojan => "it has no password",
      _ => "it has no user ID",
    }));
  }
  let params = Params(url.query_pairs().into_owned().collect());
  let name = url
    .fragment()
    .map(percent_decode)
    .filter(|name| !name.trim().is_empty());

  let network = params.get("type").unwrap_or("tcp").to_ascii_lowercase();
  let transport = transport(
    &network,
    params.get("headerType"),
    params.owned("host"),
    params.owned("path"),
    params
      .owned("serviceName")
      .or_else(|| params.owned("service_name")),
    params.owned("authority"),
    params.get("mode"),
    params.get("extra"),
  )?;
  let default_security = match protocol {
    Protocol::Trojan => "tls",
    _ => "none",
  };
  let security = security(
    params.get("security").unwrap_or(default_security),
    params.owned("sni").or_else(|| params.owned("peer")),
    params.get("alpn"),
    params.owned("fp"),
    params.owned("pbk"),
    params.owned("sid"),
    params.owned("spx"),
    &address,
    &transport,
  )?;
  let cipher = match protocol {
    Protocol::Vless => params.owned("encryption").unwrap_or_else(|| "none".into()),
    Protocol::Vmess => params.owned("encryption").unwrap_or_else(|| "auto".into()),
    Protocol::Trojan => String::new(),
  };
  let flow = match protocol {
    Protocol::Vless => params.owned("flow"),
    _ => None,
  };
  checked(ShareLink {
    protocol,
    address,
    port,
    name,
    secret,
    cipher,
    flow,
    transport,
    security,
  })
}

/// A v2 VMess link: base64 of a JSON object.
fn parse_vmess_json(text: &str) -> Result<ShareLink, DialError> {
  let value: Value =
    serde_json::from_str(text).map_err(|_| invalid("the VMess JSON does not parse"))?;
  let field = |key: &str| -> Option<String> {
    match value.get(key)? {
      Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
      Value::Number(n) => Some(n.to_string()),
      _ => None,
    }
  };
  let address = field("add").ok_or_else(|| invalid("it has no server address"))?;
  let port = field("port")
    .and_then(|p| p.parse::<u16>().ok())
    .filter(|p| *p > 0)
    .ok_or_else(|| invalid("it has no server port"))?;
  let secret = field("id").ok_or_else(|| invalid("it has no user ID"))?;
  let network = field("net")
    .unwrap_or_else(|| "tcp".into())
    .to_ascii_lowercase();
  // `type` is the TCP header, the gRPC mode or the XHTTP mode.
  let kind = field("type");
  let (header, mode) = match network.as_str() {
    "tcp" | "raw" => (kind.as_deref(), None),
    _ => (None, kind.as_deref()),
  };
  let path = field("path");
  let transport = transport(
    &network,
    header,
    field("host"),
    path.clone(),
    path,
    field("host"),
    mode,
    None,
  )?;
  let security_name = match field("tls").as_deref().unwrap_or("none") {
    "tls" => "tls",
    "" | "none" => "none",
    other => {
      return Err(DialError::new(
        DialErrorKind::Unsupported,
        format!("VMess links with {other} security are not supported."),
      ));
    }
  };
  let security = security(
    security_name,
    field("sni"),
    field("alpn").as_deref(),
    field("fp"),
    None,
    None,
    None,
    &address,
    &transport,
  )?;
  checked(ShareLink {
    protocol: Protocol::Vmess,
    address: address
      .trim_start_matches('[')
      .trim_end_matches(']')
      .to_string(),
    port,
    name: field("ps"),
    secret,
    cipher: field("scy").unwrap_or_else(|| "auto".into()),
    flow: None,
    transport,
    security,
  })
}

#[allow(clippy::too_many_arguments)]
fn transport(
  network: &str,
  header: Option<&str>,
  host: Option<String>,
  path: Option<String>,
  service_name: Option<String>,
  authority: Option<String>,
  mode: Option<&str>,
  extra: Option<&str>,
) -> Result<Transport, DialError> {
  let path_or_root = || path.clone().unwrap_or_else(|| "/".into());
  Ok(match network {
    "tcp" | "raw" => match header.map(str::to_ascii_lowercase).as_deref() {
      None | Some("none") => Transport::Tcp { http: None },
      Some("http") => Transport::Tcp {
        http: Some(HttpHeader {
          hosts: split_list(host.as_deref()),
          paths: match split_list(path.as_deref()) {
            paths if paths.is_empty() => vec!["/".into()],
            paths => paths,
          },
        }),
      },
      Some(other) => return Err(invalid(format!("the TCP header type {other} is unknown"))),
    },
    "ws" | "websocket" => Transport::Ws {
      host,
      path: path_or_root(),
    },
    "httpupgrade" => Transport::HttpUpgrade {
      host,
      path: path_or_root(),
    },
    "grpc" | "gun" => Transport::Grpc {
      service_name: service_name.unwrap_or_default(),
      authority,
      multi: mode.is_some_and(|m| m.eq_ignore_ascii_case("multi")),
    },
    "xhttp" | "splithttp" => Transport::Xhttp {
      host,
      path: path_or_root(),
      mode: match mode.map(str::to_ascii_lowercase) {
        None => "auto".into(),
        Some(m) if ["auto", "packet-up", "stream-up", "stream-one"].contains(&m.as_str()) => m,
        Some(m) => return Err(invalid(format!("the XHTTP mode {m} is unknown"))),
      },
      extra: match extra {
        None => None,
        Some(text) => match serde_json::from_str::<Value>(text) {
          Ok(Value::Object(map)) => Some(map),
          _ => return Err(invalid("the XHTTP extra settings are not a JSON object")),
        },
      },
    },
    other => {
      return Err(DialError::new(
        DialErrorKind::Unsupported,
        format!("The {other} transport is not supported. Use tcp, ws, grpc, httpupgrade or xhttp."),
      ));
    }
  })
}

#[allow(clippy::too_many_arguments)]
fn security(
  name: &str,
  sni: Option<String>,
  alpn: Option<&str>,
  fingerprint: Option<String>,
  public_key: Option<String>,
  short_id: Option<String>,
  spider_x: Option<String>,
  address: &str,
  transport: &Transport,
) -> Result<Security, DialError> {
  let fingerprint = fingerprint.map(|fp| fp.to_ascii_lowercase());
  Ok(match name.to_ascii_lowercase().as_str() {
    "none" => Security::None,
    "tls" => Security::Tls {
      server_name: sni,
      alpn: split_list(alpn),
      fingerprint,
    },
    "reality" => {
      let public_key = public_key.ok_or_else(|| invalid("REALITY needs a public key (pbk)"))?;
      let server_name = sni
        .or_else(|| transport.host().map(str::to_string))
        .or_else(|| (address.parse::<std::net::IpAddr>().is_err()).then(|| address.to_string()))
        .ok_or_else(|| invalid("REALITY needs a server name (sni)"))?;
      let short_id = short_id.unwrap_or_default();
      if short_id.len() > 16 || !short_id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid("the REALITY short ID (sid) is not hexadecimal"));
      }
      Security::Reality {
        server_name,
        public_key,
        short_id,
        fingerprint: fingerprint.unwrap_or_else(|| "chrome".into()),
        spider_x,
      }
    }
    other => {
      return Err(DialError::new(
        DialErrorKind::Unsupported,
        format!("The {other} security is not supported. Use none, tls or reality."),
      ));
    }
  })
}

/// Combinations the core refuses at start, refused here with a sentence.
fn checked(link: ShareLink) -> Result<ShareLink, DialError> {
  if matches!(link.security, Security::Reality { .. })
    && !matches!(
      link.transport,
      Transport::Tcp { http: None } | Transport::Grpc { .. } | Transport::Xhttp { .. }
    )
  {
    return Err(DialError::new(
      DialErrorKind::Unsupported,
      format!(
        "REALITY does not work over the {} transport. Use tcp, grpc or xhttp.",
        link.transport.network()
      ),
    ));
  }
  if let Some(flow) = &link.flow {
    if !VISION_FLOWS.contains(&flow.as_str()) {
      return Err(DialError::new(
        DialErrorKind::Unsupported,
        format!("The VLESS flow {flow} is not supported."),
      ));
    }
    if !matches!(link.transport, Transport::Tcp { http: None })
      || matches!(link.security, Security::None)
    {
      return Err(DialError::new(
        DialErrorKind::Unsupported,
        format!("The VLESS flow {flow} needs the tcp transport with tls or reality."),
      ));
    }
  }
  Ok(link)
}

fn split_list(value: Option<&str>) -> Vec<String> {
  value
    .unwrap_or_default()
    .split(',')
    .map(str::trim)
    .filter(|item| !item.is_empty())
    .map(str::to_string)
    .collect()
}

fn percent_decode(text: &str) -> String {
  percent_encoding::percent_decode_str(text)
    .decode_utf8_lossy()
    .into_owned()
}

fn decode_base64(text: &str) -> Option<String> {
  let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
  [STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD]
    .iter()
    .find_map(|engine| engine.decode(&compact).ok())
    .and_then(|bytes| String::from_utf8(bytes).ok())
    .filter(|json| json.trim_start().starts_with('{'))
}

#[cfg(test)]
#[path = "xray_link_tests.rs"]
mod tests;
