//! Route text in and out: proxy lines, share links, WireGuard `.conf` text and
//! the JSON export.
//!
//! Parsing is pure. Every error is one sentence that never quotes the input
//! line, because the line may hold a password.

use super::model::{ImportFormat, ProxyProtocol, RouteKind};
use super::upstream::WireGuardConfig;
use base64::Engine as _;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::net::{IpAddr, Ipv6Addr};

/// Name of the JSON export format, so a file is recognised on import.
pub const EXPORT_FORMAT: &str = "emufleet-routes";
pub const EXPORT_VERSION: u32 = 1;
/// The longest name kept. Longer names are cut.
const MAX_NAME_CHARS: usize = 120;

const PADDING_INDIFFERENT: GeneralPurposeConfig =
  GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
const BASE64_STANDARD: GeneralPurpose =
  GeneralPurpose::new(&alphabet::STANDARD, PADDING_INDIFFERENT);
const BASE64_URL: GeneralPurpose = GeneralPurpose::new(&alphabet::URL_SAFE, PADDING_INDIFFERENT);

/// Characters kept as they are in the user part of a link.
const USERINFO: &AsciiSet = &NON_ALPHANUMERIC
  .remove(b'-')
  .remove(b'.')
  .remove(b'_')
  .remove(b'~');

/// A parsed proxy, secrets included.
#[derive(Clone, PartialEq, Eq)]
pub struct ProxySpec {
  pub name: Option<String>,
  pub tags: Vec<String>,
  pub protocol: ProxyProtocol,
  pub host: String,
  pub port: u16,
  pub username: Option<String>,
  pub password: Option<String>,
  /// Shadowsocks cipher.
  pub cipher: Option<String>,
  /// The whole share link of a VLESS, VMess or Trojan route.
  pub link: Option<String>,
  pub detail: Option<String>,
}

impl fmt::Debug for ProxySpec {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "{}://{}",
      self.protocol.scheme(),
      address(&self.host, self.port)
    )
  }
}

/// A parsed WireGuard config, keys included.
#[derive(Clone, PartialEq, Eq)]
pub struct VpnSpec {
  pub name: Option<String>,
  pub tags: Vec<String>,
  pub config: WireGuardConfig,
}

impl fmt::Debug for VpnSpec {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "wireguard://{}", self.config.endpoint)
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spec {
  Proxy(ProxySpec),
  Vpn(VpnSpec),
}

/// What two saved routes have in common when they are the same route.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RouteKey {
  Proxy {
    protocol: ProxyProtocol,
    host: String,
    port: u16,
    user: Option<String>,
  },
  /// A share link without its `#name`.
  Link(String),
  WireGuard {
    endpoint: String,
    private_key: String,
  },
}

impl ProxySpec {
  pub fn key(&self) -> RouteKey {
    proxy_key(
      self.protocol,
      &self.host,
      self.port,
      self.username.as_deref(),
      self.link.as_deref(),
    )
  }

  pub fn address(&self) -> String {
    address(&self.host, self.port)
  }

  /// The name to show: the given one, else `host:port`.
  pub fn display_name(&self) -> String {
    self.name.clone().unwrap_or_else(|| self.address())
  }
}

impl VpnSpec {
  pub fn key(&self) -> RouteKey {
    vpn_key(&self.config)
  }

  pub fn display_name(&self) -> String {
    self
      .name
      .clone()
      .unwrap_or_else(|| self.config.endpoint.clone())
  }
}

pub fn proxy_key(
  protocol: ProxyProtocol,
  host: &str,
  port: u16,
  user: Option<&str>,
  link: Option<&str>,
) -> RouteKey {
  match link {
    Some(link) if protocol.needs_core() => {
      RouteKey::Link(link.split('#').next().unwrap_or(link).to_string())
    }
    _ => RouteKey::Proxy {
      protocol,
      host: host.to_ascii_lowercase(),
      port,
      user: user.map(str::to_string),
    },
  }
}

pub fn vpn_key(config: &WireGuardConfig) -> RouteKey {
  RouteKey::WireGuard {
    endpoint: config.endpoint.to_ascii_lowercase(),
    private_key: config.private_key.clone(),
  }
}

/// `host:port`, with brackets around an IPv6 host.
pub fn address(host: &str, port: u16) -> String {
  if host.contains(':') {
    format!("[{host}]:{port}")
  } else {
    format!("{host}:{port}")
  }
}

/// One item of a text being imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
  /// 1-based line where the item starts. For JSON, the item's position.
  pub line: usize,
  pub kind: RouteKind,
  pub result: Result<Spec, ParseFailure>,
}

/// A failed item: the sentence, plus whatever is safe to show about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseFailure {
  pub message: String,
  pub name: Option<String>,
  pub address: Option<String>,
}

impl ParseFailure {
  fn plain(message: impl Into<String>) -> Self {
    Self {
      message: message.into(),
      name: None,
      address: None,
    }
  }
}

impl From<String> for ParseFailure {
  fn from(message: String) -> Self {
    Self::plain(message)
  }
}

impl From<&str> for ParseFailure {
  fn from(message: &str) -> Self {
    Self::plain(message)
  }
}

/// Detect the format of `text` and parse every item in it.
pub fn parse(text: &str, default_protocol: ProxyProtocol) -> (ImportFormat, Vec<Parsed>) {
  let text = text.strip_prefix('\u{feff}').unwrap_or(text);
  // The export is an object. A text that opens with `[` is an IPv6 line or a
  // WireGuard section.
  if text.trim_start().starts_with('{') {
    return (ImportFormat::Json, parse_json(text));
  }
  if looks_like_wireguard(text) {
    return (
      ImportFormat::Wireguard,
      parse_wireguard(text, default_protocol),
    );
  }
  (ImportFormat::Lines, parse_lines(text, default_protocol))
}

fn looks_like_wireguard(text: &str) -> bool {
  text
    .lines()
    .any(|line| line.trim().eq_ignore_ascii_case("[interface]"))
}

fn parse_lines(text: &str, default_protocol: ProxyProtocol) -> Vec<Parsed> {
  text
    .lines()
    .enumerate()
    .filter_map(|(index, line)| {
      let line = line.trim();
      if line.is_empty() || line.starts_with('#') {
        return None;
      }
      Some(Parsed {
        line: index + 1,
        kind: RouteKind::Proxy,
        result: parse_proxy_line(line, default_protocol)
          .map(Spec::Proxy)
          .map_err(ParseFailure::plain),
      })
    })
    .collect()
}

