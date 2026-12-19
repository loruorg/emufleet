//! Fingerprint generation, probing, integrity preview, root, and deploy
//! commands.
//!
//! Every command here is an `async fn` whose body runs on a blocking worker.
//! A `#[tauri::command] pub fn` compiles to `ExecutionContext::Blocking` and
//! runs inline on the thread that dispatches IPC, and these bodies are the
//! longest-running in the app: [`root_device`] drives `rootAVD.sh`, which
//! patches the shared ramdisk and reboots the AVD, and [`deploy_spoof`] pushes
//! a Magisk environment and then reboots the guest. As plain `pub fn`s they
//! held the UI thread for the whole of that — and, before the deadlines added
//! in `fingerprint::root` and `fingerprint::deploy`, for the whole of a run
//! that never finished at all.
//!
//! The `DeviceStore` lookup happens before the hop and yields an owned
//! `Device`, so no `MutexGuard` is alive across the await.

use crate::catalog;
use crate::device::DeviceStore;
use crate::emulator::EmulatorStore;
use crate::fingerprint::{
  self,
  coverage::{Layer, Precision},
  probe::ProbeReport,
};
use crate::paths;
use crate::sdk;
use std::path::PathBuf;
use tauri::State;

/// Run a command body on the blocking pool. See the module docs.
async fn blocking<T, F>(work: F) -> Result<T, String>
where
  F: FnOnce() -> Result<T, String> + Send + 'static,
  T: Send + 'static,
{
  tauri::async_runtime::spawn_blocking(work)
    .await
    .map_err(|error| format!("the worker running this task did not finish: {error}"))?
}

/// One FingerprintJS detection vector and how EmuFleet covers it.
#[derive(serde::Serialize)]
pub struct FingerprintVector {
  pub signal: String,
  pub source: String,
  pub layer: String,
  pub precision: String,
  pub value: String,
  /// `unsupported`, `listed_token_absent`, or `listed_token_present`.
  pub assessment: &'static str,
}

/// A detected emulator tell in the generated profile.
#[derive(serde::Serialize)]
pub struct FingerprintTell {
  pub field: String,
  pub token: String,
  pub value: String,
}

/// The coherent identity EmuFleet would present for a device.
#[derive(serde::Serialize)]
pub struct FingerprintIdentity {
  pub brand: String,
  pub manufacturer: String,
  pub model: String,
  pub device: String,
  pub fingerprint: String,
  pub gpu_renderer: String,
  pub release: String,
  pub sdk_int: u8,
  pub security_patch: String,
  pub abi: String,
}

/// Full report for the fingerprint view: the identity, the per-vector coverage,
/// the layer split, any remaining tells, and the renderable prop overlay.
#[derive(serde::Serialize)]
pub struct FingerprintReport {
  pub coverage_claim_manifest_version: u16,
  pub property_claim_manifest_version: u16,
  pub profile_schema_version: u16,
  pub identity: FingerprintIdentity,
  pub vectors: Vec<FingerprintVector>,
  pub prop_layer_count: usize,
  pub hook_layer_count: usize,
  pub image_layer_count: usize,
  pub exact_count: usize,
  pub partial_count: usize,
  pub unsupported_count: usize,
  pub tells: Vec<FingerprintTell>,
  pub coherence_errors: Vec<String>,
  /// True only when generated values are internally coherent and contain none
  /// of the local scanner's listed virtualization tokens.
  pub generated_profile_consistent: bool,
  /// True only when the manifest contains no unsupported observation vectors.
  pub coverage_complete: bool,
  /// The `ro.*` overlay the prop layer would apply, as build.prop text.
  pub system_prop: String,
}

fn layer_label(layer: Layer) -> &'static str {
  match layer {
    Layer::Prop => "prop",
    Layer::Hook => "hook",
    Layer::Image => "image",
  }
}

fn precision_label(precision: Precision) -> &'static str {
  match precision {
    Precision::Exact => "exact",
    Precision::Partial => "partial",
    Precision::Unsupported => "unsupported",
  }
}

