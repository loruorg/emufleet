//! Native parser and client for Google's Android SDK repository XML manifests.
//!
//! Replaces the `sdkmanager --list` shellout. The manifest format is documented
//! at <https://android.googlesource.com/platform/tools/base/+/refs/heads/mirror-goog-studio-master-dev/repository/>
//! and served live at:
//! - `https://dl.google.com/android/repository/repository2-3.xml` (main SDK)
//! - `https://dl.google.com/android/repository/sys-img/{dir}/sys-img2-3.xml`
//!   (system images; the directory is **not** always the package's tag — see
//!   [`crate::sdk::tags`])
//!
//! Each `<remotePackage>` element describes one installable artifact. The same
//! `path` can appear multiple times across release channels (channel-0 = stable,
//! channel-1 = beta, channel-2 = dev, channel-3 = canary); we filter to stable
//! and pick the highest revision per path.
//!
//! Manifests are revalidated with `ETag`/`If-Modified-Since` against an on-disk
//! cache, so a refresh that finds nothing changed costs eleven conditional
//! requests and no XML body at all instead of ~1.25 MB.

use crate::paths;
use crate::sdk::licenses::License;
use crate::sdk::tags;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use url::Url;

const MAIN_MANIFEST: &str = "https://dl.google.com/android/repository/repository2-3.xml";

/// Stable channel id used by the Android SDK manifest. Beta/dev/canary
/// channels emit `<channelRef ref="channel-{1,2,3}"/>` instead.
pub const STABLE_CHANNEL: &str = "channel-0";

/// Attempts for any one network operation, the first included.
pub const MAX_ATTEMPTS: u32 = 3;
/// First backoff step; doubled per retry.
const BACKOFF_BASE: Duration = Duration::from_millis(500);
/// Ceiling on a single backoff step.
const BACKOFF_CAP: Duration = Duration::from_secs(8);
/// Deadline for `send()` — connecting, sending, and receiving the response
/// head. `connect_timeout` alone does not cover a captive portal that accepts
/// the connection and then never answers.
const SEND_DEADLINE: Duration = Duration::from_secs(45);
/// Deadline for reading a whole manifest body. Manifests are ~150 KB.
const BODY_DEADLINE: Duration = Duration::from_secs(60);
/// Per-read deadline applied by reqwest itself.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize)]
pub struct Package {
  /// `;`-separated package id, e.g. `system-images;android-34;google_apis;arm64-v8a`.
  pub path: String,
  pub display_name: String,
  pub channel_id: String,
  pub revision: Revision,
  /// Licence id from `<uses-license ref="…"/>`, when the package declares one.
  pub license_id: Option<String>,
  pub archives: Vec<Archive>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct Revision {
  pub major: u32,
  pub minor: u32,
  pub micro: u32,
}

impl std::fmt::Display for Revision {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(f, "{}.{}.{}", self.major, self.minor, self.micro)
  }
}

impl Revision {
  /// Parse the `Pkg.Revision` value written into `source.properties`.
  /// Missing components default to zero, matching the manifest's own shape.
  pub fn parse(value: &str) -> Option<Self> {
    let value = value.trim();
    if value.is_empty() {
      return None;
    }
    let mut parts = value.split('.');
    let major = parts.next()?.trim().parse().ok()?;
    let minor = parts
      .next()
      .map_or(Some(0), |p| p.trim().parse().ok())
      .unwrap_or(0);
    let micro = parts
      .next()
      .map_or(Some(0), |p| p.trim().parse().ok())
      .unwrap_or(0);
    Some(Self {
      major,
      minor,
      micro,
    })
  }
}

#[derive(Debug, Clone, Serialize)]
pub struct Archive {
  /// Absolute archive URL. Resolved during parsing against the manifest's base URL.
  pub url: String,
  pub size: u64,
  pub checksum: String,
  pub checksum_type: ChecksumKind,
  pub host_os: Option<HostOs>,
  pub host_arch: Option<HostArch>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ChecksumKind {
  Sha1,
  Sha256,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HostOs {
  Linux,
  Macos,
  Windows,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HostArch {
  X64,
  Aarch64,
}

impl HostOs {
  pub fn current() -> Self {
    #[cfg(target_os = "macos")]
    {
      Self::Macos
    }
    #[cfg(target_os = "windows")]
    {
      Self::Windows
    }
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
      Self::Linux
    }
  }

  pub fn from_manifest(value: &str) -> Option<Self> {
    match value.trim().to_lowercase().as_str() {
      "linux" => Some(Self::Linux),
      "macosx" | "macos" | "darwin" => Some(Self::Macos),
      "windows" | "win" => Some(Self::Windows),
      _ => None,
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::Linux => "Linux",
      Self::Macos => "macOS",
      Self::Windows => "Windows",
    }
  }
}

impl HostArch {
  pub fn current() -> Self {
    #[cfg(target_arch = "aarch64")]
    {
      Self::Aarch64
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
      Self::X64
    }
  }

  pub fn from_manifest(value: &str) -> Option<Self> {
    match value.trim().to_lowercase().as_str() {
      "x64" | "x86_64" => Some(Self::X64),
      "aarch64" | "arm64" => Some(Self::Aarch64),
      _ => None,
    }
  }

  pub fn label(self) -> &'static str {
    match self {
      Self::X64 => "x86-64",
      Self::Aarch64 => "arm64",
    }
  }
}

impl ChecksumKind {
  fn from_manifest(value: &str) -> Option<Self> {
    match value.trim().to_lowercase().as_str() {
      "sha1" | "sha-1" => Some(Self::Sha1),
      "sha-256" | "sha256" => Some(Self::Sha256),
      _ => None,
    }
  }
}

impl Archive {
  /// True if this archive's `<host-os>`/`<host-arch>` filter matches the host,
  /// or if the filter is absent (system images are host-agnostic and emit no filter).
  pub fn matches_host(&self, os: HostOs, arch: HostArch) -> bool {
    self.host_os.is_none_or(|h| h == os) && self.host_arch.is_none_or(|a| a == arch)
  }
}

impl Package {
  /// Pick the archive that matches the current host, preferring a more-specific
  /// match (both OS and arch specified) over a wildcard.
  pub fn archive_for_host(&self, os: HostOs, arch: HostArch) -> Option<&Archive> {
    let mut best: Option<(&Archive, u8)> = None;
    for arc in &self.archives {
      if !arc.matches_host(os, arch) {
        continue;
      }
      let specificity = u8::from(arc.host_os.is_some()) + u8::from(arc.host_arch.is_some());
      match best {
        None => best = Some((arc, specificity)),
        Some((_, s)) if specificity > s => best = Some((arc, specificity)),
        _ => {}
      }
    }
    best.map(|(arc, _)| arc)
  }

  /// True when the manifest lists an archive for `os` regardless of arch.
  pub fn has_archive_for_os(&self, os: HostOs) -> bool {
    self.archives.iter().any(|a| a.host_os == Some(os))
  }

  /// Architectures the manifest explicitly names for `os`.
  pub fn archs_for_os(&self, os: HostOs) -> Vec<HostArch> {
    let mut out: Vec<HostArch> = Vec::new();
    for arc in &self.archives {
      if arc.host_os == Some(os)
        && let Some(arch) = arc.host_arch
        && !out.contains(&arch)
      {
        out.push(arch);
      }
    }
    out
  }
}

/// A parsed manifest: its packages plus the licence bodies it defines.
#[derive(Debug, Clone, Default)]
pub struct Manifest {
  pub packages: Vec<Package>,
  pub licenses: Vec<License>,
}

impl Manifest {
  /// Map of package path to the licence id it references.
  pub fn uses_license(&self) -> BTreeMap<String, String> {
    self
      .packages
      .iter()
      .filter_map(|p| p.license_id.clone().map(|id| (p.path.clone(), id)))
      .collect()
  }