/// One proxy line or share link. `default_protocol` applies when the line has
/// no scheme.
pub fn parse_proxy_line(line: &str, default_protocol: ProxyProtocol) -> Result<ProxySpec, String> {
  let line = line.trim();
  if line.is_empty() {
    return Err("The line is empty.".into());
  }
  if line.chars().any(|c| c.is_whitespace() || c.is_control()) {
    return Err("A proxy line cannot contain spaces.".into());
  }
  match line.split_once("://") {
    Some((scheme, rest)) => parse_link(scheme, rest, line),
    None => parse_bare(line, default_protocol),
  }
}

fn parse_link(scheme: &str, rest: &str, whole: &str) -> Result<ProxySpec, String> {
  let scheme = scheme.to_ascii_lowercase();
  let protocol = match scheme.as_str() {
    "http" => ProxyProtocol::Http,
    "https" => ProxyProtocol::Https,
    "socks4" | "socks4a" => ProxyProtocol::Socks4,
    "socks5" | "socks5h" | "socks" => ProxyProtocol::Socks5,
    "ss" => return parse_shadowsocks(rest),
    "vless" | "trojan" | "vmess" => return parse_share_link(whole),
    other => {
      let shown: String = other.chars().take(16).collect();
      return Err(format!("The link type \"{shown}\" is not supported."));
    }
  };
  let (body, name) = split_fragment(rest);
  let body = body.strip_suffix('/').unwrap_or(body);
  let (credentials, authority) = match body.rsplit_once('@') {
    Some((credentials, authority)) => (Some(credentials), authority),
    None => (None, body),
  };
  if authority.contains('/') || authority.contains('?') {
    return Err("A proxy link has no path. Keep only the part up to host:port.".into());
  }
  let (host, port) = split_host_port(authority)?;
  let (username, password) = match credentials {
    None => (None, None),
    Some(credentials) => {
      let (user, pass) = credentials.split_once(':').unwrap_or((credentials, ""));
      (non_empty(decode(user)), non_empty(decode(pass)))
    }
  };
  fields_spec(
    protocol, host, port, username, password, None, None, name, None,
  )
}

/// A line with no scheme: `host:port`, `host:port:user:pass`,
/// `user:pass@host:port`, `user:pass:host:port` or `[ipv6]:port[:user:pass]`.
fn parse_bare(line: &str, protocol: ProxyProtocol) -> Result<ProxySpec, String> {
  if !matches!(
    protocol,
    ProxyProtocol::Http | ProxyProtocol::Https | ProxyProtocol::Socks4 | ProxyProtocol::Socks5
  ) {
    return Err(format!(
      "A {} route needs its full link, such as {}://...",
      protocol_label(protocol),
      protocol.scheme()
    ));
  }
  if let Some((credentials, authority)) = line.rsplit_once('@') {
    let (host, port) = split_host_port(authority)?;
    let (user, pass) = credentials.split_once(':').unwrap_or((credentials, ""));
    return fields_spec(
      protocol,
      host,
      port,
      non_empty(user.to_string()),
      non_empty(pass.to_string()),
      None,
      None,
      None,
      None,
    );
  }
  if let Some(rest) = line.strip_prefix('[') {
    let (host, after) = rest
      .split_once(']')
      .ok_or("An IPv6 address in brackets is missing its closing bracket.")?;
    let after = after
      .strip_prefix(':')
      .ok_or("The address has no port. Write it as [address]:port.")?;
    let mut fields = after.splitn(3, ':');
    let port = parse_port(fields.next().unwrap_or_default())?;
    let user = fields.next().map(str::to_string);
    let pass = fields.next().map(str::to_string);
    if user.is_some() && pass.is_none() {
      return Err(SHAPE_ERROR.into());
    }
    return fields_spec(
      protocol,
      validate_ipv6(host)?,
      port,
      user.and_then(non_empty),
      pass.and_then(non_empty),
      None,
      None,
      None,
      None,
    );
  }
  let fields: Vec<&str> = line.split(':').collect();
  let (host, port, user, pass) = match fields.as_slice() {
    [host, port] => (*host, *port, None, None),
    [first, second, third, rest @ ..] if !rest.is_empty() && is_port(second) => {
      (*first, *second, Some(*third), Some(rest.join(":")))
    }
    [user, pass, host, port] if is_port(port) => {
      (*host, *port, Some(*user), Some(pass.to_string()))
    }
    _ => return Err(SHAPE_ERROR.into()),
  };
  fields_spec(
    protocol,
    validate_host(host)?,
    parse_port(port)?,
    user.map(str::to_string).and_then(non_empty),
    pass.and_then(non_empty),
    None,
    None,
    None,
    None,
  )
}

const SHAPE_ERROR: &str = "The line does not match host:port, host:port:user:pass, user:pass@host:port or user:pass:host:port.";

/// Build a proxy from separate fields, and check that they fit the protocol.
#[allow(clippy::too_many_arguments)]
pub fn fields_spec(
  protocol: ProxyProtocol,
  host: String,
  port: u16,
  username: Option<String>,
  password: Option<String>,
  cipher: Option<String>,
  link: Option<String>,
  name: Option<String>,
  detail: Option<String>,
) -> Result<ProxySpec, String> {
  let host = validate_host(&host)?;
  if port == 0 {
    return Err(PORT_ERROR.into());
  }
  match protocol {
    ProxyProtocol::Http | ProxyProtocol::Https | ProxyProtocol::Socks5 => {
      if password.is_some() && username.is_none() {
        return Err("A password needs a user name.".into());
      }
    }
    ProxyProtocol::Socks4 => {
      if password.is_some() {
        return Err("A SOCKS4 proxy takes a user id but no password.".into());
      }
    }
    ProxyProtocol::Shadowsocks => {
      let cipher = cipher
        .as_deref()
        .filter(|c| !c.is_empty())
        .ok_or("A Shadowsocks route needs a cipher.")?;
      let password = password
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or("A Shadowsocks route needs a password.")?;
      crate::tunnel::check_shadowsocks(cipher, password).map_err(|e| e.message)?;
    }
    ProxyProtocol::Vless | ProxyProtocol::Vmess | ProxyProtocol::Trojan => {
      let Some(link) = link.as_deref() else {
        return Err(format!(
          "A {} route needs its share link.",
          protocol_label(protocol)
        ));
      };
      crate::tunnel::xray_link::parse(link).map_err(|e| e.message)?;
    }
  }
  for value in [&username, &password].into_iter().flatten() {
    if value.chars().any(char::is_control) {
      return Err("A user name or password cannot contain control characters.".into());
    }
  }
  Ok(ProxySpec {
    name: name.and_then(|n| clean_name(&n)),
    tags: Vec::new(),
    protocol,
    host,
    port,
    username,
    password,
    cipher,
    link,
    detail,
  })
}