/// Generate a profile and report local manifest coverage. This is an offline
/// consistency report, not a Play Integrity or physical-device verdict.
#[tauri::command]
pub async fn get_device_fingerprint(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<FingerprintReport, String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  blocking(move || build_fingerprint_report(&device)).await
}

/// The whole of [`get_device_fingerprint`], off the IPC thread. It walks the
/// coverage manifest, which is read from disk.
fn build_fingerprint_report(device: &crate::device::Device) -> Result<FingerprintReport, String> {
  let preset = catalog::find_preset(&device.preset_id).ok_or("Unknown device preset")?;
  let profile = fingerprint::generate(&preset, device.api_level_u8(), &device.abi, &device.id);

  let vectors: Vec<FingerprintVector> = fingerprint::coverage::vectors()
    .into_iter()
    .map(|v| {
      let value = (v.value)(&profile);
      let assessment = match v.precision {
        Precision::Unsupported => "unsupported",
        _ if v.signal == "abiType" && fingerprint::emulator_tells::abi_is_tell(&value) => {
          "listed_token_present"
        }
        _ if fingerprint::emulator_tells::scan(&value).is_some() => "listed_token_present",
        _ => "listed_token_absent",
      };
      FingerprintVector {
        signal: v.signal.to_string(),
        source: v.source.to_string(),
        layer: layer_label(v.layer).to_string(),
        precision: precision_label(v.precision).to_string(),
        value,
        assessment,
      }
    })
    .collect();

  let (prop_layer_count, hook_layer_count, image_layer_count) =
    fingerprint::coverage::layer_counts();
  let (exact_count, partial_count, unsupported_count) = fingerprint::coverage::precision_counts();

  let tells = profile
    .self_check()
    .into_iter()
    .map(|(field, tell)| FingerprintTell {
      field,
      token: tell.token.to_string(),
      value: tell.value,
    })
    .collect::<Vec<_>>();
  let coherence_errors = profile.coherence_errors();
  let generated_profile_consistent = tells.is_empty()
    && coherence_errors.is_empty()
    && vectors
      .iter()
      .all(|vector| vector.assessment != "listed_token_present");

  let report = FingerprintReport {
    coverage_claim_manifest_version: fingerprint::coverage::CLAIM_MANIFEST_VERSION,
    property_claim_manifest_version: fingerprint::props::PROPERTY_CLAIM_SCHEMA_VERSION,
    profile_schema_version: profile.schema_version,
    identity: FingerprintIdentity {
      brand: profile.brand.clone(),
      manufacturer: profile.manufacturer.clone(),
      model: profile.model.clone(),
      device: profile.device.clone(),
      fingerprint: profile.fingerprint.clone(),
      gpu_renderer: profile.gpu_renderer.clone(),
      release: profile.release_version.clone(),
      sdk_int: profile.sdk_int,
      security_patch: profile.security_patch.clone(),
      abi: profile.abi.clone(),
    },
    generated_profile_consistent,
    coverage_complete: unsupported_count == 0,
    coherence_errors,
    tells,
    vectors,
    prop_layer_count,
    hook_layer_count,
    image_layer_count,
    exact_count,
    partial_count,
    unsupported_count,
    system_prop: fingerprint::props::render_system_prop(&profile),
  };
  Ok(report)
}

/// A generated Magisk spoof module written to disk, ready to be pushed/flashed.
#[derive(serde::Serialize)]
pub struct SpoofModuleInfo {
  pub module_id: String,
  pub zip_path: String,
  pub file_count: usize,
  /// The relative paths inside the module (for display/inspection).
  pub files: Vec<String>,
}

