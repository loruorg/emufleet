//! The saved routes: one JSON file in the data root, owner-only on unix.
//!
//! The file holds every secret: proxy passwords, share links and WireGuard
//! keys. Nothing in it crosses IPC as it is. [`StoredProxy::entry`] and
//! [`StoredVpn::entry`] are the only views the interface gets, and they carry
//! `hasSecret` instead of the secret.

use super::formats::{
  self, ExportFile, ExportProxy, ExportVpn, ProxySpec, RouteKey, Spec, VpnSpec,
};
use super::guard::DnsThrough;
use super::model::{
  AnyProtocol, Assignment, EgressError, EgressErrorKind, EgressLibrary, ExportFormat, ImportItem,
  ImportPreview, ImportResult, ProxyEntry, ProxyInput, ProxyProtocol, RouteCheck, RouteEntry,
  RouteKind, VpnEntry, VpnProtocol,
};
use super::upstream::{Upstream, WireGuardConfig};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// File name in the data root.
pub const LIBRARY_FILE: &str = "routes.json";
/// Checks kept per route, newest first.
pub const HISTORY_LIMIT: usize = 20;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredProxy {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub tags: Vec<String>,
  pub created_at: String,
  pub updated_at: String,
  #[serde(default)]
  pub last_check: Option<RouteCheck>,
  pub protocol: ProxyProtocol,
  pub host: String,
  pub port: u16,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub username: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub password: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub cipher: Option<String>,
  /// The whole share link of a VLESS, VMess or Trojan route. A secret.
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub link: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub detail: Option<String>,
}

impl fmt::Debug for StoredProxy {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(
      f,
      "{} {}://{}",
      self.id,
      self.protocol.scheme(),
      formats::address(&self.host, self.port)
    )
  }
}

impl StoredProxy {
  fn from_spec(spec: ProxySpec, id: String, now: &str) -> Self {
    Self {
      id,
      name: spec.display_name(),
      tags: spec.tags,
      created_at: now.to_string(),
      updated_at: now.to_string(),
      last_check: None,
      protocol: spec.protocol,
      host: spec.host,
      port: spec.port,
      username: spec.username,
      password: spec.password,
      cipher: spec.cipher,
      link: spec.link,
      detail: spec.detail,
    }
  }

  /// What the interface sees.
  pub fn entry(&self) -> ProxyEntry {
    ProxyEntry {
      kind: RouteKind::Proxy,
      id: self.id.clone(),
      name: self.name.clone(),
      tags: self.tags.clone(),
      created_at: self.created_at.clone(),
      updated_at: self.updated_at.clone(),
      last_check: self.last_check.clone(),
      protocol: self.protocol,
      host: self.host.clone(),
      port: self.port,
      username: self.username.clone(),
      has_secret: self.password.is_some() || self.link.is_some(),
      detail: self.detail.clone(),
    }
  }

  pub fn spec(&self) -> ProxySpec {
    ProxySpec {
      name: Some(self.name.clone()),
      tags: self.tags.clone(),
      protocol: self.protocol,
      host: self.host.clone(),
      port: self.port,
      username: self.username.clone(),
      password: self.password.clone(),
      cipher: self.cipher.clone(),
      link: self.link.clone(),
      detail: self.detail.clone(),
    }
  }

  pub fn upstream(&self) -> Upstream {
    let host = self.host.clone();
    let port = self.port;
    match self.protocol {
      ProxyProtocol::Http | ProxyProtocol::Https => Upstream::Http {
        host,
        port,
        tls: self.protocol == ProxyProtocol::Https,
        username: self.username.clone(),
        password: self.password.clone(),
      },
      ProxyProtocol::Socks4 => Upstream::Socks4 {
        host,
        port,
        user_id: self.username.clone(),
      },
      ProxyProtocol::Socks5 => Upstream::Socks5 {
        host,
        port,
        username: self.username.clone(),
        password: self.password.clone(),
      },
      ProxyProtocol::Shadowsocks => Upstream::Shadowsocks {
        host,
        port,
        method: self.cipher.clone().unwrap_or_default(),
        password: self.password.clone().unwrap_or_default(),
      },
      ProxyProtocol::Vless | ProxyProtocol::Vmess | ProxyProtocol::Trojan => Upstream::Xray {
        link: self.link.clone().unwrap_or_default(),
      },
    }
  }

  pub fn key(&self) -> RouteKey {
    formats::proxy_key(
      self.protocol,
      &self.host,
      self.port,
      self.username.as_deref(),
      self.link.as_deref(),
    )
  }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredVpn {
  pub id: String,
  pub name: String,
  #[serde(default)]
  pub tags: Vec<String>,
  pub created_at: String,
  pub updated_at: String,
  #[serde(default)]
  pub last_check: Option<RouteCheck>,
  pub config: WireGuardConfig,
}

impl fmt::Debug for StoredVpn {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    write!(f, "{} wireguard://{}", self.id, self.config.endpoint)
  }
}