/// `ss://` in SIP002 form, with the user part in base64 or plain, or the
/// older form with everything in base64.
fn parse_shadowsocks(rest: &str) -> Result<ProxySpec, String> {
  let (body, name) = split_fragment(rest);
  let (body, query) = match body.split_once('?') {
    Some((body, query)) => (body, Some(query)),
    None => (body, None),
  };
  if query.is_some_and(|query| {
    url::form_urlencoded::parse(query.as_bytes()).any(|(key, _)| key == "plugin")
  }) {
    return Err("Shadowsocks plugins are not supported.".into());
  }
  let body = body.strip_suffix('/').unwrap_or(body);
  let (user_info, authority) = match body.rsplit_once('@') {
    Some((user_info, authority)) => {
      let user_info = decode(user_info);
      let user_info = if user_info.contains(':') {
        user_info
      } else {
        decode_base64_text(&user_info)
          .ok_or("The Shadowsocks link does not hold a valid cipher and password.")?
      };
      (user_info, authority.to_string())
    }
    None => {
      let decoded = decode_base64_text(body)
        .ok_or("The Shadowsocks link is not valid base64 or SIP002 text.")?;
      let (user_info, authority) = decoded
        .rsplit_once('@')
        .ok_or("The Shadowsocks link has no server address.")?;
      (user_info.to_string(), authority.to_string())
    }
  };
  let (method, password) = user_info
    .split_once(':')
    .ok_or("The Shadowsocks link does not hold a cipher and a password.")?;
  let (host, port) = split_host_port(&authority)?;
  let method = method.trim().to_ascii_lowercase();
  fields_spec(
    ProxyProtocol::Shadowsocks,
    host,
    port,
    None,
    non_empty(password.to_string()),
    non_empty(method.clone()),
    None,
    name,
    non_empty(method),
  )
}

/// A `vless://`, `vmess://` or `trojan://` share link, read by the parser
/// that builds the Xray config: a link that imports is one the core can run.
fn parse_share_link(whole: &str) -> Result<ProxySpec, String> {
  use crate::tunnel::xray_link::{self, Protocol};
  let link = xray_link::parse(whole).map_err(|e| e.message)?;
  let protocol = match link.protocol {
    Protocol::Vless => ProxyProtocol::Vless,
    Protocol::Vmess => ProxyProtocol::Vmess,
    Protocol::Trojan => ProxyProtocol::Trojan,
  };
  fields_spec(
    protocol,
    link.address.clone(),
    link.port,
    None,
    None,
    None,
    Some(whole.to_string()),
    link.name.clone(),
    Some(link.detail()),
  )
}

fn protocol_label(protocol: ProxyProtocol) -> &'static str {
  match protocol {
    ProxyProtocol::Http => "HTTP",
    ProxyProtocol::Https => "HTTPS",
    ProxyProtocol::Socks4 => "SOCKS4",
    ProxyProtocol::Socks5 => "SOCKS5",
    ProxyProtocol::Shadowsocks => "Shadowsocks",
    ProxyProtocol::Vless => "VLESS",
    ProxyProtocol::Vmess => "VMess",
    ProxyProtocol::Trojan => "Trojan",
  }
}

fn split_fragment(text: &str) -> (&str, Option<String>) {
  match text.split_once('#') {
    Some((body, fragment)) => (body, Some(decode(fragment))),
    None => (text, None),
  }
}

/// Percent-decode, keeping the text when it is not valid UTF-8.
fn decode(text: &str) -> String {
  percent_decode_str(text)
    .decode_utf8()
    .map_or_else(|_| text.to_string(), |s| s.into_owned())
}

fn decode_base64_text(text: &str) -> Option<String> {
  let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
  let bytes = BASE64_STANDARD
    .decode(&text)
    .or_else(|_| BASE64_URL.decode(&text))
    .ok()?;
  String::from_utf8(bytes).ok()
}

fn non_empty(text: String) -> Option<String> {
  (!text.is_empty()).then_some(text)
}

const PORT_ERROR: &str = "The port must be a number from 1 to 65535.";

fn is_port(text: &str) -> bool {
  parse_port(text).is_ok()
}

fn parse_port(text: &str) -> Result<u16, String> {
  if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
    return Err(PORT_ERROR.into());
  }
  match text.parse::<u16>() {
    Ok(port) if port > 0 => Ok(port),
    _ => Err(PORT_ERROR.into()),
  }
}

/// `host:port` or `[ipv6]:port`. The host comes back without brackets.
pub fn split_host_port(text: &str) -> Result<(String, u16), String> {
  if let Some(rest) = text.strip_prefix('[') {
    let (host, after) = rest
      .split_once(']')
      .ok_or("An IPv6 address in brackets is missing its closing bracket.")?;
    let port = after
      .strip_prefix(':')
      .ok_or("The address has no port. Write it as [address]:port.")?;
    return Ok((validate_ipv6(host)?, parse_port(port)?));
  }
  let (host, port) = text
    .rsplit_once(':')
    .ok_or("The address has no port. Write it as host:port.")?;
  if host.contains(':') {
    return Err("Write an IPv6 address in brackets, such as [2001:db8::1]:1080.".into());
  }
  Ok((validate_host(host)?, parse_port(port)?))
}

fn validate_ipv6(host: &str) -> Result<String, String> {
  host
    .parse::<Ipv6Addr>()
    .map(|_| host.to_string())
    .map_err(|_| "The text in brackets is not an IPv6 address.".into())
}

fn validate_host(host: &str) -> Result<String, String> {
  let host = host.trim();
  if host.is_empty() {
    return Err("The host is empty.".into());
  }
  if host.parse::<IpAddr>().is_ok() {
    return Ok(host.to_string());
  }
  let valid = host.len() <= 253
    && host
      .chars()
      .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
  if valid {
    Ok(host.to_string())
  } else {
    Err("The host is not a valid name or IP address.".into())
  }
}

/// A name with control characters removed, cut to a sane length. `None` when
/// nothing is left.
pub fn clean_name(name: &str) -> Option<String> {
  let cleaned: String = name
    .chars()
    .map(|c| if c.is_control() { ' ' } else { c })
    .take(MAX_NAME_CHARS)
    .collect();
  let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
  non_empty(cleaned)
}