/// Generate the per-device Magisk anti-detect module (DeviceSpoofLab-Magisk
/// format), zip it, and write it beside the AVD so it can be pushed to a rooted
/// emulator. Offline: does not touch the running device.
#[tauri::command]
pub async fn build_spoof_module(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<SpoofModuleInfo, String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  // Builds and writes a zip; filesystem work, never on the IPC thread.
  blocking(move || {
    let preset = catalog::find_preset(&device.preset_id).ok_or("Unknown device preset")?;
    let profile = fingerprint::generate(&preset, device.api_level_u8(), &device.abi, &device.id);

    let module_id = fingerprint::deploy::MODULE_ID;
    let module = fingerprint::magisk::generate_module(&profile, module_id);
    let zip = fingerprint::magisk::zip_module(&module)?;

    let zip_path = paths::devices_dir().join(format!("{}.spoof.zip", device.avd_name));
    std::fs::write(&zip_path, &zip).map_err(|e| format!("write module zip: {e}"))?;

    Ok(SpoofModuleInfo {
      module_id: module_id.to_string(),
      zip_path: zip_path.to_string_lossy().to_string(),
      file_count: module.files.len(),
      files: module.files.iter().map(|(p, _)| p.clone()).collect(),
    })
  })
  .await
}

/// Run the live probe against a *running* emulator: observe the allowlisted
/// local signals and report whether any contains a listed virtualization token.
#[tauri::command]
pub async fn probe_fingerprint(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<ProbeReport, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.port == 0 {
    return Err("Device is not running.".to_string());
  }
  // A liveness probe plus a whole adb sweep of the guest.
  blocking(move || {
    if !EmulatorStore::is_alive(&sdk_path, device.port) {
      return Err("Device is not running.".to_string());
    }
    let adb = sdk::get_adb_path(&sdk_path);
    let serial = format!("emulator-{}", device.port);
    let collected = fingerprint::probe::collect(&adb, &serial);
    Ok(fingerprint::probe::evaluate(&collected))
  })
  .await
}

/// Run the diagnostic probe-APK gate: install the prebuilt FingerprintJS
/// probe + androidTest APKs, run the instrumentation, and score the observed
/// per-signal values (including codecs and battery observations that the adb
/// sweep cannot reach). This known-token scan is not a Play Integrity verdict.
#[tauri::command]
pub async fn probe_fingerprint_apk(
  id: String,
  probe_apk_path: String,
  test_apk_path: String,
  runner: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<fingerprint::probe::ApkProbeResult, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.port == 0 {
    return Err("Device is not running.".to_string());
  }
  // Two APK installs and an instrumentation run inside the guest.
  blocking(move || {
    if !EmulatorStore::is_alive(&sdk_path, device.port) {
      return Err("Device is not running.".to_string());
    }
    let adb = sdk::get_adb_path(&sdk_path);
    let serial = format!("emulator-{}", device.port);
    let runner = runner.unwrap_or_else(|| {
      "com.emufleet.fpprobe.test/androidx.test.runner.AndroidJUnitRunner".to_string()
    });
    fingerprint::probe::run_probe_apk(
      &adb,
      &serial,
      std::path::Path::new(&probe_apk_path),
      std::path::Path::new(&test_apk_path),
      &runner,
    )
  })
  .await
}

#[derive(serde::Serialize)]
pub struct FingerprintClaimResult {
  pub properties: fingerprint::probe::ClaimReport,
  pub app: fingerprint::probe::ClaimReport,
  pub probe: fingerprint::probe::ApkProbeResult,
  /// All exact property and app-visible claims matched the generated profile.
  pub claim_equality_passed: bool,
  /// The diagnostic APK found none of its known emulator tokens.
  pub known_token_scan_passed: bool,
  /// The typed risk report was complete and contained no active risk evidence.
  pub risk_assessment_passed: bool,
  /// True only when the profile manifest has no unsupported observation vectors.
  pub coverage_complete: bool,
  /// All local diagnostic gates passed. This does not imply Play Integrity or
  /// physical hardware.
  pub local_diagnostic_passed: bool,
  /// This command operates only on an app-managed AVD.
  pub target_kind: &'static str,
  /// Always false because no hardware-backed physical-device check runs here.
  pub physical_device_verified: bool,
  /// Always "not_checked" because this command does not call Play Integrity.
  pub play_integrity_verdict: &'static str,
}