impl StoredVpn {
  fn from_spec(spec: VpnSpec, id: String, now: &str) -> Self {
    Self {
      id,
      name: spec.display_name(),
      tags: spec.tags,
      created_at: now.to_string(),
      updated_at: now.to_string(),
      last_check: None,
      config: spec.config,
    }
  }

  pub fn entry(&self) -> VpnEntry {
    VpnEntry {
      kind: RouteKind::Vpn,
      id: self.id.clone(),
      name: self.name.clone(),
      tags: self.tags.clone(),
      created_at: self.created_at.clone(),
      updated_at: self.updated_at.clone(),
      last_check: self.last_check.clone(),
      protocol: VpnProtocol::Wireguard,
      endpoint: self.config.endpoint.clone(),
      addresses: self.config.addresses.clone(),
      dns: self.config.dns.clone(),
    }
  }

  pub fn spec(&self) -> VpnSpec {
    VpnSpec {
      name: Some(self.name.clone()),
      tags: self.tags.clone(),
      config: self.config.clone(),
    }
  }

  pub fn key(&self) -> RouteKey {
    formats::vpn_key(&self.config)
  }
}

/// A device's private DNS settings before a route changed them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsBackup {
  /// `None` when the setting did not exist.
  pub mode: Option<String>,
  pub specifier: Option<String>,
}

/// The whole file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFile {
  #[serde(default)]
  pub proxies: Vec<StoredProxy>,
  #[serde(default)]
  pub vpns: Vec<StoredVpn>,
  /// Device id to route id.
  #[serde(default)]
  pub assignments: BTreeMap<String, String>,
  /// Route id to its checks, newest first.
  #[serde(default)]
  pub history: BTreeMap<String, Vec<RouteCheck>>,
  /// Device id to the private DNS settings a route replaced. Kept until they
  /// are restored, which can be at the device's next boot.
  #[serde(default)]
  pub dns_backups: BTreeMap<String, DnsBackup>,
}

/// One saved route of either kind.
#[derive(Debug, Clone, Copy)]
pub enum StoredRoute<'a> {
  Proxy(&'a StoredProxy),
  Vpn(&'a StoredVpn),
}

impl StoredRoute<'_> {
  pub fn name(&self) -> &str {
    match self {
      Self::Proxy(proxy) => &proxy.name,
      Self::Vpn(vpn) => &vpn.name,
    }
  }

  pub fn upstream(&self) -> Upstream {
    match self {
      Self::Proxy(proxy) => proxy.upstream(),
      Self::Vpn(vpn) => Upstream::WireGuard(vpn.config.clone()),
    }
  }

  pub fn last_check(&self) -> Option<&RouteCheck> {
    match self {
      Self::Proxy(proxy) => proxy.last_check.as_ref(),
      Self::Vpn(vpn) => vpn.last_check.as_ref(),
    }
  }

  /// What the last check says about encrypted DNS through this route.
  pub fn dns_through(&self) -> DnsThrough {
    match self.last_check().map(|check| check.dns_reachable) {
      None => DnsThrough::Unchecked,
      Some(Some(true)) => DnsThrough::Reachable,
      Some(_) => DnsThrough::Unreachable,
    }
  }

  /// The route was never checked, or not within `max_age`.
  pub fn check_due(&self, max_age: std::time::Duration) -> bool {
    let checked = self
      .last_check()
      .and_then(|check| chrono::DateTime::parse_from_rfc3339(&check.at).ok());
    checked.is_none_or(|at| {
      let age = chrono::Utc::now().signed_duration_since(at);
      age.to_std().is_ok_and(|age| age >= max_age)
    })
  }
}

pub fn new_id() -> String {
  uuid::Uuid::new_v4().to_string()
}

pub fn now() -> String {
  chrono::Utc::now().to_rfc3339()
}