// ---------------------------------------------------------------------------
// WireGuard
// ---------------------------------------------------------------------------

#[derive(Default)]
struct WgBlock {
  line: usize,
  name: Option<String>,
  private_key: Option<String>,
  addresses: Vec<String>,
  dns: Vec<String>,
  mtu: Option<String>,
  peers: Vec<WgPeer>,
  orphan_peer: bool,
}

#[derive(Default)]
struct WgPeer {
  public_key: Option<String>,
  preshared_key: Option<String>,
  allowed_ips: Vec<String>,
  endpoint: Option<String>,
  keepalive: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
  None,
  Interface,
  Peer,
  Other,
}

/// One or more `[Interface]` blocks, each with one `[Peer]`. A proxy line or
/// link outside a key line is parsed as a proxy, so a text export of a mixed
/// library reads back in full.
fn parse_wireguard(text: &str, default_protocol: ProxyProtocol) -> Vec<Parsed> {
  let mut items = Vec::new();
  let mut blocks: Vec<WgBlock> = Vec::new();
  let mut section = Section::None;
  let mut pending_name: Option<String> = None;

  for (index, raw) in text.lines().enumerate() {
    let line = raw.trim();
    let number = index + 1;
    if line.is_empty() {
      continue;
    }
    if let Some(comment) = line.strip_prefix('#') {
      if let Some((key, value)) = comment.split_once('=')
        && key.trim().eq_ignore_ascii_case("name")
      {
        pending_name = clean_name(value);
      }
      continue;
    }
    if line.eq_ignore_ascii_case("[interface]") {
      blocks.push(WgBlock {
        line: number,
        name: pending_name.take(),
        ..WgBlock::default()
      });
      section = Section::Interface;
      continue;
    }
    if line.eq_ignore_ascii_case("[peer]") {
      match blocks.last_mut() {
        Some(block) => {
          block.peers.push(WgPeer::default());
          section = Section::Peer;
        }
        None => {
          blocks.push(WgBlock {
            line: number,
            orphan_peer: true,
            ..WgBlock::default()
          });
          section = Section::Other;
        }
      }
      continue;
    }
    if line.starts_with('[') && line.ends_with(']') {
      section = Section::Other;
      continue;
    }
    let key_value = line.split_once('=').filter(|_| !line.contains("://"));
    let Some((key, value)) = key_value else {
      section = Section::None;
      items.push(Parsed {
        line: number,
        kind: RouteKind::Proxy,
        result: parse_proxy_line(line, default_protocol)
          .map(Spec::Proxy)
          .map_err(ParseFailure::plain),
      });
      continue;
    };
    let Some(block) = blocks.last_mut() else {
      continue;
    };
    if block.name.is_none() {
      block.name = pending_name.take();
    }
    let key = key.trim().to_ascii_lowercase();
    let value = value.trim().to_string();
    match section {
      Section::Interface => match key.as_str() {
        "privatekey" => block.private_key = Some(value),
        "address" => block.addresses.extend(list(&value)),
        "dns" => block.dns.extend(list(&value)),
        "mtu" => block.mtu = Some(value),
        _ => {}
      },
      Section::Peer => {
        if let Some(peer) = block.peers.last_mut() {
          match key.as_str() {
            "publickey" => peer.public_key = Some(value),
            "presharedkey" => peer.preshared_key = Some(value),
            "allowedips" => peer.allowed_ips.extend(list(&value)),
            "endpoint" => peer.endpoint = Some(value),
            "persistentkeepalive" => peer.keepalive = Some(value),
            _ => {}
          }
        }
      }
      Section::None | Section::Other => {}
    }
  }

  items.extend(blocks.into_iter().map(|block| {
    let line = block.line;
    Parsed {
      line,
      kind: RouteKind::Vpn,
      result: finish_block(block).map(Spec::Vpn),
    }
  }));
  items.sort_by_key(|item| item.line);
  items
}

fn list(value: &str) -> impl Iterator<Item = String> + '_ {
  value
    .split(',')
    .map(str::trim)
    .filter(|part| !part.is_empty())
    .map(str::to_string)
}

fn finish_block(block: WgBlock) -> Result<VpnSpec, ParseFailure> {
  let endpoint = block
    .peers
    .first()
    .and_then(|peer| peer.endpoint.clone())
    .filter(|_| block.peers.len() == 1);
  let fail = |message: String| ParseFailure {
    message,
    name: block.name.clone().or_else(|| endpoint.clone()),
    address: endpoint.clone(),
  };
  if block.orphan_peer {
    return Err(fail(
      "A [Peer] section comes before any [Interface] section.".into(),
    ));
  }
  let private_key = block
    .private_key
    .clone()
    .ok_or_else(|| fail("The [Interface] section has no PrivateKey.".into()))?;
  if !is_wireguard_key(&private_key) {
    return Err(fail("The PrivateKey is not a valid WireGuard key.".into()));
  }
  if block.addresses.is_empty() {
    return Err(fail("The [Interface] section has no Address.".into()));
  }
  let addresses = block
    .addresses
    .iter()
    .map(|address| cidr(address))
    .collect::<Option<Vec<_>>>()
    .ok_or_else(|| fail("An Address is not an IP address or CIDR range.".into()))?;
  let mtu = match &block.mtu {
    None => None,
    Some(mtu) => Some(
      mtu
        .parse::<u16>()
        .map_err(|_| fail("The MTU must be a whole number.".into()))?,
    ),
  };
  let peer = match block.peers.as_slice() {
    [] => return Err(fail("The config has no [Peer] section.".into())),
    [peer] => peer,
    many => {
      return Err(fail(format!(
        "The config has {} [Peer] sections. Only one peer is supported.",
        many.len()
      )));
    }
  };
  let public_key = peer
    .public_key
    .clone()
    .ok_or_else(|| fail("The [Peer] section has no PublicKey.".into()))?;
  if !is_wireguard_key(&public_key) {
    return Err(fail("The PublicKey is not a valid WireGuard key.".into()));
  }
  if let Some(psk) = &peer.preshared_key
    && !is_wireguard_key(psk)
  {
    return Err(fail(
      "The PresharedKey is not a valid WireGuard key.".into(),
    ));
  }
  let endpoint_text = peer
    .endpoint
    .clone()
    .ok_or_else(|| fail("The [Peer] section has no Endpoint.".into()))?;
  let (host, port) = split_host_port(&endpoint_text).map_err(|e| fail(format!("Endpoint: {e}")))?;
  let persistent_keepalive = match &peer.keepalive {
    None => None,
    Some(value) if value.eq_ignore_ascii_case("off") => None,
    Some(value) => Some(
      value
        .parse::<u16>()
        .map_err(|_| fail("PersistentKeepalive must be a whole number.".into()))?,
    ),
  };
  let allowed_ips = if peer.allowed_ips.is_empty() {
    vec!["0.0.0.0/0".to_string(), "::/0".to_string()]
  } else {
    peer.allowed_ips.clone()
  };
  Ok(VpnSpec {
    name: block.name.clone(),
    tags: Vec::new(),
    config: WireGuardConfig {
      private_key,
      addresses,
      dns: block.dns.clone(),
      mtu,
      peer_public_key: public_key,
      preshared_key: peer.preshared_key.clone(),
      endpoint: address(&host, port),
      allowed_ips,
      persistent_keepalive,
    },
  })
}