  /// Keep only stable-channel packages, highest revision per path.
  pub fn into_stable(mut self) -> Self {
    self.packages = select_stable(self.packages);
    self
  }
}

fn local_name(name: &str) -> String {
  name
    .rsplit_once(':')
    .map_or(name.to_string(), |(_, local)| local.to_string())
}

fn attr_value(tag: &BytesStart, key: &str) -> Option<String> {
  for a in tag.attributes().with_checks(false).flatten() {
    if a.key.as_ref() == key {
      return Some(a.value.into_owned());
    }
  }
  None
}

/// Resolve XML escapes. The manifest is ASCII and currently carries no
/// entities inside a licence body, but a `&amp;` appearing there later must not
/// silently change the licence hash, so decode rather than assume.
fn unescaped(raw: &str) -> String {
  quick_xml::escape::unescape(raw).map_or_else(|_| raw.to_string(), |cow| cow.into_owned())
}

/// Parse a repository manifest into its packages and licence bodies.
///
/// `base_url` is used to resolve each archive's relative `<url>` element into
/// an absolute URL. Pass the manifest's own URL.
///
/// Text is read **untrimmed**, because the SHA-1 the Android tooling stores in
/// `licenses/<id>` covers the licence body byte-for-byte, trailing newline
/// included. Scalar fields are trimmed individually instead.
pub fn parse_manifest(xml: &str, base_url: &str) -> Result<Manifest, String> {
  let mut reader = Reader::from_str(xml);
  // Deliberately NOT trim_text(true): see the note above.
  reader.config_mut().trim_text(false);

  let base = Url::parse(base_url).map_err(|e| format!("base url parse: {e}"))?;

  let mut packages: Vec<Package> = Vec::new();
  let mut licenses: Vec<License> = Vec::new();
  let mut path_stack: Vec<String> = Vec::new();
  let mut cur_pkg: Option<Package> = None;
  let mut cur_archive: Option<Archive> = None;
  let mut cur_checksum_kind: Option<ChecksumKind> = None;
  let mut cur_license: Option<License> = None;
  let mut in_complete = false;

  loop {
    match reader.read_event() {
      Err(e) => {
        return Err(format!(
          "xml parse error at byte {}: {e}",
          reader.buffer_position()
        ));
      }
      Ok(Event::Eof) => break,
      Ok(Event::Start(e)) => {
        let name = local_name(e.name().as_ref());
        match name.as_str() {
          "remotePackage" | "localPackage" => {
            let path = attr_value(&e, "path").unwrap_or_default();
            cur_pkg = Some(Package {
              path,
              display_name: String::new(),
              channel_id: String::new(),
              revision: Revision::default(),
              license_id: None,
              archives: Vec::new(),
            });
          }
          "archive" => {
            cur_archive = Some(Archive {
              url: String::new(),
              size: 0,
              checksum: String::new(),
              checksum_type: ChecksumKind::Sha1,
              host_os: None,
              host_arch: None,
            });
          }
          "complete" => in_complete = true,
          "checksum" => {
            cur_checksum_kind = attr_value(&e, "type")
              .as_deref()
              .and_then(ChecksumKind::from_manifest);
          }
          "license" => {
            cur_license = Some(License {
              id: attr_value(&e, "id").unwrap_or_default(),
              license_type: attr_value(&e, "type").unwrap_or_else(|| "text".to_string()),
              text: String::new(),
            });
          }
          _ => {}
        }
        path_stack.push(name);
      }
      Ok(Event::Empty(e)) => {
        let name = local_name(e.name().as_ref());
        match name.as_str() {
          "channelRef" => {
            if let Some(pkg) = cur_pkg.as_mut()
              && let Some(ch) = attr_value(&e, "ref")
            {
              pkg.channel_id = ch;
            }
          }
          "uses-license" => {
            if let Some(pkg) = cur_pkg.as_mut()
              && let Some(id) = attr_value(&e, "ref")
              && !id.is_empty()
            {
              pkg.license_id = Some(id);
            }
          }
          _ => {}
        }
      }
      // An entity reference inside a licence body arrives as its own event in
      // quick-xml 0.42; fold it back into the text so the hash stays exact.
      Ok(Event::GeneralRef(reference)) => {
        if let Some(license) = cur_license.as_mut() {
          match reference.resolve_char_ref() {
            Ok(Some(c)) => license.text.push(c),
            _ => {
              let name: &str = &reference;
              license.text.push_str(&unescaped(&format!("&{name};")));
            }
          }
        }
      }
      Ok(Event::CData(data)) => {
        // CDATA is literal by definition: no unescaping, straight through.
        if let Some(license) = cur_license.as_mut() {
          let literal: &str = &data;
          license.text.push_str(literal);
        }
      }
      Ok(Event::Text(t)) => {
        let raw: &str = &t;
        // Licence bodies are captured verbatim, before any trimming.
        if let Some(license) = cur_license.as_mut() {
          license.text.push_str(&unescaped(raw));
          continue;
        }
        let text = unescaped(raw).trim().to_string();
        if text.is_empty() {
          continue;
        }
        let parent = path_stack.last().map(String::as_str).unwrap_or("");
        let grand = path_stack
          .iter()
          .rev()
          .nth(1)
          .map(String::as_str)
          .unwrap_or("");

        match (grand, parent) {
          ("remotePackage" | "localPackage", "display-name") => {
            if let Some(pkg) = cur_pkg.as_mut() {
              pkg.display_name = text;
            }
          }
          ("revision", "major") => {
            if let Some(pkg) = cur_pkg.as_mut() {
              pkg.revision.major = text.parse().unwrap_or(0);
            }
          }
          ("revision", "minor") => {
            if let Some(pkg) = cur_pkg.as_mut() {
              pkg.revision.minor = text.parse().unwrap_or(0);
            }
          }
          ("revision", "micro") => {
            if let Some(pkg) = cur_pkg.as_mut() {
              pkg.revision.micro = text.parse().unwrap_or(0);
            }
          }
          ("complete", "url") if in_complete => {
            if let Some(arc) = cur_archive.as_mut() {
              arc.url = base.join(&text).map(|u| u.into()).unwrap_or(text);
            }
          }
          ("complete", "size") if in_complete => {
            if let Some(arc) = cur_archive.as_mut() {
              arc.size = text.parse().unwrap_or(0);
            }
          }
          ("complete", "checksum") if in_complete => {
            if let Some(arc) = cur_archive.as_mut() {
              arc.checksum = text;
              if let Some(kind) = cur_checksum_kind.take() {
                arc.checksum_type = kind;
              }
            }
          }
          ("archive", "host-os") => {
            if let Some(arc) = cur_archive.as_mut() {
              arc.host_os = HostOs::from_manifest(&text);
            }
          }
          ("archive", "host-arch") => {
            if let Some(arc) = cur_archive.as_mut() {
              arc.host_arch = HostArch::from_manifest(&text);
            }
          }
          _ => {}
        }
      }
      Ok(Event::End(e)) => {
        path_stack.pop();
        let name = local_name(e.name().as_ref());
        match name.as_str() {
          "remotePackage" | "localPackage" => {
            if let Some(pkg) = cur_pkg.take()
              && (!pkg.archives.is_empty() || !pkg.path.is_empty())
            {
              packages.push(pkg);
            }
          }
          "archive" => {
            if let Some(arc) = cur_archive.take()
              && let Some(pkg) = cur_pkg.as_mut()
              && !arc.url.is_empty()
            {
              pkg.archives.push(arc);
            }
          }
          "complete" => in_complete = false,
          "license" => {
            if let Some(license) = cur_license.take()
              && !license.id.is_empty()
            {
              licenses.push(license);
            }
          }
          _ => {}
        }
      }
      _ => {}
    }
  }

  Ok(Manifest { packages, licenses })
}

/// Keep only packages on the stable channel. For duplicate `path`s, keep the
/// one with the highest revision.
pub fn select_stable(packages: Vec<Package>) -> Vec<Package> {
  let mut by_path: HashMap<String, Package> = HashMap::new();
  for pkg in packages {
    if pkg.channel_id != STABLE_CHANNEL {
      continue;
    }
    by_path
      .entry(pkg.path.clone())
      .and_modify(|existing| {
        if pkg.revision > existing.revision {
          *existing = pkg.clone();
        }
      })
      .or_insert(pkg);
  }
  let mut out: Vec<Package> = by_path.into_values().collect();
  out.sort_by(|a, b| a.path.cmp(&b.path));
  out
}

// ---------------------------------------------------------------------------
// Networking
// ---------------------------------------------------------------------------

/// Whether a failed attempt is worth repeating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchError {
  /// A 404 or a malformed response: retrying cannot help.
  Permanent(String),
  /// A reset, a stall, a DNS blip or a 5xx: worth another attempt.
  Transient(String),
}

