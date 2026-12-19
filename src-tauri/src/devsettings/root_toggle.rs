//! `adb root` / `adb unroot` / `adb remount`, and the `-writable-system` flag.
//!
//! # The single most confusing failure in this whole area
//!
//! ```text
//! $ adb -s emulator-5554 root
//! adbd cannot run as root in production builds        ← EXIT STATUS 0, stderr EMPTY
//! ```
//!
//! It exits **zero**. Anything that branches on the status concludes the device
//! is now rooted, then spends the next ten minutes failing at whatever it tried
//! to do with that root. [`crate::adb::parse::parse_root_outcome`] already
//! classifies this correctly into [`RootOutcome::ProductionBuild`]; this module
//! exists to do the two things that classification alone does not:
//!
//! 1. **Predict it before the user clicks.** Every system image this app
//!    installs by default is `google_apis_playstore`, and every one of those is
//!    a production build, permanently. [`predict_root`] reads that off the
//!    properties, so the UI can explain it up front rather than after a failed
//!    attempt. Measured on the Pixel_9a:
//!
//!    ```text
//!    ro.build.type    = user
//!    ro.build.tags    = release-keys
//!    ro.debuggable    = 0
//!    ro.secure        = 1
//!    ro.build.flavor  = sdk_gphone64_arm64-user
//!    ```
//!
//!    `ro.debuggable` is the one that decides it: it is the property `adbd`
//!    itself checks. The others corroborate and are quoted in the explanation
//!    because "your image is a `-user` build with `release-keys`" is a sentence
//!    a user can act on, whereas "root failed" is not.
//!
//! 2. **Say what to do instead.** The answer is a different system image — a
//!    `google_apis` (no Play Store) or AOSP image is `userdebug` and roots
//!    fine. That belongs in the UI copy, and the i18n file carries it.
//!
//! # `remount` and `-writable-system`
//!
//! Also measured, and also not what the documentation implies:
//!
//! ```text
//! $ adb -s emulator-5554 remount
//! /system/bin/sh: remount: inaccessible or not found      ← exit 127
//! ```
//!
//! Current `adb` runs `remount` **on the device** (the transport advertises the
//! `remount_shell` feature) and this image ships no such binary. So `remount`
//! is not merely refused for lack of root here — the command does not exist.
//!
//! And the filesystem underneath is stronger evidence still:
//!
//! ```text
//! $ adb -s emulator-5554 shell cat /proc/mounts | grep ' / '
//! /dev/block/dm-0 / erofs ro,seclabel,relatime,user_xattr,acl,… 0 0
//! ```
//!
//! `/` is **erofs**, a compressed read-only filesystem. There is no remount
//! flag that makes erofs writable; the image has to be replaced. That is
//! precisely what `-writable-system` does, and its own help says so:
//!
//! ```text
//! $ emulator -help-writable-system
//!   use -writable-system to have a writable system image during your
//!   emulation session. More specifically, one should:
//!   - Start the AVD with the '-writable-system' flag.
//!   - Use 'adb remount' from a host terminal to tell the guest system to
//!     remount /system as read/write (it is mounted as readonly by default).
//!   Note that using this flag will create a temporary copy of the system
//!   image that can be very large (several hundreds of MBs), but will be
//!   destroyed at emulator exit.
//! ```
//!
//! Two consequences the UI must state rather than discover:
//!
//! - It is a **launch flag**. Toggling it changes nothing until the next start,
//!   and [`WritableSystemState`] keeps "asked for" and "in force" apart so the
//!   screen cannot claim otherwise.
//! - It is **session-scoped**. The writable copy is destroyed when the emulator
//!   exits, so every change to `/system` is lost on stop. Silently deferring
//!   that discovery to the user is not acceptable; the i18n copy says it.