/// A WireGuard key is 32 bytes in standard base64.
fn is_wireguard_key(key: &str) -> bool {
  BASE64_STANDARD
    .decode(key.trim())
    .is_ok_and(|bytes| bytes.len() == 32)
}

/// An address with its prefix length. A bare address gets /32 or /128.
fn cidr(text: &str) -> Option<String> {
  let (ip, prefix) = match text.split_once('/') {
    Some((ip, prefix)) => (ip, Some(prefix)),
    None => (text, None),
  };
  let ip: IpAddr = ip.trim().parse().ok()?;
  let max = if ip.is_ipv4() { 32 } else { 128 };
  let prefix = match prefix {
    Some(prefix) => prefix.trim().parse::<u8>().ok().filter(|p| *p <= max)?,
    None => max,
  };
  Some(format!("{ip}/{prefix}"))
}

// ---------------------------------------------------------------------------
// JSON export
// ---------------------------------------------------------------------------

/// The JSON export. Holds every secret, so it round-trips.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportFile {
  pub format: String,
  pub version: u32,
  #[serde(default)]
  pub proxies: Vec<ExportProxy>,
  #[serde(default)]
  pub vpns: Vec<ExportVpn>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportProxy {
  pub name: String,
  #[serde(default)]
  pub tags: Vec<String>,
  pub protocol: ProxyProtocol,
  pub host: String,
  pub port: u16,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub username: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub password: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cipher: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub link: Option<String>,
}

impl fmt::Debug for ExportProxy {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "{}://{}",
      self.protocol.scheme(),
      address(&self.host, self.port)
    )
  }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportVpn {
  pub name: String,
  #[serde(default)]
  pub tags: Vec<String>,
  pub config: WireGuardConfig,
}

impl fmt::Debug for ExportVpn {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "wireguard://{}", self.config.endpoint)
  }
}

impl ExportProxy {
  pub fn from_spec(spec: &ProxySpec) -> Self {
    Self {
      name: spec.display_name(),
      tags: spec.tags.clone(),
      protocol: spec.protocol,
      host: spec.host.clone(),
      port: spec.port,
      username: spec.username.clone(),
      password: spec.password.clone(),
      cipher: spec.cipher.clone(),
      link: spec.link.clone(),
    }
  }

  fn into_spec(self) -> Result<ProxySpec, String> {
    let mut spec = match (self.protocol.needs_core(), &self.link) {
      (true, Some(link)) => {
        let spec = parse_proxy_line(link, self.protocol)?;
        if spec.protocol != self.protocol {
          return Err("The link does not match the protocol.".into());
        }
        spec
      }
      _ => fields_spec(
        self.protocol,
        self.host,
        self.port,
        self.username,
        self.password,
        self.cipher.clone(),
        self.link,
        None,
        self.cipher,
      )?,
    };
    spec.name = clean_name(&self.name);
    spec.tags = clean_tags(&self.tags);
    Ok(spec)
  }
}

fn parse_json(text: &str) -> Vec<Parsed> {
  let file: ExportFile = match serde_json::from_str(text) {
    Ok(file) => file,
    Err(e) => {
      return vec![Parsed {
        line: e.line().max(1),
        kind: RouteKind::Proxy,
        result: Err(ParseFailure::plain(format!(
          "The JSON does not match the route export format (line {}, column {}).",
          e.line(),
          e.column()
        ))),
      }];
    }
  };
  if file.format != EXPORT_FORMAT {
    return vec![Parsed {
      line: 1,
      kind: RouteKind::Proxy,
      result: Err(ParseFailure::plain(
        "The JSON is not a route export from this app.",
      )),
    }];
  }
  let proxies = file.proxies.len();
  let mut items: Vec<Parsed> = file
    .proxies
    .into_iter()
    .enumerate()
    .map(|(index, proxy)| {
      let name = clean_name(&proxy.name);
      let shown = address(&proxy.host, proxy.port);
      Parsed {
        line: index + 1,
        kind: RouteKind::Proxy,
        result: proxy
          .into_spec()
          .map(Spec::Proxy)
          .map_err(|message| ParseFailure {
            message,
            name,
            address: Some(shown),
          }),
      }
    })
    .collect();
  items.extend(file.vpns.into_iter().enumerate().map(|(index, vpn)| {
    let line = proxies + index + 1;
    let text = render_wireguard(&vpn.name, &vpn.config);
    let result = match parse_wireguard(&text, ProxyProtocol::Http).pop() {
      Some(Parsed {
        result: Ok(Spec::Vpn(mut spec)),
        ..
      }) => {
        spec.tags = clean_tags(&vpn.tags);
        Ok(Spec::Vpn(spec))
      }
      Some(Parsed { result: Err(e), .. }) => Err(e),
      _ => Err(ParseFailure::plain("The WireGuard entry is not complete.")),
    };
    Parsed {
      line,
      kind: RouteKind::Vpn,
      result,
    }
  }));
  items
}

/// Tags trimmed, de-duplicated and stripped of control characters.
pub fn clean_tags(tags: &[String]) -> Vec<String> {
  let mut out: Vec<String> = Vec::new();
  for tag in tags {
    if let Some(tag) = clean_name(tag)
      && !out.contains(&tag)
    {
      out.push(tag);
    }
  }
  out
}

// ---------------------------------------------------------------------------
// Text export
// ---------------------------------------------------------------------------