impl LibraryFile {
  pub fn find(&self, id: &str) -> Option<StoredRoute<'_>> {
    self
      .proxies
      .iter()
      .find(|proxy| proxy.id == id)
      .map(StoredRoute::Proxy)
      .or_else(|| {
        self
          .vpns
          .iter()
          .find(|vpn| vpn.id == id)
          .map(StoredRoute::Vpn)
      })
  }

  pub fn require(&self, id: &str) -> Result<StoredRoute<'_>, EgressError> {
    self.find(id).ok_or_else(EgressError::not_found)
  }

  /// The interface's view: no secret.
  pub fn library(&self) -> EgressLibrary {
    EgressLibrary {
      proxies: self.proxies.iter().map(StoredProxy::entry).collect(),
      vpns: self.vpns.iter().map(StoredVpn::entry).collect(),
      assignments: self
        .assignments
        .iter()
        .map(|(device_id, route_id)| Assignment {
          device_id: device_id.clone(),
          route_id: route_id.clone(),
        })
        .collect(),
    }
  }

  /// Saved routes by what makes them the same route.
  fn keys(&self) -> HashMap<RouteKey, String> {
    let mut keys = HashMap::new();
    for proxy in &self.proxies {
      keys.entry(proxy.key()).or_insert_with(|| proxy.id.clone());
    }
    for vpn in &self.vpns {
      keys.entry(vpn.key()).or_insert_with(|| vpn.id.clone());
    }
    keys
  }

  /// Devices assigned to a route.
  pub fn users_of(&self, route_id: &str) -> Vec<String> {
    self
      .assignments
      .iter()
      .filter(|(_, route)| route.as_str() == route_id)
      .map(|(device, _)| device.clone())
      .collect()
  }

  /// True when a saved proxy runs on the Xray core.
  pub fn needs_core(&self) -> bool {
    self.proxies.iter().any(|proxy| proxy.protocol.needs_core())
  }

  pub fn record_check(&mut self, id: &str, check: &RouteCheck) {
    if let Some(proxy) = self.proxies.iter_mut().find(|proxy| proxy.id == id) {
      proxy.last_check = Some(check.clone());
    } else if let Some(vpn) = self.vpns.iter_mut().find(|vpn| vpn.id == id) {
      vpn.last_check = Some(check.clone());
    } else {
      return;
    }
    let history = self.history.entry(id.to_string()).or_default();
    history.insert(0, check.clone());
    history.truncate(HISTORY_LIMIT);
  }

  fn add(&mut self, spec: Spec, now: &str) -> String {
    let id = new_id();
    match spec {
      Spec::Proxy(spec) => self
        .proxies
        .push(StoredProxy::from_spec(spec, id.clone(), now)),
      Spec::Vpn(spec) => self.vpns.push(StoredVpn::from_spec(spec, id.clone(), now)),
    }
    id
  }

  /// Save a proxy from a link or from fields. Returns the entry, and whether
  /// the route itself changed, so a live dialer has to be rebuilt.
  pub fn save_proxy(
    &mut self,
    input: &ProxyInput,
    now: &str,
  ) -> Result<(ProxyEntry, bool), EgressError> {
    let existing = match &input.id {
      None => None,
      Some(id) => match self.find(id) {
        Some(StoredRoute::Proxy(proxy)) => Some(proxy.clone()),
        Some(StoredRoute::Vpn(_)) => {
          return Err(EgressError::invalid(
            "This route is a VPN. Import its config again to change it.",
          ));
        }
        None => return Err(EgressError::not_found()),
      },
    };
    let mut spec = match (&input.link, &existing) {
      (Some(link), _) => formats::parse_proxy_line(
        link,
        input
          .protocol
          .or(existing.as_ref().map(|p| p.protocol))
          .unwrap_or(ProxyProtocol::Http),
      )
      .map_err(EgressError::invalid)?,
      (None, Some(old)) => fields(input, Some(old))?,
      (None, None) => fields(input, None)?,
    };
    spec.name = input
      .name
      .as_deref()
      .and_then(formats::clean_name)
      .or_else(|| existing.as_ref().map(|old| old.name.clone()))
      .or(spec.name);
    spec.tags = match (&input.tags, &existing) {
      (Some(tags), _) => formats::clean_tags(tags),
      (None, Some(old)) => old.tags.clone(),
      (None, None) => Vec::new(),
    };
    let key = spec.key();
    if let Some(other) = self
      .proxies
      .iter()
      .find(|p| p.key() == key && Some(&p.id) != input.id.as_ref())
    {
      return Err(EgressError::invalid(format!(
        "This proxy is already saved as \"{}\".",
        other.name
      )));
    }

    match existing {
      None => {
        let id = self.add(Spec::Proxy(spec), now);
        let saved = self
          .proxies
          .iter()
          .find(|proxy| proxy.id == id)
          .map(StoredProxy::entry)
          .ok_or_else(EgressError::not_found)?;
        Ok((saved, false))
      }
      Some(old) => {
        let mut updated = StoredProxy::from_spec(spec, old.id.clone(), now);
        updated.created_at = old.created_at.clone();
        let changed = updated.upstream() != old.upstream();
        updated.last_check = if changed {
          None
        } else {
          old.last_check.clone()
        };
        let entry = updated.entry();
        if let Some(slot) = self.proxies.iter_mut().find(|proxy| proxy.id == old.id) {
          *slot = updated;
        }
        if changed {
          self.history.remove(&old.id);
        }
        Ok((entry, changed))
      }
    }
  }

  /// Rename or retag a route.
  pub fn rename(
    &mut self,
    id: &str,
    name: Option<&str>,
    tags: Option<&[String]>,
    now: &str,
  ) -> Result<RouteEntry, EgressError> {
    let name = match name {
      None => None,
      Some(name) => Some(
        formats::clean_name(name).ok_or_else(|| EgressError::invalid("A name cannot be empty."))?,
      ),
    };
    let tags = tags.map(formats::clean_tags);
    if let Some(proxy) = self.proxies.iter_mut().find(|proxy| proxy.id == id) {
      if let Some(name) = name {
        proxy.name = name;
      }
      if let Some(tags) = tags {
        proxy.tags = tags;
      }
      proxy.updated_at = now.to_string();
      return Ok(RouteEntry::Proxy(proxy.entry()));
    }
    if let Some(vpn) = self.vpns.iter_mut().find(|vpn| vpn.id == id) {
      if let Some(name) = name {
        vpn.name = name;
      }
      if let Some(tags) = tags {
        vpn.tags = tags;
      }
      vpn.updated_at = now.to_string();
      return Ok(RouteEntry::Vpn(vpn.entry()));
    }
    Err(EgressError::not_found())
  }

  /// Remove a route no device uses. `device_name` turns a device id into the
  /// name the refusal shows.
  pub fn delete(
    &mut self,
    id: &str,
    device_name: impl Fn(&str) -> String,
  ) -> Result<(), EgressError> {
    self.require(id)?;
    let users = self.users_of(id);
    if !users.is_empty() {
      let names: Vec<String> = users.iter().map(|device| device_name(device)).collect();
      let (subject, verb) = match names.as_slice() {
        [one] => (one.clone(), "uses"),
        [rest @ .., last] => (format!("{} and {last}", rest.join(", ")), "use"),
        [] => (String::new(), "use"),
      };
      return Err(EgressError::new(
        EgressErrorKind::Assigned,
        format!("{subject} {verb} this route. Assign another route to it first."),
      ));
    }
    self.proxies.retain(|proxy| proxy.id != id);
    self.vpns.retain(|vpn| vpn.id != id);
    self.history.remove(id);
    Ok(())
  }

  pub fn preview(&self, text: &str, default_protocol: ProxyProtocol) -> ImportPreview {
    let (format, parsed) = formats::parse(text, default_protocol);
    let keys = self.keys();
    let items = parsed
      .into_iter()
      .map(|item| match item.result {
        Ok(spec) => {
          let (name, protocol, address, key) = describe(&spec);
          ImportItem {
            line: item.line,
            kind: item.kind,
            ok: true,
            name: Some(name),
            protocol: Some(protocol),
            address: Some(address),
            duplicate_of: keys.get(&key).cloned(),
            error: None,
          }
        }
        Err(failure) => ImportItem {
          line: item.line,
          kind: item.kind,
          ok: false,
          name: failure.name,
          protocol: None,
          address: failure.address,
          duplicate_of: None,
          error: Some(failure.message),
        },
      })
      .collect();
    ImportPreview { format, items }
  }

  /// Save the parsed items on `lines`. An item that fails to parse, or that
  /// is already saved, is skipped.
  pub fn commit(
    &mut self,
    text: &str,
    lines: &[usize],
    default_protocol: ProxyProtocol,
    now: &str,
  ) -> ImportResult {
    let (_, parsed) = formats::parse(text, default_protocol);
    let mut keys = self.keys();
    let mut result = ImportResult {
      added: 0,
      skipped: 0,
      ids: Vec::new(),
    };
    let mut found = 0;
    for item in parsed {
      if !lines.contains(&item.line) {
        continue;
      }
      found += 1;
      let Ok(spec) = item.result else {
        result.skipped += 1;
        continue;
      };
      let key = describe(&spec).3;
      if keys.contains_key(&key) {
        result.skipped += 1;
        continue;
      }
      let id = self.add(spec, now);
      keys.insert(key, id.clone());
      result.ids.push(id);
      result.added += 1;
    }
    let mut requested = lines.to_vec();
    requested.sort_unstable();
    requested.dedup();
    result.skipped += requested.len().saturating_sub(found);
    result
  }

  /// The text or JSON export of `ids`, or of everything. Holds every secret.
  pub fn export(
    &self,
    ids: Option<&[String]>,
    format: ExportFormat,
  ) -> Result<String, EgressError> {
    if let Some(ids) = ids
      && let Some(_missing) = ids.iter().find(|id| self.find(id).is_none())
    {
      return Err(EgressError::not_found());
    }
    let wanted = |id: &String| ids.is_none_or(|ids| ids.contains(id));
    let proxies: Vec<ProxySpec> = self
      .proxies
      .iter()
      .filter(|proxy| wanted(&proxy.id))
      .map(StoredProxy::spec)
      .collect();
    let vpns: Vec<VpnSpec> = self
      .vpns
      .iter()
      .filter(|vpn| wanted(&vpn.id))
      .map(StoredVpn::spec)
      .collect();
    match format {
      ExportFormat::Txt => Ok(formats::render_text(&proxies, &vpns)),
      ExportFormat::Json => {
        let file = ExportFile {
          format: formats::EXPORT_FORMAT.to_string(),
          version: formats::EXPORT_VERSION,
          proxies: proxies.iter().map(ExportProxy::from_spec).collect(),
          vpns: vpns
            .iter()
            .map(|vpn| ExportVpn {
              name: vpn.display_name(),
              tags: vpn.tags.clone(),
              config: vpn.config.clone(),
            })
            .collect(),
        };
        serde_json::to_string_pretty(&file)
          .map_err(|e| EgressError::storage(format!("The export could not be written: {e}")))
      }
    }
  }

  /// Save an HTTP proxy from the old per-device setting, or find the saved
  /// copy. Returns its id.
  pub fn adopt_http(
    &mut self,
    host: &str,
    port: u16,
    username: Option<&str>,
    password: Option<&str>,
    now: &str,
  ) -> Result<String, String> {
    let spec = formats::fields_spec(
      ProxyProtocol::Http,
      host.to_string(),
      port,
      username.map(str::to_string),
      password.map(str::to_string),
      None,
      None,
      None,
      None,
    )?;
    let key = spec.key();
    if let Some(id) = self.keys().get(&key) {
      return Ok(id.clone());
    }
    Ok(self.add(Spec::Proxy(spec), now))
  }
}

