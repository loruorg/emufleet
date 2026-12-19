//! Host capability and GPU/acceleration preflight.
//!
//! Everything the app needs to know before it launches an emulator, and before
//! it lets a user create an AVD that cannot boot on this machine:
//!
//! * [`accel`] - is there a hypervisor, and if not, why not.
//! * [`gpu`] - which `-gpu <mode>` to pass, named and justified.
//! * [`features`] - the shipped `advancedFeatures.ini`, read at runtime.
//! * [`abi_supported_on_host`] - can this ABI ever run here.
//! * [`launch_flags`] - the `-gpu`/`-accel` argv the runtime should use.
//!
//! Every claim here about a flag or a mode name was taken from running the
//! real binaries out of the SDK; the module docs quote the output. Two things
//! are marked UNVERIFIED because the development machine is macOS: the Linux
//! libGL probe in [`gpu::host_gl_available`], and Windows WHPX/AEHD reporting.
//!
//! The whole probe is cached for the session. `emulator-check` and
//! `emulator -help-gpu` each spawn a process, and the UI calls this per render.

pub mod accel;
pub mod features;
pub mod gpu;

use serde::Serialize;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use accel::{AccelState, AccelVerdict};
use gpu::GpuRecommendation;

/// Deadline for one host-probe subprocess.
///
/// Both probes answer in milliseconds on a warm machine. The first run of a
/// new emulator binary is slower: the system checks the binary before it
/// runs, and ten seconds was not always enough. A probe that misses its
/// deadline is not kept for the session; see [`host_capabilities`].
pub const PROBE_TIMEOUT: Duration = Duration::from_secs(30);

/// How long an incomplete probe is used before the next call probes again.
/// Long enough that a host where a probe always fails does not pay for it on
/// every launch.
pub const INCOMPLETE_PROBE_TTL: Duration = Duration::from_secs(300);

/// `-accel <mode>` value passed on every launch, on every platform.
///
/// Verified against `emulator -help-accel` (Pkg.Revision 36.2.12), which lists
/// exactly three values:
///
/// ```text
///      auto   The default, determines automatically if acceleration
///             is supported, and uses it when possible.
///      off    Disables acceleration entirely. Mostly useful for debugging.
///      on     Force acceleration. If KVM/WHPX/AEHD is not installed or usable,
///             the emulator will refuse to start and print an error message.
/// ```
///
/// The old code passed `-accel on`, and only on Linux. `on` is the wrong
/// choice: on a host without a usable hypervisor the emulator *refuses to
/// start*. `auto` is correct on every platform, and the same help text notes
/// the flag "is ignored if you're not emulating an x86 or x86_64" image, so
/// passing it on an arm64-only host is harmless.
pub const ACCEL_MODE: &str = "auto";

/// Whether an ABI can run on this host at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum AbiSupport {
  /// The ABI matches the host CPU family and can be hardware accelerated.
  Native,
  /// The ABI cannot run on this host. Creating such an AVD produces a device
  /// that never boots.
  Unsupported,
  /// The ABI string is not one this build recognises. Not a reason to block.
  Unknown,
}

/// A host-compatibility verdict for one ABI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AbiVerdict {
  pub abi: String,
  pub support: AbiSupport,
  /// `std::env::consts::ARCH` for the host the verdict was computed for.
  pub host_arch: String,
  pub reason: String,
  /// The ABI the user should pick instead, when this one will not work.
  pub recommended_abi: Option<String>,
}

impl AbiVerdict {
  /// True only for a positively unsupported ABI. An unrecognised ABI is not
  /// blocked: a future image family should not be gated by a stale table.
  pub fn blocks_creation(&self) -> bool {
    matches!(self.support, AbiSupport::Unsupported)
  }
}

/// Which CPU family an Android ABI name belongs to.
fn abi_family(abi: &str) -> Option<&'static str> {
  match abi {
    "arm64-v8a" => Some("arm64"),
    "armeabi-v7a" | "armeabi" => Some("arm32"),
    "x86_64" => Some("x86_64"),
    "x86" => Some("x86_32"),
    "riscv64" => Some("riscv64"),
    _ => None,
  }
}

/// The ABI a given host arch should be creating AVDs with.
fn preferred_abi_for_arch(host_arch: &str) -> Option<&'static str> {
  match host_arch {
    "aarch64" | "arm64" => Some("arm64-v8a"),
    "x86_64" => Some("x86_64"),
    _ => None,
  }
}