use super::{Probe, SettingsError, SettingsResult};
use crate::adb::parse::{RootOutcome, UnrootOutcome};
use crate::adb::serial::Serial;
use crate::adb::shell;
use crate::adb::{Adb, SHELL_TIMEOUT, WAIT_FOR_DEVICE_TIMEOUT};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The property `adbd` checks before it will restart as root.
pub const PROP_DEBUGGABLE: &str = "ro.debuggable";
/// `user`, `userdebug` or `eng`.
pub const PROP_BUILD_TYPE: &str = "ro.build.type";
/// `release-keys` on a production build, `test-keys` on an engineering one.
pub const PROP_BUILD_TAGS: &str = "ro.build.tags";
/// `1` on a production build.
pub const PROP_SECURE: &str = "ro.secure";

/// Whether `adb root` can ever succeed on this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "detail")]
pub enum RootAvailability {
  /// `adbd` is already running as root.
  AlreadyRoot,
  /// A debuggable build: `adb root` should work.
  Available,
  /// A production build. Permanent for this system image — not a failure to
  /// retry, and the UI must not offer one.
  ProductionBuild,
  /// The properties did not say. The text explains what was missing.
  Unknown(String),
}

impl RootAvailability {
  /// True when offering a "become root" button makes sense.
  pub fn can_attempt(&self) -> bool {
    matches!(self, Self::Available | Self::Unknown(_))
  }

  /// True when no amount of retrying will help.
  pub fn is_permanent_refusal(&self) -> bool {
    matches!(self, Self::ProductionBuild)
  }
}

/// The device's root state, and the evidence for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootState {
  /// True when the adb shell is currently uid 0.
  pub is_root: bool,
  pub availability: RootAvailability,
  /// `ro.build.type`, e.g. `user`.
  pub build_type: Option<String>,
  /// `ro.build.tags`, e.g. `release-keys`.
  pub build_tags: Option<String>,
  /// `ro.debuggable`, the property that actually decides it.
  pub debuggable: Option<String>,
  /// True when offering a "become root" button makes sense.
  ///
  /// Serialised so the frontend branches on this rather than re-deriving it
  /// from `availability` — two copies of that rule would drift, and the way it
  /// drifts is a retry button on an image that can never grant root.
  pub can_attempt: bool,
  /// True when no amount of retrying will help, so the UI must explain instead
  /// of offering an action.
  pub permanent_refusal: bool,
  /// A sentence naming the properties this conclusion rests on.
  pub explanation: String,
}

/// Decide whether root is possible, from properties alone. Pure.
///
/// `ro.debuggable` is authoritative because it is what `adbd` reads. The build
/// type and tags are used only to phrase the explanation, and to answer
/// "unknown" honestly when the property is missing rather than assuming the
/// friendly case.
pub fn predict_root(props: &BTreeMap<String, String>, is_root: bool) -> RootState {
  let get = |key: &str| {
    props
      .get(key)
      .map(|v| v.trim())
      .filter(|v| !v.is_empty())
      .map(str::to_string)
  };
  let debuggable = get(PROP_DEBUGGABLE);
  let build_type = get(PROP_BUILD_TYPE);
  let build_tags = get(PROP_BUILD_TAGS);
  let secure = get(PROP_SECURE);

  let availability = if is_root {
    RootAvailability::AlreadyRoot
  } else {
    match debuggable.as_deref() {
      Some("1") => RootAvailability::Available,
      Some("0") => RootAvailability::ProductionBuild,
      // No `ro.debuggable` at all: fall back to the build type, and say so.
      _ => match build_type.as_deref() {
        Some("userdebug") | Some("eng") => RootAvailability::Available,
        Some("user") => RootAvailability::ProductionBuild,
        _ => RootAvailability::Unknown(
          "the device reports neither ro.debuggable nor ro.build.type".to_string(),
        ),
      },
    }
  };

  let explanation = match &availability {
    RootAvailability::AlreadyRoot => "adbd is running as root on this device.".to_string(),
    RootAvailability::Available => format!(
      "This is a debuggable build ({}), so adb root can restart adbd with full privileges.",
      describe(&build_type, &build_tags, &debuggable, &secure)
    ),
    RootAvailability::ProductionBuild => format!(
      "This is a production build ({}). adbd answers \"adbd cannot run as root in production \
       builds\" and exits 0, so nothing can grant root on this system image. Every \
       google_apis_playstore image is built this way; use a google_apis or AOSP image, which is a \
       userdebug build, if you need root.",
      describe(&build_type, &build_tags, &debuggable, &secure)
    ),
    RootAvailability::Unknown(reason) => {
      format!("Whether adb root will work here cannot be told in advance: {reason}.")
    }
  };

  RootState {
    is_root,
    can_attempt: availability.can_attempt(),
    permanent_refusal: availability.is_permanent_refusal(),
    availability,
    build_type,
    build_tags,
    debuggable,
    explanation,
  }
}

