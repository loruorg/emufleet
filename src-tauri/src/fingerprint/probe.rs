use super::emulator_tells::{abi_is_tell, scan};
use super::profile::DeviceProfile;
use crate::runtime::proc::{self, hidden_command};
use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

const PROBE_SCHEMA_VERSION: u64 = 3;
const FINGERPRINT_VARIANT_COUNT: usize = 18;
const PROBE_OUTPUT_PATH: &str = "/sdcard/Android/data/com.emufleet.fpprobe/files/signals.json";
const REQUIRED_APK_SIGNALS: &[&str] = &[
  "AbiTypeSignal",
  "AccessibilityEnabledSignal",
  "AdbEnabledSignal",
  "AlarmAlertPathSignal",
  "AndroidVersionSignal",
  "ApplicationsListSignal",
  "AvailableLocalesSignal",
  "BatteryFullCapacitySignal",
  "BatteryFullCapacityV2Signal",
  "BatteryHealthSignal",
  "CameraListSignal",
  "CodecListSignal",
  "CoresCountSignal",
  "DataRoamingEnabledSignal",
  "DateFormatSignal",
  "DefaultInputMethodSignal",
  "DefaultLanguageSignal",
  "DevelopmentSettingsEnabledSignal",
  "EncryptionStatusSignal",
  "EndButtonBehaviourSignal",
  "FingerprintSensorStatusSignal",
  "FingerprintSignal",
  "FontScaleSignal",
  "GlesVersionSignal",
  "HttpProxySignal",
  "InputDevicesSignal",
  "InputDevicesV2Signal",
  "IsPinSecurityEnabledSignal",
  "KernelVersionSignal",
  "ManufacturerNameSignal",
  "ModelNameSignal",
  "ProcCpuInfoSignal",
  "ProcCpuInfoV2Signal",
  "RegionCountrySignal",
  "RingtoneSourceSignal",
  "RttCallingModeSignal",
  "ScreenOffTimeoutSignal",
  "SdkVersionSignal",
  "SecurityProvidersSignal",
  "SensorsSignal",
  "SystemApplicationsListSignal",
  "TextAutoPunctuateSignal",
  "TextAutoReplaceEnabledSignal",
  "Time12Or24Signal",
  "TimezoneSignal",
  "TotalInternalStorageSpaceSignal",
  "TotalRamSignal",
  "TouchExplorationEnabledSignal",
  "TransitionAnimationScaleSignal",
  "WindowAnimationScaleSignal",
];