/// Pure core of [`abi_supported_on_host`], parameterised by host arch so it is
/// testable for every platform from any platform.
pub fn abi_verdict_for_arch(abi: &str, host_arch: &str) -> AbiVerdict {
  let recommended = preferred_abi_for_arch(host_arch).map(str::to_string);
  let build = |support, reason: String| AbiVerdict {
    abi: abi.to_string(),
    support,
    host_arch: host_arch.to_string(),
    reason,
    recommended_abi: recommended.clone(),
  };

  let Some(family) = abi_family(abi) else {
    return build(
      AbiSupport::Unknown,
      format!(
        "`{abi}` is not an ABI this build recognises, so it cannot be checked \
               against the host CPU. Creation is allowed; the image may or may not boot."
      ),
    );
  };

  let host_family = match host_arch {
    "aarch64" | "arm64" => "arm64",
    "x86_64" => "x86_64",
    "x86" => "x86_32",
    "riscv64" => "riscv64",
    other => {
      return build(
        AbiSupport::Unknown,
        format!("Host architecture `{other}` is not one this build knows how to check."),
      );
    }
  };

  // x86 guests run on an x86_64 host; nothing else crosses families. The
  // Android emulator has no cross-architecture CPU translation, so an
  // x86_64 image on an arm64 host does not boot slowly, it does not boot.
  let ok = family == host_family || (host_family == "x86_64" && family == "x86_32");
  if ok {
    return build(
      AbiSupport::Native,
      format!("`{abi}` matches the host CPU ({host_arch}) and can be hardware accelerated."),
    );
  }

  let suggestion = recommended
    .as_deref()
    .map(|r| format!(" Use `{r}` images on this machine."))
    .unwrap_or_default();
  build(
    AbiSupport::Unsupported,
    format!(
      "`{abi}` cannot run on this {host_arch} host. The Android emulator does not \
       translate between CPU architectures, so this AVD would never boot.{suggestion}"
    ),
  )
}

/// Whether an ABI can run on the machine this process is on.
///
/// The gap this closes: `create_device` accepted any `(api, abi, tag)` the
/// image list offered, so an `x86_64` AVD could be created on Apple Silicon
/// where it will never boot.
pub fn abi_supported_on_host(abi: &str) -> AbiVerdict {
  abi_verdict_for_arch(abi, std::env::consts::ARCH)
}

/// Split the pipe-separated payload of `emulator-check cpu-info`.
///
/// Real output on this machine:
/// `Apple CPU|Virtualization is supported||Bare metal|64-bit CPU|`
pub fn parse_cpu_info(message: &str) -> Vec<String> {
  message
    .split('|')
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .collect()
}

/// Pull `Pkg.Revision` out of an SDK package's `source.properties`.
pub fn parse_pkg_revision(text: &str) -> Option<String> {
  text.lines().find_map(|line| {
    let (key, value) = line.split_once('=')?;
    (key.trim() == "Pkg.Revision").then(|| value.trim().to_string())
  })
}

/// Everything the preflight learned about this host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostCapabilities {
  /// `std::env::consts::OS`.
  pub platform: String,
  /// `std::env::consts::ARCH`.
  pub arch: String,
  /// Whether an SDK with an emulator binary was found.
  pub sdk_present: bool,
  pub accel: AccelVerdict,
  pub gpu: GpuRecommendation,
  /// Fields of `emulator-check cpu-info`, when it ran.
  pub cpu_info: Vec<String>,
  /// `emulator-check window-mgr`, when it ran.
  pub window_manager: Option<String>,
  /// `emulator-check desktop-env`, when it ran.
  pub desktop_env: Option<String>,
  /// Whether the bundled `emulator-check` was found and produced output.
  pub emulator_check_available: bool,
  /// `Pkg.Revision` of the emulator package.
  pub emulator_revision: Option<String>,
  /// The ABI this host should be creating AVDs with.
  pub recommended_abi: Option<String>,
  /// Whether this SDK's emulator will back `/data` with a QCOW2 image rather
  /// than a raw ext4 one, read from `advancedFeatures.ini`'s
  /// `DownloadableSnapshot`. `None` means the flag was absent or the file
  /// unreadable, which a disk-resize path must treat as unknown rather than as
  /// permission to proceed.
  pub userdata_is_qcow2: Option<bool>,
  /// User-facing problems worth surfacing before a launch.
  pub warnings: Vec<String>,
}

