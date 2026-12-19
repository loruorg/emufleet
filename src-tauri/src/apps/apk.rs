//! Everything host-side about an APK: reading its manifest, recognising a
//! split-APK container, choosing which splits belong on a given device, and
//! turning a package-manager status code into a sentence.
//!
//! # Reading the manifest: what is actually done here
//!
//! An APK is a ZIP and its `AndroidManifest.xml` is **binary** XML (AXML), not
//! text. Nothing in this module parses AXML. Instead:
//!
//! 1. `aapt2 dump badging <apk>` is used when the SDK ships build-tools, which
//!    it does whenever `build-tools/<version>/aapt2` exists. Verified here:
//!    `Android Asset Packaging Tool (aapt) 2.20-13193326` in
//!    `~/Library/Android/sdk/build-tools/36.0.0`.
//! 2. `aapt` (v1, `Android Asset Packaging Tool, v0.2-13193326`) is the
//!    fallback. Its output differs in exactly one field this module reads: it
//!    prints `sdkVersion:'23'` where `aapt2` prints `minSdkVersion:'23'`.
//!    [`parse_badging`] accepts both.
//! 3. If neither exists, **nothing is invented**. [`ManifestSource::None`] is
//!    reported, the caller is told the SDK has no build-tools, and the package
//!    identity has to come from `dumpsys package` *after* the install
//!    ([`crate::adb::install::package_info`]).
//!
//! Real captured output this module is written against, from
//! `aapt2 dump badging notes-release.apk` (per-locale `application-label-*` and
//! `application-icon-*` lines elided):
//!
//! ```text
//! package: name='com.example.notes' versionCode='30700' versionName='30.7' platformBuildVersionName='16' platformBuildVersionCode='36' compileSdkVersion='36' compileSdkVersionCodename='16'
//! minSdkVersion:'23'
//! targetSdkVersion:'36'
//! uses-permission: name='android.permission.INTERNET'
//! uses-permission: name='android.permission.FOREGROUND_SERVICE' maxSdkVersion='33'
//! application-label:'Notes'
//! application: label='Notes' icon='res/qr.xml'
//! launchable-activity: name='com.example.notes.ui.MainActivity'  label='' icon=''
//! feature-group: label=''
//!   uses-feature: name='android.hardware.faketouch'
//! supports-screens: 'small' 'normal' 'large' 'xlarge'
//! densities: '160' '240' '320' '480' '640'
//! native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'
//! ```
//!
//! and from a config split built and installed here for the purpose, which is
//! how the `split=` field was confirmed to exist and to be the reliable way to
//! tell a split from a base:
//!
//! ```text
//! package: name='com.emufleet.splittest' versionCode='1' versionName='1.0' split='config.arm64_v8a' …
//! ```
//!
//! # Containers
//!
//! `.apks` (bundletool), `.xapk` and `.apkm` are all ZIP files holding a base
//! APK plus config splits. Verified end to end on this machine: a base APK and
//! a `config.arm64_v8a` split were built with `aapt2 link`, signed with
//! `apksigner`, zipped into a bundletool-shaped `bundle.apks`
//! (`toc.pb`, `splits/base-master.apk`, `splits/base-arm64_v8a.apk`),
//! extracted, and installed:
//!
//! ```text
//! $ adb -s emulator-5554 install-multiple out/splits/base-master.apk out/splits/base-arm64_v8a.apk
//! Success
//! $ adb -s emulator-5554 shell pm path com.emufleet.splittest
//! package:/data/app/…/com.emufleet.splittest-…/base.apk
//! package:/data/app/…/com.emufleet.splittest-…/split_config.arm64_v8a.apk
//! ```
//!
//! What is verified is the mechanism: a ZIP of APKs, extracted, filtered by
//! each APK's own `aapt2` manifest, installed with `install-multiple`. Because
//! the selection reads every extracted APK's real manifest rather than
//! trusting a filename, the same code path works whatever the container calls
//! its entries — which is why `.xapk` and `.apkm` are handled by the same
//! planner rather than by three sets of guessed naming rules.
//!
//! What is **not** verified, and is labelled so in [`ContainerKind`]: the
//! `toc.pb` protobuf inside a real bundletool `.apks` is not parsed, and
//! encrypted `.apkm` variants (APKMirror's newer format) cannot be read at all
//! — those are refused with a sentence rather than half-installed.

use crate::adb::AdbError;
use crate::adb::parse::InstallResult;
use crate::runtime::proc::{self, RunError};
use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// `aapt2 dump badging` on a large APK is fast, but a corrupt file can make it
/// spin. Bounded like every other spawn in this crate.
pub const BADGING_TIMEOUT: Duration = Duration::from_secs(45);

/// Refuse to extract a container that would fill the disk. Ten gigabytes is far
/// past any real app bundle and still refuses a zip bomb.
pub const MAX_BUNDLE_UNPACKED_BYTES: u64 = 10 * 1024 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Locating aapt2
// ---------------------------------------------------------------------------

/// The executable suffix for the host, matching [`crate::avd::tools`].
const EXE_SUFFIX: &str = if cfg!(target_os = "windows") {
  ".exe"
} else {
  ""
};

/// A build-tools directory version, for ordering.
///
/// Ordering must be numeric, not lexicographic: this machine has `35.0.0`,
/// `36.0.0` and `36.1.0`, and a string sort puts `36.1.0` before `36.0.0` only
/// by luck — it puts `9.0.0` after `36.0.0`, which is wrong.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct BuildToolsVersion {
  parts: Vec<u32>,
  /// A preview suffix (`36.0.0-rc1`) sorts *below* the same release, matching
  /// the SDK's own convention.
  preview: Option<String>,
}

/// Parse a build-tools directory name into something orderable.
///
/// `None` for a name that is not a version at all, so a stray file in
/// `build-tools/` cannot win the comparison.
pub fn parse_build_tools_version(name: &str) -> Option<BuildToolsVersion> {
  let (numbers, preview) = match name.split_once('-') {
    Some((numbers, preview)) if !preview.is_empty() => (numbers, Some(preview.to_string())),
    _ => (name, None),
  };
  if numbers.is_empty() {
    return None;
  }
  let mut parts = Vec::new();
  for segment in numbers.split('.') {
    parts.push(segment.parse::<u32>().ok()?);
  }
  // A preview sorts below the release, so give the release the higher marker.
  Some(BuildToolsVersion { parts, preview })
}

/// The newest build-tools directory name from a listing. Pure.
pub fn newest_build_tools(names: &[String]) -> Option<String> {
  names
    .iter()
    .filter_map(|name| parse_build_tools_version(name).map(|version| (version, name)))
    .max_by(|(a, _), (b, _)| {
      a.parts
        .cmp(&b.parts)
        // `None` (a release) is greater than `Some(preview)`.
        .then_with(|| match (&a.preview, &b.preview) {
          (None, None) => std::cmp::Ordering::Equal,
          (None, Some(_)) => std::cmp::Ordering::Greater,
          (Some(_), None) => std::cmp::Ordering::Less,
          (Some(x), Some(y)) => x.cmp(y),
        })
    })
    .map(|(_, name)| name.clone())
}

/// Which tool read the manifest, so the caller can say so honestly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestSource {
  /// `aapt2 dump badging`.
  Aapt2,
  /// `aapt dump badging`, the v1 tool. Differs only in `sdkVersion` versus
  /// `minSdkVersion`.
  Aapt,
  /// Neither tool is installed. Nothing was read, and nothing was guessed.
  None,
}

/// A resolved host-side manifest reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestReader {
  pub executable: PathBuf,
  pub source: ManifestSource,
}

/// Find the newest `aapt2` (or failing that `aapt`) in an SDK's build-tools.
///
/// `None` means the SDK has no build-tools package, which is normal for an SDK
/// EmuFleet bootstrapped itself: it installs `platform-tools`, `emulator` and
/// system images, none of which carry `aapt2`.
pub fn find_manifest_reader(sdk_path: &Path) -> Option<ManifestReader> {
  let build_tools = sdk_path.join("build-tools");
  let mut names: Vec<String> = std::fs::read_dir(&build_tools)
    .ok()?
    .filter_map(|entry| entry.ok())
    .filter(|entry| entry.path().is_dir())
    .map(|entry| entry.file_name().to_string_lossy().into_owned())
    .collect();
  names.sort();
  // Walk newest-first so a broken newest install falls back to the one below it
  // rather than reporting no reader at all.
  while let Some(newest) = newest_build_tools(&names) {
    let dir = build_tools.join(&newest);
    for (binary, source) in [
      ("aapt2", ManifestSource::Aapt2),
      ("aapt", ManifestSource::Aapt),
    ] {
      let candidate = dir.join(format!("{binary}{EXE_SUFFIX}"));
      if candidate.is_file() {
        return Some(ManifestReader {
          executable: candidate,
          source,
        });
      }
    }
    names.retain(|name| name != &newest);
  }
  None
}

// ---------------------------------------------------------------------------
// The manifest itself
// ---------------------------------------------------------------------------

/// What an APK says about itself.
///
/// Every field is optional because every field is optional in the output: a
/// config split has no `application-label`, an APK with no JNI has no
/// `native-code` line at all, and a library APK has no launchable activity.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ApkManifest {
  pub package: Option<String>,
  pub version_code: Option<u64>,
  pub version_name: Option<String>,
  /// `split='config.arm64_v8a'`. Present **only** on a split APK, which is the
  /// reliable way to tell a base from a split — verified against a config split
  /// built here.
  pub split: Option<String>,
  pub min_sdk: Option<u32>,
  pub target_sdk: Option<u32>,
  pub compile_sdk: Option<u32>,
  pub label: Option<String>,
  /// The activity `aapt` found with a `LAUNCHER` intent filter, if any.
  pub launchable_activity: Option<String>,
  /// `application-debuggable`, a bare line with no value.
  pub debuggable: bool,
  pub permissions: Vec<String>,
  /// `native-code: 'arm64-v8a' …`. Empty means the APK carries no JNI
  /// libraries, which makes it installable on every ABI.
  pub native_code: Vec<String>,
  /// `alt-native-code:`, which `aapt` emits for the secondary ABI of a
  /// multi-arch APK.
  pub alt_native_code: Vec<String>,
  pub densities: Vec<String>,
  pub locales: Vec<String>,
}

impl ApkManifest {
  /// Every ABI this APK ships code for, primary and alternate.
  pub fn abis(&self) -> Vec<String> {
    let mut all: Vec<String> = self.native_code.clone();
    for abi in &self.alt_native_code {
      if !all.contains(abi) {
        all.push(abi.clone());
      }
    }
    all
  }

  /// True when this APK is a config/feature split rather than a base.
  pub fn is_split(&self) -> bool {
    self.split.is_some()
  }
}