/// Name, protocol, address and key of a parsed item.
fn describe(spec: &Spec) -> (String, AnyProtocol, String, RouteKey) {
  match spec {
    Spec::Proxy(proxy) => (
      proxy.display_name(),
      AnyProtocol::Proxy(proxy.protocol),
      proxy.address(),
      proxy.key(),
    ),
    Spec::Vpn(vpn) => (
      vpn.display_name(),
      AnyProtocol::Vpn(VpnProtocol::Wireguard),
      vpn.config.endpoint.clone(),
      vpn.key(),
    ),
  }
}

/// A proxy from the separate fields of `input`, over `old` when updating.
fn fields(input: &ProxyInput, old: Option<&StoredProxy>) -> Result<ProxySpec, EgressError> {
  let protocol = input
    .protocol
    .or(old.map(|old| old.protocol))
    .ok_or_else(|| EgressError::invalid("Choose a protocol, or paste a link."))?;
  let host = input
    .host
    .as_deref()
    .map(str::trim)
    .map(str::to_string)
    .or_else(|| old.map(|old| old.host.clone()))
    .ok_or_else(|| EgressError::invalid("Enter the proxy host."))?;
  let port = input
    .port
    .or(old.map(|old| old.port))
    .ok_or_else(|| EgressError::invalid("Enter the proxy port."))?;
  let keep = |given: &Option<Option<String>>, stored: Option<&String>| match given {
    None => stored.cloned(),
    Some(value) => value.clone().filter(|v| !v.is_empty()),
  };
  let username = keep(&input.username, old.and_then(|old| old.username.as_ref()));
  let password = keep(&input.password, old.and_then(|old| old.password.as_ref()));
  let cipher = input
    .cipher
    .clone()
    .filter(|c| !c.trim().is_empty())
    .map(|c| c.trim().to_ascii_lowercase())
    .or_else(|| old.and_then(|old| old.cipher.clone()));
  let link = old
    .filter(|old| old.protocol == protocol)
    .and_then(|old| old.link.clone());
  let detail = match protocol {
    ProxyProtocol::Shadowsocks => cipher.clone(),
    _ => old
      .filter(|old| old.protocol == protocol)
      .and_then(|old| old.detail.clone()),
  };
  formats::fields_spec(
    protocol, host, port, username, password, cipher, link, None, detail,
  )
  .map_err(EgressError::invalid)
}