impl FetchError {
  pub fn message(&self) -> &str {
    match self {
      Self::Permanent(m) | Self::Transient(m) => m,
    }
  }

  pub fn is_transient(&self) -> bool {
    matches!(self, Self::Transient(_))
  }
}

impl std::fmt::Display for FetchError {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    f.write_str(self.message())
  }
}

/// Backoff before the retry that follows `attempt` (1-based), or `None` when
/// `attempt` was the last one allowed.
pub fn retry_delay(attempt: u32) -> Option<Duration> {
  if attempt == 0 || attempt >= MAX_ATTEMPTS {
    return None;
  }
  let factor = 1u32 << (attempt - 1);
  Some(BACKOFF_CAP.min(BACKOFF_BASE * factor))
}

/// Classify an HTTP status. 408/425/429 and every 5xx are worth retrying.
pub fn status_is_transient(status: u16) -> bool {
  matches!(status, 408 | 425 | 429) || (500..600).contains(&status)
}

/// Run `op` up to [`MAX_ATTEMPTS`] times with exponential backoff, stopping
/// early on a permanent failure.
async fn with_retry<T, F, Fut>(what: &str, mut op: F) -> Result<T, String>
where
  F: FnMut(u32) -> Fut,
  Fut: Future<Output = Result<T, FetchError>>,
{
  let mut attempt = 1;
  loop {
    match op(attempt).await {
      Ok(value) => return Ok(value),
      Err(error) if !error.is_transient() => return Err(error.message().to_string()),
      Err(error) => match retry_delay(attempt) {
        Some(delay) => {
          log::warn!(
            "{what} attempt {attempt}/{MAX_ATTEMPTS} failed ({error}); retrying in {delay:?}"
          );
          tokio::time::sleep(delay).await;
          attempt += 1;
        }
        None => {
          return Err(format!(
            "{what} failed after {MAX_ATTEMPTS} attempts: {error}"
          ));
        }
      },
    }
  }
}

static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();

/// The process-wide HTTP client. Built once so connections and TLS sessions are
/// pooled across manifest refreshes and downloads instead of being torn down
/// and rebuilt on every call.
pub fn http_client() -> Result<reqwest::Client, String> {
  CLIENT
    .get_or_init(|| {
      reqwest::Client::builder()
        .user_agent(concat!("EmuFleet/", env!("CARGO_PKG_VERSION")))
        .tcp_keepalive(Some(Duration::from_secs(30)))
        .connect_timeout(CONNECT_TIMEOUT)
        .read_timeout(READ_TIMEOUT)
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .map_err(|e| format!("http client: {e}"))
    })
    .clone()
}

/// Cached validators for one manifest URL.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct CacheMeta {
  url: String,
  etag: Option<String>,
  last_modified: Option<String>,
}

fn cache_dir() -> PathBuf {
  paths::cache_dir().join("manifests")
}

/// Stable, filesystem-safe cache slug for a URL. The readable prefix keeps the
/// cache directory inspectable; the digest suffix keeps it collision-free.
fn cache_slug(url: &str) -> String {
  use sha1::{Digest, Sha1};
  use std::fmt::Write;
  let mut readable: String = url
    .rsplit('/')
    .take(2)
    .collect::<Vec<_>>()
    .join("-")
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
        c
      } else {
        '_'
      }
    })
    .collect();
  readable.truncate(48);
  let digest = Sha1::digest(url.as_bytes());
  let mut suffix = String::new();
  for byte in digest.iter().take(6) {
    let _ = write!(&mut suffix, "{byte:02x}");
  }
  format!("{readable}-{suffix}")
}

fn cache_body_path(url: &str) -> PathBuf {
  cache_dir().join(format!("{}.xml", cache_slug(url)))
}

fn cache_meta_path(url: &str) -> PathBuf {
  cache_dir().join(format!("{}.json", cache_slug(url)))
}

fn read_cache_meta(url: &str) -> Option<CacheMeta> {
  let meta: CacheMeta =
    serde_json::from_str(&fs::read_to_string(cache_meta_path(url)).ok()?).ok()?;
  // A slug collision, however unlikely, must never serve the wrong body.
  (meta.url == url).then_some(meta)
}

fn read_cache_body(url: &str) -> Option<String> {
  fs::read_to_string(cache_body_path(url)).ok()
}

fn write_cache(url: &str, body: &str, etag: Option<String>, last_modified: Option<String>) {
  let dir = cache_dir();
  if let Err(error) = fs::create_dir_all(&dir) {
    log::debug!("manifest cache unusable ({}): {error}", dir.display());
    return;
  }
  if let Err(error) = fs::write(cache_body_path(url), body) {
    log::debug!("manifest cache write failed: {error}");
    return;
  }
  let meta = CacheMeta {
    url: url.to_string(),
    etag,
    last_modified,
  };
  if let Ok(json) = serde_json::to_string(&meta)
    && let Err(error) = fs::write(cache_meta_path(url), json)
  {
    log::debug!("manifest cache meta write failed: {error}");
  }
}

fn header_string(
  headers: &reqwest::header::HeaderMap,
  name: reqwest::header::HeaderName,
) -> Option<String> {
  headers
    .get(name)
    .and_then(|v| v.to_str().ok())
    .map(str::to_string)
}

/// How a manifest body was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManifestSource {
  /// Downloaded fresh.
  Network,
  /// Server answered 304; the cached body is current.
  NotModified,
  /// The network could not be reached and a previously cached body was used.
  StaleCache,
}