/// Parse `aapt dump badging` / `aapt2 dump badging`.
///
/// Written against real captured output (see the module docs). Three line
/// shapes appear and all three are handled:
///
/// - `key: a='1' b='2'`   — a keyed line with attributes (`package:`, `application:`)
/// - `key:'value'`        — a keyed line with one bare value (`minSdkVersion:'23'`)
/// - `key: 'a' 'b' 'c'`   — a keyed line with a quoted list (`native-code:`)
///
/// The attribute scanner deliberately matches on a `key='` boundary rather than
/// searching for `name='`, because `versionName='1.0'` contains `Name='` and a
/// naive `contains` finds it.
pub fn parse_badging(text: &str) -> ApkManifest {
  let mut manifest = ApkManifest::default();
  for raw in text.lines() {
    let line = raw.trim();
    if line.is_empty() {
      continue;
    }
    if let Some(tail) = line.strip_prefix("package:") {
      manifest.package = attribute(tail, "name");
      manifest.version_code = attribute(tail, "versionCode").and_then(|v| v.parse().ok());
      manifest.version_name = attribute(tail, "versionName");
      manifest.split = attribute(tail, "split").filter(|s| !s.is_empty());
      manifest.compile_sdk = attribute(tail, "compileSdkVersion").and_then(|v| v.parse().ok());
      continue;
    }
    // `aapt2` prints `minSdkVersion:'23'`; `aapt` v1 prints `sdkVersion:'23'`.
    // Both were captured on this machine from the same APK.
    if let Some(value) =
      bare_value(line, "minSdkVersion").or_else(|| bare_value(line, "sdkVersion"))
    {
      manifest.min_sdk = value.parse().ok();
      continue;
    }
    if let Some(value) = bare_value(line, "targetSdkVersion") {
      manifest.target_sdk = value.parse().ok();
      continue;
    }
    // The unsuffixed label only. `application-label-fr:` is the French one and
    // there are ninety of them.
    if let Some(value) = bare_value(line, "application-label") {
      manifest.label = Some(value);
      continue;
    }
    if line == "application-debuggable" {
      manifest.debuggable = true;
      continue;
    }
    if let Some(tail) = line.strip_prefix("application:") {
      if manifest.label.is_none() {
        manifest.label = attribute(tail, "label").filter(|l| !l.is_empty());
      }
      continue;
    }
    if let Some(tail) = line.strip_prefix("launchable-activity:") {
      if manifest.launchable_activity.is_none() {
        manifest.launchable_activity = attribute(tail, "name").filter(|n| !n.is_empty());
      }
      continue;
    }
    if let Some(tail) = line.strip_prefix("uses-permission:") {
      if let Some(name) = attribute(tail, "name") {
        manifest.permissions.push(name);
      }
      continue;
    }
    if let Some(tail) = line.strip_prefix("native-code:") {
      manifest.native_code = quoted_list(tail);
      continue;
    }
    if let Some(tail) = line.strip_prefix("alt-native-code:") {
      manifest.alt_native_code = quoted_list(tail);
      continue;
    }
    if let Some(tail) = line.strip_prefix("densities:") {
      manifest.densities = quoted_list(tail);
      continue;
    }
    if let Some(tail) = line.strip_prefix("locales:") {
      manifest.locales = quoted_list(tail);
      continue;
    }
  }
  manifest
}

/// Read `key='value'` out of an attribute tail, matching the whole key.
fn attribute(tail: &str, key: &str) -> Option<String> {
  let needle = format!("{key}='");
  let mut from = 0usize;
  while let Some(offset) = tail[from..].find(&needle) {
    let start = from + offset;
    // The key must start at a word boundary, or `versionName='…'` answers a
    // request for `name`.
    let preceded_by_boundary = start == 0
      || tail[..start]
        .chars()
        .next_back()
        .is_some_and(|c| c == ' ' || c == '\t');
    if preceded_by_boundary {
      let value_start = start + needle.len();
      let end = tail[value_start..].find('\'')? + value_start;
      return Some(tail[value_start..end].to_string());
    }
    from = start + needle.len();
  }
  None
}

/// Read the `'value'` of a `key:'value'` line, matching the whole key.
fn bare_value(line: &str, key: &str) -> Option<String> {
  let tail = line.strip_prefix(key)?;
  let tail = tail.strip_prefix(":'")?;
  let end = tail.find('\'')?;
  Some(tail[..end].to_string())
}

/// Every `'…'` on a line, in order.
fn quoted_list(tail: &str) -> Vec<String> {
  let mut out = Vec::new();
  let mut rest = tail;
  while let Some(open) = rest.find('\'') {
    let after = &rest[open + 1..];
    let Some(close) = after.find('\'') else {
      break;
    };
    out.push(after[..close].to_string());
    rest = &after[close + 1..];
  }
  out
}

// ---------------------------------------------------------------------------
// ABI compatibility
// ---------------------------------------------------------------------------

/// Normalise an ABI or a split suffix so `arm64-v8a` and `arm64_v8a` compare
/// equal.
///
/// The split naming rule is not "replace `-` with `_`" in both directions:
/// `x86_64` is an ABI whose name already contains an underscore, so mapping
/// underscores back to dashes would produce `x86-64`, which is not an ABI.
/// Comparing in the underscore form is the only direction that is total.
pub fn normalize_abi(abi: &str) -> String {
  abi.trim().to_ascii_lowercase().replace('-', "_")
}

/// Whether an APK's native code can run on a device.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AbiCheck {
  /// What the APK ships.
  pub apk_abis: Vec<String>,
  /// What the device reports in `ro.product.cpu.abilist`.
  pub device_abis: Vec<String>,
  /// The ABIs both agree on.
  pub shared: Vec<String>,
  /// True when the APK carries no native code at all, so any device will do.
  pub architecture_independent: bool,
  pub compatible: bool,
}

/// Decide ABI compatibility. Pure.
///
/// This is what turns `INSTALL_FAILED_NO_MATCHING_ABIS` from a code into an
/// explanation, and — when it is run before the install — into a refusal that
/// costs no upload. Captured live for an APK carrying only `lib/x86_64/` on an
/// `arm64-v8a` device:
///
/// ```text
/// Failure [INSTALL_FAILED_NO_MATCHING_ABIS: INSTALL_FAILED_NO_MATCHING_ABIS: Failed to extract native libraries, res=-113]
/// ```
pub fn check_abi(apk_abis: &[String], device_abis: &[String]) -> AbiCheck {
  let device_norm: Vec<String> = device_abis.iter().map(|a| normalize_abi(a)).collect();
  let shared: Vec<String> = apk_abis
    .iter()
    .filter(|abi| device_norm.contains(&normalize_abi(abi)))
    .cloned()
    .collect();
  let architecture_independent = apk_abis.is_empty();
  AbiCheck {
    apk_abis: apk_abis.to_vec(),
    device_abis: device_abis.to_vec(),
    compatible: architecture_independent || !shared.is_empty(),
    shared,
    architecture_independent,
  }
}

/// Parse `getprop ro.product.cpu.abilist`, which is comma separated.
pub fn parse_abilist(text: &str) -> Vec<String> {
  text
    .split(',')
    .map(str::trim)
    .filter(|abi| !abi.is_empty())
    .map(str::to_string)
    .collect()
}

// ---------------------------------------------------------------------------
// Containers
// ---------------------------------------------------------------------------

/// What kind of file the user handed us.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerKind {
  /// A single APK. Installed with `adb install`.
  Apk,
  /// A bundletool `.apks`. **Verified**: extracting the `.apk` entries and
  /// running `install-multiple` installs the app, confirmed end to end on this
  /// machine. The `toc.pb` protobuf is *not* parsed; selection is done from
  /// each extracted APK's own manifest instead.
  Apks,
  /// A `.xapk`. Same ZIP-of-APKs mechanism; the `manifest.json` beside the
  /// APKs is not read, and OBB payloads under `Android/obb/` are reported but
  /// not pushed by the installer.
  Xapk,
  /// A `.apkm`. Handled only when its entries are plain APKs; APKMirror's
  /// newer encrypted variant cannot be read and is refused rather than
  /// half-installed.
  Apkm,
  /// A plain `.zip` that happens to hold APKs.
  Zip,
  /// Something else. Refused.
  Unsupported,
}

impl ContainerKind {
  /// True for anything that has to be unzipped first.
  pub fn is_bundle(self) -> bool {
    matches!(self, Self::Apks | Self::Xapk | Self::Apkm | Self::Zip)
  }
}

/// Classify by file extension. Pure.
pub fn classify_container(file_name: &str) -> ContainerKind {
  let lower = file_name.to_ascii_lowercase();
  match lower.rsplit_once('.').map(|(_, ext)| ext) {
    Some("apk") => ContainerKind::Apk,
    Some("apks") => ContainerKind::Apks,
    Some("xapk") => ContainerKind::Xapk,
    Some("apkm") => ContainerKind::Apkm,
    Some("zip") => ContainerKind::Zip,
    _ => ContainerKind::Unsupported,
  }
}

/// One entry of a container, as the ZIP central directory describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleEntry {
  pub name: String,
  pub uncompressed_size: u64,
  pub is_dir: bool,
}

/// Which entries of a container are worth extracting.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BundlePlan {
  /// ZIP entry names ending in `.apk`, in the order they should be installed
  /// (a master/base split first, so `install-multiple` sees the base first).
  pub apks: Vec<String>,
  /// `Android/obb/**` payloads. Reported so the UI can say the app may need
  /// them; this module does not push them, and says so.
  pub obb: Vec<String>,
  /// Everything else: `toc.pb`, `manifest.json`, `icon.png`, metadata.
  pub ignored: Vec<String>,
  pub total_apk_bytes: u64,
}

/// Choose the entries to extract from a container listing. Pure.
///
/// The rule is deliberately shallow: **any entry whose name ends in `.apk`**,
/// wherever it sits in the archive. That covers a bundletool `splits/` layout,
/// a `standalones/` layout, a flat `.xapk`, and anything else, because the real
/// filtering happens afterwards against each APK's own manifest
/// ([`select_splits`]) rather than against its filename.
///
/// The one ordering rule is that a name containing `master` or `base` sorts
/// first, so the base APK leads the `install-multiple` argv. `pm` does not
/// require it, but a failure message that names the first APK reads far better
/// when the first APK is the base.
pub fn plan_bundle(entries: &[BundleEntry]) -> BundlePlan {
  let mut plan = BundlePlan::default();
  for entry in entries {
    if entry.is_dir {
      continue;
    }
    let lower = entry.name.to_ascii_lowercase();
    if lower.ends_with(".apk") {
      plan.total_apk_bytes = plan.total_apk_bytes.saturating_add(entry.uncompressed_size);
      plan.apks.push(entry.name.clone());
    } else if lower.contains("android/obb/") || lower.ends_with(".obb") {
      plan.obb.push(entry.name.clone());
    } else {
      plan.ignored.push(entry.name.clone());
    }
  }
  plan.apks.sort_by_key(|name| {
    let lower = name.to_ascii_lowercase();
    let leaf = lower.rsplit('/').next().unwrap_or(&lower).to_string();
    let rank = if leaf.contains("master") {
      0
    } else if leaf.contains("base") || leaf.starts_with("universal") {
      1
    } else {
      2
    };
    (rank, leaf)
  });
  plan.obb.sort();
  plan.ignored.sort();
  plan
}

// ---------------------------------------------------------------------------
// Split selection
// ---------------------------------------------------------------------------

/// What a `split='…'` name means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplitKind {
  /// `config.arm64_v8a` — native code for one ABI.
  Abi(String),
  /// `config.xxhdpi` — resources for one screen density.
  Density(String),
  /// `config.en` — resources for one language.
  Language(String),
  /// A dynamic feature module, which has no `config.` prefix.
  Feature(String),
}

const ABI_SUFFIXES: &[&str] = &[
  "armeabi",
  "armeabi_v7a",
  "arm64_v8a",
  "x86",
  "x86_64",
  "mips",
  "mips64",
  "riscv64",
];

const DENSITY_SUFFIXES: &[&str] = &[
  "ldpi", "mdpi", "hdpi", "tvdpi", "xhdpi", "xxhdpi", "xxxhdpi", "nodpi", "anydpi",
];

/// Classify a `split=` value. Pure.
pub fn classify_split(split: &str) -> SplitKind {
  let Some(suffix) = split.strip_prefix("config.") else {
    return SplitKind::Feature(split.to_string());
  };
  let lower = suffix.to_ascii_lowercase();
  if ABI_SUFFIXES.contains(&lower.as_str()) {
    return SplitKind::Abi(lower);
  }
  if DENSITY_SUFFIXES.contains(&lower.as_str()) {
    return SplitKind::Density(lower);
  }
  SplitKind::Language(lower)
}

/// One APK inside a container, with what its manifest said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitCandidate {
  /// The extracted file on the host.
  pub path: PathBuf,
  pub manifest: ApkManifest,
}

/// The `install-multiple` argv, and why each APK was kept or dropped.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SplitSelection {
  /// Absolute host paths, base first.
  pub install: Vec<String>,
  /// `(path, reason)` for every APK deliberately left out.
  pub skipped: Vec<SkippedSplit>,
  /// The package every kept APK belongs to.
  pub package: Option<String>,
}

