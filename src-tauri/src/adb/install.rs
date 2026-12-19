//! Installing, removing and describing packages.
//!
//! Two rules run through the whole module.
//!
//! **The exit code is necessary but not sufficient.** `adb install` exits 1 on
//! failure, but *where* it writes the reason moves: an install failure goes to
//! stderr, an uninstall failure to stdout. And `pm install` run through a shell
//! reports the shell's status, not the package manager's. So every result is
//! decided by [`parse::parse_install_result`] over both streams, with the exit
//! code as a cross-check.
//!
//! **Package names and APK paths are validated before anything is spawned.**
//! Both reach `adb` as `argv` elements with no shell in between, so this is not
//! about injection; it is about a value that starts with `-` being read as an
//! option, and about failing on a missing APK with a sentence instead of an
//! `INSTALL_FAILED` code from three layers down.

use super::parse::{self, InstallResult, PackageEntry, PackageInfo};
use super::shell::{self, Quoting};
use super::{Adb, AdbError, SHELL_TIMEOUT, TRANSFER_TIMEOUT};
use crate::adb::serial::Serial;
use std::path::Path;

/// What `adb install` should be told to do.
///
/// Every flag is one adb documents, quoted from `adb --help` on
/// platform-tools 36.0.0:
///
/// ```text
/// -r: replace existing application
/// -t: allow test packages
/// -d: allow version code downgrade (debuggable packages only)
/// -g: grant all runtime permissions
/// --abi ABI: override platform's default ABI
/// ```
///
/// Note that current adb *implies* `-r`: installing an already-installed APK
/// without it still printed `Success` on this machine. The flag is kept because
/// it is free and because older platform-tools do not imply it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct InstallOptions {
  /// `-r`. Replace an existing installation instead of failing.
  pub reinstall: bool,
  /// `-t`. Allow an APK marked `testOnly`, which Gradle sets on every debug
  /// build — without this, installing a debug build fails with
  /// `INSTALL_FAILED_TEST_ONLY`.
  pub allow_test: bool,
  /// `-d`. Allow a lower `versionCode` than what is installed. Debuggable
  /// packages only, per adb's own help.
  pub allow_downgrade: bool,
  /// `-g`. Grant every runtime permission at install time.
  pub grant_permissions: bool,
  /// `--abi`. Override the ABI. An unknown value is refused by the device with
  /// a Java stack trace, not an `INSTALL_FAILED_*` code.
  pub abi: Option<String>,
}

/// Build the argv for `adb install`. Pure, so the flag mapping is testable
/// without a device.
pub fn install_args(options: &InstallOptions, apk: &str) -> Vec<String> {
  let mut args = vec!["install".to_string()];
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
  if let Some(abi) = &options.abi {
    args.push("--abi".to_string());
    args.push(abi.clone());
  }
  args.push(apk.to_string());
  args
}

/// Which packages `pm list packages` should return.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PackageFilter {
  #[default]
  All,
  /// `-3`. Installed by a user or by `adb install`.
  ThirdParty,
  /// `-s`. Shipped with the system image. Note that this list still contains
  /// `/data/app` paths for updated system apps, which is why
  /// [`PackageEntry::system`] is read from the path and not from this flag.
  System,
  /// `-d`. Disabled.
  Disabled,
  /// `-e`. Enabled.
  Enabled,
}

impl PackageFilter {
  fn flag(self) -> Option<&'static str> {
    match self {
      Self::All => None,
      Self::ThirdParty => Some("-3"),
      Self::System => Some("-s"),
      Self::Disabled => Some("-d"),
      Self::Enabled => Some("-e"),
    }
  }
}

/// Build the device-side argv for `pm list packages`. Pure.
///
/// `-f` is always included: without the APK path there is no way to tell an
/// updated system app from a user-installed one, and the caller's filter flag
/// cannot answer that (see [`PackageFilter::System`]).
pub fn list_packages_args(filter: PackageFilter, with_uid: bool) -> Vec<String> {
  let mut args = vec![
    "pm".to_string(),
    "list".to_string(),
    "packages".to_string(),
    "-f".to_string(),
  ];
  if with_uid {
    args.push("-U".to_string());
  }
  if let Some(flag) = filter.flag() {
    args.push(flag.to_string());
  }
  args
}