/// Fetch a manifest body, revalidating an on-disk cache with
/// `If-None-Match`/`If-Modified-Since`.
///
/// Retries transient failures. When every attempt fails but a cached body
/// exists, the cached body is returned as [`ManifestSource::StaleCache`] rather
/// than failing outright — an offline user keeps a working catalogue.
pub async fn fetch_manifest_body(url: &str) -> Result<(String, ManifestSource), String> {
  let cached_meta = read_cache_meta(url);
  let has_cached_body = cache_body_path(url).exists();

  let outcome = with_retry(&format!("fetch {url}"), |_attempt| {
    let url = url.to_string();
    let meta = cached_meta.clone();
    async move {
      let client = http_client().map_err(FetchError::Permanent)?;
      let mut request = client.get(&url);
      if has_cached_body {
        if let Some(etag) = meta.as_ref().and_then(|m| m.etag.clone()) {
          request = request.header(reqwest::header::IF_NONE_MATCH, etag);
        }
        if let Some(modified) = meta.as_ref().and_then(|m| m.last_modified.clone()) {
          request = request.header(reqwest::header::IF_MODIFIED_SINCE, modified);
        }
      }

      let response = tokio::time::timeout(SEND_DEADLINE, request.send())
        .await
        .map_err(|_| FetchError::Transient(format!("no response within {SEND_DEADLINE:?}")))?
        .map_err(|e| FetchError::Transient(format!("{e}")))?;

      let status = response.status();
      if status.as_u16() == 304 {
        return Ok((None, ManifestSource::NotModified));
      }
      if !status.is_success() {
        let message = format!("HTTP {status}");
        return Err(if status_is_transient(status.as_u16()) {
          FetchError::Transient(message)
        } else {
          FetchError::Permanent(message)
        });
      }

      let etag = header_string(response.headers(), reqwest::header::ETAG);
      let last_modified = header_string(response.headers(), reqwest::header::LAST_MODIFIED);
      let body = tokio::time::timeout(BODY_DEADLINE, response.text())
        .await
        .map_err(|_| FetchError::Transient(format!("body stalled past {BODY_DEADLINE:?}")))?
        .map_err(|e| FetchError::Transient(format!("read body: {e}")))?;
      Ok((Some((body, etag, last_modified)), ManifestSource::Network))
    }
  })
  .await;

  match outcome {
    Ok((Some((body, etag, last_modified)), source)) => {
      write_cache(url, &body, etag, last_modified);
      Ok((body, source))
    }
    Ok((None, _)) => match read_cache_body(url) {
      Some(body) => Ok((body, ManifestSource::NotModified)),
      // The server says "unchanged" but our body vanished under us. Ask again
      // unconditionally rather than reporting an empty catalogue.
      None => {
        log::warn!("{url}: 304 with no cached body; refetching unconditionally");
        let _ = fs::remove_file(cache_meta_path(url));
        Box::pin(fetch_manifest_body(url)).await
      }
    },
    Err(error) => match read_cache_body(url) {
      Some(body) => {
        log::warn!("{url}: {error}; serving cached manifest");
        Ok((body, ManifestSource::StaleCache))
      }
      None => Err(error),
    },
  }
}

async fn fetch_and_parse(url: &str) -> Result<(Manifest, ManifestSource), String> {
  let (xml, source) = fetch_manifest_body(url).await?;
  let manifest = parse_manifest(&xml, url)?;
  Ok((manifest.into_stable(), source))
}

/// The last cached copy of the manifest that serves `path_tag`, parsed, with
/// no network round trip. `None` when nothing was cached yet.
///
/// For decisions that must be instant, such as naming the rows a bootstrap is
/// about to fill before its own fetch has returned.
pub fn cached_manifest_for_tag(path_tag: &str) -> Option<Manifest> {
  let url = tags::manifest_url(tags::manifest_dir_for_path_tag(path_tag)?);
  read_cache_meta(&url)?;
  let body = read_cache_body(&url)?;
  parse_manifest(&body, &url).ok().map(Manifest::into_stable)
}

/// Fetch and parse the main `repository2-3.xml` (platform-tools, emulator, …).
pub async fn fetch_main_manifest() -> Result<Manifest, String> {
  let (manifest, source) = fetch_and_parse(MAIN_MANIFEST).await?;
  log::debug!(
    "main manifest: {} packages, {} licences ({source:?})",
    manifest.packages.len(),
    manifest.licenses.len()
  );
  Ok(manifest)
}

/// Fetch and parse one system-image manifest **directory** (e.g. `google_apis`,
/// which also serves the `google_apis_ps16k` tag).
pub async fn fetch_system_image_manifest(manifest_dir: &str) -> Result<Manifest, String> {
  Ok(fetch_and_parse(&tags::manifest_url(manifest_dir)).await?.0)
}

/// Fetch the manifest that serves `path_tag`, resolved through the tag table.
///
/// This is the fix for the six families that were listed but uninstallable:
/// deriving the URL from the tag segment produced a 404 for `default`,
/// `android-wear-signed`, `google_apis_ps16k`, `google_apis_playstore_ps16k`,
/// `google-tv-ps16k`, `google-xr` and `android-automotive-playstore`.
pub async fn fetch_manifest_for_tag(path_tag: &str) -> Result<Manifest, String> {
  let dir = tags::manifest_dir_for_path_tag(path_tag)
    .ok_or_else(|| format!("unknown system-image tag: {path_tag}"))?;
  fetch_system_image_manifest(dir).await
}

/// One manifest directory that could not be fetched.
#[derive(Debug, Clone, Serialize)]
pub struct ManifestFailure {
  pub manifest_dir: String,
  /// The package tags this directory would have supplied.
  pub path_tags: Vec<String>,
  pub error: String,
}

/// Everything the system-image manifests yielded, plus what failed.
#[derive(Debug, Clone, Default)]
pub struct SystemImageCatalog {
  pub packages: Vec<Package>,
  pub licenses: Vec<License>,
  pub failures: Vec<ManifestFailure>,
  /// Directories that answered, whether from the network or a cache.
  pub reached: usize,
  /// Directories that were attempted.
  pub attempted: usize,
}

impl SystemImageCatalog {
  /// True when not a single manifest could be read. That is a connectivity
  /// failure, not an empty catalogue, and must be reported as such.
  pub fn totally_unreachable(&self) -> bool {
    self.attempted > 0 && self.reached == 0
  }

  /// A single sentence naming what failed, for the UI.
  pub fn failure_summary(&self) -> Option<String> {
    if self.failures.is_empty() {
      return None;
    }
    let first = self.failures.first()?;
    if self.totally_unreachable() {
      return Some(format!(
        "Could not reach the Android SDK repository ({} of {} manifests failed). {}: {}",
        self.failures.len(),
        self.attempted,
        first.manifest_dir,
        first.error
      ));
    }
    Some(format!(
      "{} of {} system-image manifests could not be refreshed ({}: {}); showing the rest.",
      self.failures.len(),
      self.attempted,
      first.manifest_dir,
      first.error
    ))
  }

  /// Map of package path to the licence id it references.
  pub fn uses_license(&self) -> BTreeMap<String, String> {
    self
      .packages
      .iter()
      .filter_map(|p| p.license_id.clone().map(|id| (p.path.clone(), id)))
      .collect()
  }
}

/// Fetch every distinct system-image manifest concurrently.
///
/// One failing directory no longer drags the others down and no longer
/// disappears into a log line: it is reported in
/// [`SystemImageCatalog::failures`] so the caller can tell an empty catalogue
/// apart from an unreachable repository.
pub async fn fetch_all_system_image_manifests() -> SystemImageCatalog {
  let dirs = tags::manifest_dirs();
  let mut handles = Vec::with_capacity(dirs.len());
  for dir in &dirs {
    let dir = (*dir).to_string();
    handles.push(tokio::spawn(async move {
      let result = fetch_system_image_manifest(&dir).await;
      (dir, result)
    }));
  }

  let mut catalog = SystemImageCatalog {
    attempted: dirs.len(),
    ..SystemImageCatalog::default()
  };
  let mut seen_license_ids: Vec<String> = Vec::new();

  for outcome in futures_util::future::join_all(handles).await {
    let (dir, result) = match outcome {
      Ok(pair) => pair,
      Err(error) => {
        log::warn!("sys-img manifest task panicked or was cancelled: {error}");
        catalog.failures.push(ManifestFailure {
          manifest_dir: "<task>".to_string(),
          path_tags: Vec::new(),
          error: error.to_string(),
        });
        continue;
      }
    };
    match result {
      Ok(manifest) => {
        catalog.reached += 1;
        log::debug!("sys-img {dir}: {} packages", manifest.packages.len());
        for license in manifest.licenses {
          if !seen_license_ids.contains(&license.id) {
            seen_license_ids.push(license.id.clone());
            catalog.licenses.push(license);
          }
        }
        catalog.packages.extend(manifest.packages);
      }
      Err(error) => {
        log::warn!("sys-img {dir} fetch failed: {error}");
        catalog.failures.push(ManifestFailure {
          path_tags: tags::path_tags_in(&dir)
            .into_iter()
            .map(str::to_string)
            .collect(),
          manifest_dir: dir,
          error,
        });
      }
    }
  }
  catalog
}

// ---------------------------------------------------------------------------
// Host preflight
// ---------------------------------------------------------------------------