/// One line for a proxy: `scheme://user:pass@host:port`, or the share link as
/// stored.
pub fn render_proxy_line(spec: &ProxySpec) -> String {
  if let Some(link) = &spec.link
    && spec.protocol.needs_core()
  {
    return link.clone();
  }
  let authority = address(&spec.host, spec.port);
  if spec.protocol == ProxyProtocol::Shadowsocks {
    let user_info = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!(
      "{}:{}",
      spec.cipher.as_deref().unwrap_or_default(),
      spec.password.as_deref().unwrap_or_default()
    ));
    let name = utf8_percent_encode(&spec.display_name(), USERINFO).to_string();
    return format!("ss://{user_info}@{authority}#{name}");
  }
  let credentials = match (&spec.username, &spec.password) {
    (Some(user), Some(pass)) => format!(
      "{}:{}@",
      utf8_percent_encode(user, USERINFO),
      utf8_percent_encode(pass, USERINFO)
    ),
    (Some(user), None) => format!("{}@", utf8_percent_encode(user, USERINFO)),
    _ => String::new(),
  };
  format!("{}://{credentials}{authority}", spec.protocol.scheme())
}

/// A full `.conf` block, with the name as a `# Name =` comment.
pub fn render_wireguard(name: &str, config: &WireGuardConfig) -> String {
  let mut out = String::new();
  if let Some(name) = clean_name(name) {
    out.push_str(&format!("# Name = {name}\n"));
  }
  out.push_str("[Interface]\n");
  out.push_str(&format!("PrivateKey = {}\n", config.private_key));
  out.push_str(&format!("Address = {}\n", config.addresses.join(", ")));
  if !config.dns.is_empty() {
    out.push_str(&format!("DNS = {}\n", config.dns.join(", ")));
  }
  if let Some(mtu) = config.mtu {
    out.push_str(&format!("MTU = {mtu}\n"));
  }
  out.push_str("\n[Peer]\n");
  out.push_str(&format!("PublicKey = {}\n", config.peer_public_key));
  if let Some(psk) = &config.preshared_key {
    out.push_str(&format!("PresharedKey = {psk}\n"));
  }
  out.push_str(&format!("AllowedIPs = {}\n", config.allowed_ips.join(", ")));
  out.push_str(&format!("Endpoint = {}\n", config.endpoint));
  if let Some(keepalive) = config.persistent_keepalive {
    out.push_str(&format!("PersistentKeepalive = {keepalive}\n"));
  }
  out
}