/// Reject a package name that is not one.
///
/// An Android package name is dot-separated Java identifiers. The check is
/// deliberately a little loose (it allows a leading digit in a segment, which
/// `aapt` also tolerates) but it refuses the two shapes that cause real
/// trouble: a leading `-`, which `adb` would read as an option, and anything
/// with whitespace or a shell metacharacter, which would change the meaning of
/// the `pm` command line it is spliced into.
pub fn validate_package_name(name: &str) -> Result<(), AdbError> {
  let trimmed = name.trim();
  if trimmed.is_empty() {
    return Err(AdbError::Rejected("No package name was given.".to_string()));
  }
  if trimmed.len() > 255 {
    return Err(AdbError::Rejected(
      "That package name is too long to be a real one.".to_string(),
    ));
  }
  if trimmed.starts_with('-') {
    return Err(AdbError::Rejected(format!(
      "{trimmed:?} starts with '-', which adb would read as an option."
    )));
  }
  if let Some(bad) = trimmed
    .chars()
    .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_')))
  {
    return Err(AdbError::Rejected(format!(
      "{trimmed:?} is not a valid Android package name: it contains {bad:?}."
    )));
  }
  Ok(())
}

/// Install an APK from the host.
///
/// The local file is checked first. `adb` reports a missing one as
/// `adb: failed to stat <path>: No such file or directory` — captured verbatim
/// on this machine — which never reaches the package manager and so carries no
/// `INSTALL_FAILED_*` code. Catching it here turns it into a sentence.
pub async fn install(
  adb: &Adb,
  serial: &Serial,
  apk: &Path,
  options: &InstallOptions,
) -> Result<InstallResult, AdbError> {
  let metadata = std::fs::metadata(apk)
    .map_err(|e| AdbError::Io(format!("Cannot read {}: {e}", apk.display())))?;
  if !metadata.is_file() {
    return Err(AdbError::Io(format!(
      "{} is not a file, so there is nothing to install.",
      apk.display()
    )));
  }
  let apk_text = apk.to_string_lossy().into_owned();
  let args = install_args(options, &apk_text);
  let borrowed: Vec<&str> = args.iter().map(String::as_str).collect();
  let captured = adb.run(serial, &borrowed, TRANSFER_TIMEOUT).await?;
  Ok(verdict(&captured.combined_text(), captured.success()))
}

/// Remove a package.
///
/// `-k` keeps the data and cache directories, which is adb's own flag.
pub async fn uninstall(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  keep_data: bool,
) -> Result<InstallResult, AdbError> {
  validate_package_name(package)?;
  let mut args = vec!["uninstall"];
  if keep_data {
    args.push("-k");
  }
  args.push(package);
  let captured = adb.run(serial, &args, TRANSFER_TIMEOUT).await?;
  Ok(verdict(&captured.combined_text(), captured.success()))
}

/// Reconcile what adb printed with how it exited.
///
/// The text is the authority for *why*; the exit code is a cross-check that
/// catches the case where adb said nothing recognisable at all. A run that
/// exits non-zero is never reported as a success, whatever the text says.
fn verdict(text: &str, exit_ok: bool) -> InstallResult {
  let mut result = parse::parse_install_result(text);
  if result.success && !exit_ok {
    result.success = false;
    if result.message == "Success" {
      result.message = "adb printed Success but exited non-zero.".to_string();
    }
  }
  result
}

/// List the packages on the device, with origin, version code and enabled
/// state on each entry.
///
/// Three reads run at the same time: the list itself, the `-s` set (which
/// names updated system apps whose APK is under `/data`), and the `-d` set.
/// The list asks for `--show-versioncode` first; a release older than Android
/// 9 refuses that option, and the list is read again without it.
pub async fn list_packages(
  adb: &Adb,
  serial: &Serial,
  filter: PackageFilter,
  with_uid: bool,
) -> Result<Vec<PackageEntry>, AdbError> {
  let main = async {
    let mut args = list_packages_args(filter, with_uid);
    args.push("--show-versioncode".to_string());
    match read_package_list(adb, serial, &args).await {
      Ok(entries) => Ok(entries),
      Err(_) => read_package_list(adb, serial, &list_packages_args(filter, with_uid)).await,
    }
  };
  let system_args = short_list_args("-s");
  let disabled_args = short_list_args("-d");
  let system = read_package_list(adb, serial, &system_args);
  let disabled = read_package_list(adb, serial, &disabled_args);
  let (main, system, disabled) = futures_util::join!(main, system, disabled);
  let mut entries = main?;
  // The two sets only add detail. A failure there must not hide the list.
  if let Ok(system) = system {
    parse::mark_updated_system(&mut entries, &system);
  }
  if let Ok(disabled) = disabled {
    parse::mark_disabled(&mut entries, &disabled);
  }
  Ok(entries)
}