/// What the manifest says about running EmuFleet on this host.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HostSupport {
  pub host_os: HostOs,
  pub host_arch: HostArch,
  /// False when Google publishes no emulator archive for this OS/arch pair, so
  /// bootstrap can never succeed.
  pub emulator_available: bool,
  /// True when the only platform-tools archive for this OS carries no
  /// `<host-arch>` and the host is one where that archive is the wrong ABI.
  pub adb_arch_mismatch: bool,
  /// Human-readable blockers, empty when the host is fully supported.
  pub blockers: Vec<String>,
  /// Non-fatal warnings.
  pub warnings: Vec<String>,
}

impl HostSupport {
  pub fn is_supported(&self) -> bool {
    self.blockers.is_empty()
  }
}

/// Decide whether this host can be bootstrapped, from the manifest itself.
///
/// Verified against `repository2-3.xml` on 2026-08-29: the emulator publishes
/// exactly linux/x64, macosx/x64, macosx/aarch64 and windows/x64 — there is no
/// linux/aarch64 build — and platform-tools declares only `<host-os>` with no
/// `<host-arch>`, so on arm64 Linux the x86-64 `adb` installs happily and then
/// fails to execute. Both are detected here rather than surfacing later as an
/// opaque download or spawn failure.
pub fn evaluate_host_support(main: &[Package], os: HostOs, arch: HostArch) -> HostSupport {
  let emulator = main.iter().find(|p| p.path == "emulator");
  let platform_tools = main.iter().find(|p| p.path == "platform-tools");

  let mut blockers = Vec::new();
  let mut warnings = Vec::new();

  let emulator_available = emulator.is_some_and(|p| p.archive_for_host(os, arch).is_some());
  if !emulator_available {
    match emulator {
      Some(pkg) => {
        let available = pkg.archs_for_os(os);
        let detail = if available.is_empty() {
          format!("no {} build at all", os.label())
        } else {
          format!(
            "only {} on {}",
            available
              .iter()
              .map(|a| a.label())
              .collect::<Vec<_>>()
              .join(", "),
            os.label()
          )
        };
        blockers.push(format!(
          "Google publishes no Android emulator for {} {}: the SDK repository lists {detail}. \
           EmuFleet cannot run emulators on this machine.",
          os.label(),
          arch.label()
        ));
      }
      None => blockers.push(
        "The SDK manifest lists no emulator package at all; the repository response looks \
         truncated or malformed."
          .to_string(),
      ),
    }
  }

  // platform-tools ships one archive per OS with no arch filter. That is fine
  // on macOS (universal binary) and on Windows (x86-64 emulation), but the
  // Linux archive is x86-64 only.
  let adb_arch_mismatch = matches!((os, arch), (HostOs::Linux, HostArch::Aarch64))
    && platform_tools.is_some_and(|p| p.has_archive_for_os(os) && p.archs_for_os(os).is_empty());
  if adb_arch_mismatch {
    blockers.push(
      "Google publishes only an x86-64 build of platform-tools for Linux, so the bundled adb \
       will not execute on arm64. Install your distribution's android-tools package and point \
       EmuFleet at it instead."
        .to_string(),
    );
  }

  if platform_tools.is_none() {
    warnings.push("The SDK manifest lists no platform-tools package.".to_string());
  }

  HostSupport {
    host_os: os,
    host_arch: arch,
    emulator_available,
    adb_arch_mismatch,
    blockers,
    warnings,
  }
}

/// The host verdict from what Google is known to publish, with no network.
///
/// The emulator archives verified in `repository2-3.xml` on 2026-08-29 and
/// again on 2026-10-23 are linux/x64, macosx/x64, macosx/aarch64 and
/// windows/x64; platform-tools has one archive per OS with no `<host-arch>`.
/// The verdict is [`evaluate_host_support`] over exactly that, so the wording
/// matches the online check. Evaluating an *empty* package list instead, as
/// the offline command used to, reported "the manifest lists no emulator
/// package at all" as a blocker on every host until the network answered, and
/// forever when it did not.
pub fn offline_host_support(os: HostOs, arch: HostArch) -> HostSupport {
  fn archive(os: HostOs, arch: Option<HostArch>) -> Archive {
    Archive {
      url: String::new(),
      size: 0,
      checksum: String::new(),
      checksum_type: ChecksumKind::Sha1,
      host_os: Some(os),
      host_arch: arch,
    }
  }
  fn known(path: &str, archives: Vec<Archive>) -> Package {
    Package {
      path: path.to_string(),
      display_name: path.to_string(),
      channel_id: STABLE_CHANNEL.to_string(),
      revision: Revision::default(),
      license_id: None,
      archives,
    }
  }
  let published = [
    known(
      "emulator",
      vec![
        archive(HostOs::Linux, Some(HostArch::X64)),
        archive(HostOs::Macos, Some(HostArch::X64)),
        archive(HostOs::Macos, Some(HostArch::Aarch64)),
        archive(HostOs::Windows, Some(HostArch::X64)),
      ],
    ),
    known(
      "platform-tools",
      vec![
        archive(HostOs::Macos, None),
        archive(HostOs::Linux, None),
        archive(HostOs::Windows, None),
      ],
    ),
  ];
  evaluate_host_support(&published, os, arch)
}

#[cfg(test)]
mod tests {
  use super::*;

  const FIXTURE_MAIN: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<sdk:sdk-repository xmlns:sdk="http://schemas.android.com/sdk/android/repo/repository2/03">
  <license id="android-sdk-license" type="text">Terms and Conditions

This is the Android SDK License Agreement.
</license>
  <license id="android-sdk-preview-license" type="text">Preview terms.
</license>
  <channel id="channel-0">stable</channel>
  <channel id="channel-2">dev</channel>
  <remotePackage path="platform-tools">
    <revision><major>37</major><minor>0</minor><micro>0</micro></revision>
    <display-name>Android SDK Platform-Tools</display-name>
    <uses-license ref="android-sdk-license"/>
    <channelRef ref="channel-0"/>
    <archives>
      <archive>
        <complete>
          <size>16442240</size>
          <checksum type="sha1">aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa</checksum>
          <url>platform-tools_r37.0.0-darwin.zip</url>
        </complete>
        <host-os>macosx</host-os>
      </archive>
      <archive>
        <complete>
          <size>9167924</size>
          <checksum type="sha1">bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb</checksum>
          <url>platform-tools_r37.0.0-linux.zip</url>
        </complete>
        <host-os>linux</host-os>
      </archive>
    </archives>
  </remotePackage>
  <remotePackage path="emulator">
    <revision><major>36</major><minor>6</minor><micro>8</micro></revision>
    <display-name>Android Emulator (preview)</display-name>
    <uses-license ref="android-sdk-preview-license"/>
    <channelRef ref="channel-2"/>
    <archives>
      <archive>
        <complete>
          <size>460986696</size>
          <checksum type="sha1">cccccccccccccccccccccccccccccccccccccccc</checksum>
          <url>emulator-darwin_aarch64-preview.zip</url>
        </complete>
        <host-os>macosx</host-os>
        <host-arch>aarch64</host-arch>
      </archive>
    </archives>
  </remotePackage>
  <remotePackage path="emulator">
    <revision><major>36</major><minor>5</minor><micro>11</micro></revision>
    <display-name>Android Emulator</display-name>
    <uses-license ref="android-sdk-license"/>
    <channelRef ref="channel-0"/>
    <archives>
      <archive>
        <complete>
          <size>460986696</size>
          <checksum type="sha1">dddddddddddddddddddddddddddddddddddddddd</checksum>
          <url>emulator-darwin_aarch64-stable.zip</url>
        </complete>
        <host-os>macosx</host-os>
        <host-arch>aarch64</host-arch>
      </archive>
      <archive>
        <complete>
          <size>460986696</size>
          <checksum type="sha1">eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee</checksum>
          <url>emulator-darwin_x64-stable.zip</url>
        </complete>
        <host-os>macosx</host-os>
        <host-arch>x64</host-arch>
      </archive>
      <archive>
        <complete>
          <size>460986696</size>
          <checksum type="sha1">1111111111111111111111111111111111111111</checksum>
          <url>emulator-linux_x64-stable.zip</url>
        </complete>
        <host-os>linux</host-os>
        <host-arch>x64</host-arch>
      </archive>
    </archives>
  </remotePackage>
</sdk:sdk-repository>
"#;