/// The text export: proxy lines first, then one `.conf` block per VPN.
pub fn render_text(proxies: &[ProxySpec], vpns: &[VpnSpec]) -> String {
  let mut out: String = proxies
    .iter()
    .map(|spec| render_proxy_line(spec) + "\n")
    .collect();
  for vpn in vpns {
    if !out.is_empty() {
      out.push('\n');
    }
    out.push_str(&render_wireguard(&vpn.display_name(), &vpn.config));
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  const KEY_A: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
  const KEY_B: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";

  fn proxy(line: &str) -> ProxySpec {
    parse_proxy_line(line, ProxyProtocol::Http).unwrap_or_else(|e| panic!("{line}: {e}"))
  }

  fn refused(line: &str) -> String {
    parse_proxy_line(line, ProxyProtocol::Http).expect_err(line)
  }

  #[test]
  fn every_bare_line_shape_parses() {
    let plain = proxy("10.0.0.9:3128");
    assert_eq!((plain.host.as_str(), plain.port), ("10.0.0.9", 3128));
    assert_eq!(plain.username, None);
    assert_eq!(plain.display_name(), "10.0.0.9:3128");

    let colon = proxy("proxy.example.com:8080:bob:hunter2");
    assert_eq!(colon.host, "proxy.example.com");
    assert_eq!(colon.username.as_deref(), Some("bob"));
    assert_eq!(colon.password.as_deref(), Some("hunter2"));

    let at = proxy("bob:hunter2@proxy.example.com:8080");
    assert_eq!(at.host, "proxy.example.com");
    assert_eq!(at.password.as_deref(), Some("hunter2"));

    let user_first = proxy("bob:hunter2:proxy.example.com:8080");
    assert_eq!(user_first.host, "proxy.example.com");
    assert_eq!(user_first.port, 8080);
    assert_eq!(user_first.username.as_deref(), Some("bob"));

    let colon_in_password = proxy("h.example:1080:bob:a:b");
    assert_eq!(colon_in_password.password.as_deref(), Some("a:b"));

    let v6 = proxy("[2001:db8::1]:1080");
    assert_eq!(v6.host, "2001:db8::1");
    assert_eq!(v6.address(), "[2001:db8::1]:1080");
    let v6_auth = proxy("[2001:db8::1]:1080:bob:pw");
    assert_eq!(v6_auth.username.as_deref(), Some("bob"));
  }

  #[test]
  fn the_default_protocol_applies_to_bare_lines_only() {
    let socks = parse_proxy_line("h.example:1080", ProxyProtocol::Socks5).expect("parse");
    assert_eq!(socks.protocol, ProxyProtocol::Socks5);
    let http = parse_proxy_line("http://h.example:1080", ProxyProtocol::Socks5).expect("parse");
    assert_eq!(http.protocol, ProxyProtocol::Http);
    assert!(parse_proxy_line("h.example:1080", ProxyProtocol::Vless).is_err());
  }

  #[test]
  fn every_scheme_maps_to_its_protocol() {
    for (line, protocol) in [
      ("http://h.example:1", ProxyProtocol::Http),
      ("https://h.example:1", ProxyProtocol::Https),
      ("socks4://h.example:1", ProxyProtocol::Socks4),
      ("socks4a://h.example:1", ProxyProtocol::Socks4),
      ("socks5://h.example:1", ProxyProtocol::Socks5),
      ("socks5h://h.example:1", ProxyProtocol::Socks5),
      ("SOCKS://h.example:1", ProxyProtocol::Socks5),
    ] {
      assert_eq!(proxy(line).protocol, protocol, "{line}");
    }
    let named = proxy("socks5://bob:p%40ss@h.example:1080/#My%20proxy");
    assert_eq!(named.password.as_deref(), Some("p@ss"));
    assert_eq!(named.name.as_deref(), Some("My proxy"));
  }

  #[test]
  fn shadowsocks_links_parse_in_all_three_spellings() {
    let user_info = BASE64_URL.encode("chacha20-ietf-poly1305:s3cret");
    let sip002 = proxy(&format!("ss://{user_info}@ss.example:8388#Tokyo"));
    assert_eq!(sip002.protocol, ProxyProtocol::Shadowsocks);
    assert_eq!(sip002.cipher.as_deref(), Some("chacha20-ietf-poly1305"));
    assert_eq!(sip002.password.as_deref(), Some("s3cret"));
    assert_eq!(sip002.name.as_deref(), Some("Tokyo"));
    assert_eq!(sip002.detail.as_deref(), Some("chacha20-ietf-poly1305"));

    let plain = proxy("ss://aes-256-gcm:pa%3Ass@ss.example:8388");
    assert_eq!(plain.password.as_deref(), Some("pa:ss"));

    let legacy = BASE64_STANDARD.encode("aes-128-gcm:pw@1.2.3.4:443");
    let old = proxy(&format!("ss://{legacy}#Old"));
    assert_eq!(old.host, "1.2.3.4");
    assert_eq!(old.port, 443);

    let plugin = refused(&format!(
      "ss://{user_info}@ss.example:8388/?plugin=obfs-local%3Bobfs%3Dhttp"
    ));
    assert!(plugin.contains("plugin"), "{plugin}");
  }

  #[test]
  fn vless_and_trojan_links_keep_the_link_and_describe_the_transport() {
    let line = "vless://11111111-2222-3333-4444-555555555555@v.example:443?type=ws&security=tls&path=%2Fws#Edge%201";
    let vless = proxy(line);
    assert_eq!(vless.protocol, ProxyProtocol::Vless);
    assert_eq!(vless.host, "v.example");
    assert_eq!(vless.port, 443);
    assert_eq!(vless.name.as_deref(), Some("Edge 1"));
    assert_eq!(vless.detail.as_deref(), Some("ws · tls"));
    assert_eq!(vless.link.as_deref(), Some(line));
    assert_eq!(vless.username, None, "the uuid is a secret");

    let reality = proxy("vless://id@r.example:443?security=reality&sni=x&pbk=key#R");
    assert!(refused("vless://id@r.example:443?security=reality&sni=x#R").contains("pbk"));
    assert_eq!(reality.detail.as_deref(), Some("tcp · reality"));

    let trojan = proxy("trojan://pw@t.example:443#T");
    assert_eq!(trojan.protocol, ProxyProtocol::Trojan);
    assert_eq!(trojan.detail.as_deref(), Some("tcp · tls"));

    let v6 = proxy("vless://id@[2001:db8::2]:443#V6");
    assert_eq!(v6.host, "2001:db8::2");
  }

  #[test]
  fn vmess_base64_json_uses_ps_as_the_name() {
    let json =
      r#"{"v":"2","ps":"HK 01","add":"m.example","port":"443","id":"abc","net":"ws","tls":"tls"}"#;
    let line = format!("vmess://{}", BASE64_STANDARD.encode(json));
    let vmess = proxy(&line);
    assert_eq!(vmess.protocol, ProxyProtocol::Vmess);
    assert_eq!(vmess.name.as_deref(), Some("HK 01"));
    assert_eq!(vmess.host, "m.example");
    assert_eq!(vmess.port, 443);
    assert_eq!(vmess.detail.as_deref(), Some("ws · tls"));
    assert_eq!(vmess.link.as_deref(), Some(line.as_str()));

    let numeric_port = format!(
      "vmess://{}",
      BASE64_URL.encode(r#"{"add":"m.example","port":8443,"id":"abc"}"#)
    );
    assert_eq!(proxy(&numeric_port).port, 8443);
    assert_eq!(proxy(&numeric_port).detail.as_deref(), Some("tcp"));
    assert!(refused("vmess://not-base64!!").contains("share link is not valid"));
  }

  #[test]
  fn duplicate_keys_ignore_the_link_name() {
    let a = proxy("vless://id@v.example:443?type=ws#One");
    let b = proxy("vless://id@v.example:443?type=ws#Two");
    assert_eq!(a.key(), b.key());
    let c = proxy("bob:pw@H.example:1");
    let d = proxy("http://bob:other@h.example:1");
    assert_eq!(c.key(), d.key());
    let e = proxy("alice:pw@h.example:1");
    assert_ne!(c.key(), e.key());
  }

  #[test]
  fn errors_are_sentences_without_the_secret() {
    for line in [
      "h.example",
      "h.example:99999",
      "h.example:0",
      "bob:hunter2@h.example",
      "a:b:c",
      "bob:hunter2:host",
      "ftp://bob:hunter2@h.example:21",
      "http://bob:hunter2@h.example:1/path",
      "2001:db8::1:1080",
      "bad host:1",
      ":hunter2@h.example:1",
    ] {
      let error = refused(line);
      assert!(!error.contains("hunter2"), "{line}: {error}");
      assert!(error.ends_with('.'), "{line}: {error}");
    }
  }

  #[test]
  fn blank_lines_and_comments_are_skipped_and_line_numbers_kept() {
    let (format, items) = parse(
      "# my proxies\n\n1.2.3.4:80\nnot a proxy\r\n  5.6.7.8:81  \n",
      ProxyProtocol::Http,
    );
    assert_eq!(format, ImportFormat::Lines);
    let lines: Vec<usize> = items.iter().map(|item| item.line).collect();
    assert_eq!(lines, vec![3, 4, 5]);
    assert!(items[0].result.is_ok());
    assert!(items[1].result.is_err());
    assert!(items[2].result.is_ok());
  }

  fn wg_conf(name: &str, peers: usize) -> String {
    let mut text = format!(
      "# Name = {name}\n[Interface]\nPrivateKey = {KEY_A}\nAddress = 10.64.0.2/32, fd00::2/128\nDNS = 10.64.0.1, 2001:db8::53\nMTU = 1380\n"
    );
    for _ in 0..peers {
      text.push_str(&format!(
        "\n[Peer]\nPublicKey = {KEY_B}\nPresharedKey = {KEY_A}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = wg.example:51820\nPersistentKeepalive = 25\n"
      ));
    }
    text
  }

  #[test]
  fn a_wireguard_config_parses_every_field() {
    let (format, items) = parse(&wg_conf("Home", 1), ProxyProtocol::Http);
    assert_eq!(format, ImportFormat::Wireguard);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].line, 2);
    let Ok(Spec::Vpn(vpn)) = &items[0].result else {
      panic!("{:?}", items[0].result);
    };
    assert_eq!(vpn.name.as_deref(), Some("Home"));
    let config = &vpn.config;
    assert_eq!(config.addresses, vec!["10.64.0.2/32", "fd00::2/128"]);
    assert_eq!(config.dns, vec!["10.64.0.1", "2001:db8::53"]);
    assert_eq!(config.mtu, Some(1380));
    assert_eq!(config.endpoint, "wg.example:51820");
    assert_eq!(config.allowed_ips, vec!["0.0.0.0/0", "::/0"]);
    assert_eq!(config.persistent_keepalive, Some(25));
    assert_eq!(config.preshared_key.as_deref(), Some(KEY_A));
  }

  #[test]
  fn several_configs_in_one_text_each_take_their_own_name() {
    let text = format!("{}\n{}", wg_conf("One", 1), wg_conf("Two", 1));
    let (_, items) = parse(&text, ProxyProtocol::Http);
    let names: Vec<String> = items
      .iter()
      .map(|item| match &item.result {
        Ok(Spec::Vpn(vpn)) => vpn.display_name(),
        other => panic!("{other:?}"),
      })
      .collect();
    assert_eq!(names, vec!["One", "Two"]);
  }

  #[test]
  fn a_config_without_exactly_one_peer_is_refused_with_a_sentence() {
    let (_, none) = parse(&wg_conf("None", 0), ProxyProtocol::Http);
    let error = none[0].result.clone().expect_err("no peer");
    assert_eq!(error.message, "The config has no [Peer] section.");
    let (_, two) = parse(&wg_conf("Two", 2), ProxyProtocol::Http);
    let error = two[0].result.clone().expect_err("two peers");
    assert!(
      error.message.contains("2 [Peer] sections"),
      "{}",
      error.message
    );
    assert!(!error.message.contains(KEY_A));
    assert_eq!(error.name.as_deref(), Some("Two"));
  }

  #[test]
  fn a_config_without_a_name_is_named_after_its_endpoint() {
    let text = wg_conf("x", 1).replace("# Name = x\n", "");
    let (_, items) = parse(&text, ProxyProtocol::Http);
    let Ok(Spec::Vpn(vpn)) = &items[0].result else {
      panic!("parse");
    };
    assert_eq!(vpn.display_name(), "wg.example:51820");
  }

  #[test]
  fn a_bad_key_is_refused_without_quoting_it() {
    let text = wg_conf("x", 1).replace(KEY_A, "c2VjcmV0");
    let (_, items) = parse(&text, ProxyProtocol::Http);
    let error = items[0].result.clone().expect_err("bad key");
    assert!(error.message.contains("PrivateKey"), "{}", error.message);
    assert!(!error.message.contains("c2VjcmV0"));
  }

  #[test]
  fn the_text_export_reads_back_the_same_routes() {
    let proxies: Vec<ProxySpec> = [
      "http://bob:p%40ss%3Aw@h.example:3128",
      "socks5://h.example:1080",
      "socks4://ident@h.example:1080",
      "vless://id@v.example:443?type=ws&security=tls#Edge",
    ]
    .iter()
    .map(|line| proxy(line))
    .collect();
    let mut ss = proxy(&format!(
      "ss://{}@ss.example:8388#Tokyo",
      BASE64_URL.encode("aes-256-gcm:pw")
    ));
    ss.tags = Vec::new();
    let mut all = proxies.clone();
    all.push(ss);
    let Ok(Spec::Vpn(vpn)) = parse(&wg_conf("Home", 1), ProxyProtocol::Http).1[0]
      .result
      .clone()
    else {
      panic!("vpn");
    };
    let text = render_text(&all, std::slice::from_ref(&vpn));
    let (format, items) = parse(&text, ProxyProtocol::Http);
    assert_eq!(format, ImportFormat::Wireguard);
    let mut read_proxies = Vec::new();
    let mut read_vpns = Vec::new();
    for item in items {
      match item.result.expect("parse") {
        Spec::Proxy(spec) => read_proxies.push(spec),
        Spec::Vpn(spec) => read_vpns.push(spec),
      }
    }
    assert_eq!(read_proxies.len(), all.len());
    for (read, written) in read_proxies.iter().zip(&all) {
      assert_eq!(read.key(), written.key());
      assert_eq!(read.password, written.password);
      assert_eq!(read.cipher, written.cipher);
    }
    assert!(read_vpns == vec![vpn]);
  }

  #[test]
  fn the_json_export_round_trips() {
    let spec = proxy("socks5://bob:hunter2@h.example:1080#Main");
    let Ok(Spec::Vpn(vpn)) = parse(&wg_conf("Home", 1), ProxyProtocol::Http).1[0]
      .result
      .clone()
    else {
      panic!("vpn");
    };
    let mut tagged = ExportProxy::from_spec(&spec);
    tagged.tags = vec!["eu".into()];
    let file = ExportFile {
      format: EXPORT_FORMAT.into(),
      version: EXPORT_VERSION,
      proxies: vec![tagged],
      vpns: vec![ExportVpn {
        name: "Home".into(),
        tags: vec![],
        config: vpn.config.clone(),
      }],
    };
    let text = serde_json::to_string_pretty(&file).expect("json");
    let (format, items) = parse(&text, ProxyProtocol::Http);
    assert_eq!(format, ImportFormat::Json);
    assert_eq!(items.len(), 2);
    assert_eq!((items[0].line, items[1].line), (1, 2));
    let Ok(Spec::Proxy(read)) = &items[0].result else {
      panic!("{:?}", items[0].result);
    };
    assert_eq!(read.password.as_deref(), Some("hunter2"));
    assert_eq!(read.name.as_deref(), Some("Main"));
    assert_eq!(read.tags, vec!["eu"]);
    let Ok(Spec::Vpn(read_vpn)) = &items[1].result else {
      panic!("{:?}", items[1].result);
    };
    assert!(read_vpn.config == vpn.config);
  }

  #[test]
  fn malformed_json_is_one_error_item() {
    let (format, items) = parse("{\"format\": ", ProxyProtocol::Http);
    assert_eq!(format, ImportFormat::Json);
    assert_eq!(items.len(), 1);
    assert!(items[0].result.is_err());
    let (_, other) = parse(r#"{"format":"x","version":1}"#, ProxyProtocol::Http);
    assert!(other[0].result.is_err());
  }

  #[test]
  fn debug_output_never_carries_a_secret() {
    let spec = proxy("http://bob:hunter2@h.example:1");
    assert!(!format!("{spec:?}").contains("hunter2"));
    let export = ExportProxy::from_spec(&spec);
    assert!(!format!("{export:?}").contains("hunter2"));
  }
}