/// Assemble the warning list from the parts. Pure so the wording is tested.
fn build_warnings(accel: &AccelVerdict, gpu: &GpuRecommendation, sdk_present: bool) -> Vec<String> {
  let mut warnings = Vec::new();
  if !sdk_present {
    warnings.push(
      "No Android SDK was detected, so host capabilities could not be probed with the \
       emulator's own tools."
        .to_string(),
    );
  }
  match accel.state {
    AccelState::NotAccelerated | AccelState::Unknown => warnings.push(accel.reason.clone()),
    AccelState::Accelerated => {}
  }
  if gpu.is_software_fallback {
    warnings.push(gpu.reason.clone());
  }
  if !gpu.modes_enumerated {
    warnings.push(
      "The emulator's supported GPU modes could not be enumerated; the renderer choice \
       is a fallback rather than a measured one."
        .to_string(),
    );
  }
  warnings
}

/// Run the whole preflight against an SDK root. Does not touch the cache, so
/// tests and callers with an explicit SDK path can use it directly.
pub fn probe(sdk_root: Option<&Path>) -> HostCapabilities {
  let platform = gpu::current_platform();
  let sdk_present = sdk_root.is_some();

  let outcomes = sdk_root
    .map(|root| {
      accel::run_emulator_check(
        root,
        &["accel", "hyper-v", "cpu-info", "window-mgr", "desktop-env"],
      )
      .unwrap_or_default()
    })
    .unwrap_or_default();
  let emulator_check_available = !outcomes.is_empty();

  let accel_verdict = accel::detect(&outcomes);

  let gpu_modes = sdk_root
    .and_then(|root| {
      let emulator = root.join("emulator").join(if cfg!(target_os = "windows") {
        "emulator.exe"
      } else {
        "emulator"
      });
      gpu::read_gpu_help(&emulator)
    })
    .map(|help| gpu::parse_gpu_modes(&help))
    .unwrap_or_default();
  let gpu_rec = gpu::recommend_gpu(platform, &gpu_modes, gpu::host_gl_available());

  // `emulator-check` reports an unimplemented argument in-band with code 100
  // rather than failing, so an absent subcommand is filtered out here instead
  // of being mistaken for an answer.
  let usable = |name: &str| {
    accel::find_outcome(&outcomes, name)
      .filter(|o| !o.is_unknown_argument() && !o.message.is_empty())
  };

  let cpu_info = usable("cpu-info")
    .map(|o| parse_cpu_info(&o.message))
    .unwrap_or_default();
  let window_manager = usable("window-mgr").map(|o| o.message.clone());
  let desktop_env = usable("desktop-env").map(|o| o.message.clone());

  let emulator_revision = sdk_root.and_then(|root| {
    std::fs::read_to_string(root.join("emulator").join("source.properties"))
      .ok()
      .as_deref()
      .and_then(parse_pkg_revision)
  });

  // Read straight from `sdk_root` rather than through the session cache, so a
  // caller that passes an explicit SDK path gets that SDK's answer.
  let userdata_is_qcow2 = sdk_root.and_then(|root| features::load(root).userdata_is_qcow2());

  let warnings = build_warnings(&accel_verdict, &gpu_rec, sdk_present);

  HostCapabilities {
    platform: std::env::consts::OS.to_string(),
    arch: std::env::consts::ARCH.to_string(),
    sdk_present,
    accel: accel_verdict,
    gpu: gpu_rec,
    cpu_info,
    window_manager,
    desktop_env,
    emulator_check_available,
    emulator_revision,
    recommended_abi: preferred_abi_for_arch(std::env::consts::ARCH).map(str::to_string),
    userdata_is_qcow2,
    warnings,
  }
}

static CACHE: OnceLock<HostCapabilities> = OnceLock::new();
/// The last incomplete probe and when it ran. Used for
/// [`INCOMPLETE_PROBE_TTL`], then probed again.
static INCOMPLETE: Mutex<Option<(std::time::Instant, HostCapabilities)>> = Mutex::new(None);
static FEATURES: OnceLock<features::EmulatorFeatures> = OnceLock::new();
/// Held for the duration of a probe, so N callers arriving together spawn one
/// pair of subprocesses between them rather than N pairs each.
static PROBE_LOCK: Mutex<()> = Mutex::new(());