fn local_diagnostic_passes(
  property_claims: bool,
  app_claims: bool,
  known_token_scan: bool,
  risk_assessment: bool,
  coverage_complete: bool,
) -> bool {
  property_claims && app_claims && known_token_scan && risk_assessment && coverage_complete
}

#[tauri::command]
pub async fn verify_fingerprint_claims(
  id: String,
  probe_apk_path: String,
  test_apk_path: String,
  runner: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<FingerprintClaimResult, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.port == 0 {
    return Err("Device is not running.".to_string());
  }
  blocking(move || {
    run_claim_verification(&sdk_path, &device, &probe_apk_path, &test_apk_path, runner)
  })
  .await
}

/// The whole of [`verify_fingerprint_claims`], off the IPC thread: an adb
/// property sweep, two APK installs and an instrumentation run.
fn run_claim_verification(
  sdk_path: &std::path::Path,
  device: &crate::device::Device,
  probe_apk_path: &str,
  test_apk_path: &str,
  runner: Option<String>,
) -> Result<FingerprintClaimResult, String> {
  if !EmulatorStore::is_alive(sdk_path, device.port) {
    return Err("Device is not running.".to_string());
  }
  let preset = catalog::find_preset(&device.preset_id).ok_or("Unknown device preset")?;
  let profile = fingerprint::generate(&preset, device.api_level_u8(), &device.abi, &device.id);
  let adb = sdk::get_adb_path(sdk_path);
  let serial = format!("emulator-{}", device.port);
  let properties = fingerprint::probe::verify_property_claims(
    &adb,
    &serial,
    &fingerprint::props::build_prop_map(&profile),
  );
  let runner = runner.unwrap_or_else(|| {
    "com.emufleet.fpprobe.test/androidx.test.runner.AndroidJUnitRunner".to_string()
  });
  let probe = fingerprint::probe::run_probe_apk(
    &adb,
    &serial,
    std::path::Path::new(probe_apk_path),
    std::path::Path::new(test_apk_path),
    &runner,
  )?;
  let app = fingerprint::probe::verify_apk_claims(&probe.surfaces, &profile);
  let claim_equality_passed = properties.passed && app.passed;
  let known_token_scan_passed = probe.report.known_token_scan_passed;
  let risk_assessment_passed = probe.risk.no_evidence_observed;
  let coverage_complete = fingerprint::coverage::precision_counts().2 == 0;
  let local_diagnostic_passed = local_diagnostic_passes(
    properties.passed,
    app.passed,
    known_token_scan_passed,
    risk_assessment_passed,
    coverage_complete,
  );
  Ok(FingerprintClaimResult {
    properties,
    app,
    probe,
    claim_equality_passed,
    known_token_scan_passed,
    risk_assessment_passed,
    coverage_complete,
    local_diagnostic_passed,
    target_kind: "managed_emulator",
    physical_device_verified: false,
    play_integrity_verdict: "not_checked",
  })
}

/// Preview of the DEVICE_INTEGRITY stack EmuFleet would deploy for a device.
#[derive(serde::Serialize)]
pub struct IntegrityPreview {
  pub pif_json: String,
  pub target_txt: String,
  pub security_patch_txt: String,
  /// "unverified" | "missing" | "invalid: <why>"
  pub keybox_status: String,
  pub notes: Vec<String>,
}

fn keybox_status_label(s: &fingerprint::integrity::KeyboxStatus) -> String {
  use fingerprint::integrity::KeyboxStatus::*;
  match s {
    Unverified => "unverified".to_string(),
    Missing => "missing".to_string(),
    Invalid(why) => format!("invalid: {why}"),
  }
}