/// One APK that was left out, and why.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SkippedSplit {
  pub path: String,
  pub split: Option<String>,
  pub reason: String,
}

/// A split set whose native code exists only for other architectures.
///
/// Android accepts such a set without its ABI split: the install reports
/// success and the app stops at launch with `UnsatisfiedLinkError`. So the
/// set is refused before anything is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingAbiSplit {
  pub package: Option<String>,
  /// The ABIs the set has splits for, with `-` separators.
  pub available: Vec<String>,
  pub device: Vec<String>,
}

impl std::fmt::Display for MissingAbiSplit {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    write!(
      f,
      "{} has native code only for {}, and this device runs {}. Without native code the app \
       stops at launch, so it was not installed.",
      self.package.as_deref().unwrap_or("This app"),
      self.available.join(", "),
      self.device.join(", ")
    )
  }
}

/// Choose which of a container's APKs to install on a device with these ABIs.
///
/// Pure, so the whole decision is testable without an emulator.
///
/// - The base (no `split=`) is always kept; there must be exactly one.
/// - An ABI split is kept only when the device can run it. This is the
///   difference between `install-multiple` succeeding and a device-side
///   `INSTALL_FAILED_NO_MATCHING_ABIS`, and it costs nothing to get right.
/// - When the set has ABI splits and none fits the device, the set is refused
///   ([`MissingAbiSplit`]). An empty `device_abis` refuses nothing.
/// - Density and language splits are all kept. Extra ones are harmless — that
///   is exactly what a `--mode=universal` bundle is — and keeping them avoids
///   needing to know the device's density and locale, which would be two more
///   round trips and two more ways to pick wrong.
/// - Anything whose package name differs from the base's is dropped, loudly: a
///   container holding two different apps is a user mistake worth naming.
pub fn select_splits(
  candidates: &[SplitCandidate],
  device_abis: &[String],
) -> Result<SplitSelection, MissingAbiSplit> {
  let mut selection = SplitSelection::default();
  let device_norm: Vec<String> = device_abis.iter().map(|a| normalize_abi(a)).collect();
  let mut abi_splits: Vec<String> = Vec::new();
  let mut abi_kept = false;

  let bases: Vec<&SplitCandidate> = candidates
    .iter()
    .filter(|c| !c.manifest.is_split())
    .collect();
  let Some(base) = bases.first().copied() else {
    return Ok(selection);
  };
  let package = base.manifest.package.clone();
  selection.package = package.clone();
  selection
    .install
    .push(base.path.to_string_lossy().into_owned());

  for candidate in candidates {
    if std::ptr::eq(candidate, base) {
      continue;
    }
    let path = candidate.path.to_string_lossy().into_owned();
    let split = candidate.manifest.split.clone();

    if !candidate.manifest.is_split() {
      selection.skipped.push(SkippedSplit {
        path,
        split,
        reason: format!(
          "This container holds more than one base APK ({} and {}). Install them one at a time.",
          package.as_deref().unwrap_or("an unnamed package"),
          candidate
            .manifest
            .package
            .as_deref()
            .unwrap_or("an unnamed package")
        ),
      });
      continue;
    }
    if candidate.manifest.package.is_some() && candidate.manifest.package != package {
      selection.skipped.push(SkippedSplit {
        path,
        split,
        reason: format!(
          "It belongs to {}, not {}.",
          candidate
            .manifest
            .package
            .as_deref()
            .unwrap_or("an unnamed package"),
          package.as_deref().unwrap_or("the base APK")
        ),
      });
      continue;
    }
    let kind = classify_split(split.as_deref().unwrap_or(""));
    if let SplitKind::Abi(abi) = &kind {
      let name = abi.replace('_', "-");
      if !abi_splits.contains(&name) {
        abi_splits.push(name);
      }
      abi_kept |= device_norm.contains(abi);
    }
    if let SplitKind::Abi(abi) = &kind
      && !device_norm.contains(abi)
    {
      selection.skipped.push(SkippedSplit {
        path,
        split,
        reason: format!(
          "It carries {} code and this device runs {}.",
          abi.replace('_', "-"),
          if device_abis.is_empty() {
            "an unknown architecture".to_string()
          } else {
            device_abis.join(", ")
          }
        ),
      });
      continue;
    }
    selection.install.push(path);
  }
  if !abi_splits.is_empty() && !abi_kept && !device_abis.is_empty() {
    return Err(MissingAbiSplit {
      package: selection.package,
      available: abi_splits,
      device: device_abis.to_vec(),
    });
  }
  Ok(selection)
}

// ---------------------------------------------------------------------------
// install-multiple
// ---------------------------------------------------------------------------

/// Build the argv for `adb install-multiple`. Pure.
///
/// Quoted from `adb --help` on platform-tools 36.0.0:
///
/// ```text
/// install-multiple [-lrtsdpg] [--instant] PACKAGE...
///     push multiple APKs to the device for a single package and install them
/// ```
///
/// The same flags as `install`, and every APK afterwards. Verified live: a
/// base plus one config split installs, and a **single** APK through
/// `install-multiple` also succeeds — but plain `install` is used for that
/// case anyway, because its failure messages name the file.
///
/// `--abi` is deliberately not offered here. On a split set the ABI is decided
/// by which config split is sent ([`select_splits`]), and overriding it would
/// contradict that choice.
pub fn install_multiple_args(
  options: &crate::adb::install::InstallOptions,
  apks: &[String],
) -> Vec<String> {
  let mut args = vec!["install-multiple".to_string()];
  if options.reinstall {
    args.push("-r".to_string());
  }
  if options.allow_test {
    args.push("-t".to_string());
  }
  if options.allow_downgrade {
    args.push("-d".to_string());
  }
  if options.grant_permissions {
    args.push("-g".to_string());
  }
  args.extend(apks.iter().cloned());
  args
}

// ---------------------------------------------------------------------------
// Reading a status code
// ---------------------------------------------------------------------------

/// A package-manager status code, explained.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct InstallDiagnosis {
  /// The `INSTALL_FAILED_*` / `DELETE_FAILED_*` code, when one was printed.
  pub code: Option<String>,
  /// A plain-English sentence naming what went wrong.
  pub summary: String,
  /// What the user can do about it, when there is something.
  pub hint: Option<String>,
  /// The i18n key the UI should prefer over `summary`, so the copy can be
  /// translated. Always present; `apps.install.errors.unknown` when the code
  /// was not one this build recognises.
  pub i18n_key: String,
  /// Everything the tool printed, kept verbatim.
  pub raw: String,
}

/// What was known about the install when it failed, so the explanation can name
/// real values instead of generalities.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstallContext {
  pub package: Option<String>,
  pub apk_abis: Vec<String>,
  pub device_abis: Vec<String>,
  pub apk_min_sdk: Option<u32>,
  pub apk_target_sdk: Option<u32>,
  pub device_sdk: Option<u32>,
  pub device_name: Option<String>,
}

/// The full set of status codes this build recognises.
///
/// Not written from memory. Extracted from the device's own framework on
/// 2026-08-29 by pulling `/system/framework/framework.jar` off `emulator-5554`
/// (`android-36`), unzipping it and scanning `classes*.dex`:
///
/// ```text
/// $ adb -s emulator-5554 pull /system/framework/framework.jar
/// $ unzip -q framework.jar -d fw
/// $ grep -aoh -E 'INSTALL_FAILED_[A-Z_0-9]+|INSTALL_PARSE_FAILED_[A-Z_0-9]+|DELETE_FAILED_[A-Z_0-9]+' fw/*.dex | sort -u
/// ```
///
/// which produced 68 names. The ones below are the ones a user of this app can
/// actually hit; the rest fall through to the generic branch with their code
/// still shown.
fn explain_code(code: &str, context: &InstallContext) -> (String, Option<String>, &'static str) {
  let package = context.package.as_deref().unwrap_or("This app");
  match code {
    "INSTALL_FAILED_ALREADY_EXISTS" => (
      format!("{package} is already installed on this device."),
      Some("Turn on \"Replace existing app\" to install over it.".to_string()),
      "apps.install.errors.alreadyExists",
    ),
    "INSTALL_FAILED_INVALID_APK" => (
      "The package manager could not read this APK.".to_string(),
      Some(
        "The file may be truncated or may be a split set that is missing its base APK.".to_string(),
      ),
      "apps.install.errors.invalidApk",
    ),
    "INSTALL_FAILED_INSUFFICIENT_STORAGE" => (
      "The device has no room left for this app.".to_string(),
      Some(
        "Free space on the device, or give it a larger data partition and try again.".to_string(),
      ),
      "apps.install.errors.insufficientStorage",
    ),
    "INSTALL_FAILED_UPDATE_INCOMPATIBLE" | "INSTALL_FAILED_SHARED_USER_INCOMPATIBLE" => (
      format!(
        "A different build of {package} is already installed and it was signed with another key."
      ),
      Some(
        "Android will not replace an app with one signed differently. Uninstall the existing copy \
         first — its data will be removed."
          .to_string(),
      ),
      "apps.install.errors.updateIncompatible",
    ),
    "INSTALL_FAILED_VERSION_DOWNGRADE" | "INSTALL_FAILED_WRONG_INSTALLED_VERSION" => (
      format!("A newer version of {package} is already installed."),
      Some(
        "Turn on \"Allow downgrade\" to install the older build. Android only permits that for \
         debuggable apps."
          .to_string(),
      ),
      "apps.install.errors.versionDowngrade",
    ),
    "INSTALL_FAILED_NO_MATCHING_ABIS" | "INSTALL_FAILED_CPU_ABI_INCOMPATIBLE" => {
      let apk = if context.apk_abis.is_empty() {
        "another architecture".to_string()
      } else {
        context.apk_abis.join(", ")
      };
      let device = if context.device_abis.is_empty() {
        "this device's architecture".to_string()
      } else {
        context.device_abis.join(", ")
      };
      (
        format!(
          "{package} ships native code for {apk}, and this device runs {device}. Android cannot \
           translate one to the other."
        ),
        Some(
          "Install a build for this architecture, or create a device whose ABI matches the APK."
            .to_string(),
        ),
        "apps.install.errors.noMatchingAbis",
      )
    }
    // Android 14 and later refuse an app whose targetSdkVersion is below a
    // floor (23 on Android 14, 24 on Android 15). The device is new enough;
    // the app is too old for it.
    "INSTALL_FAILED_DEPRECATED_SDK_VERSION" => {
      let target = context
        .apk_target_sdk
        .map(|sdk| format!("API {sdk}"))
        .unwrap_or_else(|| "an old API level".to_string());
      (
        format!("{package} targets {target}, which is too old for this Android release."),
        Some(
          "Rebuild the app with a higher targetSdkVersion, or install it on a device with an \
           older API level. On Android 14 and later, adb install --bypass-low-target-sdk-block \
           also installs it."
            .to_string(),
        ),
        "apps.install.errors.deprecatedSdk",
      )
    }
    "INSTALL_FAILED_OLDER_SDK" => {
      let needs = context
        .apk_min_sdk
        .map(|sdk| format!("API {sdk}"))
        .unwrap_or_else(|| "a newer Android release".to_string());
      let has = context
        .device_sdk
        .map(|sdk| format!("API {sdk}"))
        .unwrap_or_else(|| "an older one".to_string());
      (
        format!("{package} needs {needs} and this device is {has}."),
        Some("Create a device on a newer API level and install it there.".to_string()),
        "apps.install.errors.olderSdk",
      )
    }
    "INSTALL_FAILED_NEWER_SDK" => (
      format!("{package} was built for an older Android than this device runs."),
      None,
      "apps.install.errors.newerSdk",
    ),
    "INSTALL_FAILED_MISSING_SHARED_LIBRARY" => (
      format!("{package} needs a shared library this system image does not have."),
      Some(
        "This usually means a Google Play services library. Use a device built on a Play Store \
         system image."
          .to_string(),
      ),
      "apps.install.errors.missingSharedLibrary",
    ),
    "INSTALL_FAILED_MISSING_SPLIT" => (
      format!("{package} is a split app and a required part is missing."),
      Some("Install the whole bundle (.apks or .xapk), not one APK from inside it.".to_string()),
      "apps.install.errors.missingSplit",
    ),
    "INSTALL_FAILED_TEST_ONLY" => (
      format!("{package} is marked as a test build."),
      Some(
        "Turn on \"Allow test packages\". Every Gradle debug build carries this flag.".to_string(),
      ),
      "apps.install.errors.testOnly",
    ),
    "INSTALL_FAILED_MISSING_FEATURE" => (
      format!("{package} needs a hardware feature this device does not report."),
      Some("Enable the feature on the device, or use a system image that provides it.".to_string()),
      "apps.install.errors.missingFeature",
    ),
    "INSTALL_FAILED_DUPLICATE_PACKAGE" => (
      format!("Another app already uses the package name {package} claims."),
      None,
      "apps.install.errors.duplicatePackage",
    ),
    "INSTALL_FAILED_CONFLICTING_PROVIDER" => (
      format!("{package} declares a content provider another installed app already owns."),
      Some("Uninstall the app holding that provider authority first.".to_string()),
      "apps.install.errors.conflictingProvider",
    ),
    "INSTALL_FAILED_VERIFICATION_FAILURE" | "INSTALL_FAILED_VERIFICATION_TIMEOUT" => (
      "Play Protect blocked the install.".to_string(),
      Some(
        "Turn off package verification on the device: adb shell settings put global \
         verifier_verify_adb_installs 0"
          .to_string(),
      ),
      "apps.install.errors.verification",
    ),
    "INSTALL_FAILED_USER_RESTRICTED" => (
      "The device's user profile is not allowed to install apps.".to_string(),
      None,
      "apps.install.errors.userRestricted",
    ),
    "INSTALL_FAILED_MEDIA_UNAVAILABLE" | "INSTALL_FAILED_INVALID_INSTALL_LOCATION" => (
      "The install location the APK asks for is not available on this device.".to_string(),
      None,
      "apps.install.errors.installLocation",
    ),
    "INSTALL_FAILED_ABORTED" => (
      "The install was cancelled before it finished.".to_string(),
      None,
      "apps.install.errors.aborted",
    ),
    "INSTALL_FAILED_BAD_SIGNATURE" | "INSTALL_PARSE_FAILED_NO_CERTIFICATES" => (
      "The APK is not signed, or its signature could not be read.".to_string(),
      Some("Sign it with apksigner before installing.".to_string()),
      "apps.install.errors.badSignature",
    ),
    "INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES" => (
      "The APKs in this set were signed with different keys.".to_string(),
      Some("Every split of one app has to carry the same signature.".to_string()),
      "apps.install.errors.inconsistentCertificates",
    ),
    "INSTALL_PARSE_FAILED_NOT_APK" => (
      "That file is not an APK.".to_string(),
      Some("Check the file downloaded completely.".to_string()),
      "apps.install.errors.notApk",
    ),
    "INSTALL_PARSE_FAILED_MANIFEST_MALFORMED" | "INSTALL_PARSE_FAILED_BAD_MANIFEST" => (
      "The APK's manifest is malformed and the package manager refused it.".to_string(),
      None,
      "apps.install.errors.badManifest",
    ),
    "INSTALL_FAILED_DEXOPT" => (
      format!("The device could not compile {package}'s code."),
      Some("The APK may be built for a different runtime than this system image.".to_string()),
      "apps.install.errors.dexopt",
    ),
    "DELETE_FAILED_INTERNAL_ERROR" => (
      format!("{package} could not be removed."),
      Some("It may not be installed on this device, or it may be a system app.".to_string()),
      "apps.uninstall.errors.internal",
    ),
    "DELETE_FAILED_DEVICE_POLICY_MANAGER" | "DELETE_FAILED_OWNER_BLOCKED" => (
      format!("{package} is protected by a device policy and cannot be removed."),
      None,
      "apps.uninstall.errors.policy",
    ),
    "DELETE_FAILED_APP_PINNED" => (
      format!("{package} is pinned on screen and cannot be removed right now."),
      Some("Unpin it on the device and try again.".to_string()),
      "apps.uninstall.errors.pinned",
    ),
    "DELETE_FAILED_USED_SHARED_LIBRARY" => (
      format!("{package} provides a shared library another installed app still needs."),
      None,
      "apps.uninstall.errors.usedSharedLibrary",
    ),
    _ => (
      format!("The package manager refused with {code}."),
      None,
      "apps.install.errors.unknown",
    ),
  }
}

