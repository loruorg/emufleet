//! Can this copy of EmuFleet replace itself?
//!
//! The updater replaces the app it runs from: the `.app` bundle, the NSIS or
//! MSI install, the AppImage file, or the `.deb` or `.rpm` package. Some copies
//! must not be touched. A portable Windows folder is not where the installer
//! would put the new version, and Scoop owns its copy. A Nix store path is
//! read-only and Nix owns it. macOS runs an app from Downloads or a disk image
//! from a read-only translocated copy. An AppImage that was unpacked is no
//! longer one file. A development build has no installer at all. Those get the
//! release page instead of an install that fails.

use serde::Serialize;
use std::path::Path;
use tauri::utils::config::BundleType;

/// How this copy takes a new version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Install {
  /// The updater installs the new version over this copy, then restarts it.
  InPlace,
  /// The user gets the new version from the release page or their package
  /// manager.
  Manual { reason: ManualReason },
}

/// Why this copy cannot replace itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ManualReason {
  /// The portable Windows zip, also what Scoop installs.
  Portable,
  /// A path in the read-only Nix store.
  Nix,
  /// macOS runs the app from a read-only copy until it is in Applications.
  Translocated,
  /// An AppImage that runs unpacked, not as the one file.
  Unpacked,
  /// A build that no installer made.
  Development,
}

/// The name of the file next to the executable in the portable Windows zip.
pub const PORTABLE_MARKER: &str = "portable.txt";

/// What the decision reads about the running copy.
#[derive(Debug, Clone)]
pub struct Facts<'a> {
  pub os: Os,
  /// The package type the bundler wrote into the executable.
  pub bundle: Option<BundleType>,
  pub exe: &'a Path,
  /// The `APPIMAGE` path, set when the app runs as an AppImage.
  pub appimage: Option<&'a Path>,
  /// [`PORTABLE_MARKER`] is next to the executable.
  pub portable_marker: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
  Mac,
  Windows,
  Linux,
}

impl Os {
  pub const fn current() -> Self {
    if cfg!(target_os = "macos") {
      Self::Mac
    } else if cfg!(windows) {
      Self::Windows
    } else {
      Self::Linux
    }
  }
}

/// Decide from the facts. Pure.
pub fn classify(facts: &Facts<'_>) -> Install {
  let manual = |reason| Install::Manual { reason };
  let exe = facts.exe.to_string_lossy().replace('\\', "/");
  if exe.starts_with("/nix/store/") {
    return manual(ManualReason::Nix);
  }
  match facts.os {
    Os::Windows if facts.portable_marker => manual(ManualReason::Portable),
    Os::Windows => match facts.bundle {
      Some(BundleType::Nsis | BundleType::Msi) => Install::InPlace,
      _ => manual(ManualReason::Development),
    },
    Os::Mac if exe.contains("/AppTranslocation/") => manual(ManualReason::Translocated),
    Os::Mac if exe.contains(".app/Contents/MacOS/") => Install::InPlace,
    Os::Mac => manual(ManualReason::Development),
    Os::Linux => match facts.bundle {
      Some(BundleType::AppImage) if facts.appimage.is_some() => Install::InPlace,
      Some(BundleType::AppImage) => manual(ManualReason::Unpacked),
      Some(BundleType::Deb | BundleType::Rpm) => Install::InPlace,
      _ => manual(ManualReason::Development),
    },
  }
}

/// [`classify`] for the running process.
pub fn current(appimage: Option<&Path>) -> Install {
  let exe = std::env::current_exe().unwrap_or_default();
  let portable_marker = exe
    .parent()
    .is_some_and(|dir| dir.join(PORTABLE_MARKER).is_file());
  classify(&Facts {
    os: Os::current(),
    bundle: tauri::utils::platform::bundle_type(),
    exe: &exe,
    appimage,
    portable_marker,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn facts(os: Os, bundle: Option<BundleType>, exe: &str) -> Facts<'_> {
    Facts {
      os,
      bundle,
      exe: Path::new(exe),
      appimage: None,
      portable_marker: false,
    }
  }

  fn manual(reason: ManualReason) -> Install {
    Install::Manual { reason }
  }

  #[test]
  fn installed_copies_update_in_place() {
    let mac = facts(
      Os::Mac,
      Some(BundleType::App),
      "/Applications/EmuFleet.app/Contents/MacOS/emufleet",
    );
    assert_eq!(classify(&mac), Install::InPlace);
    for bundle in [BundleType::Nsis, BundleType::Msi] {
      let windows = facts(
        Os::Windows,
        Some(bundle),
        r"C:\Users\u\AppData\Local\EmuFleet\emufleet.exe",
      );
      assert_eq!(classify(&windows), Install::InPlace);
    }
    for bundle in [BundleType::Deb, BundleType::Rpm] {
      let linux = facts(Os::Linux, Some(bundle), "/usr/bin/emufleet");
      assert_eq!(classify(&linux), Install::InPlace);
    }
    let appimage = Facts {
      appimage: Some(Path::new("/home/u/Apps/EmuFleet.AppImage")),
      ..facts(
        Os::Linux,
        Some(BundleType::AppImage),
        "/tmp/.mount_EmuFlexyz/usr/bin/emufleet",
      )
    };
    assert_eq!(classify(&appimage), Install::InPlace);
  }

  #[test]
  fn copies_the_updater_must_not_touch_get_the_release_page() {
    let portable = Facts {
      portable_marker: true,
      ..facts(
        Os::Windows,
        Some(BundleType::Nsis),
        r"C:\Users\u\scoop\apps\emufleet\current\EmuFleet.exe",
      )
    };
    assert_eq!(classify(&portable), manual(ManualReason::Portable));

    let nix = Facts {
      appimage: Some(Path::new("/nix/store/abc-emufleet/EmuFleet.AppImage")),
      ..facts(
        Os::Linux,
        Some(BundleType::AppImage),
        "/nix/store/abc-emufleet-extracted/usr/bin/emufleet",
      )
    };
    assert_eq!(classify(&nix), manual(ManualReason::Nix));

    let translocated = facts(
      Os::Mac,
      Some(BundleType::App),
      "/private/var/folders/x/AppTranslocation/1/d/EmuFleet.app/Contents/MacOS/emufleet",
    );
    assert_eq!(classify(&translocated), manual(ManualReason::Translocated));

    let unpacked = facts(
      Os::Linux,
      Some(BundleType::AppImage),
      "/home/u/squashfs-root/usr/bin/emufleet",
    );
    assert_eq!(classify(&unpacked), manual(ManualReason::Unpacked));
  }

  #[test]
  fn builds_without_an_installer_are_development_builds() {
    let cases = [
      facts(
        Os::Windows,
        None,
        r"C:\src\emufleet\target\debug\emufleet.exe",
      ),
      facts(Os::Linux, None, "/src/emufleet/target/debug/emufleet"),
      facts(
        Os::Mac,
        Some(BundleType::App),
        "/src/emufleet/target/debug/emufleet",
      ),
    ];
    for case in cases {
      assert_eq!(
        classify(&case),
        manual(ManualReason::Development),
        "{case:?}"
      );
    }
  }

  #[test]
  fn the_wire_form_names_the_kind_and_the_reason() {
    let json = serde_json::to_value(manual(ManualReason::Portable)).unwrap();
    assert_eq!(
      json,
      serde_json::json!({ "kind": "manual", "reason": "portable" })
    );
    let json = serde_json::to_value(Install::InPlace).unwrap();
    assert_eq!(json, serde_json::json!({ "kind": "inPlace" }));
  }
}