/// The library file and its in-memory copy.
pub struct LibraryStore {
  path: PathBuf,
  state: Mutex<LibraryFile>,
  /// Memory holds a change that [`LibraryStore::update_soon`] has not
  /// written yet.
  dirty: AtomicBool,
}

/// How long [`LibraryStore::update_soon`] gathers changes into one write.
const WRITE_DELAY: Duration = Duration::from_millis(800);

impl LibraryStore {
  /// Open the file at `path`. A missing file is an empty library. A corrupt
  /// one is moved aside and reported, never silently replaced.
  pub fn open(path: PathBuf) -> Self {
    let stamp = crate::store::atomic_json::now_stamp();
    let (loaded, warning) =
      crate::store::atomic_json::load_json::<LibraryFile>(&path, &stamp).into_parts();
    if let Some(warning) = &warning {
      log::warn!("route library {}: {warning}", path.display());
    }
    Self {
      path,
      state: Mutex::new(loaded.unwrap_or_default()),
      dirty: AtomicBool::new(false),
    }
  }

  /// Read the library.
  pub fn read<R>(&self, read: impl FnOnce(&LibraryFile) -> R) -> R {
    match self.state.lock() {
      Ok(state) => read(&state),
      Err(poisoned) => read(&poisoned.into_inner()),
    }
  }

  /// Change the library and write it. The change is kept only when the
  /// write succeeds, so memory and disk never disagree.
  pub fn update<R>(
    &self,
    edit: impl FnOnce(&mut LibraryFile) -> Result<R, EgressError>,
  ) -> Result<R, EgressError> {
    let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
    let mut next = state.clone();
    let result = edit(&mut next)?;
    if next != *state {
      let bytes = serde_json::to_vec_pretty(&next)
        .map_err(|e| EgressError::storage(format!("The routes could not be encoded: {e}")))?;
      write_private(&self.path, &bytes).map_err(|e| {
        EgressError::storage(format!(
          "The routes could not be saved to {}: {e}",
          self.path.display()
        ))
      })?;
      *state = next;
      self.dirty.store(false, Ordering::Release);
    }
    Ok(result)
  }