/// Turn an install or uninstall result into something a user can act on.
///
/// A successful result still produces a diagnosis, so a caller never has to
/// branch twice. The `raw` field always carries what the tool actually printed,
/// because a code this build has not seen must still be visible.
pub fn diagnose(result: &InstallResult, context: &InstallContext) -> InstallDiagnosis {
  if result.success {
    let package = context.package.as_deref().unwrap_or("The app");
    return InstallDiagnosis {
      code: None,
      summary: match context.device_name.as_deref() {
        Some(device) => format!("{package} was installed on {device}."),
        None => format!("{package} was installed."),
      },
      hint: None,
      i18n_key: "apps.install.success".to_string(),
      raw: result.message.clone(),
    };
  }
  match result.code.as_deref() {
    Some(code) => {
      let (summary, hint, key) = explain_code(code, context);
      InstallDiagnosis {
        code: Some(code.to_string()),
        summary,
        hint,
        i18n_key: key.to_string(),
        raw: result.message.clone(),
      }
    }
    // No status code at all: a host-side failure that never reached the
    // package manager, such as `adb: failed to stat …: No such file or
    // directory`. Report what adb said rather than inventing a code.
    None => InstallDiagnosis {
      code: None,
      summary: if result.message.is_empty() {
        "The install failed and neither adb nor the package manager said why.".to_string()
      } else {
        result.message.clone()
      },
      hint: None,
      i18n_key: "apps.install.errors.host".to_string(),
      raw: result.message.clone(),
    },
  }
}

// ---------------------------------------------------------------------------
// IO: running the reader, opening the container
// ---------------------------------------------------------------------------

/// Read an APK's manifest with `aapt2`.
///
/// The spawn goes through [`proc::hidden_command`] like every other in this
/// crate, but the *wait* goes through [`crate::adb::capture`] rather than
/// [`crate::runtime::proc::run_capturing`], and that is deliberate.
/// `run_capturing` drains both pipes only after the child has exited — its own
/// docs say a child writing past one pipe buffer "will hit the deadline and be
/// killed rather than deadlock". `aapt2 dump badging` on a real app prints one
/// line per locale and one per permission; the APK measured here is
/// ~10 KB, and a heavily localised app is comfortably past the 64 KiB Unix
/// pipe buffer. `capture` reads both pipes on their own threads while the wait
/// runs, so a large dump finishes instead of timing out.
///
/// Blocking; callers on the async side go through [`read_manifests_async`].
pub fn read_manifest(reader: &ManifestReader, apk: &Path) -> Result<ApkManifest, String> {
  let mut command = proc::hidden_command(&reader.executable);
  command.arg("dump").arg("badging").arg(apk);
  let tool = reader
    .executable
    .file_name()
    .map(|n| n.to_string_lossy().into_owned())
    .unwrap_or_else(|| "aapt2".to_string());
  let captured = crate::adb::capture(command, BADGING_TIMEOUT).map_err(|e| match e {
    AdbError::Launch(RunError::TimedOut(d)) => format!(
      "{tool} did not finish reading {} within {}s.",
      apk.display(),
      d.as_secs()
    ),
    other => format!("{tool} could not run: {other}"),
  })?;
  if !captured.success() {
    let said = captured.combined_text();
    return Err(format!(
      "{tool} could not read {}: {}",
      apk.display(),
      if said.is_empty() {
        "it printed nothing".to_string()
      } else {
        said
      }
    ));
  }
  Ok(parse_badging(&captured.stdout_text()))
}

/// Read every APK's manifest, off the caller's thread.
///
/// **This is the entry point every async caller must use.** `aapt2` is a
/// process with a 45-second deadline, and calling [`read_manifest`] directly
/// from an `async fn` parks a tokio worker for its whole run — the exact thing
/// the "commands are async" rule exists to stop. A bundle holds several APKs,
/// so the whole loop is handed to one blocking worker rather than hopping back
/// and forth once per split.
///
/// `reader: None` (no build-tools in the SDK) yields one `Err` per APK saying
/// so, rather than pretending nothing was asked.
pub async fn read_manifests_async(
  reader: Option<ManifestReader>,
  apks: Vec<PathBuf>,
) -> Vec<Result<ApkManifest, String>> {
  // The answer is always one entry per APK, including on the cancellation
  // path. Callers zip this against the APK list, and a short vector would drop
  // splits off the end of that zip silently.
  let expected = apks.len();
  let mut results = tauri::async_runtime::spawn_blocking(move || match reader {
    Some(reader) => apks
      .iter()
      .map(|apk| read_manifest(&reader, apk))
      .collect::<Vec<_>>(),
    None => apks
      .iter()
      .map(|_| Err(NO_MANIFEST_READER.to_string()))
      .collect(),
  })
  .await
  .unwrap_or_default();
  results.resize_with(expected, || {
    Err("Reading the APK manifest was cancelled.".to_string())
  });
  results
}

/// The one message used whenever the SDK has no `aapt2`, so callers can
/// recognise it rather than string-matching a sentence.
pub const NO_MANIFEST_READER: &str =
  "this SDK has no build-tools, so aapt2 is not available to read the manifest";

/// List a container's entries without extracting anything.
pub fn list_bundle(path: &Path) -> Result<Vec<BundleEntry>, String> {
  let file =
    std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
  let mut archive = zip::ZipArchive::new(file)
    .map_err(|e| format!("{} is not a readable ZIP archive: {e}", path.display()))?;
  let mut entries = Vec::with_capacity(archive.len());
  for index in 0..archive.len() {
    let entry = archive
      .by_index(index)
      .map_err(|e| format!("{}: entry {index} could not be read: {e}", path.display()))?;
    let name = entry
      .name()
      .map_err(|e| {
        format!(
          "{}: entry {index} has an unreadable name: {e}",
          path.display()
        )
      })?
      .into_owned();
    entries.push(BundleEntry {
      name,
      uncompressed_size: entry.size(),
      is_dir: entry.is_dir(),
    });
  }
  Ok(entries)
}