fn describe(
  build_type: &Option<String>,
  build_tags: &Option<String>,
  debuggable: &Option<String>,
  secure: &Option<String>,
) -> String {
  let mut parts = Vec::new();
  if let Some(value) = build_type {
    parts.push(format!("ro.build.type={value}"));
  }
  if let Some(value) = build_tags {
    parts.push(format!("ro.build.tags={value}"));
  }
  if let Some(value) = debuggable {
    parts.push(format!("ro.debuggable={value}"));
  }
  if let Some(value) = secure {
    parts.push(format!("ro.secure={value}"));
  }
  if parts.is_empty() {
    "no build properties reported".to_string()
  } else {
    parts.join(", ")
  }
}

/// Parse the uid out of `id` output. Pure.
///
/// Captured verbatim from the device:
///
/// ```text
/// uid=2000(shell) gid=2000(shell) groups=2000(shell),1004(input),… context=u:r:shell:s0
/// ```
///
/// The only reliable live answer to "is this shell root". `service.adb.root`
/// is empty on this image even while the question is perfectly well defined,
/// so it cannot be used.
pub fn parse_id_uid(text: &str) -> Option<u32> {
  let rest = text.trim_start().strip_prefix("uid=")?;
  let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
  digits.parse().ok()
}

// ---------------------------------------------------------------------------
// Writable system
// ---------------------------------------------------------------------------

/// One line of `/proc/mounts`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MountEntry {
  pub source: String,
  pub mount_point: String,
  pub filesystem: String,
  pub options: Vec<String>,
}

impl MountEntry {
  /// True when the mount carries the `rw` option.
  pub fn is_writable(&self) -> bool {
    self.options.iter().any(|option| option == "rw")
  }

  /// True for a filesystem that is read-only by construction, where no
  /// remount can help. `erofs` and `squashfs` are compressed images with no
  /// write path at all.
  pub fn is_inherently_read_only(&self) -> bool {
    matches!(self.filesystem.as_str(), "erofs" | "squashfs")
  }
}

/// Parse `/proc/mounts`. Pure.
///
/// Fields are `source mountpoint fstype options dump pass`, space separated.
/// Captured verbatim:
///
/// ```text
/// /dev/block/dm-0 / erofs ro,seclabel,relatime,user_xattr,acl,cache_strategy=readaround 0 0
/// /dev/block/dm-2 /system_ext erofs ro,seclabel,relatime,user_xattr,acl,… 0 0
/// ```
pub fn parse_mounts(text: &str) -> Vec<MountEntry> {
  text
    .lines()
    .filter_map(|line| {
      let mut fields = line.split_whitespace();
      let source = fields.next()?;
      let mount_point = fields.next()?;
      let filesystem = fields.next()?;
      let options = fields.next().unwrap_or_default();
      Some(MountEntry {
        source: source.to_string(),
        mount_point: mount_point.to_string(),
        filesystem: filesystem.to_string(),
        options: options
          .split(',')
          .filter(|option| !option.is_empty())
          .map(str::to_string)
          .collect(),
      })
    })
    .collect()
}