/// Generate the PlayIntegrityFix + TrickyStore config for a device, validating
/// an optional user-supplied keybox. Offline.
#[tauri::command]
pub async fn get_integrity_preview(
  id: String,
  keybox_path: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<IntegrityPreview, String> {
  let device = devices.get(&id).ok_or("Device not found")?;
  // Reads a user-supplied keybox from disk, which may be on a slow volume.
  blocking(move || {
    let preset = catalog::find_preset(&device.preset_id).ok_or("Unknown device preset")?;
    let profile = fingerprint::generate(&preset, device.api_level_u8(), &device.abi, &device.id);

    let keybox_contents = match &keybox_path {
      Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("read keybox: {e}"))?),
      None => None,
    };
    let bundle = fingerprint::integrity::build_bundle(&profile, &[], keybox_contents.as_deref());

    Ok(IntegrityPreview {
      pif_json: fingerprint::integrity::generate_pif_json(&profile),
      target_txt: fingerprint::integrity::generate_target_txt(&[]),
      security_patch_txt: fingerprint::integrity::generate_security_patch_txt(&profile),
      keybox_status: keybox_status_label(&bundle.keybox_status),
      notes: bundle.notes,
    })
  })
  .await
}

/// Result of a root attempt against a running emulator.
#[derive(serde::Serialize)]
pub struct RootResult {
  pub rootable_via_adb: bool,
  pub verified_rooted: bool,
  pub output: String,
  pub note: String,
}

/// Root a running emulator with rootAVD so the spoof/integrity modules can be
/// installed. `rootavd_dir` is a local checkout of newbit1/rootAVD.
#[tauri::command]
pub async fn root_device(
  id: String,
  rootavd_dir: String,
  devices: State<'_, DeviceStore>,
) -> Result<RootResult, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.port == 0 {
    return Err("Device is not running. Start it (cold boot) before rooting.".to_string());
  }
  // The longest-running command in the app: `rootAVD.sh` patches the shared
  // ramdisk and reboots the AVD. Minutes at best, and bounded by
  // `fingerprint::root::ROOTAVD_TIMEOUT` at worst.
  blocking(move || {
    if !EmulatorStore::is_alive(&sdk_path, device.port) {
      return Err("Device is not running. Start it (cold boot) before rooting.".to_string());
    }
    let serial = format!("emulator-{}", device.port);
    let inv = fingerprint::root::plan_rootavd(
      &rootavd_dir,
      &sdk_path.to_string_lossy(),
      device.api_level_u8(),
      &device.tag,
      &device.abi,
      &serial,
    );
    let magisk_source = PathBuf::from(&rootavd_dir).join("Magisk.zip");
    let magisk_copy = paths::devices_dir().join(format!("{}.magisk.apk", device.avd_name));
    std::fs::copy(&magisk_source, &magisk_copy)
      .map_err(|error| format!("preserve Magisk APK: {error}"))?;
    let adb = sdk::get_adb_path(&sdk_path);
    let output = fingerprint::root::execute_rootavd(&inv, &adb)?;
    let verified = fingerprint::root::verify_root(&adb, &serial);
    Ok(RootResult {
      rootable_via_adb: fingerprint::root::image_is_adb_rootable(&device.tag),
      verified_rooted: verified,
      output,
      note: "rootAVD patches the shared ramdisk.img; cold-reboot the emulator to load it, then verify root again.".to_string(),
    })
  })
  .await
}

#[tauri::command]
pub async fn check_device_rooted(
  id: String,
  devices: State<'_, DeviceStore>,
) -> Result<bool, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.port == 0 {
    return Err("Device is not booted.".to_string());
  }
  blocking(move || {
    if !EmulatorStore::is_alive(&sdk_path, device.port) {
      return Err("Device is not booted.".to_string());
    }
    Ok(fingerprint::root::verify_root(
      &sdk::get_adb_path(&sdk_path),
      &format!("emulator-{}", device.port),
    ))
  })
  .await
}

/// Stage + deploy the spoof module and integrity files to a rooted, running
/// emulator, then reboot. Returns per-step results.
#[tauri::command]
pub async fn deploy_spoof(
  id: String,
  keybox_path: Option<String>,
  devices: State<'_, DeviceStore>,
) -> Result<Vec<fingerprint::deploy::StepResult>, String> {
  let sdk_path = sdk::detect_sdk().ok_or("No Android SDK detected.")?;
  let device = devices.get(&id).ok_or("Device not found")?;
  if device.port == 0 {
    return Err("Device is not running.".to_string());
  }
  // Pushes a Magisk environment and a module zip, then reboots the guest.
  blocking(move || stage_and_deploy(&sdk_path, &device, keybox_path)).await
}