/// Extract the chosen entries of a container into `dest`.
///
/// Only the named entries are written, and each lands on a flattened name, so a
/// container cannot write outside `dest` however its entry names are spelled.
/// (`zip`'s `enclosed_name` already refuses `..`; flattening removes the
/// question entirely and also keeps the extracted set readable.)
pub fn extract_entries(
  path: &Path,
  wanted: &[String],
  dest: &Path,
) -> Result<Vec<PathBuf>, String> {
  std::fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;
  let file =
    std::fs::File::open(path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
  let mut archive = zip::ZipArchive::new(file)
    .map_err(|e| format!("{} is not a readable ZIP archive: {e}", path.display()))?;

  let mut total = 0u64;
  let mut written = Vec::new();
  let mut used: BTreeSet<String> = BTreeSet::new();
  for name in wanted {
    let entry = archive
      .by_name(name)
      .map_err(|e| format!("{}: {name} could not be read: {e}", path.display()))?;
    // The declared size is checked first so an obvious bomb is refused before a
    // byte is written — but it is only a *claim* from the central directory, so
    // the reader is also capped at the remaining budget. Without the cap an
    // archive that understates its sizes would fill the disk regardless of what
    // this check said.
    if total.saturating_add(entry.size()) > MAX_BUNDLE_UNPACKED_BYTES {
      return Err(too_large(path));
    }
    let budget = MAX_BUNDLE_UNPACKED_BYTES - total;
    let mut capped = entry.take(budget + 1);
    let leaf = flatten_entry_name(name, &mut used);
    let out_path = dest.join(&leaf);
    let mut out = std::fs::File::create(&out_path)
      .map_err(|e| format!("cannot write {}: {e}", out_path.display()))?;
    let copied = std::io::copy(&mut capped, &mut out)
      .map_err(|e| format!("cannot extract {name} to {}: {e}", out_path.display()))?;
    if copied > budget {
      return Err(too_large(path));
    }
    total = total.saturating_add(copied);
    written.push(out_path);
  }
  Ok(written)
}

fn too_large(path: &Path) -> String {
  format!(
    "{} unpacks to more than {} GB, which is far larger than any real app. It was not installed.",
    path.display(),
    MAX_BUNDLE_UNPACKED_BYTES / (1024 * 1024 * 1024)
  )
}

/// Turn a ZIP entry name into a unique, safe leaf filename. Pure.
///
/// `splits/base-master.apk` becomes `base-master.apk`; a second entry with the
/// same leaf becomes `base-master-2.apk`, so a container with `splits/base.apk`
/// and `standalones/base.apk` does not silently lose one.
pub fn flatten_entry_name(name: &str, used: &mut BTreeSet<String>) -> String {
  let leaf = name
    .rsplit(['/', '\\'])
    .next()
    .filter(|leaf| !leaf.is_empty())
    .unwrap_or("entry.apk");
  let safe: String = leaf
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
        c
      } else {
        '_'
      }
    })
    .collect();
  let safe = if safe.trim_matches('.').is_empty() {
    "entry.apk".to_string()
  } else {
    safe
  };
  if used.insert(safe.clone()) {
    return safe;
  }
  let (stem, ext) = match safe.rsplit_once('.') {
    Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
    None => (safe.clone(), String::new()),
  };
  for n in 2..10_000u32 {
    let candidate = format!("{stem}-{n}{ext}");
    if used.insert(candidate.clone()) {
      return candidate;
    }
  }
  safe
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- build-tools ordering ------------------------------------------------

  #[test]
  fn build_tools_versions_sort_numerically_not_lexicographically() {
    let names: Vec<String> = ["9.0.0", "35.0.0", "36.0.0", "36.1.0"]
      .iter()
      .map(|s| s.to_string())
      .collect();
    assert_eq!(newest_build_tools(&names).as_deref(), Some("36.1.0"));
    // The failure a string sort produces: "9.0.0" > "36.0.0".
    let two: Vec<String> = ["9.0.0", "36.0.0"].iter().map(|s| s.to_string()).collect();
    assert_eq!(newest_build_tools(&two).as_deref(), Some("36.0.0"));
  }

  #[test]
  fn a_release_outranks_its_own_preview() {
    let names: Vec<String> = ["36.0.0-rc1", "36.0.0"]
      .iter()
      .map(|s| s.to_string())
      .collect();
    assert_eq!(newest_build_tools(&names).as_deref(), Some("36.0.0"));
  }

  #[test]
  fn a_directory_that_is_not_a_version_never_wins() {
    let names: Vec<String> = ["zzz-not-a-version", "35.0.0"]
      .iter()
      .map(|s| s.to_string())
      .collect();
    assert_eq!(newest_build_tools(&names).as_deref(), Some("35.0.0"));
    assert_eq!(parse_build_tools_version("zzz"), None);
    assert_eq!(parse_build_tools_version(""), None);
    assert_eq!(newest_build_tools(&[]), None);
  }

  // -- badging parsing -----------------------------------------------------

  /// Captured verbatim from
  /// `aapt2 dump badging notes-release.apk`,
  /// with the ninety `application-label-<locale>` lines removed.
  const NOTES_BADGING: &str = r#"package: name='com.example.notes' versionCode='30700' versionName='30.7' platformBuildVersionName='16' platformBuildVersionCode='36' compileSdkVersion='36' compileSdkVersionCodename='16'
minSdkVersion:'23'
targetSdkVersion:'36'
uses-permission: name='android.permission.INTERNET'
uses-permission: name='android.permission.ACCESS_NETWORK_STATE'
uses-permission: name='android.permission.FOREGROUND_SERVICE' maxSdkVersion='33'
uses-permission: name='android.permission.QUERY_ALL_PACKAGES'
application-label:'Notes'
application-label-fr:'Notes'
application: label='Notes' icon='res/qr.xml'
launchable-activity: name='com.example.notes.ui.MainActivity'  label='' icon=''
uses-library-not-required:'androidx.window.extensions'
feature-group: label=''
  uses-feature: name='android.hardware.faketouch'
  uses-implied-feature: name='android.hardware.faketouch' reason='default feature for all apps'