  /// Change the library in memory now, and write it a moment later in one
  /// write with every other change made meanwhile. For check results, which
  /// a "Check all" run makes many of at once; a crash in the moment loses
  /// only them.
  pub fn update_soon(&'static self, edit: impl FnOnce(&mut LibraryFile)) {
    edit(&mut self.state.lock().unwrap_or_else(|p| p.into_inner()));
    if !self.dirty.swap(true, Ordering::AcqRel) {
      tauri::async_runtime::spawn(async move {
        tokio::time::sleep(WRITE_DELAY).await;
        self.flush();
      });
    }
  }

  /// Write a change [`LibraryStore::update_soon`] holds. For app exit too.
  pub fn flush(&self) {
    let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
    if !self.dirty.swap(false, Ordering::AcqRel) {
      return;
    }
    let written = serde_json::to_vec_pretty(&*state)
      .map_err(io::Error::other)
      .and_then(|bytes| write_private(&self.path, &bytes));
    if let Err(e) = written {
      log::warn!(
        "the route checks could not be saved to {}: {e}",
        self.path.display()
      );
    }
  }
}

/// Write `bytes` to `path` atomically, readable by the owner only on unix.
/// The previous copy is kept as `.bak` with the same permissions.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
  let parent = path.parent().unwrap_or(Path::new("."));
  fs::create_dir_all(parent)?;
  let mut temp_name = path.file_name().unwrap_or_default().to_os_string();
  temp_name.push(format!(".tmp-{}", std::process::id()));
  let temp = path.with_file_name(temp_name);
  let _ = fs::remove_file(&temp);
  {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
      use std::os::unix::fs::OpenOptionsExt;
      options.mode(0o600);
    }
    let mut file = options.open(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
  }
  if path.exists() {
    let backup = crate::store::atomic_json::backup_path(path);
    if fs::copy(path, &backup).is_ok() {
      restrict(&backup);
    }
  }
  if let Err(e) = fs::rename(&temp, path) {
    let _ = fs::remove_file(&temp);
    return Err(e);
  }
  restrict(path);
  Ok(())
}