/// Session-cached host capabilities.
///
/// A probe that ran without an SDK is intentionally NOT cached: the user is
/// very likely to bootstrap one during the session, and pinning a "no SDK"
/// answer for the whole process would make the preflight permanently wrong.
/// That is exactly why the probe itself has to be serialised — the uncached
/// case is reached by every caller until the SDK exists, and each one was
/// spawning its own `emulator-check` and `emulator -help-gpu`.
pub fn host_capabilities() -> HostCapabilities {
  if let Some(cached) = CACHE.get() {
    return cached.clone();
  }
  // A poisoned lock only means some earlier probe panicked; the data behind it
  // is a `()`, so there is nothing to distrust.
  let _one_probe_at_a_time = PROBE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
  if let Some(cached) = CACHE.get() {
    return cached.clone();
  }
  if let Some((at, caps)) = INCOMPLETE
    .lock()
    .unwrap_or_else(|e| e.into_inner())
    .as_ref()
    && at.elapsed() < INCOMPLETE_PROBE_TTL
  {
    return caps.clone();
  }
  let sdk = crate::sdk::detect_sdk();
  let caps = probe(sdk.as_deref());
  if is_complete(&caps) {
    let _ = CACHE.set(caps.clone());
  } else if caps.sdk_present {
    // A probe that timed out (often the first run of a new emulator binary)
    // is used for a while and then asked again, never kept for the session.
    *INCOMPLETE.lock().unwrap_or_else(|e| e.into_inner()) =
      Some((std::time::Instant::now(), caps.clone()));
  }
  caps
}

/// True when both emulator probes answered, so the result can be kept for
/// the session. Pure.
pub fn is_complete(caps: &HostCapabilities) -> bool {
  caps.sdk_present && caps.emulator_check_available && caps.gpu.modes_enumerated
}

/// Session-cached emulator feature flags, read from the SDK's shipped
/// `advancedFeatures.ini`. Same caching rule as [`host_capabilities`].
pub fn emulator_features() -> features::EmulatorFeatures {
  if let Some(cached) = FEATURES.get() {
    return cached.clone();
  }
  let Some(sdk) = crate::sdk::detect_sdk() else {
    return features::EmulatorFeatures {
      source_path: None,
      loaded: false,
      flags: Default::default(),
      error: Some("No Android SDK detected.".to_string()),
    };
  };
  let loaded = features::load(&sdk);
  if loaded.loaded {
    let _ = FEATURES.set(loaded.clone());
  }
  loaded
}

/// Pure core of [`launch_flags`], so the argv is tested without spawning
/// anything.
pub fn launch_flags_for(gpu: &GpuRecommendation, headless: bool) -> Vec<String> {
  let mode = if headless {
    gpu
      .headless_mode
      .clone()
      .unwrap_or_else(|| gpu.mode.clone())
  } else {
    gpu.mode.clone()
  };
  vec![
    "-gpu".to_string(),
    mode,
    "-accel".to_string(),
    ACCEL_MODE.to_string(),
  ]
}