/// The whole of [`deploy_spoof`], off the IPC thread.
fn stage_and_deploy(
  sdk_path: &std::path::Path,
  device: &crate::device::Device,
  keybox_path: Option<String>,
) -> Result<Vec<fingerprint::deploy::StepResult>, String> {
  if !EmulatorStore::is_alive(sdk_path, device.port) {
    return Err("Device is not running.".to_string());
  }
  let preset = catalog::find_preset(&device.preset_id).ok_or("Unknown device preset")?;
  let profile = fingerprint::generate(&preset, device.api_level_u8(), &device.abi, &device.id);

  let staging = paths::devices_dir().join(format!("{}.spoof", device.avd_name));
  std::fs::create_dir_all(&staging).map_err(|e| format!("create staging dir: {e}"))?;

  let module = fingerprint::magisk::generate_module(&profile, fingerprint::deploy::MODULE_ID);
  let zip = fingerprint::magisk::zip_module(&module)?;
  let zip_local = staging.join(format!("{}.zip", fingerprint::deploy::MODULE_ID));
  std::fs::write(&zip_local, &zip).map_err(|e| format!("write module zip: {e}"))?;

  let keybox_contents = match &keybox_path {
    Some(p) => Some(std::fs::read_to_string(p).map_err(|e| format!("read keybox: {e}"))?),
    None => None,
  };
  let bundle = fingerprint::integrity::build_bundle(&profile, &[], keybox_contents.as_deref());

  let mut staged: Vec<fingerprint::deploy::StagedFile> = Vec::new();
  for (final_path, remote_tmp, mode) in fingerprint::deploy::integrity_destinations() {
    let basename = final_path.rsplit('/').next().unwrap_or(final_path);
    let local = staging.join(basename);
    if final_path == fingerprint::integrity::KEYBOX_PATH {
      match (&keybox_path, &bundle.keybox_status) {
        (Some(src), fingerprint::integrity::KeyboxStatus::Unverified) => {
          std::fs::copy(src, &local).map_err(|e| format!("copy keybox: {e}"))?;
        }
        _ => continue,
      }
    } else {
      let bytes = bundle
        .files
        .iter()
        .find(|(p, _)| p == final_path)
        .map(|(_, b)| b.clone())
        .ok_or_else(|| format!("missing staged content for {final_path}"))?;
      std::fs::write(&local, &bytes).map_err(|e| format!("write {basename}: {e}"))?;
    }
    staged.push(fingerprint::deploy::StagedFile {
      local: local.to_string_lossy().to_string(),
      remote_tmp: remote_tmp.to_string(),
      final_path: final_path.to_string(),
      mode,
    });
  }

  let magisk_apk = paths::devices_dir().join(format!("{}.magisk.apk", device.avd_name));
  if !magisk_apk.is_file() {
    return Err("Pinned Magisk APK is missing. Root the device again.".to_string());
  }
  let plan = fingerprint::deploy::plan_deploy(
    &zip_local.to_string_lossy(),
    &magisk_apk.to_string_lossy(),
    &staged,
  );
  let adb = sdk::get_adb_path(sdk_path);
  let serial = format!("emulator-{}", device.port);
  fingerprint::deploy::execute(&adb, &serial, &plan)
}

#[cfg(test)]
mod tests {
  use super::local_diagnostic_passes;

  #[test]
  fn local_diagnostic_pass_requires_every_gate() {
    for property_claims in [false, true] {
      for app_claims in [false, true] {
        for known_token_scan in [false, true] {
          for risk_assessment in [false, true] {
            for coverage_complete in [false, true] {
              assert_eq!(
                local_diagnostic_passes(
                  property_claims,
                  app_claims,
                  known_token_scan,
                  risk_assessment,
                  coverage_complete,
                ),
                property_claims
                  && app_claims
                  && known_token_scan
                  && risk_assessment
                  && coverage_complete
              );
            }
          }
        }
      }
    }
  }
}