#[cfg(unix)]
fn restrict(path: &Path) {
  use std::os::unix::fs::PermissionsExt;
  let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict(_path: &Path) {}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_route_is_due_for_a_check_when_never_or_long_ago_checked() {
    let check = |at: String| RouteCheck {
      at,
      ok: true,
      exit_ip: None,
      country: None,
      latency_ms: None,
      dns_reachable: Some(true),
      error: None,
    };
    let mut lib = LibraryFile::default();
    let id = lib.add(
      Spec::Proxy(formats::parse_proxy_line("10.0.0.1:3128", ProxyProtocol::Http).expect("line")),
      &now(),
    );
    let hour = std::time::Duration::from_secs(3600);
    assert!(lib.find(&id).expect("route").check_due(hour));
    lib.record_check(&id, &check(now()));
    let route = lib.find(&id).expect("route");
    assert!(!route.check_due(hour));
    assert_eq!(route.dns_through(), DnsThrough::Reachable);
    lib.record_check(
      &id,
      &check((chrono::Utc::now() - chrono::Duration::hours(2)).to_rfc3339()),
    );
    assert!(lib.find(&id).expect("route").check_due(hour));
  }

  #[tokio::test]
  async fn checks_recorded_soon_reach_the_disk_in_one_write() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(LIBRARY_FILE);
    let store: &'static LibraryStore = Box::leak(Box::new(LibraryStore::open(path.clone())));
    let id = store
      .update(|lib| {
        Ok(lib.add(
          Spec::Proxy(
            formats::parse_proxy_line("10.0.0.2:3128", ProxyProtocol::Http).expect("line"),
          ),
          &now(),
        ))
      })
      .expect("add");
    let written = || {
      std::fs::metadata(&path)
        .expect("file")
        .modified()
        .expect("time")
    };
    let before = written();
    for _ in 0..5 {
      store.update_soon(|lib| {
        lib.record_check(
          &id,
          &RouteCheck {
            at: now(),
            ok: false,
            exit_ip: None,
            country: None,
            latency_ms: None,
            dns_reachable: None,
            error: Some("down".into()),
          },
        );
      });
    }
    assert_eq!(written(), before, "nothing is written at once");
    store.flush();
    let reopened = LibraryStore::open(path.clone());
    assert_eq!(reopened.read(|lib| lib.history[&id].len()), 5);
    store.flush();
  }
  use serde_json::json;

  const KEY_A: &str = "yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=";
  const KEY_B: &str = "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=";
  const NOW: &str = "2026-10-24T00:00:00Z";

  fn input(value: serde_json::Value) -> ProxyInput {
    serde_json::from_value(value).expect("input")
  }

  fn wg_text() -> String {
    format!(
      "# Name = Home\n[Interface]\nPrivateKey = {KEY_A}\nAddress = 10.0.0.2/32\n\n[Peer]\nPublicKey = {KEY_B}\nEndpoint = wg.example:51820\n"
    )
  }

  fn library_with_everything() -> LibraryFile {
    let mut library = LibraryFile::default();
    library
      .save_proxy(
        &input(json!({ "link": "socks5://bob:hunter2@s.example:1080#Main" })),
        NOW,
      )
      .expect("socks");
    library
      .save_proxy(
        &input(json!({ "link": "vless://secret-uuid@v.example:443?type=ws&security=tls#Edge" })),
        NOW,
      )
      .expect("vless");
    let preview = library.preview(&wg_text(), ProxyProtocol::Http);
    library.commit(
      &wg_text(),
      &[preview.items[0].line],
      ProxyProtocol::Http,
      NOW,
    );
    library
  }

  #[test]
  fn no_serialized_entry_carries_a_secret() {
    let library = library_with_everything();
    let shown = serde_json::to_string(&library.library()).expect("json");
    for secret in ["hunter2", "secret-uuid", KEY_A, KEY_B] {
      assert!(!shown.contains(secret), "{secret} leaked: {shown}");
    }
    assert!(shown.contains("\"hasSecret\":true"), "{shown}");
    let preview = library.preview(
      "socks5://bob:hunter2@s.example:1080\nhttp://bob:hunter2@h.example:1/x\n",
      ProxyProtocol::Http,
    );
    let shown = serde_json::to_string(&preview).expect("json");
    assert!(!shown.contains("hunter2"), "{shown}");
    for proxy in &library.proxies {
      assert!(!format!("{proxy:?}").contains("hunter2"));
    }
  }

  #[test]
  fn a_preview_marks_duplicates_and_a_commit_skips_them() {
    let mut library = library_with_everything();
    let socks_id = library.proxies[0].id.clone();
    let text = "socks5://bob:other@S.example:1080#Again\n1.2.3.4:8080\nnonsense\n";
    let preview = library.preview(text, ProxyProtocol::Http);
    assert_eq!(
      preview.items[0].duplicate_of.as_deref(),
      Some(socks_id.as_str())
    );
    assert_eq!(preview.items[1].duplicate_of, None);
    assert!(!preview.items[2].ok);
    let result = library.commit(text, &[1, 2, 3, 9], ProxyProtocol::Http, NOW);
    assert_eq!(result.added, 1);
    assert_eq!(result.skipped, 3);
    assert_eq!(library.proxies.len(), 3);
    let again = library.commit(text, &[2], ProxyProtocol::Http, NOW);
    assert_eq!((again.added, again.skipped), (0, 1));
  }

  #[test]
  fn a_commit_saves_only_the_requested_lines() {
    let mut library = LibraryFile::default();
    let result = library.commit(
      "1.1.1.1:1\n2.2.2.2:2\n3.3.3.3:3\n",
      &[2],
      ProxyProtocol::Socks5,
      NOW,
    );
    assert_eq!(result.added, 1);
    assert_eq!(library.proxies[0].host, "2.2.2.2");
    assert_eq!(library.proxies[0].protocol, ProxyProtocol::Socks5);
  }

  #[test]
  fn an_update_keeps_an_omitted_password_and_clears_a_null_one() {
    let mut library = LibraryFile::default();
    let (saved, _) = library
      .save_proxy(
        &input(json!({ "protocol": "http", "host": "h.example", "port": 8080, "username": "bob", "password": "hunter2" })),
        NOW,
      )
      .expect("save");
    let (renamed, changed) = library
      .save_proxy(&input(json!({ "id": saved.id, "name": "Office" })), NOW)
      .expect("rename");
    assert!(!changed);
    assert_eq!(renamed.name, "Office");
    assert_eq!(library.proxies[0].password.as_deref(), Some("hunter2"));
    let (_, changed) = library
      .save_proxy(
        &input(json!({ "id": saved.id, "password": null, "username": null })),
        NOW,
      )
      .expect("clear");
    assert!(changed);
    assert_eq!(library.proxies[0].password, None);
    assert!(!library.proxies[0].entry().has_secret);
  }

  #[test]
  fn saving_the_same_proxy_twice_is_refused() {
    let mut library = LibraryFile::default();
    library
      .save_proxy(&input(json!({ "link": "h.example:1" })), NOW)
      .expect("first");
    let error = library
      .save_proxy(&input(json!({ "link": "http://h.example:1" })), NOW)
      .expect_err("second");
    assert_eq!(error.kind, EgressErrorKind::Invalid);
  }

  #[test]
  fn a_route_in_use_cannot_be_deleted_and_the_refusal_names_the_devices() {
    let mut library = library_with_everything();
    let id = library.proxies[0].id.clone();
    library.assignments.insert("d1".into(), id.clone());
    library.assignments.insert("d2".into(), id.clone());
    let error = library
      .delete(&id, |device| format!("Phone {device}"))
      .expect_err("assigned");
    assert_eq!(error.kind, EgressErrorKind::Assigned);
    assert!(
      error.message.contains("Phone d1 and Phone d2 use"),
      "{}",
      error.message
    );
    library.assignments.clear();
    library.record_check(
      &id,
      &RouteCheck {
        at: NOW.into(),
        ok: true,
        exit_ip: None,
        country: None,
        latency_ms: None,
        dns_reachable: None,
        error: None,
      },
    );
    library.delete(&id, |d| d.to_string()).expect("delete");
    assert!(library.find(&id).is_none());
    assert!(!library.history.contains_key(&id));
  }

  #[test]
  fn history_keeps_the_newest_twenty() {
    let mut library = library_with_everything();
    let id = library.vpns[0].id.clone();
    for n in 0..25 {
      library.record_check(
        &id,
        &RouteCheck {
          at: format!("{n}"),
          ok: true,
          exit_ip: None,
          country: None,
          latency_ms: Some(n),
          dns_reachable: Some(true),
          error: None,
        },
      );
    }
    let history = &library.history[&id];
    assert_eq!(history.len(), HISTORY_LIMIT);
    assert_eq!(history[0].at, "24");
    assert_eq!(
      library.vpns[0].last_check.as_ref().map(|c| c.at.as_str()),
      Some("24")
    );
  }

  #[test]
  fn the_json_export_imports_into_an_empty_library_unchanged() {
    let library = library_with_everything();
    let text = library.export(None, ExportFormat::Json).expect("export");
    assert!(text.contains("hunter2"), "an export holds the secrets");
    let mut fresh = LibraryFile::default();
    let preview = fresh.preview(&text, ProxyProtocol::Http);
    let lines: Vec<usize> = preview.items.iter().map(|item| item.line).collect();
    let result = fresh.commit(&text, &lines, ProxyProtocol::Http, NOW);
    assert_eq!(result.added, 3);
    for (a, b) in library.proxies.iter().zip(&fresh.proxies) {
      assert_eq!(a.upstream(), b.upstream());
      assert_eq!(a.name, b.name);
    }
    assert!(library.vpns[0].config == fresh.vpns[0].config);
    assert_eq!(fresh.vpns[0].name, "Home");
  }

  #[test]
  fn exporting_an_unknown_id_is_refused() {
    let library = library_with_everything();
    let error = library
      .export(Some(&["nope".to_string()]), ExportFormat::Txt)
      .expect_err("unknown");
    assert_eq!(error.kind, EgressErrorKind::NotFound);
  }

  #[test]
  fn the_file_is_owner_only_and_reopens_with_its_secrets() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join(LIBRARY_FILE);
    let store = LibraryStore::open(path.clone());
    store
      .update(|library| {
        library.save_proxy(&input(json!({ "link": "bob:hunter2@h.example:1" })), NOW)
      })
      .expect("save");
    store
      .update(|library| library.save_proxy(&input(json!({ "link": "h2.example:2" })), NOW))
      .expect("save again");
    #[cfg(unix)]
    {
      use std::os::unix::fs::PermissionsExt;
      for file in [path.clone(), crate::store::atomic_json::backup_path(&path)] {
        let mode = fs::metadata(&file).expect("meta").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", file.display());
      }
    }
    let reopened = LibraryStore::open(path);
    reopened.read(|library| {
      assert_eq!(library.proxies.len(), 2);
      assert_eq!(library.proxies[0].password.as_deref(), Some("hunter2"));
    });
  }

  #[test]
  fn a_failed_edit_changes_nothing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = LibraryStore::open(dir.path().join(LIBRARY_FILE));
    let result: Result<(), EgressError> = store.update(|library| {
      library.assignments.insert("d".into(), "r".into());
      Err(EgressError::invalid("no"))
    });
    assert!(result.is_err());
    store.read(|library| assert!(library.assignments.is_empty()));
    assert!(!dir.path().join(LIBRARY_FILE).exists());
  }

  #[test]
  fn each_protocol_becomes_the_matching_upstream() {
    let mut library = LibraryFile::default();
    for link in [
      "https://u:p@h.example:443",
      "socks4://ident@h.example:1080",
      &format!(
        "ss://{}@ss.example:8388",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, "aes-256-gcm:pw")
      ),
      "trojan://pw@t.example:443#T",
    ] {
      library
        .save_proxy(&input(json!({ "link": link })), NOW)
        .expect(link);
    }
    let upstreams: Vec<Upstream> = library.proxies.iter().map(StoredProxy::upstream).collect();
    assert!(matches!(&upstreams[0], Upstream::Http { tls: true, .. }));
    assert!(matches!(&upstreams[1], Upstream::Socks4 { user_id: Some(id), .. } if id == "ident"));
    assert!(
      matches!(&upstreams[2], Upstream::Shadowsocks { method, password, .. } if method == "aes-256-gcm" && password == "pw")
    );
    assert!(matches!(&upstreams[3], Upstream::Xray { link } if link.starts_with("trojan://")));
    assert!(library.needs_core());
  }
}