/// The `-gpu` and `-accel` arguments the emulator should be started with on
/// this host, ready to splice into the launch argv.
pub fn launch_flags(headless: bool) -> Vec<String> {
  launch_flags_for(&host_capabilities().gpu, headless)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::hostcheck::gpu::{HostPlatform, MODE_HEADLESS_AUTO, MODE_HOST, MODE_SWIFTSHADER};

  fn real_modes() -> Vec<String> {
    vec![
      "auto".to_string(),
      "auto-no-window".to_string(),
      "host".to_string(),
      "swiftshader_indirect".to_string(),
      "angle_indirect".to_string(),
      "guest".to_string(),
    ]
  }

  #[test]
  fn arm64_host_rejects_x86_images() {
    for abi in ["x86_64", "x86"] {
      let verdict = abi_verdict_for_arch(abi, "aarch64");
      assert_eq!(verdict.support, AbiSupport::Unsupported, "{abi}");
      assert!(verdict.blocks_creation(), "{abi}");
      assert!(verdict.reason.contains("never boot"), "{abi}");
      assert_eq!(
        verdict.recommended_abi.as_deref(),
        Some("arm64-v8a"),
        "{abi}"
      );
    }
  }

  #[test]
  fn arm64_host_accepts_arm64_images() {
    let verdict = abi_verdict_for_arch("arm64-v8a", "aarch64");
    assert_eq!(verdict.support, AbiSupport::Native);
    assert!(!verdict.blocks_creation());
  }

  #[test]
  fn x86_64_host_accepts_both_x86_abis() {
    assert_eq!(
      abi_verdict_for_arch("x86_64", "x86_64").support,
      AbiSupport::Native
    );
    assert_eq!(
      abi_verdict_for_arch("x86", "x86_64").support,
      AbiSupport::Native
    );
  }

  #[test]
  fn x86_64_host_rejects_arm_images() {
    for abi in ["arm64-v8a", "armeabi-v7a"] {
      assert_eq!(
        abi_verdict_for_arch(abi, "x86_64").support,
        AbiSupport::Unsupported,
        "{abi}"
      );
    }
  }

  #[test]
  fn arm32_images_do_not_run_on_an_arm64_host() {
    // armeabi-v7a is a distinct family; the emulator ships no 32-bit ARM
    // guest support for arm64 hosts.
    let verdict = abi_verdict_for_arch("armeabi-v7a", "aarch64");
    assert_eq!(verdict.support, AbiSupport::Unsupported);
  }

  #[test]
  fn an_unrecognised_abi_is_unknown_and_never_blocks() {
    let verdict = abi_verdict_for_arch("loongarch64", "x86_64");
    assert_eq!(verdict.support, AbiSupport::Unknown);
    assert!(!verdict.blocks_creation());
  }

  #[test]
  fn an_unrecognised_host_arch_is_unknown_and_never_blocks() {
    let verdict = abi_verdict_for_arch("arm64-v8a", "powerpc64");
    assert_eq!(verdict.support, AbiSupport::Unknown);
    assert!(!verdict.blocks_creation());
    assert_eq!(verdict.recommended_abi, None);
  }

  #[test]
  fn riscv64_only_matches_a_riscv64_host() {
    assert_eq!(
      abi_verdict_for_arch("riscv64", "riscv64").support,
      AbiSupport::Native
    );
    assert_eq!(
      abi_verdict_for_arch("riscv64", "aarch64").support,
      AbiSupport::Unsupported
    );
  }

  #[test]
  fn abi_supported_on_host_agrees_with_the_pure_core() {
    let abi = "arm64-v8a";
    assert_eq!(
      abi_supported_on_host(abi),
      abi_verdict_for_arch(abi, std::env::consts::ARCH)
    );
  }

  #[test]
  fn cpu_info_splits_on_pipes_and_drops_the_empty_field() {
    // The real message has a doubled pipe and a trailing pipe.
    let fields = parse_cpu_info("Apple CPU|Virtualization is supported||Bare metal|64-bit CPU|");
    assert_eq!(
      fields,
      vec![
        "Apple CPU",
        "Virtualization is supported",
        "Bare metal",
        "64-bit CPU"
      ]
    );
  }

  #[test]
  fn cpu_info_of_an_empty_message_is_empty() {
    assert!(parse_cpu_info("").is_empty());
  }

  #[test]
  fn pkg_revision_is_read_from_real_source_properties() {
    // Verbatim from <sdk>/emulator/source.properties on this machine.
    let text = "Pkg.UserSrc=false\nPkg.Revision=36.2.12\nPkg.Path=emulator\n";
    assert_eq!(parse_pkg_revision(text).as_deref(), Some("36.2.12"));
    assert_eq!(parse_pkg_revision("Pkg.Path=emulator\n"), None);
  }

  #[test]
  fn launch_flags_are_explicit_and_never_auto_gpu() {
    let rec = gpu::recommend_gpu(HostPlatform::MacOs, &real_modes(), true);
    let flags = launch_flags_for(&rec, false);
    assert_eq!(flags, vec!["-gpu", MODE_HOST, "-accel", "auto"]);
    assert!(!flags.contains(&"auto".to_string()) || flags[1] != "auto");
  }

  #[test]
  fn headless_launch_uses_auto_no_window_when_the_binary_offers_it() {
    let rec = gpu::recommend_gpu(HostPlatform::MacOs, &real_modes(), true);
    let flags = launch_flags_for(&rec, true);
    assert_eq!(flags, vec!["-gpu", MODE_HEADLESS_AUTO, "-accel", "auto"]);
  }

  #[test]
  fn headless_falls_back_to_the_windowed_mode_when_auto_no_window_is_absent() {
    let modes = vec!["host".to_string()];
    let rec = gpu::recommend_gpu(HostPlatform::MacOs, &modes, true);
    assert_eq!(
      launch_flags_for(&rec, true),
      vec!["-gpu", "host", "-accel", "auto"]
    );
  }

  #[test]
  fn accel_mode_is_auto_not_on() {
    // `-accel on` makes the emulator refuse to start on an unaccelerated
    // host, which is what the previous Linux-only code risked.
    assert_eq!(ACCEL_MODE, "auto");
  }

  #[test]
  fn software_fallback_becomes_a_user_visible_warning() {
    let rec = gpu::recommend_gpu(HostPlatform::Linux, &real_modes(), false);
    assert_eq!(rec.mode, MODE_SWIFTSHADER);
    let verdict = AccelVerdict {
      state: AccelState::Accelerated,
      hypervisor: Some("KVM".to_string()),
      reason: "fine".to_string(),
      check_code: None,
      check_message: None,
    };
    let warnings = build_warnings(&verdict, &rec, true);
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("swiftshader_indirect"));
  }

  #[test]
  fn an_accelerated_host_on_the_gpu_produces_no_warnings() {
    let rec = gpu::recommend_gpu(HostPlatform::MacOs, &real_modes(), true);
    let verdict = AccelVerdict {
      state: AccelState::Accelerated,
      hypervisor: Some("Hypervisor.framework".to_string()),
      reason: "fine".to_string(),
      check_code: Some(0),
      check_message: None,
    };
    assert!(build_warnings(&verdict, &rec, true).is_empty());
  }

  #[test]
  fn an_unknown_accel_state_still_warns() {
    let rec = gpu::recommend_gpu(HostPlatform::MacOs, &real_modes(), true);
    let verdict = AccelVerdict {
      state: AccelState::Unknown,
      hypervisor: None,
      reason: "could not check".to_string(),
      check_code: None,
      check_message: None,
    };
    let warnings = build_warnings(&verdict, &rec, true);
    assert_eq!(warnings, vec!["could not check".to_string()]);
  }

  #[test]
  fn probing_without_an_sdk_is_honest_about_it() {
    let caps = probe(None);
    assert!(!caps.sdk_present);
    assert!(!caps.emulator_check_available);
    assert!(caps.warnings.iter().any(|w| w.contains("No Android SDK")));
    // It still yields an explicit, non-`auto` gpu mode.
    assert_ne!(caps.gpu.mode, gpu::MODE_AUTO);
    // Unknown, never a default. A disk-resize path must not read "no SDK" as
    // "the userdata image is raw ext4".
    assert_eq!(caps.userdata_is_qcow2, None);
  }

  /// `DownloadableSnapshot` decides whether `/data` is backed by a QCOW2 pair
  /// or a raw ext4 image, which is exactly what the resize tier turns on. It
  /// is read from the SDK's own file, never assumed.
  #[test]
  fn the_userdata_image_format_comes_from_the_sdks_own_feature_file() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let lib = dir.path().join("emulator").join("lib");
    std::fs::create_dir_all(&lib).expect("mkdir");

    std::fs::write(
      lib.join("advancedFeatures.ini"),
      "DownloadableSnapshot = on\n",
    )
    .expect("write");
    assert_eq!(probe(Some(dir.path())).userdata_is_qcow2, Some(true));

    std::fs::write(
      lib.join("advancedFeatures.ini"),
      "DownloadableSnapshot = off\n",
    )
    .expect("write");
    assert_eq!(probe(Some(dir.path())).userdata_is_qcow2, Some(false));

    // Absent flag: unknown, not "off".
    std::fs::write(lib.join("advancedFeatures.ini"), "Vulkan = on\n").expect("write");
    assert_eq!(probe(Some(dir.path())).userdata_is_qcow2, None);
  }

  /// L20: only a probe where both emulator tools answered is kept for the
  /// session.
  #[test]
  fn only_a_complete_probe_is_kept() {
    let mut caps = probe(None);
    assert!(!is_complete(&caps), "no SDK is never complete");
    caps.sdk_present = true;
    caps.emulator_check_available = true;
    caps.gpu.modes_enumerated = true;
    assert!(is_complete(&caps));
    caps.gpu.modes_enumerated = false;
    assert!(
      !is_complete(&caps),
      "a GPU probe that timed out is asked again"
    );
    caps.gpu.modes_enumerated = true;
    caps.emulator_check_available = false;
    assert!(!is_complete(&caps));
  }
}