/// The mount that actually backs `/system`. Pure.
///
/// On a system-as-root device — every modern Android, including this emulator
/// image — there is no separate `/system` mount: the system partition *is* `/`.
/// Looking only for `/system` finds nothing and concludes, wrongly, that the
/// state is unknown.
pub fn system_mount(mounts: &[MountEntry]) -> Option<&MountEntry> {
  mounts
    .iter()
    .find(|mount| mount.mount_point == "/system")
    .or_else(|| mounts.iter().find(|mount| mount.mount_point == "/"))
}

/// Whether `-writable-system` was asked for, and whether it is in force.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WritableSystemState {
  /// Stored in the device's settings; applied on the next start.
  pub requested: bool,
  /// True when `/system` is genuinely mounted read-write right now.
  pub active: bool,
  /// What the mount table says, in words.
  pub detail: String,
}

/// Decide the writable-system state from the mount table. Pure.
pub fn writable_system_state(requested: bool, mounts: &[MountEntry]) -> WritableSystemState {
  let Some(mount) = system_mount(mounts) else {
    return WritableSystemState {
      requested,
      active: false,
      detail: "The device did not report a mount for / or /system.".to_string(),
    };
  };
  let active = mount.is_writable();
  let detail = if active {
    format!(
      "{} is mounted read-write ({}).",
      mount.mount_point, mount.filesystem
    )
  } else if mount.is_inherently_read_only() {
    format!(
      "{} is a {} image, which is read-only by construction: no remount can make it writable. \
       Starting with -writable-system replaces it with a writable copy for that session.",
      mount.mount_point, mount.filesystem
    )
  } else {
    format!(
      "{} is mounted read-only ({}).",
      mount.mount_point, mount.filesystem
    )
  };
  WritableSystemState {
    requested,
    active,
    detail,
  }
}

// ---------------------------------------------------------------------------
// IO
// ---------------------------------------------------------------------------

/// Is this adb shell running as uid 0?
pub async fn is_root(adb: &Adb, serial: &Serial) -> SettingsResult<bool> {
  let text = shell::run_text(adb, serial, &["id"], SHELL_TIMEOUT).await?;
  Ok(parse_id_uid(&text) == Some(0))
}

/// Read the mount table.
pub async fn read_mounts(adb: &Adb, serial: &Serial) -> SettingsResult<Vec<MountEntry>> {
  let text = shell::run_text(adb, serial, &["cat", "/proc/mounts"], SHELL_TIMEOUT).await?;
  Ok(parse_mounts(&text))
}

/// What a root toggle did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootToggleReport {
  /// True when the shell is root after the call.
  pub is_root: bool,
  /// Whether the transport was dropped and waited for.
  pub reconnected: bool,
  /// What `adb root`/`unroot` printed, verbatim.
  pub message: String,
  /// The refreshed state, so the caller needs no second round trip.
  pub state: RootState,
}

/// Turn `adb root` output into a sentence. Pure.
pub fn describe_root_outcome(outcome: &RootOutcome) -> String {
  match outcome {
    RootOutcome::Restarted => "adbd restarted as root.".to_string(),
    RootOutcome::AlreadyRoot => "adbd was already running as root.".to_string(),
    RootOutcome::ProductionBuild => {
      "adbd cannot run as root in production builds. This system image will never allow it."
        .to_string()
    }
    RootOutcome::Unknown(text) => format!("adb root answered: {text}"),
  }
}

/// Turn `adb unroot` output into a sentence. Pure.
pub fn describe_unroot_outcome(outcome: &UnrootOutcome) -> String {
  match outcome {
    UnrootOutcome::Restarted => "adbd restarted without root.".to_string(),
    UnrootOutcome::NotRoot => "adbd was already running without root.".to_string(),
    UnrootOutcome::Unknown(text) => format!("adb unroot answered: {text}"),
  }
}