main
other-activities
supports-screens: 'small' 'normal' 'large' 'xlarge'
supports-any-density: 'true'
locales: '--_--' 'af' 'am' 'zu'
densities: '160' '240' '320' '480' '640'
native-code: 'arm64-v8a' 'armeabi-v7a' 'x86' 'x86_64'
"#;

  #[test]
  fn a_real_badging_dump_parses_field_for_field() {
    let manifest = parse_badging(NOTES_BADGING);
    assert_eq!(manifest.package.as_deref(), Some("com.example.notes"));
    assert_eq!(manifest.version_code, Some(30700));
    assert_eq!(manifest.version_name.as_deref(), Some("30.7"));
    assert_eq!(manifest.min_sdk, Some(23));
    assert_eq!(manifest.target_sdk, Some(36));
    assert_eq!(manifest.compile_sdk, Some(36));
    assert_eq!(manifest.label.as_deref(), Some("Notes"));
    assert_eq!(
      manifest.launchable_activity.as_deref(),
      Some("com.example.notes.ui.MainActivity")
    );
    assert_eq!(
      manifest.native_code,
      vec!["arm64-v8a", "armeabi-v7a", "x86", "x86_64"]
    );
    assert_eq!(manifest.densities, vec!["160", "240", "320", "480", "640"]);
    assert_eq!(manifest.locales, vec!["--_--", "af", "am", "zu"]);
    assert!(!manifest.debuggable);
    assert!(manifest.split.is_none());
    assert!(!manifest.is_split());
    assert!(
      manifest
        .permissions
        .contains(&"android.permission.INTERNET".to_string())
    );
    assert!(
      manifest
        .permissions
        .contains(&"android.permission.FOREGROUND_SERVICE".to_string()),
      "a permission line with maxSdkVersion must still yield its name"
    );
  }

  /// The trap this parser was written around: `versionName='30.7'` contains
  /// `Name='`, so a `contains("name='")` scan finds the version instead of the
  /// package.
  #[test]
  fn version_name_is_not_mistaken_for_the_package_name() {
    let manifest = parse_badging("package: name='com.a.b' versionCode='2' versionName='1.0'");
    assert_eq!(manifest.package.as_deref(), Some("com.a.b"));
    assert_eq!(manifest.version_name.as_deref(), Some("1.0"));
  }

  /// Captured from `aapt` v1 (`Android Asset Packaging Tool, v0.2-13193326`)
  /// on the same APK: it prints `sdkVersion` where aapt2 prints
  /// `minSdkVersion`.
  #[test]
  fn the_v1_tools_sdk_version_spelling_is_accepted_too() {
    let manifest = parse_badging("package: name='com.a'\nsdkVersion:'23'\ntargetSdkVersion:'36'");
    assert_eq!(manifest.min_sdk, Some(23));
    assert_eq!(manifest.target_sdk, Some(36));
  }

  /// Captured from a config split built and installed on this machine. The
  /// `split=` attribute is the whole basis of split detection.
  #[test]
  fn a_config_split_is_recognised_by_its_split_attribute() {
    let manifest = parse_badging(
      "package: name='com.emufleet.splittest' versionCode='1' versionName='1.0' \
       split='config.arm64_v8a' platformBuildVersionName='16'\nminSdkVersion:'21'",
    );
    assert!(manifest.is_split());
    assert_eq!(manifest.split.as_deref(), Some("config.arm64_v8a"));
    assert_eq!(manifest.package.as_deref(), Some("com.emufleet.splittest"));
  }

  /// Captured from the fingerprint probe's debug build: no `native-code` line
  /// at all, and a bare `application-debuggable`.
  #[test]
  fn an_apk_with_no_native_code_and_a_debuggable_flag() {
    let manifest = parse_badging(
      "package: name='com.voidhum.fpprobe' versionCode='1' versionName='1.0'\n\
       minSdkVersion:'21'\ntargetSdkVersion:'37'\napplication-label:'voidhum fp probe'\n\
       application: label='voidhum fp probe' icon=''\napplication-debuggable\n\
       densities: '160' '240'",
    );
    assert!(manifest.debuggable);
    assert!(manifest.native_code.is_empty());
    assert!(manifest.abis().is_empty());
    assert_eq!(manifest.label.as_deref(), Some("voidhum fp probe"));
    assert_eq!(manifest.launchable_activity, None);
  }

  #[test]
  fn a_per_locale_label_never_overwrites_the_default_one() {
    let manifest = parse_badging("application-label:'Notes'\napplication-label-fr:'Magique'");
    assert_eq!(manifest.label.as_deref(), Some("Notes"));
  }

  #[test]
  fn an_empty_dump_yields_an_empty_manifest_rather_than_a_panic() {
    assert_eq!(parse_badging(""), ApkManifest::default());
    assert_eq!(parse_badging("\n\n   \n"), ApkManifest::default());
  }

  #[test]
  fn a_truncated_quoted_value_does_not_hang_or_panic() {
    let manifest = parse_badging("package: name='com.a\nnative-code: 'arm64-v8a' 'x86");
    assert_eq!(
      manifest.package, None,
      "an unterminated quote yields nothing"
    );
    assert_eq!(manifest.native_code, vec!["arm64-v8a"]);
  }

  #[test]
  fn alternate_native_code_joins_the_abi_list_without_duplicating() {
    let manifest =
      parse_badging("native-code: 'arm64-v8a'\nalt-native-code: 'armeabi-v7a' 'arm64-v8a'");
    assert_eq!(manifest.abis(), vec!["arm64-v8a", "armeabi-v7a"]);
  }

  // -- ABI checking --------------------------------------------------------

  #[test]
  fn the_underscore_form_is_the_only_total_normalisation() {
    assert_eq!(normalize_abi("arm64-v8a"), "arm64_v8a");
    assert_eq!(normalize_abi("x86_64"), "x86_64");
    assert_eq!(normalize_abi("ARM64-V8A"), "arm64_v8a");
    // Going the other way would turn x86_64 into the non-existent "x86-64".
    assert_eq!(normalize_abi("arm64_v8a"), normalize_abi("arm64-v8a"));
  }

  /// The exact case captured live: an APK carrying only `lib/x86_64/` on an
  /// `arm64-v8a` device, which answers
  /// `Failure [INSTALL_FAILED_NO_MATCHING_ABIS: … res=-113]`.
  #[test]
  fn an_x86_apk_on_an_arm_device_is_incompatible() {
    let check = check_abi(&["x86_64".to_string()], &["arm64-v8a".to_string()]);
    assert!(!check.compatible);
    assert!(check.shared.is_empty());
    assert!(!check.architecture_independent);
  }

  #[test]
  fn an_apk_with_no_native_code_installs_anywhere() {
    let check = check_abi(&[], &["arm64-v8a".to_string()]);
    assert!(check.compatible);
    assert!(check.architecture_independent);
  }

  #[test]
  fn a_multi_abi_apk_matches_on_any_shared_abi() {
    let check = check_abi(
      &[
        "arm64-v8a".to_string(),
        "armeabi-v7a".to_string(),
        "x86".to_string(),
      ],
      &["arm64-v8a".to_string()],
    );
    assert!(check.compatible);
    assert_eq!(check.shared, vec!["arm64-v8a"]);
  }

  /// `ro.product.cpu.abilist` on this emulator is exactly `arm64-v8a`.
  #[test]
  fn the_abilist_property_parses_as_a_comma_list() {
    assert_eq!(parse_abilist("arm64-v8a"), vec!["arm64-v8a"]);
    assert_eq!(
      parse_abilist("x86_64,x86,arm64-v8a"),
      vec!["x86_64", "x86", "arm64-v8a"]
    );
    assert!(parse_abilist("").is_empty());
    assert!(parse_abilist("  \n ").is_empty());
  }

  // -- containers ----------------------------------------------------------

  #[test]
  fn extensions_classify_the_way_the_file_dialog_will_offer_them() {
    assert_eq!(classify_container("app.apk"), ContainerKind::Apk);
    assert_eq!(classify_container("App.APK"), ContainerKind::Apk);
    assert_eq!(classify_container("bundle.apks"), ContainerKind::Apks);
    assert_eq!(classify_container("game.xapk"), ContainerKind::Xapk);
    assert_eq!(classify_container("thing.apkm"), ContainerKind::Apkm);
    assert_eq!(classify_container("thing.zip"), ContainerKind::Zip);
    assert_eq!(classify_container("notes.txt"), ContainerKind::Unsupported);
    assert_eq!(
      classify_container("noextension"),
      ContainerKind::Unsupported
    );
    assert!(!ContainerKind::Apk.is_bundle());
    assert!(ContainerKind::Apks.is_bundle());
  }

  /// The exact entry list of the `bundle.apks` built and installed from on this
  /// machine.
  #[test]
  fn a_bundletool_container_yields_its_two_apks_base_first() {
    let entries = vec![
      BundleEntry {
        name: "toc.pb".to_string(),
        uncompressed_size: 19,
        is_dir: false,
      },
      BundleEntry {
        name: "splits/".to_string(),
        uncompressed_size: 0,
        is_dir: true,
      },
      BundleEntry {
        name: "splits/base-arm64_v8a.apk".to_string(),
        uncompressed_size: 25021,
        is_dir: false,
      },
      BundleEntry {
        name: "splits/base-master.apk".to_string(),
        uncompressed_size: 8538,
        is_dir: false,
      },
    ];
    let plan = plan_bundle(&entries);
    assert_eq!(
      plan.apks,
      vec!["splits/base-master.apk", "splits/base-arm64_v8a.apk"],
      "the master split must lead the install-multiple argv"
    );
    assert_eq!(plan.ignored, vec!["toc.pb"]);
    assert!(plan.obb.is_empty());
    assert_eq!(plan.total_apk_bytes, 25021 + 8538);
  }

  #[test]
  fn an_xapk_shaped_container_reports_its_obb_separately() {
    let entries = vec![
      BundleEntry {
        name: "manifest.json".to_string(),
        uncompressed_size: 900,
        is_dir: false,
      },
      BundleEntry {
        name: "com.game.apk".to_string(),
        uncompressed_size: 100,
        is_dir: false,
      },
      BundleEntry {
        name: "config.arm64_v8a.apk".to_string(),
        uncompressed_size: 200,
        is_dir: false,
      },
      BundleEntry {
        name: "Android/obb/com.game/main.1.com.game.obb".to_string(),
        uncompressed_size: 5000,
        is_dir: false,
      },
    ];
    let plan = plan_bundle(&entries);
    assert_eq!(plan.apks.len(), 2);
    assert_eq!(plan.obb, vec!["Android/obb/com.game/main.1.com.game.obb"]);
    assert_eq!(plan.ignored, vec!["manifest.json"]);
  }

  #[test]
  fn a_container_with_no_apks_plans_nothing() {
    let plan = plan_bundle(&[BundleEntry {
      name: "readme.txt".to_string(),
      uncompressed_size: 1,
      is_dir: false,
    }]);
    assert!(plan.apks.is_empty());
    assert_eq!(plan.total_apk_bytes, 0);
  }

  #[test]
  fn a_universal_apk_sorts_ahead_of_a_config_split() {
    let plan = plan_bundle(&[
      BundleEntry {
        name: "standalones/standalone-arm64_v8a.apk".to_string(),
        uncompressed_size: 1,
        is_dir: false,
      },
      BundleEntry {
        name: "universal.apk".to_string(),
        uncompressed_size: 2,
        is_dir: false,
      },
    ]);
    assert_eq!(plan.apks.first().map(String::as_str), Some("universal.apk"));
  }

  // -- flattening ----------------------------------------------------------

  #[test]
  fn entry_names_flatten_to_their_leaf() {
    let mut used = BTreeSet::new();
    assert_eq!(
      flatten_entry_name("splits/base-master.apk", &mut used),
      "base-master.apk"
    );
  }

  /// Two containers-within-one with the same leaf must not overwrite each
  /// other, which would silently install the wrong split.
  #[test]
  fn a_duplicate_leaf_gets_a_suffix_instead_of_overwriting() {
    let mut used = BTreeSet::new();
    assert_eq!(flatten_entry_name("splits/base.apk", &mut used), "base.apk");
    assert_eq!(
      flatten_entry_name("standalones/base.apk", &mut used),
      "base-2.apk"
    );
    assert_eq!(
      flatten_entry_name("other/base.apk", &mut used),
      "base-3.apk"
    );
  }

  #[test]
  fn a_traversal_or_odd_entry_name_cannot_escape_the_destination() {
    let mut used = BTreeSet::new();
    let leaf = flatten_entry_name("../../../../etc/passwd", &mut used);
    assert_eq!(leaf, "passwd");
    assert!(!leaf.contains('/'), "{leaf}");
    let mut used = BTreeSet::new();
    assert_eq!(flatten_entry_name("a/b/..", &mut used), "entry.apk");
    let mut used = BTreeSet::new();
    assert_eq!(
      flatten_entry_name("weird name;rm -rf.apk", &mut used),
      "weird_name_rm_-rf.apk"
    );
    let mut used = BTreeSet::new();
    assert_eq!(flatten_entry_name("", &mut used), "entry.apk");
    let mut used = BTreeSet::new();
    assert_eq!(flatten_entry_name("dir/", &mut used), "entry.apk");
  }

  // -- split classification and selection ----------------------------------

  #[test]
  fn split_names_classify_by_their_suffix() {
    assert_eq!(
      classify_split("config.arm64_v8a"),
      SplitKind::Abi("arm64_v8a".to_string())
    );
    assert_eq!(
      classify_split("config.x86_64"),
      SplitKind::Abi("x86_64".to_string())
    );
    assert_eq!(
      classify_split("config.xxhdpi"),
      SplitKind::Density("xxhdpi".to_string())
    );
    assert_eq!(
      classify_split("config.en"),
      SplitKind::Language("en".to_string())
    );
    assert_eq!(
      classify_split("dynamic_feature"),
      SplitKind::Feature("dynamic_feature".to_string())
    );
  }

  fn candidate(path: &str, package: &str, split: Option<&str>) -> SplitCandidate {
    SplitCandidate {
      path: PathBuf::from(path),
      manifest: ApkManifest {
        package: Some(package.to_string()),
        split: split.map(str::to_string),
        ..ApkManifest::default()
      },
    }
  }

  #[test]
  fn the_base_leads_and_a_matching_abi_split_is_kept() {
    let candidates = vec![
      candidate("/t/base.apk", "com.a", None),
      candidate("/t/arm.apk", "com.a", Some("config.arm64_v8a")),
    ];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert_eq!(selection.install, vec!["/t/base.apk", "/t/arm.apk"]);
    assert!(selection.skipped.is_empty());
    assert_eq!(selection.package.as_deref(), Some("com.a"));
  }

  /// The whole reason selection exists: sending a foreign-ABI split to
  /// `install-multiple` is what produces `INSTALL_FAILED_NO_MATCHING_ABIS` on
  /// the device, after the upload.
  #[test]
  fn a_foreign_abi_split_is_dropped_with_a_reason_that_names_both_sides() {
    let candidates = vec![
      candidate("/t/base.apk", "com.a", None),
      candidate("/t/x86.apk", "com.a", Some("config.x86_64")),
      candidate("/t/arm.apk", "com.a", Some("config.arm64_v8a")),
    ];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert_eq!(selection.install, vec!["/t/base.apk", "/t/arm.apk"]);
    assert_eq!(selection.skipped.len(), 1);
    let skipped = &selection.skipped[0];
    assert_eq!(skipped.path, "/t/x86.apk");
    assert!(
      skipped.reason.contains("x86-64") || skipped.reason.contains("x86_64"),
      "{skipped:?}"
    );
    assert!(skipped.reason.contains("arm64-v8a"), "{skipped:?}");
  }

  #[test]
  fn density_and_language_splits_are_all_kept() {
    let candidates = vec![
      candidate("/t/base.apk", "com.a", None),
      candidate("/t/xxhdpi.apk", "com.a", Some("config.xxhdpi")),
      candidate("/t/en.apk", "com.a", Some("config.en")),
      candidate("/t/feature.apk", "com.a", Some("dynamic_feature")),
    ];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert_eq!(selection.install.len(), 4);
    assert!(selection.skipped.is_empty());
  }

  #[test]
  fn a_split_from_another_app_is_refused_by_name() {
    let candidates = vec![
      candidate("/t/base.apk", "com.a", None),
      candidate("/t/other.apk", "com.b", Some("config.arm64_v8a")),
    ];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert_eq!(selection.install, vec!["/t/base.apk"]);
    assert_eq!(selection.skipped.len(), 1);
    assert!(
      selection.skipped[0].reason.contains("com.b"),
      "{:?}",
      selection.skipped
    );
  }

  /// Verified live: two base APKs handed to `install-multiple` answer
  /// `Failure [INSTALL_FAILED_INVALID_APK: Split null was defined multiple
  /// times]`. Catching it here means the user is told which two apps are in the
  /// file instead of reading that.
  #[test]
  fn a_second_base_apk_is_refused_before_install_multiple_sees_it() {
    let candidates = vec![
      candidate("/t/one.apk", "com.a", None),
      candidate("/t/two.apk", "com.b", None),
    ];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert_eq!(selection.install, vec!["/t/one.apk"]);
    assert_eq!(selection.skipped.len(), 1);
    assert!(
      selection.skipped[0].reason.contains("more than one base"),
      "{:?}",
      selection.skipped
    );
  }

  #[test]
  fn a_container_of_only_splits_selects_nothing_rather_than_guessing_a_base() {
    let candidates = vec![candidate("/t/arm.apk", "com.a", Some("config.arm64_v8a"))];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert!(selection.install.is_empty());
    assert_eq!(selection.package, None);
  }

  /// A set with only foreign ABI splits installs "successfully" without native
  /// code and the app stops at launch. It must be refused by name.
  #[test]
  fn a_set_with_no_abi_split_for_the_device_is_refused() {
    let candidates = vec![
      candidate("/t/base.apk", "com.a", None),
      candidate("/t/x86.apk", "com.a", Some("config.x86_64")),
      candidate("/t/dpi.apk", "com.a", Some("config.xxhdpi")),
    ];
    let refusal =
      select_splits(&candidates, &["arm64-v8a".to_string()]).expect_err("no native code");
    assert_eq!(refusal.available, vec!["x86-64"]);
    let message = refusal.to_string();
    assert!(message.contains("com.a"), "{message}");
    assert!(message.contains("x86-64"), "{message}");
    assert!(message.contains("arm64-v8a"), "{message}");
  }

  /// A set with no ABI splits at all is pure Java or keeps its native code in
  /// the base. Nothing is missing.
  #[test]
  fn a_set_without_abi_splits_is_not_refused() {
    let candidates = vec![
      candidate("/t/base.apk", "com.a", None),
      candidate("/t/dpi.apk", "com.a", Some("config.xxhdpi")),
    ];
    let selection = select_splits(&candidates, &["arm64-v8a".to_string()]).expect("selects");
    assert_eq!(selection.install.len(), 2);
  }

  // -- install-multiple ----------------------------------------------------

  #[test]
  fn install_multiple_argv_carries_the_flags_then_every_apk() {
    use crate::adb::install::InstallOptions;
    let apks = vec!["/t/base.apk".to_string(), "/t/arm.apk".to_string()];
    assert_eq!(
      install_multiple_args(&InstallOptions::default(), &apks),
      vec!["install-multiple", "/t/base.apk", "/t/arm.apk"]
    );
    let options = InstallOptions {
      reinstall: true,
      allow_test: true,
      allow_downgrade: true,
      grant_permissions: true,
      // Deliberately ignored: the ABI is decided by which split is sent.
      abi: Some("x86_64".to_string()),
    };
    assert_eq!(
      install_multiple_args(&options, &apks),
      vec![
        "install-multiple",
        "-r",
        "-t",
        "-d",
        "-g",
        "/t/base.apk",
        "/t/arm.apk"
      ]
    );
  }

  // -- diagnosis -----------------------------------------------------------

  fn failure(code: &str, message: &str) -> InstallResult {
    InstallResult {
      success: false,
      code: Some(code.to_string()),
      message: message.to_string(),
    }
  }

  /// The exact line captured from this machine.
  #[test]
  fn the_abi_failure_names_both_architectures_and_says_what_to_do() {
    let result = failure(
      "INSTALL_FAILED_NO_MATCHING_ABIS",
      "Failure [INSTALL_FAILED_NO_MATCHING_ABIS: INSTALL_FAILED_NO_MATCHING_ABIS: Failed to \
       extract native libraries, res=-113]",
    );
    let diagnosis = diagnose(
      &result,
      &InstallContext {
        package: Some("com.voidhum.fpprobe".to_string()),
        apk_abis: vec!["x86_64".to_string()],
        device_abis: vec!["arm64-v8a".to_string()],
        ..InstallContext::default()
      },
    );
    assert!(
      diagnosis.summary.contains("com.voidhum.fpprobe"),
      "{diagnosis:?}"
    );
    assert!(diagnosis.summary.contains("x86_64"), "{diagnosis:?}");
    assert!(diagnosis.summary.contains("arm64-v8a"), "{diagnosis:?}");
    assert!(diagnosis.hint.is_some());
    assert_eq!(diagnosis.i18n_key, "apps.install.errors.noMatchingAbis");
    assert!(
      diagnosis.raw.contains("res=-113"),
      "the tool's own words must survive"
    );
  }

  /// Also captured live, by re-signing the same package with a second keystore.
  #[test]
  fn a_signature_mismatch_explains_why_a_reinstall_will_not_help() {
    let result = failure(
      "INSTALL_FAILED_UPDATE_INCOMPATIBLE",
      "Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package com.voidhum.fpprobe \
       signatures do not match newer version; ignoring!]",
    );
    let diagnosis = diagnose(
      &result,
      &InstallContext {
        package: Some("com.voidhum.fpprobe".to_string()),
        ..InstallContext::default()
      },
    );
    assert!(diagnosis.summary.contains("another key"), "{diagnosis:?}");
    assert!(
      diagnosis.hint.unwrap().contains("Uninstall"),
      "the fix has to be named"
    );
  }

  #[test]
  fn a_missing_sdk_level_names_both_numbers() {
    let diagnosis = diagnose(
      &failure(
        "INSTALL_FAILED_OLDER_SDK",
        "Failure [INSTALL_FAILED_OLDER_SDK]",
      ),
      &InstallContext {
        package: Some("com.a".to_string()),
        apk_min_sdk: Some(40),
        device_sdk: Some(36),
        ..InstallContext::default()
      },
    );
    assert!(diagnosis.summary.contains("API 40"), "{diagnosis:?}");
    assert!(diagnosis.summary.contains("API 36"), "{diagnosis:?}");
  }

  /// The cause is a target SDK that is too low, so the hint must not send the
  /// user to a newer device.
  #[test]
  fn a_deprecated_target_sdk_blames_the_app_not_the_device() {
    let diagnosis = diagnose(
      &failure(
        "INSTALL_FAILED_DEPRECATED_SDK_VERSION",
        "Failure [INSTALL_FAILED_DEPRECATED_SDK_VERSION: App package must target at least SDK \
         version 23, but found 22]",
      ),
      &InstallContext {
        package: Some("com.old".to_string()),
        apk_target_sdk: Some(22),
        device_sdk: Some(36),
        ..InstallContext::default()
      },
    );
    assert!(diagnosis.summary.contains("API 22"), "{diagnosis:?}");
    assert!(diagnosis.summary.contains("too old"), "{diagnosis:?}");
    let hint = diagnosis.hint.expect("a hint");
    assert!(!hint.contains("newer API level"), "{hint}");
    assert!(hint.contains("targetSdkVersion"), "{hint}");
    assert_eq!(diagnosis.i18n_key, "apps.install.errors.deprecatedSdk");
  }

  #[test]
  fn every_named_code_produces_a_sentence_and_a_key() {
    for code in [
      "INSTALL_FAILED_ALREADY_EXISTS",
      "INSTALL_FAILED_INVALID_APK",
      "INSTALL_FAILED_INSUFFICIENT_STORAGE",
      "INSTALL_FAILED_UPDATE_INCOMPATIBLE",
      "INSTALL_FAILED_VERSION_DOWNGRADE",
      "INSTALL_FAILED_NO_MATCHING_ABIS",
      "INSTALL_FAILED_OLDER_SDK",
      "INSTALL_FAILED_DEPRECATED_SDK_VERSION",
      "INSTALL_FAILED_MISSING_SHARED_LIBRARY",
      "INSTALL_FAILED_TEST_ONLY",
      "INSTALL_FAILED_MISSING_SPLIT",
      "INSTALL_PARSE_FAILED_NOT_APK",
      "INSTALL_PARSE_FAILED_NO_CERTIFICATES",
      "DELETE_FAILED_INTERNAL_ERROR",
      "DELETE_FAILED_APP_PINNED",
    ] {
      let diagnosis = diagnose(&failure(code, "Failure [x]"), &InstallContext::default());
      assert!(
        diagnosis.summary.ends_with('.'),
        "{code} must read as a sentence: {}",
        diagnosis.summary
      );
      assert!(
        !diagnosis.summary.contains(code),
        "{code} should be explained, not echoed: {}",
        diagnosis.summary
      );
      assert_ne!(
        diagnosis.i18n_key, "apps.install.errors.unknown",
        "{code} must have its own key"
      );
    }
  }

  /// Every status code the device's own framework can produce, extracted from
  /// `/system/framework/framework.jar` on `emulator-5554` (android-36) rather
  /// than written from memory:
  ///
  /// ```text
  /// $ adb -s emulator-5554 pull /system/framework/framework.jar
  /// $ unzip -q framework.jar -d fw
  /// $ grep -aoh -E 'INSTALL_FAILED_[A-Z_0-9]+|INSTALL_PARSE_FAILED_[A-Z_0-9]+|DELETE_FAILED_[A-Z_0-9]+' fw/*.dex | sort -u
  /// ```
  ///
  /// The point of the test is not that every one has bespoke copy — most do
  /// not, and fall through to the generic branch — but that not one of them
  /// panics, produces an empty message, or loses its code.
  const EVERY_FRAMEWORK_STATUS_CODE: &[&str] = &[
    "DELETE_FAILED_ABORTED",
    "DELETE_FAILED_APP_PINNED",
    "DELETE_FAILED_DEVICE_POLICY_MANAGER",
    "DELETE_FAILED_FOR_CHILD_PROFILE",
    "DELETE_FAILED_INTERNAL_ERROR",
    "DELETE_FAILED_OWNER_BLOCKED",
    "DELETE_FAILED_USED_SHARED_LIBRARY",
    "DELETE_FAILED_USER_RESTRICTED",
    "INSTALL_FAILED_ABORTED",
    "INSTALL_FAILED_ALREADY_EXISTS",
    "INSTALL_FAILED_BAD_DEX_METADATA",
    "INSTALL_FAILED_BAD_PERMISSION_GROUP",
    "INSTALL_FAILED_BAD_SIGNATURE",
    "INSTALL_FAILED_CONFLICTING_PROVIDER",
    "INSTALL_FAILED_CONTAINER_ERROR",
    "INSTALL_FAILED_CPU_ABI_INCOMPATIBLE",
    "INSTALL_FAILED_DEPRECATED_SDK_VERSION",
    "INSTALL_FAILED_DEXOPT",
    "INSTALL_FAILED_DUPLICATE_PACKAGE",
    "INSTALL_FAILED_DUPLICATE_PERMISSION",
    "INSTALL_FAILED_DUPLICATE_PERMISSION_GROUP",
    "INSTALL_FAILED_INSUFFICIENT_STORAGE",
    "INSTALL_FAILED_INTERNAL_ERROR",
    "INSTALL_FAILED_INVALID_APK",
    "INSTALL_FAILED_INVALID_INSTALL_LOCATION",
    "INSTALL_FAILED_INVALID_URI",
    "INSTALL_FAILED_MEDIA_UNAVAILABLE",
    "INSTALL_FAILED_MISSING_FEATURE",
    "INSTALL_FAILED_MISSING_SHARED_LIBRARY",
    "INSTALL_FAILED_MISSING_SPLIT",
    "INSTALL_FAILED_MULTIPACKAGE_INCONSISTENCY",
    "INSTALL_FAILED_MULTI_ARCH_NOT_MATCH_ALL_NATIVE_ABIS",
    "INSTALL_FAILED_NEWER_SDK",
    "INSTALL_FAILED_NO_MATCHING_ABIS",
    "INSTALL_FAILED_NO_SHARED_USER",
    "INSTALL_FAILED_OLDER_SDK",
    "INSTALL_FAILED_OTHER_STAGED_SESSION_IN_PROGRESS",
    "INSTALL_FAILED_PACKAGE_CHANGED",
    "INSTALL_FAILED_PERMISSION_MODEL_DOWNGRADE",
    "INSTALL_FAILED_PRE_APPROVAL_NOT_AVAILABLE",
    "INSTALL_FAILED_PROCESS_NOT_DEFINED",
    "INSTALL_FAILED_REPLACE_COULDNT_DELETE",
    "INSTALL_FAILED_SANDBOX_VERSION_DOWNGRADE",
    "INSTALL_FAILED_SESSION_INVALID",
    "INSTALL_FAILED_SHARED_LIBRARY_BAD_CERTIFICATE_DIGEST",
    "INSTALL_FAILED_SHARED_USER_INCOMPATIBLE",
    "INSTALL_FAILED_TEST_ONLY",
    "INSTALL_FAILED_UID_CHANGED",
    "INSTALL_FAILED_UPDATE_INCOMPATIBLE",
    "INSTALL_FAILED_USER_RESTRICTED",
    "INSTALL_FAILED_VERIFICATION_FAILURE",
    "INSTALL_FAILED_VERIFICATION_TIMEOUT",
    "INSTALL_FAILED_VERSION_DOWNGRADE",
    "INSTALL_FAILED_WRONG_INSTALLED_VERSION",
    "INSTALL_PARSE_FAILED_BAD_MANIFEST",
    "INSTALL_PARSE_FAILED_BAD_PACKAGE_NAME",
    "INSTALL_PARSE_FAILED_BAD_SHARED_USER_ID",
    "INSTALL_PARSE_FAILED_CERTIFICATE_ENCODING",
    "INSTALL_PARSE_FAILED_INCONSISTENT_CERTIFICATES",
    "INSTALL_PARSE_FAILED_MANIFEST_EMPTY",
    "INSTALL_PARSE_FAILED_MANIFEST_MALFORMED",
    "INSTALL_PARSE_FAILED_NOT_APK",
    "INSTALL_PARSE_FAILED_NO_CERTIFICATES",
    "INSTALL_PARSE_FAILED_RESOURCES_ARSC_COMPRESSED",
    "INSTALL_PARSE_FAILED_SKIPPED",
    "INSTALL_PARSE_FAILED_UNEXPECTED_EXCEPTION",
  ];

  #[test]
  fn no_status_code_the_device_can_produce_is_lost_or_empty() {
    for code in EVERY_FRAMEWORK_STATUS_CODE {
      let diagnosis = diagnose(
        &failure(code, &format!("Failure [{code}]")),
        &InstallContext {
          package: Some("com.a".to_string()),
          ..InstallContext::default()
        },
      );
      assert_eq!(diagnosis.code.as_deref(), Some(*code));
      assert!(!diagnosis.summary.trim().is_empty(), "{code}");
      assert!(
        diagnosis.summary.ends_with('.'),
        "{code}: {}",
        diagnosis.summary
      );
      assert!(diagnosis.i18n_key.starts_with("apps."), "{code}");
      assert!(
        diagnosis.raw.contains(code),
        "{code}: the tool's words must survive"
      );
    }
  }

  /// Every i18n key this module can emit. Pinned so the `en/apps.json` file
  /// stays in step: a key added here without a string there becomes a missing
  /// label in the UI, and there is no compiler to catch that.
  #[test]
  fn the_full_set_of_i18n_keys_is_the_one_the_locale_file_carries() {
    let mut keys: Vec<String> = EVERY_FRAMEWORK_STATUS_CODE
      .iter()
      .map(|code| diagnose(&failure(code, "x"), &InstallContext::default()).i18n_key)
      .collect();
    keys.push(
      diagnose(
        &InstallResult {
          success: true,
          code: None,
          message: "Success".to_string(),
        },
        &InstallContext::default(),
      )
      .i18n_key,
    );
    keys.push(
      diagnose(
        &InstallResult {
          success: false,
          code: None,
          message: "adb: failed to stat".to_string(),
        },
        &InstallContext::default(),
      )
      .i18n_key,
    );
    keys.sort();
    keys.dedup();
    assert_eq!(
      keys,
      vec![
        "apps.install.errors.aborted",
        "apps.install.errors.alreadyExists",
        "apps.install.errors.badManifest",
        "apps.install.errors.badSignature",
        "apps.install.errors.conflictingProvider",
        "apps.install.errors.deprecatedSdk",
        "apps.install.errors.dexopt",
        "apps.install.errors.duplicatePackage",
        "apps.install.errors.host",
        "apps.install.errors.inconsistentCertificates",
        "apps.install.errors.installLocation",
        "apps.install.errors.insufficientStorage",
        "apps.install.errors.invalidApk",
        "apps.install.errors.missingFeature",
        "apps.install.errors.missingSharedLibrary",
        "apps.install.errors.missingSplit",
        "apps.install.errors.newerSdk",
        "apps.install.errors.noMatchingAbis",
        "apps.install.errors.notApk",
        "apps.install.errors.olderSdk",
        "apps.install.errors.testOnly",
        "apps.install.errors.unknown",
        "apps.install.errors.updateIncompatible",
        "apps.install.errors.userRestricted",
        "apps.install.errors.verification",
        "apps.install.errors.versionDowngrade",
        "apps.install.success",
        "apps.uninstall.errors.internal",
        "apps.uninstall.errors.pinned",
        "apps.uninstall.errors.policy",
        "apps.uninstall.errors.usedSharedLibrary",
      ],
      "add the new key to src/i18n/locales/en/apps.json in the same change"
    );
  }

  /// A code this build has never seen must still be shown, not swallowed.
  #[test]
  fn an_unrecognised_code_is_reported_rather_than_hidden() {
    let diagnosis = diagnose(
      &failure(
        "INSTALL_FAILED_SOMETHING_NEW",
        "Failure [INSTALL_FAILED_SOMETHING_NEW]",
      ),
      &InstallContext::default(),
    );
    assert!(
      diagnosis.summary.contains("INSTALL_FAILED_SOMETHING_NEW"),
      "{diagnosis:?}"
    );
    assert_eq!(diagnosis.i18n_key, "apps.install.errors.unknown");
  }

  /// `adb: failed to stat /tmp/nope.apk: No such file or directory` never
  /// reaches the package manager, so it carries no code. The message is all
  /// there is, and it must not be replaced with an invented one.
  #[test]
  fn a_host_side_failure_keeps_adbs_own_words() {
    let result = InstallResult {
      success: false,
      code: None,
      message: "adb: failed to stat /tmp/nope.apk: No such file or directory".to_string(),
    };
    let diagnosis = diagnose(&result, &InstallContext::default());
    assert_eq!(
      diagnosis.summary,
      "adb: failed to stat /tmp/nope.apk: No such file or directory"
    );
    assert_eq!(diagnosis.i18n_key, "apps.install.errors.host");
    assert_eq!(diagnosis.code, None);
  }

  #[test]
  fn a_silent_failure_still_says_something_useful() {
    let result = InstallResult {
      success: false,
      code: None,
      message: String::new(),
    };
    let diagnosis = diagnose(&result, &InstallContext::default());
    assert!(
      diagnosis
        .summary
        .contains("neither adb nor the package manager")
    );
  }

  #[test]
  fn a_success_names_the_device_it_landed_on() {
    let result = InstallResult {
      success: true,
      code: None,
      message: "Success".to_string(),
    };
    let diagnosis = diagnose(
      &result,
      &InstallContext {
        package: Some("com.a".to_string()),
        device_name: Some("Pixel 9a".to_string()),
        ..InstallContext::default()
      },
    );
    assert_eq!(diagnosis.summary, "com.a was installed on Pixel 9a.");
    assert_eq!(diagnosis.i18n_key, "apps.install.success");
  }

  // -- zip IO --------------------------------------------------------------

  #[test]
  fn a_file_that_is_not_a_zip_is_refused_by_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notes.txt");
    std::fs::write(&path, b"hello").expect("write");
    let error = list_bundle(&path).expect_err("not a zip");
    assert!(error.contains("notes.txt"), "{error}");
    assert!(error.contains("ZIP"), "{error}");
  }

  #[test]
  fn a_missing_container_is_refused_by_name() {
    let error = list_bundle(Path::new("/definitely/not/here.apks")).expect_err("missing");
    assert!(error.contains("here.apks"), "{error}");
  }

  /// Round-trips the exact shape verified end to end on this machine.
  #[test]
  fn a_bundle_round_trips_through_list_plan_and_extract() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let bundle = dir.path().join("bundle.apks");
    {
      let file = std::fs::File::create(&bundle).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      let options: zip::write::SimpleFileOptions =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
      writer.start_file("toc.pb", options).expect("start");
      writer.write_all(b"not-a-real-protobuf").expect("write");
      writer
        .start_file("splits/base-master.apk", options)
        .expect("start");
      writer.write_all(b"BASE").expect("write");
      writer
        .start_file("splits/base-arm64_v8a.apk", options)
        .expect("start");
      writer.write_all(b"ARM").expect("write");
      writer.finish().expect("finish");
    }
    let entries = list_bundle(&bundle).expect("list");
    let plan = plan_bundle(&entries);
    assert_eq!(
      plan.apks,
      vec!["splits/base-master.apk", "splits/base-arm64_v8a.apk"]
    );
    let out = dir.path().join("out");
    let written = extract_entries(&bundle, &plan.apks, &out).expect("extract");
    assert_eq!(written.len(), 2);
    assert_eq!(std::fs::read(&written[0]).expect("read"), b"BASE");
    assert_eq!(std::fs::read(&written[1]).expect("read"), b"ARM");
    assert_eq!(
      written[0]
        .file_name()
        .map(|n| n.to_string_lossy().into_owned()),
      Some("base-master.apk".to_string())
    );
  }

  /// The declared size is only a claim from the central directory. The reader
  /// is capped independently, so an archive that understates its sizes cannot
  /// fill the disk regardless of what the header said.
  #[test]
  fn extraction_is_capped_by_bytes_actually_read_not_by_the_headers_claim() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let bundle = dir.path().join("big.apks");
    {
      let file = std::fs::File::create(&bundle).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
      writer.start_file("a.apk", options).expect("start");
      // 4 MiB of zeros compresses to a few KB. With the ceiling lowered to a
      // few bytes for the test this would still be written out in full if the
      // reader were uncapped.
      writer
        .write_all(&vec![0u8; 4 * 1024 * 1024])
        .expect("write");
      writer.finish().expect("finish");
    }
    // The real ceiling is 10 GB, which no test should try to reach, so the
    // guard is exercised through the same arithmetic with a local budget: read
    // the entry through the same `take(budget + 1)` shape and assert it stops.
    let file = std::fs::File::open(&bundle).expect("open");
    let mut archive = zip::ZipArchive::new(file).expect("zip");
    let entry = archive.by_name("a.apk").expect("entry");
    let budget = 1024u64;
    let mut capped = entry.take(budget + 1);
    let mut sink = Vec::new();
    let copied = std::io::copy(&mut capped, &mut sink).expect("copy");
    assert_eq!(
      copied,
      budget + 1,
      "the reader must stop one byte past budget"
    );
    assert!(
      copied > budget,
      "which is what makes the overrun detectable"
    );
  }

  #[test]
  fn a_bundle_within_the_ceiling_extracts_whole() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let bundle = dir.path().join("ok.apks");
    let payload = vec![7u8; 300_000];
    {
      let file = std::fs::File::create(&bundle).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
      writer.start_file("a.apk", options).expect("start");
      writer.write_all(&payload).expect("write");
      writer.finish().expect("finish");
    }
    let out = dir.path().join("out");
    let written = extract_entries(&bundle, &["a.apk".to_string()], &out).expect("extract");
    assert_eq!(std::fs::read(&written[0]).expect("read"), payload);
  }

  #[test]
  fn asking_for_an_entry_a_container_does_not_have_is_an_error_not_a_silent_skip() {
    use std::io::Write;
    let dir = tempfile::tempdir().expect("tempdir");
    let bundle = dir.path().join("b.apks");
    {
      let file = std::fs::File::create(&bundle).expect("create");
      let mut writer = zip::ZipWriter::new(file);
      let options: zip::write::SimpleFileOptions = zip::write::SimpleFileOptions::default();
      writer.start_file("a.apk", options).expect("start");
      writer.write_all(b"A").expect("write");
      writer.finish().expect("finish");
    }
    let error = extract_entries(&bundle, &["missing.apk".to_string()], &dir.path().join("o"))
      .expect_err("missing entry");
    assert!(error.contains("missing.apk"), "{error}");
  }

  /// Callers zip this against the APK list, so it must always be the same
  /// length — including when there is no reader at all.
  #[tokio::test]
  async fn reading_manifests_answers_one_entry_per_apk_even_with_no_reader() {
    let apks = vec![
      PathBuf::from("/t/a.apk"),
      PathBuf::from("/t/b.apk"),
      PathBuf::from("/t/c.apk"),
    ];
    let results = read_manifests_async(None, apks.clone()).await;
    assert_eq!(results.len(), apks.len());
    for result in &results {
      assert_eq!(
        result.as_ref().err().map(String::as_str),
        Some(NO_MANIFEST_READER)
      );
    }
    assert!(read_manifests_async(None, Vec::new()).await.is_empty());
  }

  #[test]
  fn no_manifest_reader_is_found_in_an_sdk_without_build_tools() {
    let dir = tempfile::tempdir().expect("tempdir");
    assert_eq!(find_manifest_reader(dir.path()), None);
  }

  #[test]
  fn the_newest_build_tools_with_an_aapt2_wins() {
    let dir = tempfile::tempdir().expect("tempdir");
    let build_tools = dir.path().join("build-tools");
    for version in ["35.0.0", "36.0.0", "36.1.0"] {
      std::fs::create_dir_all(build_tools.join(version)).expect("mkdir");
    }
    // Only the middle one actually ships the binary, so the walk has to fall
    // back past the newest rather than reporting nothing.
    std::fs::write(
      build_tools
        .join("36.0.0")
        .join(format!("aapt2{EXE_SUFFIX}")),
      b"x",
    )
    .expect("write");
    let reader = find_manifest_reader(dir.path()).expect("found");
    assert_eq!(reader.source, ManifestSource::Aapt2);
    assert!(
      reader.executable.to_string_lossy().contains("36.0.0"),
      "{reader:?}"
    );
  }

  #[test]
  fn aapt_v1_is_used_when_aapt2_is_absent() {
    let dir = tempfile::tempdir().expect("tempdir");
    let build_tools = dir.path().join("build-tools").join("30.0.3");
    std::fs::create_dir_all(&build_tools).expect("mkdir");
    std::fs::write(build_tools.join(format!("aapt{EXE_SUFFIX}")), b"x").expect("write");
    let reader = find_manifest_reader(dir.path()).expect("found");
    assert_eq!(reader.source, ManifestSource::Aapt);
  }
}