  const FIXTURE_SYS_IMG: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<sys-img:sdk-sys-img xmlns:sys-img="http://schemas.android.com/sdk/android/repo/sys-img2/03">
  <license id="android-sdk-license" type="text">Terms and Conditions

This is the Android SDK License Agreement.
</license>
  <remotePackage path="system-images;android-34;google_apis;arm64-v8a">
    <revision><major>14</major></revision>
    <display-name>Google APIs ARM 64 v8a System Image</display-name>
    <uses-license ref="android-sdk-license"/>
    <channelRef ref="channel-0"/>
    <archives>
      <archive>
        <complete>
          <size>1610393229</size>
          <checksum type="sha1">ffffffffffffffffffffffffffffffffffffffff</checksum>
          <url>arm64-v8a-34_r14.zip</url>
        </complete>
      </archive>
    </archives>
  </remotePackage>
  <remotePackage path="system-images;android-36.1;google_apis_ps16k;arm64-v8a">
    <revision><major>3</major></revision>
    <display-name>Google APIs 16 KB Page Size ARM 64 v8a System Image</display-name>
    <uses-license ref="android-sdk-license"/>
    <channelRef ref="channel-0"/>
    <archives>
      <archive>
        <complete>
          <size>1710393229</size>
          <checksum type="sha256">00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff</checksum>
          <url>arm64-v8a-36_1-ps16k_r03.zip</url>
        </complete>
      </archive>
    </archives>
  </remotePackage>
</sys-img:sdk-sys-img>
"#;

  fn main_packages() -> Vec<Package> {
    parse_manifest(FIXTURE_MAIN, MAIN_MANIFEST)
      .expect("parse ok")
      .packages
  }

  fn stable_main() -> Vec<Package> {
    select_stable(main_packages())
  }