/// Become root, or stop being root, and report honestly which happened.
///
/// The reconnection wait is [`crate::adb::Adb::root`]'s: `adbd` going away and
/// coming back leaves a window where the old transport still answers, and a
/// caller that fires immediately afterwards lands on a socket about to close.
pub async fn toggle_root(
  adb: &Adb,
  serial: &Serial,
  want_root: bool,
) -> SettingsResult<RootToggleReport> {
  let (message, reconnected) = if want_root {
    let outcome = adb.root(serial, WAIT_FOR_DEVICE_TIMEOUT).await?;
    (describe_root_outcome(&outcome), outcome.needs_reconnect())
  } else {
    let outcome = adb.unroot(serial, WAIT_FOR_DEVICE_TIMEOUT).await?;
    (describe_unroot_outcome(&outcome), outcome.needs_reconnect())
  };

  // Ask the device rather than believing the message: this is the whole point.
  let now_root = is_root(adb, serial).await?;
  let props = super::props::read_properties(adb, serial).await?;
  let state = predict_root(&props, now_root);

  Ok(RootToggleReport {
    is_root: now_root,
    reconnected,
    message,
    state,
  })
}

/// `adb remount`, with its real failure reported rather than smoothed over.
///
/// Returns the text `adb` printed on success. On this image it fails with exit
/// 127 and `/system/bin/sh: remount: inaccessible or not found`, which becomes
/// a [`SettingsError::Tool`] carrying that message plus what it means.
pub async fn remount(adb: &Adb, serial: &Serial) -> SettingsResult<String> {
  match adb.remount(serial, false).await {
    Ok(text) => Ok(text),
    Err(error) => Err(SettingsError::Tool(format!(
      "adb remount failed on {serial}: {error}. Current adb runs remount on the device itself, \
       and this system image ships no remount binary. Start the device with -writable-system to \
       get a writable system image for the session."
    ))),
  }
}

/// The routes that would make `/system` writable, and what each says here.
///
/// Shown next to the toggle so the user is not left guessing why a switch they
/// turned on has not changed anything yet.
pub fn writable_system_routes(state: &WritableSystemState, root: &RootState) -> Vec<Probe> {
  vec![
    Probe::new(
      "emulator -writable-system",
      if state.requested {
        "requested; it takes effect on the next start and lasts only for that session"
      } else {
        "not requested for the next start"
      },
      true,
    ),
    Probe::new(
      "adb remount",
      if root.is_root {
        "available: the shell is root"
      } else {
        "/system/bin/sh: remount: inaccessible or not found (needs root, and this image ships no \
         remount binary)"
      },
      root.is_root,
    ),
    Probe::new("cat /proc/mounts", state.detail.clone(), state.active),
  ]
}

#[cfg(test)]
mod tests {
  use super::*;

  fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
      .iter()
      .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
      .collect()
  }

  /// The exact properties read off the Pixel_9a used for this work.
  fn playstore_image() -> BTreeMap<String, String> {
    props(&[
      ("ro.build.type", "user"),
      ("ro.build.tags", "release-keys"),
      ("ro.debuggable", "0"),
      ("ro.secure", "1"),
      ("ro.build.flavor", "sdk_gphone64_arm64-user"),
    ])
  }

  // -- prediction ---------------------------------------------------------

  #[test]
  fn the_real_play_store_image_is_predicted_as_a_permanent_refusal() {
    let state = predict_root(&playstore_image(), false);
    assert_eq!(state.availability, RootAvailability::ProductionBuild);
    assert!(state.availability.is_permanent_refusal());
    assert!(
      !state.availability.can_attempt(),
      "the UI must not offer a retry that can never work"
    );
    assert!(!state.is_root);
  }

  /// The explanation has to name the properties and the way out, or it is not
  /// actionable — this is the failure the whole module was written for.
  #[test]
  fn the_explanation_quotes_the_properties_and_names_the_fix() {
    let state = predict_root(&playstore_image(), false);
    assert!(
      state.explanation.contains("ro.debuggable=0"),
      "{}",
      state.explanation
    );
    assert!(
      state.explanation.contains("ro.build.type=user"),
      "{}",
      state.explanation
    );
    assert!(
      state.explanation.contains("release-keys"),
      "{}",
      state.explanation
    );
    assert!(
      state.explanation.contains("ro.secure=1"),
      "{}",
      state.explanation
    );
    assert!(
      state.explanation.contains("google_apis_playstore"),
      "{}",
      state.explanation
    );
    assert!(
      state.explanation.contains("userdebug"),
      "the way out must be named: {}",
      state.explanation
    );
  }

  #[test]
  fn a_debuggable_build_is_predicted_as_rootable() {
    let state = predict_root(
      &props(&[
        ("ro.build.type", "userdebug"),
        ("ro.build.tags", "test-keys"),
        ("ro.debuggable", "1"),
      ]),
      false,
    );
    assert_eq!(state.availability, RootAvailability::Available);
    assert!(state.availability.can_attempt());
    assert!(!state.availability.is_permanent_refusal());
  }

  /// `ro.debuggable` is what adbd itself reads, so it wins even when the build
  /// type disagrees.
  #[test]
  fn ro_debuggable_outranks_the_build_type() {
    let state = predict_root(
      &props(&[("ro.build.type", "user"), ("ro.debuggable", "1")]),
      false,
    );
    assert_eq!(state.availability, RootAvailability::Available);

    let other = predict_root(
      &props(&[("ro.build.type", "userdebug"), ("ro.debuggable", "0")]),
      false,
    );
    assert_eq!(other.availability, RootAvailability::ProductionBuild);
  }

  #[test]
  fn without_ro_debuggable_the_build_type_decides() {
    assert_eq!(
      predict_root(&props(&[("ro.build.type", "eng")]), false).availability,
      RootAvailability::Available
    );
    assert_eq!(
      predict_root(&props(&[("ro.build.type", "user")]), false).availability,
      RootAvailability::ProductionBuild
    );
  }

  /// Guessing the friendly case would offer a root button that fails; guessing
  /// the unfriendly one would hide a working feature. Say "unknown".
  #[test]
  fn a_device_reporting_nothing_is_unknown_rather_than_assumed() {
    let state = predict_root(&props(&[]), false);
    assert!(matches!(state.availability, RootAvailability::Unknown(_)));
    assert!(state.availability.can_attempt(), "unknown is worth trying");
    assert!(!state.availability.is_permanent_refusal());
  }

  #[test]
  fn a_blank_property_counts_as_absent() {
    let state = predict_root(
      &props(&[("ro.debuggable", "  "), ("ro.build.type", "")]),
      false,
    );
    assert!(matches!(state.availability, RootAvailability::Unknown(_)));
    assert_eq!(state.debuggable, None);
    assert_eq!(state.build_type, None);
  }

  /// A rooted shell is root whatever the properties claim.
  #[test]
  fn an_already_root_shell_outranks_every_property() {
    let state = predict_root(&playstore_image(), true);
    assert_eq!(state.availability, RootAvailability::AlreadyRoot);
    assert!(state.is_root);
    assert!(!state.availability.can_attempt());
  }

  // -- id parsing ---------------------------------------------------------

  /// Verbatim from the device.
  #[test]
  fn the_real_shell_id_line_parses_as_uid_2000() {
    let line = "uid=2000(shell) gid=2000(shell) groups=2000(shell),1004(input),1007(log),\
                1011(adb),1015(sdcard_rw) context=u:r:shell:s0";
    assert_eq!(parse_id_uid(line), Some(2000));
  }

  #[test]
  fn a_root_id_line_parses_as_zero() {
    assert_eq!(
      parse_id_uid("uid=0(root) gid=0(root) groups=0(root) context=u:r:su:s0"),
      Some(0)
    );
  }

  #[test]
  fn surrounding_whitespace_does_not_defeat_the_uid_parse() {
    assert_eq!(parse_id_uid("  uid=0(root) gid=0(root)\n"), Some(0));
  }

  /// A failed `id` must not read as uid 0, or an unrooted device is reported
  /// as root.
  #[test]
  fn output_that_cannot_be_read_is_none_rather_than_zero() {
    for bad in ["", "error: closed", "gid=0(root)", "uid=(root)", "uid=x"] {
      assert_eq!(parse_id_uid(bad), None, "{bad:?}");
    }
  }

  // -- mounts -------------------------------------------------------------

  /// Verbatim from the device.
  const REAL_MOUNTS: &str = "\
/dev/block/dm-0 / erofs ro,seclabel,relatime,user_xattr,acl,cache_strategy=readaround 0 0
/dev/block/dm-2 /system_ext erofs ro,seclabel,relatime,user_xattr,acl,cache_strategy=readaround 0 0
/dev/block/vdc /data ext4 rw,seclabel,nosuid,nodev,noatime 0 0
";

  #[test]
  fn the_real_mount_table_parses_field_for_field() {
    let mounts = parse_mounts(REAL_MOUNTS);
    assert_eq!(mounts.len(), 3);
    assert_eq!(mounts[0].source, "/dev/block/dm-0");
    assert_eq!(mounts[0].mount_point, "/");
    assert_eq!(mounts[0].filesystem, "erofs");
    assert!(mounts[0].options.contains(&"ro".to_string()));
    assert!(!mounts[0].is_writable());
    assert!(mounts[2].is_writable());
  }

  /// On a system-as-root device there is no `/system` line at all: the system
  /// partition is `/`. Looking only for `/system` would report "unknown".
  #[test]
  fn the_system_mount_falls_back_to_the_root_filesystem() {
    let mounts = parse_mounts(REAL_MOUNTS);
    let system = system_mount(&mounts).expect("system-as-root must be found");
    assert_eq!(system.mount_point, "/");
    assert_eq!(system.filesystem, "erofs");
  }

  /// …but a real `/system` mount, where one exists, wins over `/`.
  #[test]
  fn an_explicit_system_mount_is_preferred_over_the_root_one() {
    let mounts = parse_mounts(
      "/dev/root / ext4 ro,seclabel 0 0\n/dev/block/sda /system ext4 rw,seclabel 0 0\n",
    );
    let system = system_mount(&mounts).expect("found");
    assert_eq!(system.mount_point, "/system");
    assert!(system.is_writable());
  }

  /// A line with fewer than three fields cannot be a mount and is dropped; a
  /// line with at least three is taken, since `/proc/mounts` guarantees no
  /// more than the trailing dump/pass pair after the options.
  #[test]
  fn a_malformed_mount_line_is_skipped_rather_than_poisoning_the_table() {
    let mounts = parse_mounts("garbage\n\n/dev/root / ext4 rw 0 0\nalso bad\n");
    assert_eq!(
      mounts.len(),
      1,
      "'garbage' and 'also bad' have fewer than three fields"
    );
    assert_eq!(system_mount(&mounts).expect("found").mount_point, "/");

    // A line with three fields but no options is still a usable mount, and
    // must read as read-only rather than as writable-by-default.
    let sparse = parse_mounts("tmpfs /tmp tmpfs\n");
    assert_eq!(sparse.len(), 1);
    assert!(!sparse[0].is_writable());
  }

  #[test]
  fn erofs_and_squashfs_are_recognised_as_unremountable() {
    let mounts = parse_mounts(REAL_MOUNTS);
    assert!(mounts[0].is_inherently_read_only());
    assert!(!mounts[2].is_inherently_read_only());
    let squash = parse_mounts("/dev/loop0 /system squashfs ro 0 0\n");
    assert!(squash[0].is_inherently_read_only());
  }

  // -- writable system ----------------------------------------------------

  /// The real device: requested by the user, but the running session has an
  /// erofs `/`. "Asked for" and "in force" must not be conflated.
  #[test]
  fn a_request_does_not_make_the_system_writable() {
    let state = writable_system_state(true, &parse_mounts(REAL_MOUNTS));
    assert!(state.requested);
    assert!(!state.active, "the running session is still read-only");
    assert!(state.detail.contains("erofs"), "{}", state.detail);
    assert!(
      state.detail.contains("-writable-system"),
      "the detail must say what would fix it: {}",
      state.detail
    );
  }

  #[test]
  fn a_genuinely_writable_system_is_reported_as_active() {
    let state = writable_system_state(true, &parse_mounts("/dev/root / ext4 rw,seclabel 0 0\n"));
    assert!(state.active);
    assert!(state.detail.contains("read-write"), "{}", state.detail);
  }

  #[test]
  fn an_ordinary_read_only_ext4_is_not_blamed_on_the_filesystem() {
    let state = writable_system_state(false, &parse_mounts("/dev/root / ext4 ro,seclabel 0 0\n"));
    assert!(!state.active);
    assert!(state.detail.contains("read-only"), "{}", state.detail);
    assert!(
      !state.detail.contains("by construction"),
      "ext4 can be remounted; only erofs/squashfs cannot: {}",
      state.detail
    );
  }

  #[test]
  fn an_empty_mount_table_is_reported_rather_than_assumed_writable() {
    let state = writable_system_state(true, &[]);
    assert!(!state.active);
    assert!(state.detail.contains("did not report"), "{}", state.detail);
  }

  #[test]
  fn the_routes_explain_why_a_requested_toggle_has_not_taken_effect() {
    let state = writable_system_state(true, &parse_mounts(REAL_MOUNTS));
    let root = predict_root(&playstore_image(), false);
    let routes = writable_system_routes(&state, &root);
    let flag = routes
      .iter()
      .find(|probe| probe.command.contains("-writable-system"))
      .expect("listed");
    assert!(flag.answer.contains("next start"), "{flag:?}");
    assert!(flag.answer.contains("session"), "{flag:?}");
    let remount = routes
      .iter()
      .find(|probe| probe.command == "adb remount")
      .expect("listed");
    assert!(!remount.usable);
    assert!(remount.answer.contains("inaccessible"), "{remount:?}");
  }

  // -- outcome wording ----------------------------------------------------

  #[test]
  fn the_production_build_outcome_says_it_is_never_going_to_work() {
    let text = describe_root_outcome(&RootOutcome::ProductionBuild);
    assert!(text.contains("production builds"), "{text}");
    assert!(text.contains("never"), "{text}");
  }

  #[test]
  fn every_root_outcome_gets_a_sentence() {
    assert!(describe_root_outcome(&RootOutcome::Restarted).contains("root"));
    assert!(describe_root_outcome(&RootOutcome::AlreadyRoot).contains("already"));
    assert!(
      describe_root_outcome(&RootOutcome::Unknown("weird".to_string())).contains("weird"),
      "an unrecognised answer must be shown, not swallowed"
    );
  }

  #[test]
  fn every_unroot_outcome_gets_a_sentence() {
    assert!(describe_unroot_outcome(&UnrootOutcome::Restarted).contains("without root"));
    assert!(describe_unroot_outcome(&UnrootOutcome::NotRoot).contains("already"));
    assert!(
      describe_unroot_outcome(&UnrootOutcome::Unknown("weird".to_string())).contains("weird")
    );
  }

  #[test]
  fn root_state_serialises_with_a_kind_the_frontend_can_branch_on() {
    let json = serde_json::to_string(&predict_root(&playstore_image(), false)).expect("serialize");
    assert!(json.contains("\"kind\":\"productionBuild\""), "{json}");
    assert!(json.contains("\"isRoot\":false"), "{json}");
    assert!(json.contains("\"buildType\":\"user\""), "{json}");
  }
}