/// `pm list packages <flag>`, names only.
fn short_list_args(flag: &str) -> Vec<String> {
  ["pm", "list", "packages", flag]
    .iter()
    .map(|part| (*part).to_string())
    .collect()
}

async fn read_package_list(
  adb: &Adb,
  serial: &Serial,
  args: &[String],
) -> Result<Vec<PackageEntry>, AdbError> {
  let captured = shell::run(adb, serial, args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  let captured = captured.require("shell pm list packages")?;
  Ok(parse::parse_package_list(&captured.stdout_text()))
}

/// Describe one package.
///
/// `dumpsys package <pkg>` is ~1200 lines for a real app, almost all of it
/// intent filters, so this goes through the draining capture rather than
/// [`crate::runtime::proc::run`], which would only read the pipe after the
/// child exited.
pub async fn package_info(
  adb: &Adb,
  serial: &Serial,
  package: &str,
) -> Result<PackageInfo, AdbError> {
  Ok(parse::parse_package_info(
    &package_dump(adb, serial, package).await?,
  ))
}

/// The text of `dumpsys package <pkg>`, for a caller that reads more than
/// [`PackageInfo`] out of it.
pub async fn package_dump(adb: &Adb, serial: &Serial, package: &str) -> Result<String, AdbError> {
  validate_package_name(package)?;
  let args = vec![
    "dumpsys".to_string(),
    "package".to_string(),
    package.to_string(),
  ];
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  // `dumpsys package <unknown>` exits 0 and prints `Unable to find package: x`,
  // so the not-installed answer comes from the text, not the status.
  let captured = captured.require("shell dumpsys package")?;
  Ok(captured.stdout_text())
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- argv construction ---------------------------------------------------

  #[test]
  fn a_default_install_passes_only_the_apk() {
    assert_eq!(
      install_args(&InstallOptions::default(), "/tmp/app.apk"),
      vec!["install", "/tmp/app.apk"]
    );
  }

  /// Each flag is one adb documents; the order matches adb's own help so a
  /// reader can check them off against `adb --help`.
  #[test]
  fn every_install_flag_maps_to_the_one_adb_documents() {
    let options = InstallOptions {
      reinstall: true,
      allow_test: true,
      allow_downgrade: true,
      grant_permissions: true,
      abi: Some("arm64-v8a".to_string()),
    };
    assert_eq!(
      install_args(&options, "/tmp/app.apk"),
      vec![
        "install",
        "-r",
        "-t",
        "-d",
        "-g",
        "--abi",
        "arm64-v8a",
        "/tmp/app.apk"
      ]
    );
  }

  /// The APK always comes last: adb's grammar is
  /// `install [-lrtsdg] [--instant] PACKAGE`.
  #[test]
  fn the_apk_path_is_always_the_last_argument() {
    let options = InstallOptions {
      abi: Some("x86_64".to_string()),
      ..InstallOptions::default()
    };
    let args = install_args(&options, "/tmp/a b.apk");
    assert_eq!(args.last().map(String::as_str), Some("/tmp/a b.apk"));
  }

  /// `-f` is unconditional: the APK path is the only way to tell an updated
  /// system app from a user-installed one, and the filter flag cannot.
  #[test]
  fn a_package_listing_always_asks_for_the_apk_path() {
    assert_eq!(
      list_packages_args(PackageFilter::All, false),
      vec!["pm", "list", "packages", "-f"]
    );
    assert_eq!(
      list_packages_args(PackageFilter::ThirdParty, false),
      vec!["pm", "list", "packages", "-f", "-3"]
    );
    assert_eq!(
      list_packages_args(PackageFilter::System, true),
      vec!["pm", "list", "packages", "-f", "-U", "-s"]
    );
    assert_eq!(
      list_packages_args(PackageFilter::Disabled, false)
        .last()
        .map(String::as_str),
      Some("-d")
    );
    assert_eq!(
      list_packages_args(PackageFilter::Enabled, false)
        .last()
        .map(String::as_str),
      Some("-e")
    );
  }

  #[test]
  fn the_default_filter_is_everything() {
    assert_eq!(PackageFilter::default(), PackageFilter::All);
    assert_eq!(PackageFilter::All.flag(), None);
  }

  // -- package name validation ---------------------------------------------

  #[test]
  fn real_package_names_are_accepted() {
    for name in [
      "com.whatsapp",
      "com.forgessa.desktop",
      "com.android.systemui.emulation.pixel_3_xl",
      "com.google.android.gms",
      "a",
    ] {
      assert!(validate_package_name(name).is_ok(), "{name} must be valid");
    }
  }

  /// The name is spliced into the `pm` command line that `adb shell` sends, so
  /// a space or a `;` would change what runs on the other side. It is refused
  /// here as well as quoted there.
  #[test]
  fn a_name_that_is_not_a_package_name_is_refused() {
    for name in [
      "com.foo; rm -rf /sdcard",
      "com.foo bar",
      "com.foo|id",
      "com/foo",
      "com.foo$",
      "",
      "   ",
    ] {
      assert!(
        validate_package_name(name).is_err(),
        "{name:?} must be refused"
      );
    }
  }

  #[test]
  fn a_leading_dash_is_refused_because_adb_would_read_it_as_an_option() {
    let error = validate_package_name("-k").expect_err("must refuse");
    assert!(error.to_string().contains("option"), "{error}");
  }

  #[test]
  fn an_absurdly_long_name_is_refused() {
    assert!(validate_package_name(&"a".repeat(256)).is_err());
    assert!(validate_package_name(&"a".repeat(255)).is_ok());
  }

  // -- verdict reconciliation ----------------------------------------------

  #[test]
  fn a_clean_install_is_a_success() {
    let result = verdict("Performing Streamed Install\nSuccess", true);
    assert!(result.success);
    assert_eq!(result.code, None);
  }

  /// The text says one thing and the status another. A non-zero exit always
  /// wins, because reporting an install that did not happen is the worse bug.
  #[test]
  fn a_non_zero_exit_overrides_the_word_success() {
    let result = verdict("Success", false);
    assert!(!result.success);
    assert!(result.message.contains("exited non-zero"), "{result:?}");
  }

  #[test]
  fn a_real_failure_keeps_its_code_whatever_the_exit_status() {
    let text = "adb: failed to install /tmp/bogus.apk: Failure [INSTALL_PARSE_FAILED_NOT_APK: Failed to parse /data/app/vmdl1996003260.tmp/base.apk]";
    for exit_ok in [true, false] {
      let result = verdict(text, exit_ok);
      assert!(!result.success);
      assert_eq!(result.code.as_deref(), Some("INSTALL_PARSE_FAILED_NOT_APK"));
    }
  }

  /// Captured verbatim from `adb uninstall com.example.definitely.not.here`,
  /// which prints its failure on stdout and exits 1.
  #[test]
  fn an_uninstall_failure_survives_the_reconciliation() {
    let result = verdict("Failure [DELETE_FAILED_INTERNAL_ERROR]", false);
    assert!(!result.success);
    assert_eq!(result.code.as_deref(), Some("DELETE_FAILED_INTERNAL_ERROR"));
  }

  #[test]
  fn silence_with_a_clean_exit_is_still_not_a_success() {
    let result = verdict("", true);
    assert!(
      !result.success,
      "nothing was printed, so nothing is known to have worked"
    );
  }

  // -- options serialisation -----------------------------------------------

  /// The frontend sends this straight through, so the shape has to survive an
  /// object with only the fields it cares about.
  #[test]
  fn install_options_deserialise_from_a_partial_object() {
    let options: InstallOptions =
      serde_json::from_str(r#"{"reinstall":true,"grant_permissions":true}"#).expect("parse");
    assert!(options.reinstall);
    assert!(options.grant_permissions);
    assert!(!options.allow_test);
    assert_eq!(options.abi, None);
    let empty: InstallOptions = serde_json::from_str("{}").expect("parse");
    assert_eq!(empty, InstallOptions::default());
  }

  #[test]
  fn a_package_filter_round_trips_as_snake_case() {
    let filter: PackageFilter = serde_json::from_str("\"third_party\"").expect("parse");
    assert_eq!(filter, PackageFilter::ThirdParty);
    assert_eq!(
      serde_json::to_string(&PackageFilter::System).expect("encode"),
      "\"system\""
    );
  }
}