#[derive(Debug, Default, Clone)]
pub struct CollectedSignals {
  pub build_fingerprint: String,
  pub model: String,
  pub manufacturer: String,
  pub abi: String,
  pub android_version: String,
  pub kernel_version: String,
  pub cpuinfo: String,
  pub gles_version: String,
  pub sensors: Vec<String>,
  pub input_devices: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SignalReading {
  pub signal: String,
  pub listed_token_absent: bool,
  pub unavailable: bool,
  pub tell: Option<String>,
  pub informational: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProbeReport {
  pub readings: Vec<SignalReading>,
  pub listed_token_absent_count: usize,
  pub listed_token_present_count: usize,
  pub unavailable_count: usize,
  pub total: usize,
  pub known_token_scan_passed: bool,
}

fn scored(signal: &str, value: &str) -> SignalReading {
  let unavailable = value.trim().is_empty() || value.starts_with("redacted:");
  let tell = if value.trim().is_empty() {
    Some("empty".to_string())
  } else if unavailable {
    None
  } else {
    scan(value).map(|t| t.token.to_string())
  };
  SignalReading {
    signal: signal.to_string(),
    listed_token_absent: !unavailable && tell.is_none(),
    unavailable,
    tell,
    informational: false,
  }
}

fn info(signal: &str, value: &str) -> SignalReading {
  let unavailable = value.trim().is_empty();
  SignalReading {
    signal: signal.to_string(),
    listed_token_absent: !unavailable && scan(value).is_none(),
    unavailable,
    tell: None,
    informational: true,
  }
}

pub fn evaluate(c: &CollectedSignals) -> ProbeReport {
  let mut readings = vec![
    scored("Build.FINGERPRINT", &c.build_fingerprint),
    scored("Build.MODEL", &c.model),
    scored("Build.MANUFACTURER", &c.manufacturer),
  ];

  let abi_unavailable = c.abi.trim().is_empty();
  readings.push(SignalReading {
    signal: "abiType".to_string(),
    listed_token_absent: !abi_unavailable && !abi_is_tell(&c.abi),
    unavailable: abi_unavailable,
    tell: if abi_unavailable {
      Some("empty".to_string())
    } else if abi_is_tell(&c.abi) {
      Some("x86".to_string())
    } else {
      None
    },
    informational: false,
  });

  readings.push(scored("kernelVersion", &c.kernel_version));
  readings.push(scored("procCpuInfo", &c.cpuinfo));
  readings.push(info("Build.VERSION.RELEASE", &c.android_version));
  readings.push(info("glesVersion", &c.gles_version));

  if c.sensors.is_empty() {
    readings.push(scored("sensors", ""));
  } else {
    for (i, s) in c.sensors.iter().enumerate() {
      readings.push(scored(&format!("sensor[{i}]"), s));
    }
  }
  if c.input_devices.is_empty() {
    readings.push(scored("inputDevices", ""));
  } else {
    for (i, s) in c.input_devices.iter().enumerate() {
      readings.push(scored(&format!("inputDevice[{i}]"), s));
    }
  }

  finalize(readings)
}

fn finalize(readings: Vec<SignalReading>) -> ProbeReport {
  let scored_only: Vec<&SignalReading> = readings.iter().filter(|r| !r.informational).collect();
  let total = scored_only.len();
  let listed_token_absent_count = scored_only
    .iter()
    .filter(|reading| reading.listed_token_absent)
    .count();
  let unavailable_count = scored_only
    .iter()
    .filter(|reading| reading.unavailable)
    .count();
  let listed_token_present_count = scored_only
    .iter()
    .filter(|reading| !reading.unavailable && reading.tell.is_some())
    .count();
  ProbeReport {
    known_token_scan_passed: total > 0 && listed_token_absent_count == total,
    listed_token_absent_count,
    listed_token_present_count,
    unavailable_count,
    total,
    readings,
  }
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ApkProbeResult {
  pub report: ProbeReport,
  pub schema_version: u64,
  pub fingerprint_variants: usize,
  #[serde(skip_serializing)]
  pub surfaces: serde_json::Value,
  pub risk: RiskSummary,
}

/// A redacted, local-only assessment of probe risk fields. It can disqualify
/// a local diagnostic result, but cannot establish physical hardware.
#[derive(Debug, Clone, serde::Serialize)]
pub struct RiskSummary {
  pub evidence_found: bool,
  pub no_evidence_observed: bool,
  pub inconclusive: bool,
  pub evidence: Vec<&'static str>,
  pub unavailable: Vec<&'static str>,
}

fn is_abi_signal(signal: &str) -> bool {
  matches!(
    signal.to_ascii_lowercase().as_str(),
    "abitype" | "abitypesignal" | "build.supportedabis"
  )
}

fn evaluate_named(pairs: &[(String, String)]) -> ProbeReport {
  let readings = pairs
    .iter()
    .map(|(sig, val)| {
      let unavailable = val.trim().is_empty() || val.starts_with("redacted:");
      let tell = if val.trim().is_empty() {
        Some("empty".to_string())
      } else if unavailable {
        None
      } else {
        scan(val)
          .map(|t| t.token.to_string())
          .or_else(|| (is_abi_signal(sig) && abi_is_tell(val)).then(|| "x86".to_string()))
      };
      SignalReading {
        signal: sig.clone(),
        listed_token_absent: !unavailable && tell.is_none(),
        unavailable,
        tell,
        informational: false,
      }
    })
    .collect();
  finalize(readings)
}

fn validate_apk_signal_coverage(pairs: &[(String, String)]) -> Result<(), String> {
  let mut observed = HashSet::with_capacity(pairs.len());
  for (signal, _) in pairs {
    if !observed.insert(signal.as_str()) {
      return Err(format!("probe json contains duplicate signal `{signal}`"));
    }
  }
  let missing = REQUIRED_APK_SIGNALS
    .iter()
    .copied()
    .filter(|signal| !observed.contains(signal))
    .collect::<Vec<_>>();
  if missing.is_empty() {
    Ok(())
  } else {
    Err(format!(
      "probe json is missing required signal readings: {}",
      missing.join(", ")
    ))
  }
}

pub fn parse_probe_json(json: &str) -> Result<Vec<(String, String)>, String> {
  let v: serde_json::Value =
    serde_json::from_str(json).map_err(|e| format!("probe json parse: {e}"))?;
  let arr = v
    .get("signals")
    .and_then(|x| x.as_array())
    .ok_or("probe json missing `signals` array")?;
  let pairs = arr
    .iter()
    .enumerate()
    .map(|(index, s)| {
      let sig = s
        .get("signal")
        .and_then(serde_json::Value::as_str)
        .filter(|signal| !signal.trim().is_empty())
        .ok_or_else(|| format!("probe signal {index} is missing a name"))?
        .to_string();
      let val = match s.get("value") {
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
        None => String::new(),
      };
      Ok((sig, val))
    })
    .collect::<Result<Vec<_>, String>>()?;
  if pairs.is_empty() {
    return Err("probe json has no valid signal readings".to_string());
  }
  Ok(pairs)
}

fn nonempty_string<'a>(
  object: &'a serde_json::Value,
  key: &str,
  label: &str,
) -> Result<&'a str, String> {
  object
    .get(key)
    .and_then(serde_json::Value::as_str)
    .filter(|value| !value.trim().is_empty())
    .ok_or_else(|| format!("{label} missing nonempty `{key}`"))
}

fn validate_fingerprint_matrix(entries: &[serde_json::Value]) -> Result<HashSet<String>, String> {
  let mut combinations = HashSet::with_capacity(entries.len());
  let mut matrix_signals = HashSet::new();
  let versions = ["V_1", "V_2", "V_3", "V_4", "V_5", "V_6"];
  let stabilities = ["STABLE", "OPTIMAL", "UNIQUE"];
  for (index, entry) in entries.iter().enumerate() {
    let label = format!("fingerprint matrix entry {index}");
    let version = nonempty_string(entry, "version", &label)?;
    let stability = nonempty_string(entry, "stability", &label)?;
    if !versions.contains(&version) || !stabilities.contains(&stability) {
      return Err(format!(
        "{label} has unexpected version/stability `{version}/{stability}`"
      ));
    }
    if entry
      .get("fingerprintPresent")
      .and_then(serde_json::Value::as_bool)
      != Some(true)
    {
      return Err(format!("{label} did not produce a fingerprint"));
    }
    let signals = entry
      .get("signals")
      .and_then(serde_json::Value::as_array)
      .filter(|signals| !signals.is_empty())
      .ok_or_else(|| format!("{label} missing nonempty `signals` array"))?;
    let signal_count = entry
      .get("signalCount")
      .and_then(serde_json::Value::as_u64)
      .and_then(|count| usize::try_from(count).ok())
      .filter(|count| *count == signals.len())
      .ok_or_else(|| format!("{label} has an inconsistent `signalCount`"))?;
    let mut entry_signals = HashSet::with_capacity(signal_count);
    for signal in signals {
      let name = signal
        .as_str()
        .filter(|name| !name.is_empty())
        .ok_or_else(|| format!("{label} contains a malformed signal name"))?;
      if !entry_signals.insert(name) {
        return Err(format!("{label} contains duplicate signal `{name}`"));
      }
      matrix_signals.insert(name.to_string());
    }
    if !combinations.insert((version, stability)) {
      return Err(format!(
        "fingerprint matrix contains duplicate {version}/{stability}"
      ));
    }
  }
  Ok(matrix_signals)
}

fn validate_probe_document(
  document: &serde_json::Value,
  pairs: &[(String, String)],
) -> Result<(u64, usize), String> {
  let schema_version = document
    .get("schemaVersion")
    .and_then(serde_json::Value::as_u64)
    .ok_or("probe json missing numeric `schemaVersion`")?;
  if schema_version != PROBE_SCHEMA_VERSION {
    return Err(format!(
      "unsupported probe schema {schema_version}; expected {PROBE_SCHEMA_VERSION}"
    ));
  }
  let fingerprints = document
    .get("fingerprints")
    .and_then(serde_json::Value::as_array)
    .ok_or("probe json missing `fingerprints` array")?;
  let fingerprint_variants = fingerprints.len();
  if fingerprint_variants != FINGERPRINT_VARIANT_COUNT {
    return Err(format!(
      "incomplete fingerprint matrix: {fingerprint_variants}/{FINGERPRINT_VARIANT_COUNT}"
    ));
  }
  let matrix_signals = validate_fingerprint_matrix(fingerprints)?;
  let flat_signals = pairs
    .iter()
    .map(|(signal, _)| signal.clone())
    .collect::<HashSet<_>>();
  if matrix_signals != flat_signals {
    return Err("fingerprint matrix and flat signal coverage disagree".to_string());
  }
  if !document
    .get("surfaces")
    .is_some_and(serde_json::Value::is_object)
  {
    return Err("probe json missing `surfaces` object".to_string());
  }
  if !document
    .get("risk")
    .is_some_and(serde_json::Value::is_object)
  {
    return Err("probe json missing `risk` object".to_string());
  }
  Ok((schema_version, fingerprint_variants))
}

fn risk_summary(risk: &serde_json::Value) -> RiskSummary {
  let mut evidence = Vec::new();
  let mut unavailable = Vec::new();

  for (key, label) in [
    ("emulatorBuild", "emulator_build"),
    ("magiskPackage", "magisk_package"),
    ("xposedPackage", "xposed_package"),
    ("debuggableApp", "debuggable_app"),
  ] {
    match risk.get(key).and_then(serde_json::Value::as_bool) {
      Some(true) => evidence.push(label),
      Some(false) => {}
      None => unavailable.push(label),
    }
  }

  for (key, label) in [("qemuFiles", "qemu_files"), ("rootFiles", "root_files")] {
    match risk.get(key).and_then(serde_json::Value::as_array) {
      Some(values) if !values.is_empty() => evidence.push(label),
      Some(_) => {}
      None => unavailable.push(label),
    }
  }

  for (key, label) in [
    ("adbEnabled", "adb_enabled"),
    ("developmentSettingsEnabled", "development_settings_enabled"),
  ] {
    match risk.get(key).and_then(serde_json::Value::as_i64) {
      Some(1) => evidence.push(label),
      Some(0) => {}
      _ => unavailable.push(label),
    }
  }

  let inconclusive = !unavailable.is_empty();
  let evidence_found = !evidence.is_empty();
  RiskSummary {
    evidence_found,
    no_evidence_observed: !evidence_found && !inconclusive,
    inconclusive,
    evidence,
    unavailable,
  }
}

fn remove_probe_output(adb: &Path, serial: &str) -> Result<(), String> {
  let mut cmd = hidden_command(adb);
  cmd.args(["-s", serial, "shell", "rm", "-f", PROBE_OUTPUT_PATH]);
  let captured =
    proc::capture(cmd, PROBE_SHELL_TIMEOUT).map_err(|e| format!("remove signals.json: {e}"))?;
  if captured.success() {
    Ok(())
  } else {
    Err(format!(
      "remove signals.json failed: {}",
      captured.combined_text()
    ))
  }
}

pub fn run_probe_apk(
  adb: &Path,
  serial: &str,
  probe_apk: &Path,
  test_apk: &Path,
  runner: &str,
) -> Result<ApkProbeResult, String> {
  let install = |apk: &Path| -> Result<(), String> {
    let mut cmd = hidden_command(adb);
    cmd.args(["-s", serial, "install", "-r", "-g"]).arg(apk);
    let captured =
      proc::capture(cmd, PROBE_RUN_TIMEOUT).map_err(|e| format!("adb install: {e}"))?;
    if captured.success() {
      Ok(())
    } else {
      // `adb install` prints its failure to stderr, but the combined text is
      // read here because a bare stderr is empty on some refusals.
      Err(captured.combined_text())
    }
  };

  // Clear any prior transient capture before installation as well as after the
  // run. This prevents an install failure from leaving an older raw file in the
  // retained AVD state.
  remove_probe_output(adb, serial).map_err(|error| format!("clear prior probe output: {error}"))?;
  install(probe_apk)?;
  install(test_apk)?;

  let instrumentation = {
    let mut cmd = hidden_command(adb);
    cmd.args([
      "-s",
      serial,
      "shell",
      "am",
      "instrument",
      "-w",
      "-r",
      "-e",
      "class",
      "com.emufleet.fpprobe.SignalDumpTest",
      runner,
    ]);
    proc::capture(cmd, PROBE_RUN_TIMEOUT)
  };
  match instrumentation {
    Ok(captured) if captured.success() => {}
    Ok(captured) => {
      let detail = captured.combined_text();
      remove_probe_output(adb, serial).map_err(|cleanup| {
        format!("probe instrumentation failed: {detail}; cleanup also failed: {cleanup}")
      })?;
      return Err(format!("probe instrumentation failed: {detail}"));
    }
    Err(error) => {
      remove_probe_output(adb, serial).map_err(|cleanup| {
        format!("start probe instrumentation: {error}; cleanup also failed: {cleanup}")
      })?;
      return Err(format!("start probe instrumentation: {error}"));
    }
  }

  // The test writes signals.json to the app's external files dir; pull it.
  let json_result = {
    let mut cmd = hidden_command(adb);
    cmd.args(["-s", serial, "shell", "cat", PROBE_OUTPUT_PATH]);
    proc::capture(cmd, PROBE_SHELL_TIMEOUT)
  };
  // Remove transient raw observations before parsing. The cleanup attempt runs
  // even when instrumentation or the read command fails.
  let cleanup_result = remove_probe_output(adb, serial);
  let json = match (json_result, cleanup_result) {
    (Ok(json), Ok(())) => json,
    (Err(read), Ok(())) => return Err(format!("read signals.json: {read}")),
    (Ok(_), Err(cleanup)) => return Err(format!("cleanup after probe read: {cleanup}")),
    (Err(read), Err(cleanup)) => {
      return Err(format!(
        "read signals.json: {read}; cleanup also failed: {cleanup}"
      ));
    }
  };
  if !json.success() {
    return Err(format!(
      "read signals.json failed: {}",
      json.combined_text()
    ));
  }
  let json_text = String::from_utf8_lossy(&json.stdout);
  if json_text.trim().is_empty() {
    return Err("probe produced no signals.json".to_string());
  }
  let pairs = parse_probe_json(&json_text)?;
  validate_apk_signal_coverage(&pairs)?;
  let document: serde_json::Value =
    serde_json::from_str(&json_text).map_err(|e| format!("probe json parse: {e}"))?;
  let (schema_version, fingerprint_variants) = validate_probe_document(&document, &pairs)?;
  let risk = risk_summary(document.get("risk").unwrap_or(&serde_json::Value::Null));
  Ok(ApkProbeResult {
    report: evaluate_named(&pairs),
    schema_version,
    fingerprint_variants,
    surfaces: document
      .get("surfaces")
      .cloned()
      .unwrap_or(serde_json::Value::Null),
    risk,
  })
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
  Matched,
  Mismatched,
  Missing,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ClaimAssertion {
  pub surface: String,
  pub status: ClaimStatus,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ClaimReport {
  pub assertions: Vec<ClaimAssertion>,
  pub matched: usize,
  pub total: usize,
  pub passed: bool,
}

fn claim(surface: String, expected: String, actual: String) -> ClaimAssertion {
  let status = if actual == expected {
    ClaimStatus::Matched
  } else if actual.trim().is_empty() {
    ClaimStatus::Missing
  } else {
    ClaimStatus::Mismatched
  };
  ClaimAssertion { surface, status }
}

fn finish_claims(assertions: Vec<ClaimAssertion>) -> ClaimReport {
  let total = assertions.len();
  let matched = assertions
    .iter()
    .filter(|a| a.status == ClaimStatus::Matched)
    .count();
  ClaimReport {
    passed: total > 0 && matched == total,
    assertions,
    matched,
    total,
  }
}

pub fn verify_property_claims(
  adb: &Path,
  serial: &str,
  expected: &[(String, String)],
) -> ClaimReport {
  finish_claims(
    expected
      .iter()
      .map(|(key, value)| {
        claim(
          format!("property.{key}"),
          value.clone(),
          getprop(adb, serial, key),
        )
      })
      .collect(),
  )
}

fn json_scalar(value: Option<&serde_json::Value>) -> String {
  match value {
    Some(serde_json::Value::String(s)) => s.clone(),
    Some(serde_json::Value::Number(n)) => n.to_string(),
    Some(serde_json::Value::Bool(b)) => b.to_string(),
    Some(serde_json::Value::Null) | None => String::new(),
    Some(other) => other.to_string(),
  }
}

pub fn verify_apk_claims(surfaces: &serde_json::Value, profile: &DeviceProfile) -> ClaimReport {
  let expected = [
    ("build.brand", profile.brand.as_str()),
    ("build.manufacturer", profile.manufacturer.as_str()),
    ("build.model", profile.model.as_str()),
    ("build.device", profile.device.as_str()),
    ("build.product", profile.product.as_str()),
    ("build.board", profile.board.as_str()),
    ("build.hardware", profile.hardware.as_str()),
    ("build.fingerprint", profile.fingerprint.as_str()),
    ("build.id", profile.build_id.as_str()),
    ("build.display", profile.build_id.as_str()),
    ("build.incremental", profile.build_incremental.as_str()),
    ("build.release", profile.release_version.as_str()),
    ("build.securityPatch", profile.security_patch.as_str()),
    ("build.type", profile.build_type.as_str()),
    ("build.tags", profile.build_tags.as_str()),
  ];
  let mut assertions = expected
    .into_iter()
    .map(|(key, value)| {
      claim(
        format!("apk.{key}"),
        value.to_string(),
        json_scalar(surfaces.get(key)),
      )
    })
    .collect::<Vec<_>>();
  assertions.push(claim(
    "apk.build.bootloader".to_string(),
    format!("{}-1.0-{}", profile.device, profile.build_incremental),
    json_scalar(surfaces.get("build.bootloader")),
  ));
  assertions.push(claim(
    "apk.build.sdk".to_string(),
    profile.sdk_int.to_string(),
    json_scalar(surfaces.get("build.sdk")),
  ));
  assertions.push(claim(
    "apk.build.supportedAbis".to_string(),
    serde_json::to_string(
      &profile
        .abilist
        .split(',')
        .filter(|abi| !abi.is_empty())
        .collect::<Vec<_>>(),
    )
    .unwrap_or_default(),
    json_scalar(surfaces.get("build.supportedAbis")),
  ));
  assertions.push(claim(
    "apk.runtime.cores".to_string(),
    profile.cpu_cores.to_string(),
    json_scalar(surfaces.get("runtime.cores")),
  ));
  assertions.push(claim(
    "apk.display.densityDpi".to_string(),
    profile.density.to_string(),
    json_scalar(surfaces.get("display.densityDpi")),
  ));
  let personalization = surfaces.get("personalization");
  for (key, expected) in [
    ("defaultLocale", profile.identifiers.locale.clone()),
    ("timezone", profile.identifiers.timezone.clone()),
    (
      "region",
      profile.identifiers.country_iso.to_ascii_uppercase(),
    ),
  ] {
    assertions.push(claim(
      format!("apk.personalization.{key}"),
      expected,
      json_scalar(personalization.and_then(|value| value.get(key))),
    ));
  }
  finish_claims(assertions)
}

/// Longest one probe question may take. These used to be unbounded
/// `.output()` calls, which is the one thing [`crate::runtime::proc`] exists to
/// stop: `dumpsys sensorservice` against a wedged transport hung the whole
/// probe with nothing able to end it.
const PROBE_SHELL_TIMEOUT: Duration = Duration::from_secs(60);

/// Longest an APK install or an instrumentation run may take. Far longer than a
/// question, because both move real work onto the device.
const PROBE_RUN_TIMEOUT: Duration = Duration::from_secs(300);

fn adb_shell(adb: &Path, serial: &str, args: &[&str]) -> String {
  let mut cmd = hidden_command(adb);
  cmd.arg("-s").arg(serial).arg("shell");
  for a in args {
    cmd.arg(a);
  }
  proc::capture(cmd, PROBE_SHELL_TIMEOUT)
    .ok()
    .map(|captured| captured.stdout_text())
    .unwrap_or_default()
}

fn getprop(adb: &Path, serial: &str, key: &str) -> String {
  adb_shell(adb, serial, &["getprop", key])
}

/// Decode `ro.opengles.version` (a packed int, high 16 bits major, low 16 minor)
/// into "major.minor". FingerprintJS's `glesVersion` reads exactly this value.
fn decode_gles_version(raw: &str) -> String {
  match raw.trim().parse::<u32>() {
    Ok(v) => format!("{}.{}", v >> 16, v & 0xffff),
    Err(_) => String::new(),
  }
}

/// Collect the FingerprintJS-relevant signals from a running emulator.
pub fn collect(adb: &Path, serial: &str) -> CollectedSignals {
  let sensor_dump = adb_shell(adb, serial, &["dumpsys", "sensorservice"]);
  let input_dump = adb_shell(adb, serial, &["cat", "/proc/bus/input/devices"]);

  CollectedSignals {
    build_fingerprint: getprop(adb, serial, "ro.build.fingerprint"),
    model: getprop(adb, serial, "ro.product.model"),
    manufacturer: getprop(adb, serial, "ro.product.manufacturer"),
    abi: getprop(adb, serial, "ro.product.cpu.abi"),
    android_version: getprop(adb, serial, "ro.build.version.release"),
    kernel_version: adb_shell(adb, serial, &["uname", "-r"]),
    cpuinfo: adb_shell(adb, serial, &["cat", "/proc/cpuinfo"]),
    gles_version: decode_gles_version(&getprop(adb, serial, "ro.opengles.version")),
    sensors: parse_sensor_dump(&sensor_dump),
    input_devices: parse_input_devices(&input_dump),
  }
}

/// Extract `name|vendor` pairs from `dumpsys sensorservice`. Forgiving: a format
/// change degrades to fewer readings, never a panic.
fn parse_sensor_dump(dump: &str) -> Vec<String> {
  let mut out = Vec::new();
  for line in dump.lines() {
    let l = line.trim();
    // Typical: "0x00000000) Goldfish 3-axis Accelerometer | Goldfish | ..."
    if let Some((_, after)) = l.split_once(") ")
      && let Some((name, tail)) = after.split_once('|')
    {
      let vendor = tail.split('|').next().unwrap_or("").trim();
      out.push(format!("{}|{}", name.trim(), vendor));
    }
  }
  out
}

/// Extract input-device names from `/proc/bus/input/devices` (`N: Name="..."`).
fn parse_input_devices(dump: &str) -> Vec<String> {
  let mut out = Vec::new();
  for line in dump.lines() {
    let l = line.trim();
    if let Some(rest) = l.strip_prefix("N: Name=") {
      out.push(rest.trim_matches('"').to_string());
    }
  }
  out
}

#[cfg(test)]
mod tests {
  use super::*;

  fn physical_like_fixture() -> CollectedSignals {
    CollectedSignals {
      build_fingerprint: "google/husky/husky:14/AP1A.240505.004/11583682:user/release-keys".into(),
      model: "Pixel 8 Pro".into(),
      manufacturer: "Google".into(),
      abi: "arm64-v8a".into(),
      android_version: "14".into(),
      kernel_version: "5.15.94-android14-11-g0123456789ab-ab12345678".into(),
      cpuinfo: "processor\t: 0\nBogoMIPS\t: 38.40\nFeatures\t: fp asimd\nCPU implementer\t: 0x41\nHardware\t: Qualcomm Technologies, Inc SM8550".into(),
      gles_version: "3.2".into(),
      sensors: vec!["BMI160 accelerometer|Bosch".into(), "AK09918 magnetometer|AKM".into()],
      input_devices: vec!["fts_ts".into(), "gpio-keys".into()],
    }
  }

  fn stock_emulator() -> CollectedSignals {
    CollectedSignals {
      build_fingerprint: "google/sdk_gphone64_arm64/emu64a:14/UE1A.230829.036/11228894:userdebug/dev-keys".into(),
      model: "sdk_gphone64_arm64".into(),
      manufacturer: "Google".into(),
      abi: "x86_64".into(),
      android_version: "14".into(),
      kernel_version: "6.6.30-android14-11 (goldfish)".into(),
      cpuinfo: "processor\t: 0\nvendor_id\t: GenuineIntel\nflags\t: fpu vme ... hypervisor\nHardware\t: ranchu".into(),
      gles_version: "3.0".into(),
      sensors: vec!["Goldfish 3-axis Accelerometer|The Android Open Source Project".into()],
      input_devices: vec!["qwerty2".into(), "Goldfish virtual input".into()],
    }
  }

  #[test]
  fn physical_like_fixture_has_no_listed_tokens() {
    let report = evaluate(&physical_like_fixture());
    let findings: Vec<&str> = report
      .readings
      .iter()
      .filter(|reading| !reading.listed_token_absent)
      .map(|r| r.signal.as_str())
      .collect();
    assert!(
      report.known_token_scan_passed,
      "fixture should have no listed tokens; findings: {findings:?}"
    );
    assert_eq!(report.listed_token_absent_count, report.total);
  }

  #[test]
  fn stock_emulator_fails_with_specific_tells() {
    let report = evaluate(&stock_emulator());
    assert!(!report.known_token_scan_passed);
    let findings: Vec<&str> = report
      .readings
      .iter()
      .filter(|reading| !reading.listed_token_absent)
      .map(|r| r.signal.as_str())
      .collect();
    assert!(findings.contains(&"Build.FINGERPRINT"), "{findings:?}");
    assert!(findings.contains(&"Build.MODEL"));
    assert!(findings.contains(&"abiType"));
    assert!(findings.contains(&"kernelVersion"));
    assert!(findings.contains(&"procCpuInfo"));
    assert!(findings.iter().any(|s| s.starts_with("sensor")));
    assert!(findings.iter().any(|s| s.starts_with("inputDevice")));
  }

  #[test]
  fn cpuinfo_hypervisor_and_genuineintel_are_flagged() {
    let mut c = physical_like_fixture();
    c.cpuinfo = "vendor_id : GenuineIntel\nflags : hypervisor".into();
    let report = evaluate(&c);
    let cpu = report
      .readings
      .iter()
      .find(|r| r.signal == "procCpuInfo")
      .unwrap();
    assert!(!cpu.listed_token_absent);
  }

  #[test]
  fn gles_version_is_informational_not_scored() {
    let mut c = physical_like_fixture();
    c.gles_version = "3.2".into();
    let report = evaluate(&c);
    let gles = report
      .readings
      .iter()
      .find(|r| r.signal == "glesVersion")
      .unwrap();
    assert!(gles.informational);
  }

  #[test]
  fn missing_collections_do_not_disappear_from_the_result() {
    let mut fixture = physical_like_fixture();
    fixture.sensors.clear();
    fixture.input_devices.clear();
    let report = evaluate(&fixture);
    assert!(!report.known_token_scan_passed);
    assert!(
      report
        .readings
        .iter()
        .any(|reading| reading.signal == "sensors" && !reading.listed_token_absent)
    );
    assert!(
      report
        .readings
        .iter()
        .any(|reading| reading.signal == "inputDevices" && !reading.listed_token_absent)
    );
  }

  #[test]
  fn decode_gles_version_unpacks_major_minor() {
    assert_eq!(decode_gles_version("196610"), "3.2"); // 0x00030002
    assert_eq!(decode_gles_version("196608"), "3.0"); // 0x00030000
    assert_eq!(decode_gles_version("bogus"), "");
  }

  #[test]
  fn sensor_dump_parser_extracts_name_and_vendor() {
    let dump = "0x00000000) Goldfish 3-axis Accelerometer | Goldfish | version=1 |\n\
                0x00000001) BMI160 gyroscope | Bosch | version=1 |";
    let sensors = parse_sensor_dump(dump);
    assert_eq!(sensors.len(), 2);
    assert!(sensors[0].contains("Goldfish 3-axis Accelerometer|Goldfish"));
    assert!(sensors[1].contains("BMI160 gyroscope|Bosch"));
  }

  #[test]
  fn input_devices_parser_extracts_names() {
    let dump = "I: Bus=0000\nN: Name=\"qwerty2\"\nP: Phys=\n\nN: Name=\"gpio-keys\"";
    let names = parse_input_devices(dump);
    assert_eq!(names, vec!["qwerty2", "gpio-keys"]);
  }

  #[test]
  fn parse_probe_json_extracts_named_signals() {
    let json = r#"{
      "fingerprint": "a1b2c3",
      "signals": [
        {"signal": "Build.FINGERPRINT", "value": "google/husky/husky:14/AP1A/1:user/release-keys"},
        {"signal": "abiType", "value": "arm64-v8a"},
        {"signal": "coresCount", "value": 8}
      ]
    }"#;
    let pairs = parse_probe_json(json).expect("parse ok");
    assert_eq!(pairs.len(), 3);
    assert_eq!(pairs[1], ("abiType".to_string(), "arm64-v8a".to_string()));
    // Non-string values are stringified.
    assert_eq!(pairs[2].1, "8");
  }

  #[test]
  fn parse_probe_json_errors_without_signals() {
    assert!(parse_probe_json(r#"{"fingerprint":"x"}"#).is_err());
    assert!(parse_probe_json(r#"{"fingerprint":"x","signals":[]}"#).is_err());
    assert!(parse_probe_json(r#"{"signals":[{"value":"missing-name"}]}"#).is_err());
  }

  #[test]
  fn probe_schema_requires_complete_v3_shape() {
    let pairs = REQUIRED_APK_SIGNALS
      .iter()
      .map(|signal| ((*signal).to_string(), "observed".to_string()))
      .collect::<Vec<_>>();
    let fingerprints = (1..=6)
      .flat_map(|version| {
        ["STABLE", "OPTIMAL", "UNIQUE"].map(move |stability| {
          let signals = REQUIRED_APK_SIGNALS.to_vec();
          serde_json::json!({
            "version": format!("V_{version}"),
            "stability": stability,
            "fingerprintPresent": true,
            "signalCount": signals.len(),
            "signals": signals,
          })
        })
      })
      .collect::<Vec<_>>();
    let mut document = serde_json::json!({
      "schemaVersion": 3,
      "fingerprints": fingerprints,
      "surfaces": {},
      "risk": {},
    });
    assert_eq!(
      validate_probe_document(&document, &pairs).unwrap(),
      (PROBE_SCHEMA_VERSION, FINGERPRINT_VARIANT_COUNT)
    );
    let valid = document.clone();

    document["schemaVersion"] = serde_json::json!(1);
    assert!(validate_probe_document(&document, &pairs).is_err());
    document = valid.clone();
    document["fingerprints"] = serde_json::json!([]);
    assert!(validate_probe_document(&document, &pairs).is_err());
    document = valid.clone();
    document["fingerprints"][0]["signals"] = serde_json::json!([]);
    assert!(validate_probe_document(&document, &pairs).is_err());
    document = valid.clone();
    document["fingerprints"][0]["fingerprintPresent"] = serde_json::json!(false);
    assert!(validate_probe_document(&document, &pairs).is_err());
    document = valid.clone();
    let signals = document["fingerprints"][0]["signals"]
      .as_array_mut()
      .unwrap();
    signals.push(signals[0].clone());
    let signal_count = signals.len();
    document["fingerprints"][0]["signalCount"] = serde_json::json!(signal_count);
    assert!(validate_probe_document(&document, &pairs).is_err());
    assert!(validate_probe_document(&valid, &pairs[..pairs.len() - 1]).is_err());
  }

  #[test]
  fn empty_named_probe_never_passes() {
    assert!(!evaluate_named(&[]).known_token_scan_passed);
    let report = evaluate_named(&[("model".to_string(), String::new())]);
    assert!(!report.known_token_scan_passed);
    assert_eq!(report.unavailable_count, 1);
    assert_eq!(report.readings[0].tell.as_deref(), Some("empty"));
  }

  #[test]
  fn redacted_values_are_unavailable_not_token_absent() {
    let report = evaluate_named(&[(
      "ApplicationsListSignal".to_string(),
      "redacted:package_inventory".to_string(),
    )]);
    assert!(!report.known_token_scan_passed);
    assert_eq!(report.listed_token_absent_count, 0);
    assert_eq!(report.listed_token_present_count, 0);
    assert_eq!(report.unavailable_count, 1);
    assert!(report.readings[0].unavailable);
  }

  #[test]
  fn apk_signal_coverage_is_complete_and_unique() {
    let complete = REQUIRED_APK_SIGNALS
      .iter()
      .map(|signal| ((*signal).to_string(), "observed".to_string()))
      .collect::<Vec<_>>();
    assert!(validate_apk_signal_coverage(&complete).is_ok());
    assert!(validate_apk_signal_coverage(&complete[..complete.len() - 1]).is_err());

    let mut duplicate = complete;
    duplicate.push(duplicate[0].clone());
    assert!(validate_apk_signal_coverage(&duplicate).is_err());
  }

  #[test]
  fn abi_rule_only_applies_to_abi_signal() {
    let report = evaluate_named(&[
      (
        "RandomIdentifierSignal".to_string(),
        "serial-X86-demo".to_string(),
      ),
      ("AbiTypeSignal".to_string(), "x86_64".to_string()),
    ]);
    assert!(report.readings[0].listed_token_absent);
    assert!(!report.readings[1].listed_token_absent);
  }

  #[test]
  fn risk_summary_is_fail_closed_and_redacted() {
    let no_evidence = risk_summary(&serde_json::json!({
      "emulatorBuild": false,
      "qemuFiles": [],
      "rootFiles": [],
      "magiskPackage": false,
      "xposedPackage": false,
      "debuggableApp": false,
      "adbEnabled": 0,
      "developmentSettingsEnabled": 0,
    }));
    assert!(no_evidence.no_evidence_observed);
    assert!(!no_evidence.evidence_found);
    assert!(!no_evidence.inconclusive);

    let evidence = risk_summary(&serde_json::json!({
      "emulatorBuild": true,
      "qemuFiles": ["/sensitive/path"],
      "rootFiles": [],
      "magiskPackage": false,
      "xposedPackage": false,
      "debuggableApp": true,
      "adbEnabled": 1,
      "developmentSettingsEnabled": 0,
    }));
    assert!(evidence.evidence_found);
    assert!(!evidence.no_evidence_observed);
    let serialized = serde_json::to_string(&evidence).unwrap();
    assert!(!serialized.contains("/sensitive/path"));

    let malformed = risk_summary(&serde_json::json!({"adbEnabled": -1}));
    assert!(malformed.inconclusive);
    assert!(!malformed.no_evidence_observed);
  }

  #[test]
  fn serialized_reports_omit_values_and_surfaces() {
    let report = evaluate_named(&[(
      "ModelNameSignal".to_string(),
      "secret-observed-value".to_string(),
    )]);
    let result = ApkProbeResult {
      report,
      schema_version: PROBE_SCHEMA_VERSION,
      fingerprint_variants: FINGERPRINT_VARIANT_COUNT,
      surfaces: serde_json::json!({"settings.androidId": "secret-android-id"}),
      risk: risk_summary(&serde_json::json!({})),
    };
    let serialized = serde_json::to_string(&result).unwrap();
    assert!(!serialized.contains("secret-observed-value"));
    assert!(!serialized.contains("secret-android-id"));
    assert!(!serialized.contains("surfaces"));
  }

  #[test]
  fn apk_claims_require_exact_profile_values() {
    use crate::catalog::find_preset;
    use crate::fingerprint::profile;

    let preset = find_preset("google-pixel-8-pro-2023").unwrap();
    let profile = profile::generate(&preset, 34, "arm64-v8a", "claims");
    let mut surfaces = serde_json::Map::new();
    for (key, value) in [
      ("build.brand", profile.brand.clone()),
      ("build.manufacturer", profile.manufacturer.clone()),
      ("build.model", profile.model.clone()),
      ("build.device", profile.device.clone()),
      ("build.product", profile.product.clone()),
      ("build.board", profile.board.clone()),
      ("build.hardware", profile.hardware.clone()),
      ("build.fingerprint", profile.fingerprint.clone()),
      ("build.id", profile.build_id.clone()),
      ("build.display", profile.build_id.clone()),
      ("build.incremental", profile.build_incremental.clone()),
      ("build.release", profile.release_version.clone()),
      ("build.securityPatch", profile.security_patch.clone()),
      ("build.type", profile.build_type.clone()),
      ("build.tags", profile.build_tags.clone()),
    ] {
      surfaces.insert(key.to_string(), serde_json::Value::String(value));
    }
    surfaces.insert(
      "build.bootloader".to_string(),
      serde_json::Value::String(format!(
        "{}-1.0-{}",
        profile.device, profile.build_incremental
      )),
    );
    surfaces.insert(
      "build.sdk".to_string(),
      serde_json::Value::Number(profile.sdk_int.into()),
    );
    surfaces.insert(
      "build.supportedAbis".to_string(),
      serde_json::json!(profile.abilist.split(',').collect::<Vec<_>>()),
    );
    surfaces.insert(
      "runtime.cores".to_string(),
      serde_json::Value::Number(profile.cpu_cores.into()),
    );
    surfaces.insert(
      "gles.version".to_string(),
      serde_json::Value::String("3.2".to_string()),
    );
    surfaces.insert(
      "display.densityDpi".to_string(),
      serde_json::Value::Number(profile.density.into()),
    );
    surfaces.insert(
      "personalization".to_string(),
      serde_json::json!({
        "defaultLocale": profile.identifiers.locale.clone(),
        "timezone": profile.identifiers.timezone.clone(),
        "region": profile.identifiers.country_iso.to_ascii_uppercase(),
      }),
    );
    let mut report = verify_apk_claims(&serde_json::Value::Object(surfaces.clone()), &profile);
    assert!(report.passed);
    surfaces.insert(
      "build.model".to_string(),
      serde_json::Value::String("wrong".to_string()),
    );
    report = verify_apk_claims(&serde_json::Value::Object(surfaces), &profile);
    assert!(!report.passed);
    assert_eq!(
      report
        .assertions
        .iter()
        .find(|a| a.surface == "apk.build.model")
        .unwrap()
        .status,
      ClaimStatus::Mismatched
    );
  }

  #[test]
  fn generated_profile_has_no_listed_tokens() {
    use crate::catalog::find_preset;
    use crate::fingerprint::{hardware, profile};

    let p = find_preset("google-pixel-8-pro-2023").expect("preset");
    let prof = profile::generate(&p, 34, "arm64-v8a", "capstone-seed");

    let signals = CollectedSignals {
      build_fingerprint: prof.fingerprint.clone(),
      model: prof.model.clone(),
      manufacturer: prof.manufacturer.clone(),
      abi: prof.abi.clone(),
      android_version: prof.release_version.clone(),
      kernel_version: prof.kernel_version.clone(),
      cpuinfo: hardware::cpuinfo_text(&hardware::cpuinfo_hardware_name(
        &prof.soc_manufacturer,
        &prof.soc_model,
      )),
      gles_version: "3.2".into(),
      sensors: prof
        .sensors
        .iter()
        .map(|(n, v)| format!("{n}|{v}"))
        .collect(),
      input_devices: vec!["fts_ts".into(), "gpio-keys".into()],
    };

    let report = evaluate(&signals);
    let findings: Vec<&str> = report
      .readings
      .iter()
      .filter(|reading| !reading.listed_token_absent)
      .map(|r| r.signal.as_str())
      .collect();
    assert!(
      report.known_token_scan_passed,
      "the generated profile must have no listed tokens; findings: {findings:?}"
    );

    assert!(!evaluate(&stock_emulator()).known_token_scan_passed);
  }

  #[test]
  fn evaluate_named_scores_apk_signals_including_codecs_and_battery() {
    // The APK path carries signals the adb sweep can't: codecs, battery mAh.
    let without_listed_tokens = vec![
      (
        "Build.FINGERPRINT".to_string(),
        "google/husky/husky:14/AP1A/1:user/release-keys".to_string(),
      ),
      ("abiType".to_string(), "arm64-v8a".to_string()),
      ("codec[0]".to_string(), "c2.qti.avc.decoder".to_string()),
      ("batteryTotalCapacity".to_string(), "5050".to_string()),
      (
        "sensors[0]".to_string(),
        "BMI160 accelerometer|Bosch".to_string(),
      ),
    ];
    assert!(evaluate_named(&without_listed_tokens).known_token_scan_passed);

    let with_listed_tokens = vec![
      ("abiType".to_string(), "x86_64".to_string()),
      (
        "sensors[0]".to_string(),
        "Goldfish 3-axis Accelerometer|The Android Open Source Project".to_string(),
      ),
    ];
    let report = evaluate_named(&with_listed_tokens);
    assert!(!report.known_token_scan_passed);
    assert_eq!(report.listed_token_absent_count, 0);
  }
}