  #[test]
  fn parser_extracts_all_remote_packages() {
    let packages = main_packages();
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[0].path, "platform-tools");
    assert_eq!(packages[0].display_name, "Android SDK Platform-Tools");
    assert_eq!(packages[0].channel_id, "channel-0");
    assert_eq!(packages[0].revision.major, 37);
  }

  #[test]
  fn parser_resolves_relative_urls_against_base() {
    let packages = main_packages();
    let mac_archive = packages[0]
      .archives
      .iter()
      .find(|a| a.host_os == Some(HostOs::Macos))
      .expect("macos archive");
    assert_eq!(
      mac_archive.url,
      "https://dl.google.com/android/repository/platform-tools_r37.0.0-darwin.zip"
    );
  }

  #[test]
  fn parser_captures_archive_checksum_and_size() {
    let packages = main_packages();
    let linux_arc = packages[0]
      .archives
      .iter()
      .find(|a| a.host_os == Some(HostOs::Linux))
      .expect("linux archive");
    assert_eq!(linux_arc.size, 9167924);
    assert_eq!(linux_arc.checksum_type, ChecksumKind::Sha1);
    assert_eq!(
      linux_arc.checksum,
      "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
    );
  }

  #[test]
  fn parser_reads_sha256_checksums() {
    let manifest = parse_manifest(
      FIXTURE_SYS_IMG,
      "https://dl.google.com/android/repository/sys-img/google_apis/sys-img2-3.xml",
    )
    .expect("parse ok");
    let ps16k = manifest
      .packages
      .iter()
      .find(|p| p.path.contains("ps16k"))
      .expect("ps16k package");
    assert_eq!(ps16k.archives[0].checksum_type, ChecksumKind::Sha256);
    assert_eq!(ps16k.archives[0].checksum.len(), 64);
  }

  #[test]
  fn select_stable_filters_out_non_stable_channels() {
    let stable = stable_main();
    let paths: Vec<_> = stable.iter().map(|p| p.path.as_str()).collect();
    assert!(paths.contains(&"platform-tools"));
    assert!(paths.contains(&"emulator"));
    let emulators: Vec<_> = stable.iter().filter(|p| p.path == "emulator").collect();
    assert_eq!(emulators.len(), 1);
    assert_eq!(emulators[0].channel_id, "channel-0");
    assert_eq!(emulators[0].revision.minor, 5);
  }

  #[test]
  fn archive_for_host_prefers_specific_match() {
    let stable = stable_main();
    let emu = stable.iter().find(|p| p.path == "emulator").expect("emu");
    assert_eq!(
      emu
        .archive_for_host(HostOs::Macos, HostArch::Aarch64)
        .expect("mac arm")
        .host_arch,
      Some(HostArch::Aarch64)
    );
    assert_eq!(
      emu
        .archive_for_host(HostOs::Macos, HostArch::X64)
        .expect("mac x64")
        .host_arch,
      Some(HostArch::X64)
    );
  }

  #[test]
  fn archive_for_host_returns_none_when_unsupported() {
    let stable = stable_main();
    let pt = stable
      .iter()
      .find(|p| p.path == "platform-tools")
      .expect("pt");
    assert!(
      pt.archive_for_host(HostOs::Macos, HostArch::Aarch64)
        .is_some()
    );
    assert!(
      pt.archive_for_host(HostOs::Windows, HostArch::X64)
        .is_none()
    );
  }

  #[test]
  fn system_image_archive_has_no_host_filter() {
    let manifest = parse_manifest(
      FIXTURE_SYS_IMG,
      "https://dl.google.com/android/repository/sys-img/google_apis/sys-img2-3.xml",
    )
    .expect("parse ok");
    assert_eq!(manifest.packages.len(), 2);
    let arc = &manifest.packages[0].archives[0];
    assert!(arc.host_os.is_none());
    assert!(arc.host_arch.is_none());
    assert_eq!(
      arc.url,
      "https://dl.google.com/android/repository/sys-img/google_apis/arm64-v8a-34_r14.zip"
    );
    assert!(arc.matches_host(HostOs::Linux, HostArch::X64));
    assert!(arc.matches_host(HostOs::Macos, HostArch::Aarch64));
  }

  #[test]
  fn revision_ordering_is_semver_like() {
    let r1 = Revision {
      major: 36,
      minor: 5,
      micro: 11,
    };
    let r2 = Revision {
      major: 36,
      minor: 6,
      micro: 8,
    };
    assert!(r2 > r1);
    assert!(
      Revision {
        major: 37,
        minor: 0,
        micro: 0
      } > r2
    );
  }

  #[test]
  fn revision_parses_and_renders() {
    assert_eq!(
      Revision::parse("37.0.1"),
      Some(Revision {
        major: 37,
        minor: 0,
        micro: 1
      })
    );
    assert_eq!(
      Revision::parse("14"),
      Some(Revision {
        major: 14,
        minor: 0,
        micro: 0
      })
    );
    assert_eq!(Revision::parse("36.6").expect("ok").to_string(), "36.6.0");
    assert_eq!(Revision::parse(""), None);
    assert_eq!(Revision::parse("nope"), None);
  }

  #[test]
  fn host_os_round_trips_known_strings() {
    assert_eq!(HostOs::from_manifest("macosx"), Some(HostOs::Macos));
    assert_eq!(HostOs::from_manifest("darwin"), Some(HostOs::Macos));
    assert_eq!(HostOs::from_manifest("Linux"), Some(HostOs::Linux));
    assert_eq!(HostOs::from_manifest("windows"), Some(HostOs::Windows));
    assert!(HostOs::from_manifest("solaris").is_none());
  }

  #[test]
  fn host_arch_round_trips_known_strings() {
    assert_eq!(HostArch::from_manifest("x64"), Some(HostArch::X64));
    assert_eq!(HostArch::from_manifest("x86_64"), Some(HostArch::X64));
    assert_eq!(HostArch::from_manifest("aarch64"), Some(HostArch::Aarch64));
    assert_eq!(HostArch::from_manifest("arm64"), Some(HostArch::Aarch64));
    assert!(HostArch::from_manifest("riscv64").is_none());
  }

  #[test]
  fn checksum_kind_round_trips() {
    assert_eq!(
      ChecksumKind::from_manifest("sha1"),
      Some(ChecksumKind::Sha1)
    );
    assert_eq!(
      ChecksumKind::from_manifest("sha-256"),
      Some(ChecksumKind::Sha256)
    );
    assert!(ChecksumKind::from_manifest("md5").is_none());
  }

  // -- licences ------------------------------------------------------------

  #[test]
  fn parser_collects_license_bodies() {
    let manifest = parse_manifest(FIXTURE_MAIN, MAIN_MANIFEST).expect("parse ok");
    assert_eq!(manifest.licenses.len(), 2);
    let ids: Vec<&str> = manifest.licenses.iter().map(|l| l.id.as_str()).collect();
    assert!(ids.contains(&"android-sdk-license"));
    assert!(ids.contains(&"android-sdk-preview-license"));
    assert_eq!(manifest.licenses[0].license_type, "text");
  }

  #[test]
  fn license_text_is_captured_untrimmed() {
    // The trailing newline before </license> is part of what Android's tooling
    // hashes; trimming it would produce an acceptance hash Gradle rejects.
    let manifest = parse_manifest(FIXTURE_MAIN, MAIN_MANIFEST).expect("parse ok");
    let sdk = manifest
      .licenses
      .iter()
      .find(|l| l.id == "android-sdk-license")
      .expect("licence");
    assert!(sdk.text.starts_with("Terms and Conditions"));
    assert!(sdk.text.ends_with("License Agreement.\n"));
    assert!(sdk.text.contains("\n\n"), "blank line must survive");
  }

  #[test]
  fn license_hash_matches_a_direct_sha1_of_the_body() {
    let manifest = parse_manifest(FIXTURE_MAIN, MAIN_MANIFEST).expect("parse ok");
    let sdk = manifest
      .licenses
      .iter()
      .find(|l| l.id == "android-sdk-license")
      .expect("licence");
    let expected = {
      use sha1::{Digest, Sha1};
      use std::fmt::Write;
      let digest = Sha1::digest(sdk.text.as_bytes());
      let mut out = String::new();
      for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
      }
      out
    };
    assert_eq!(sdk.hash(), expected);
    assert_eq!(sdk.hash().len(), 40);
  }

  #[test]
  fn parser_records_uses_license_references() {
    let manifest = parse_manifest(FIXTURE_MAIN, MAIN_MANIFEST).expect("parse ok");
    let uses = manifest.uses_license();
    assert_eq!(
      uses.get("platform-tools").map(String::as_str),
      Some("android-sdk-license")
    );
    // Both emulator entries declare a licence; the stable one wins after
    // select_stable, so the map is keyed by path and holds one value.
    assert!(uses.contains_key("emulator"));
  }

  #[test]
  fn stable_selection_keeps_the_stable_packages_license() {
    let manifest = parse_manifest(FIXTURE_MAIN, MAIN_MANIFEST)
      .expect("parse ok")
      .into_stable();
    let emu = manifest
      .packages
      .iter()
      .find(|p| p.path == "emulator")
      .expect("emu");
    assert_eq!(emu.license_id.as_deref(), Some("android-sdk-license"));
  }

  #[test]
  fn xml_entities_inside_a_license_are_decoded() {
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<repo>
  <license id="x" type="text">A &amp; B &lt;tag&gt; &quot;q&quot;</license>
</repo>"#;
    let manifest = parse_manifest(xml, MAIN_MANIFEST).expect("parse ok");
    assert_eq!(manifest.licenses[0].text, "A & B <tag> \"q\"");
  }

  #[test]
  fn a_license_with_no_id_is_dropped() {
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<repo><license type="text">body</license></repo>"#;
    assert!(
      parse_manifest(xml, MAIN_MANIFEST)
        .expect("parse ok")
        .licenses
        .is_empty()
    );
  }

  #[test]
  fn parser_also_reads_local_package_documents() {
    // package.xml files written on install use <localPackage>; reading them
    // back is how installed revisions are recovered.
    let xml = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<ns2:repository xmlns:ns2="http://schemas.android.com/repository/android/common/02">
  <license id="android-sdk-license" type="text">Terms
</license>
  <localPackage path="platform-tools" obsolete="false">
    <revision><major>36</major><minor>0</minor><micro>0</micro></revision>
    <display-name>Android SDK Platform-Tools</display-name>
    <uses-license ref="android-sdk-license"/>
  </localPackage>
</ns2:repository>"#;
    let manifest = parse_manifest(xml, MAIN_MANIFEST).expect("parse ok");
    assert_eq!(manifest.packages.len(), 1);
    assert_eq!(manifest.packages[0].path, "platform-tools");
    assert_eq!(manifest.packages[0].revision.major, 36);
    assert_eq!(
      manifest.packages[0].license_id.as_deref(),
      Some("android-sdk-license")
    );
  }

  // -- retry policy --------------------------------------------------------

  #[test]
  fn retry_delay_backs_off_exponentially_then_stops() {
    assert_eq!(retry_delay(1), Some(Duration::from_millis(500)));
    assert_eq!(retry_delay(2), Some(Duration::from_millis(1000)));
    // MAX_ATTEMPTS is 3, so there is no delay after the third attempt.
    assert_eq!(retry_delay(3), None);
    assert_eq!(retry_delay(99), None);
    assert_eq!(retry_delay(0), None);
  }

  #[test]
  fn retry_delay_is_capped() {
    // Guard the shift in retry_delay against overflow if MAX_ATTEMPTS grows.
    for attempt in 1..MAX_ATTEMPTS {
      let delay = retry_delay(attempt).expect("delay");
      assert!(delay <= BACKOFF_CAP, "attempt {attempt} exceeded the cap");
    }
  }

  #[test]
  fn transient_statuses_are_classified_correctly() {
    for status in [408, 425, 429, 500, 502, 503, 504] {
      assert!(status_is_transient(status), "{status} should be retried");
    }
    for status in [400, 401, 403, 404, 410, 200, 301] {
      assert!(!status_is_transient(status), "{status} must not be retried");
    }
  }

  #[tokio::test]
  async fn with_retry_gives_up_after_max_attempts() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let calls = AtomicU32::new(0);
    let result: Result<(), String> = with_retry("test", |_| {
      calls.fetch_add(1, Ordering::SeqCst);
      async { Err(FetchError::Transient("boom".to_string())) }
    })
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), MAX_ATTEMPTS);
    let error = result.expect_err("must fail");
    assert!(error.contains("after 3 attempts"), "{error}");
  }

  #[tokio::test]
  async fn with_retry_does_not_repeat_a_permanent_failure() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let calls = AtomicU32::new(0);
    let result: Result<(), String> = with_retry("test", |_| {
      calls.fetch_add(1, Ordering::SeqCst);
      async { Err(FetchError::Permanent("HTTP 404".to_string())) }
    })
    .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1, "404 must not be retried");
    assert_eq!(result.expect_err("must fail"), "HTTP 404");
  }

  #[tokio::test]
  async fn with_retry_succeeds_on_a_later_attempt() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let calls = AtomicU32::new(0);
    let result: Result<u32, String> = with_retry("test", |attempt| {
      let seen = calls.fetch_add(1, Ordering::SeqCst) + 1;
      async move {
        if seen < 3 {
          Err(FetchError::Transient("blip".to_string()))
        } else {
          Ok(attempt)
        }
      }
    })
    .await;
    assert_eq!(result.expect("eventually ok"), 3);
    assert_eq!(calls.load(Ordering::SeqCst), 3);
  }

  #[test]
  fn fetch_error_reports_its_own_retryability() {
    assert!(FetchError::Transient("x".into()).is_transient());
    assert!(!FetchError::Permanent("x".into()).is_transient());
    assert_eq!(FetchError::Permanent("msg".into()).to_string(), "msg");
  }

  // -- cache addressing ----------------------------------------------------

  #[test]
  fn cache_slugs_are_stable_and_distinct_per_url() {
    let a = cache_slug("https://dl.google.com/android/repository/sys-img/android/sys-img2-3.xml");
    let b =
      cache_slug("https://dl.google.com/android/repository/sys-img/android-tv/sys-img2-3.xml");
    assert_ne!(a, b);
    assert_eq!(
      a,
      cache_slug("https://dl.google.com/android/repository/sys-img/android/sys-img2-3.xml")
    );
    assert!(
      a.bytes()
        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'),
      "slug must be filesystem safe: {a}"
    );
    assert!(!a.contains('/'), "slug must not contain a path separator");
    assert!(!a.contains(".."), "slug must not contain a traversal");
  }

  #[test]
  fn cache_slug_survives_a_hostile_url() {
    let slug = cache_slug("https://example.test/../../etc/passwd?x=/y");
    assert!(!slug.contains('/'));
    assert!(!slug.contains(".."));
  }

  #[test]
  fn cache_paths_derive_from_the_slug() {
    let url = "https://dl.google.com/android/repository/repository2-3.xml";
    let body = cache_body_path(url);
    let meta = cache_meta_path(url);
    assert_eq!(body.extension().and_then(|e| e.to_str()), Some("xml"));
    assert_eq!(meta.extension().and_then(|e| e.to_str()), Some("json"));
    assert_eq!(body.parent(), meta.parent());
  }

  // -- host preflight ------------------------------------------------------

  #[test]
  fn host_support_accepts_a_published_pair() {
    let support = evaluate_host_support(&stable_main(), HostOs::Macos, HostArch::Aarch64);
    assert!(support.is_supported(), "{:?}", support.blockers);
    assert!(support.emulator_available);
    assert!(!support.adb_arch_mismatch);
  }

  #[test]
  fn host_support_rejects_arm64_linux_for_the_emulator() {
    // Verified live: repository2-3.xml lists linux/x64 only.
    let support = evaluate_host_support(&stable_main(), HostOs::Linux, HostArch::Aarch64);
    assert!(!support.emulator_available);
    assert!(!support.is_supported());
    let joined = support.blockers.join(" ");
    assert!(joined.contains("no Android emulator"), "{joined}");
    assert!(joined.contains("x86-64"), "{joined}");
  }

  #[test]
  fn host_support_flags_the_arm64_linux_adb_abi_mismatch() {
    let support = evaluate_host_support(&stable_main(), HostOs::Linux, HostArch::Aarch64);
    assert!(support.adb_arch_mismatch);
    assert!(
      support.blockers.iter().any(|b| b.contains("adb")),
      "{:?}",
      support.blockers
    );
  }

  #[test]
  fn host_support_does_not_flag_adb_on_arm64_macos() {
    // The darwin platform-tools archive is a universal binary, so the absent
    // <host-arch> is not a problem there.
    let support = evaluate_host_support(&stable_main(), HostOs::Macos, HostArch::Aarch64);
    assert!(!support.adb_arch_mismatch);
  }

  #[test]
  fn host_support_reports_a_missing_emulator_package() {
    let support = evaluate_host_support(&[], HostOs::Macos, HostArch::Aarch64);
    assert!(!support.is_supported());
    assert!(
      support.blockers.iter().any(|b| b.contains("no emulator")),
      "{:?}",
      support.blockers
    );
    assert!(!support.warnings.is_empty());
  }

  #[test]
  fn archs_for_os_lists_only_explicit_entries() {
    let stable = stable_main();
    let emu = stable.iter().find(|p| p.path == "emulator").expect("emu");
    assert_eq!(emu.archs_for_os(HostOs::Linux), vec![HostArch::X64]);
    let pt = stable
      .iter()
      .find(|p| p.path == "platform-tools")
      .expect("pt");
    assert!(pt.archs_for_os(HostOs::Linux).is_empty());
    assert!(pt.has_archive_for_os(HostOs::Linux));
    assert!(!pt.has_archive_for_os(HostOs::Windows));
  }

  // -- catalogue aggregation ----------------------------------------------

  fn failure(dir: &str) -> ManifestFailure {
    ManifestFailure {
      manifest_dir: dir.to_string(),
      path_tags: tags::path_tags_in(dir)
        .into_iter()
        .map(str::to_string)
        .collect(),
      error: "connection reset".to_string(),
    }
  }

  #[test]
  fn total_network_failure_is_distinguishable_from_an_empty_catalogue() {
    let offline = SystemImageCatalog {
      attempted: 11,
      reached: 0,
      failures: (0..11).map(|_| failure("google_apis")).collect(),
      ..SystemImageCatalog::default()
    };
    assert!(offline.totally_unreachable());
    let summary = offline.failure_summary().expect("summary");
    assert!(summary.contains("Could not reach"), "{summary}");

    // Reached everything, found nothing: a genuinely empty catalogue.
    let empty = SystemImageCatalog {
      attempted: 11,
      reached: 11,
      ..SystemImageCatalog::default()
    };
    assert!(!empty.totally_unreachable());
    assert!(empty.failure_summary().is_none());
  }

  #[test]
  fn partial_failure_is_reported_without_hiding_the_rest() {
    let partial = SystemImageCatalog {
      attempted: 11,
      reached: 10,
      failures: vec![failure("android-wear-cn")],
      ..SystemImageCatalog::default()
    };
    assert!(!partial.totally_unreachable());
    let summary = partial.failure_summary().expect("summary");
    assert!(summary.contains("1 of 11"), "{summary}");
    assert!(summary.contains("showing the rest"), "{summary}");
  }

  #[test]
  fn a_failure_names_the_tags_it_cost_us() {
    let f = failure("google_apis");
    assert!(f.path_tags.contains(&"google_apis_ps16k".to_string()));
  }

  #[test]
  fn catalog_uses_license_maps_paths_to_ids() {
    let manifest = parse_manifest(
      FIXTURE_SYS_IMG,
      "https://dl.google.com/android/repository/sys-img/google_apis/sys-img2-3.xml",
    )
    .expect("parse ok");
    let catalog = SystemImageCatalog {
      packages: manifest.packages,
      licenses: manifest.licenses,
      attempted: 1,
      reached: 1,
      failures: Vec::new(),
    };
    let uses = catalog.uses_license();
    assert_eq!(
      uses
        .get("system-images;android-34;google_apis;arm64-v8a")
        .map(String::as_str),
      Some("android-sdk-license")
    );
    assert_eq!(uses.len(), 2);
  }

  #[test]
  fn the_offline_verdict_supports_every_published_host_and_only_those() {
    for (os, arch) in [
      (HostOs::Macos, HostArch::Aarch64),
      (HostOs::Macos, HostArch::X64),
      (HostOs::Linux, HostArch::X64),
      (HostOs::Windows, HostArch::X64),
    ] {
      let support = offline_host_support(os, arch);
      assert!(
        support.is_supported(),
        "{os:?}/{arch:?}: {:?}",
        support.blockers
      );
      assert!(support.warnings.is_empty(), "{:?}", support.warnings);
    }
    let linux_arm = offline_host_support(HostOs::Linux, HostArch::Aarch64);
    assert!(!linux_arm.is_supported());
    assert!(linux_arm.adb_arch_mismatch);
    assert!(!offline_host_support(HostOs::Windows, HostArch::Aarch64).is_supported());
  }
}
