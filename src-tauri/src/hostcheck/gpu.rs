//! GPU renderer preflight and `-gpu <mode>` selection.
//!
//! The app passed no `-gpu` flag at all, which leaves the emulator in `auto`.
//! `emulator -help-gpu` (Pkg.Revision 36.2.12) is explicit about what `auto`
//! actually does, and it is the reason a recommendation must be *named*:
//!
//! ```text
//!   The 'auto' mode is the default. In this mode, the hw.gpu.enabled setting
//!   in the AVD's hardware-qemu.ini file will determine whether GPU emulation
//!   is enabled.
//! ```
//!
//! So `auto` defers to whatever was baked into the AVD, and the AVD's
//! `hw.gpu.mode` is written once at creation time. When that resolves to a
//! software rasterizer the emulator renders on the CPU and the user has no
//! indication why the device feels slow. An explicit flag on every launch is
//! the fix.
//!
//! The mode list is not hardcoded. It is read out of the local binary, whose
//! `-help-gpu` output on this machine is:
//!
//! ```text
//!      auto (default)       -> Auto-select the renderer.
//!      auto-no-window       -> Auto-select the renderer when
//!                              running headless. ...
//!      host                 -> Use the host system's OpenGL driver.
//!      swiftshader_indirect -> Use SwiftShader software renderer on the
//!                              host, ...
//!      angle_indirect       -> Use ANGLE, an OpenGL ES to D3D11 renderer
//!                              (Windows 7 SP1 + Platform update, ...)
//!      guest                -> Use guest-side software rendering. For
//!                              advanced users only. Warning: slow!
//! ```

use crate::runtime::proc::{self, hidden_command};
use serde::Serialize;
use std::path::Path;
use std::time::Duration;

/// The host's own OpenGL driver. The fast path everywhere it works.
pub const MODE_HOST: &str = "host";
/// SwiftShader on the host. A CPU rasterizer, and only ever a named fallback.
pub const MODE_SWIFTSHADER: &str = "swiftshader_indirect";
/// Headless auto-select, per `-help-gpu`.
pub const MODE_HEADLESS_AUTO: &str = "auto-no-window";
/// The mode that must never be chosen implicitly.
pub const MODE_AUTO: &str = "auto";

/// Why `-gpu auto` is not an acceptable default, quoted for the UI.
pub const WHY_NOT_AUTO: &str = "`-gpu auto` is the emulator's default and defers to hw.gpu.mode \
   baked into the AVD's hardware-qemu.ini at creation time, so it can silently \
   resolve to a CPU rasterizer. EmuFleet always passes an explicit mode.";

/// Host families that change the renderer decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostPlatform {
  MacOs,
  Windows,
  Linux,
  Unknown,
}

/// The platform this binary was built for.
pub fn current_platform() -> HostPlatform {
  if cfg!(target_os = "macos") {
    HostPlatform::MacOs
  } else if cfg!(target_os = "windows") {
    HostPlatform::Windows
  } else if cfg!(target_os = "linux") {
    HostPlatform::Linux
  } else {
    HostPlatform::Unknown
  }
}

/// A named `-gpu` choice with the reasoning attached.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GpuRecommendation {
  /// The value to pass as `-gpu <mode>` for a windowed launch.
  pub mode: String,
  /// The value to pass for a headless launch, when the local binary offers
  /// one. `None` means fall back to [`GpuRecommendation::mode`].
  pub headless_mode: Option<String>,
  /// True when [`GpuRecommendation::mode`] is a software rasterizer chosen
  /// because the host GPU path was unavailable.
  pub is_software_fallback: bool,
  /// Human-readable justification, shown to the user verbatim.
  pub reason: String,
  /// Every mode the local `emulator -help-gpu` listed.
  pub supported_modes: Vec<String>,
  /// True when the mode list came from the real binary rather than a guess.
  pub modes_enumerated: bool,
  pub why_not_auto: &'static str,
}

/// A `-gpu` mode name: lowercase, alphanumeric plus `-`/`_`.
fn is_mode_token(token: &str) -> bool {
  !token.is_empty()
    && token.starts_with(|c: char| c.is_ascii_lowercase())
    && token
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Extract the mode names from `emulator -help-gpu` output.
///
/// Each mode sits on the left of an `->` arrow; continuation lines of a
/// description carry no arrow and are skipped. The `(default)` annotation on
/// `auto` is dropped by taking only the first whitespace-separated token.
pub fn parse_gpu_modes(help: &str) -> Vec<String> {
  let mut modes: Vec<String> = Vec::new();
  for line in help.lines() {
    let Some((left, _)) = line.split_once("->") else {
      continue;
    };
    let Some(name) = left.split_whitespace().next() else {
      continue;
    };
    if !is_mode_token(name) {
      continue;
    }
    if !modes.iter().any(|m| m == name) {
      modes.push(name.to_string());
    }
  }
  modes
}

/// Heuristic for "Linux has a working GL the emulator can use".
///
/// UNVERIFIED on the development machine, which is macOS. Both inputs are
/// passed in so the decision itself stays pure and testable; `cfg(test)` keeps
/// it compiled on every host so those tests run there too.
#[cfg(any(target_os = "linux", test))]
pub fn linux_gl_ok(has_display: bool, has_libgl: bool) -> bool {
  has_display && has_libgl
}

/// Choose the `-gpu` mode for this host.
///
/// `gl_ok` is only consulted on Linux, where a headless or driverless box
/// genuinely cannot use `host`. macOS and Windows always have a system GL/D3D
/// path available to the emulator.
pub fn recommend_gpu(platform: HostPlatform, modes: &[String], gl_ok: bool) -> GpuRecommendation {
  let has = |m: &str| modes.iter().any(|x| x == m);
  let headless_mode = has(MODE_HEADLESS_AUTO).then(|| MODE_HEADLESS_AUTO.to_string());
  let supported_modes = modes.to_vec();

  // Enumeration failed: still refuse `auto`, and say plainly that the list
  // could not be read rather than pretending the choice was informed.
  if modes.is_empty() {
    return GpuRecommendation {
      mode: MODE_HOST.to_string(),
      headless_mode: None,
      is_software_fallback: false,
      reason: "Could not read `emulator -help-gpu`, so the supported renderer list is \
               unknown. Falling back to an explicit `-gpu host`, which is still \
               preferable to `-gpu auto`."
        .to_string(),
      supported_modes,
      modes_enumerated: false,
      why_not_auto: WHY_NOT_AUTO,
    };
  }

  let host_is_viable = match platform {
    HostPlatform::MacOs | HostPlatform::Windows => true,
    HostPlatform::Linux => gl_ok,
    HostPlatform::Unknown => false,
  };

  if has(MODE_HOST) && host_is_viable {
    let reason = match platform {
      HostPlatform::MacOs => {
        "Using the host GPU (`-gpu host`). macOS always exposes a system OpenGL \
         driver to the emulator."
      }
      HostPlatform::Windows => {
        "Using the host GPU (`-gpu host`). Windows exposes a system OpenGL/D3D \
         driver to the emulator."
      }
      HostPlatform::Linux => {
        "Using the host GPU (`-gpu host`). A display server and a libGL were both \
         found on this host."
      }
      HostPlatform::Unknown => "Using the host GPU (`-gpu host`).",
    };
    return GpuRecommendation {
      mode: MODE_HOST.to_string(),
      headless_mode,
      is_software_fallback: false,
      reason: reason.to_string(),
      supported_modes,
      modes_enumerated: true,
      why_not_auto: WHY_NOT_AUTO,
    };
  }

  if has(MODE_SWIFTSHADER) {
    let cause = match platform {
      HostPlatform::Linux if !gl_ok => {
        "no display server or no libGL was found on this Linux host, so `-gpu host` \
         would fail"
      }
      HostPlatform::Unknown => "this platform is not a supported emulator host",
      _ => "the local emulator does not list `host` as a supported renderer",
    };
    return GpuRecommendation {
      mode: MODE_SWIFTSHADER.to_string(),
      headless_mode,
      is_software_fallback: true,
      reason: format!(
        "Falling back to the SwiftShader CPU renderer (`-gpu swiftshader_indirect`) \
         because {cause}. Rendering runs on the CPU, so the device will feel slow. \
         This is a deliberate, named fallback, not the emulator's silent default."
      ),
      supported_modes,
      modes_enumerated: true,
      why_not_auto: WHY_NOT_AUTO,
    };
  }

  // Neither `host` nor `swiftshader_indirect` is offered. Take the first
  // listed mode that is not `auto`, and say so.
  let chosen = modes
    .iter()
    .find(|m| m.as_str() != MODE_AUTO && m.as_str() != MODE_HEADLESS_AUTO)
    .cloned()
    .unwrap_or_else(|| MODE_HOST.to_string());
  GpuRecommendation {
    reason: format!(
      "The local emulator lists neither `host` nor `swiftshader_indirect`. Using \
       `-gpu {chosen}`, the first explicit mode it does offer ({}).",
      modes.join(", ")
    ),
    is_software_fallback: true,
    mode: chosen,
    headless_mode,
    supported_modes,
    modes_enumerated: true,
    why_not_auto: WHY_NOT_AUTO,
  }
}

/// Read `emulator -help-gpu` from the SDK. Returns `None` when the binary is
/// missing, would not run, or did not answer inside the deadline.
pub fn read_gpu_help(emulator: &Path) -> Option<String> {
  read_gpu_help_with(emulator, super::PROBE_TIMEOUT)
}

/// [`read_gpu_help`] with the deadline injected.
///
/// This is a full `emulator` process on a path that may be a network volume,
/// run from synchronous commands. Unbounded — which is what the `.output()`
/// here used to be — one slow exec froze the UI with nothing to cancel.
pub fn read_gpu_help_with(emulator: &Path, timeout: Duration) -> Option<String> {
  if !emulator.exists() {
    return None;
  }
  let mut command = hidden_command(emulator);
  command.arg("-help-gpu");
  let output = proc::run_capturing(command, timeout)
    .map_err(|e| {
      log::warn!("could not read `emulator -help-gpu`: {e}");
      e
    })
    .ok()?;
  let text = output.text();
  if text.trim().is_empty() {
    None
  } else {
    Some(text.to_string())
  }
}

/// Whether this Linux host looks able to use `-gpu host`. Always `true` off
/// Linux, where the caller ignores it.
pub fn host_gl_available() -> bool {
  #[cfg(target_os = "linux")]
  {
    let has_display = ["DISPLAY", "WAYLAND_DISPLAY"]
      .iter()
      .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()));
    // UNVERIFIED: these are the conventional libGL locations; the development
    // machine is macOS, so this path could not be exercised here.
    let has_libgl = [
      "/usr/lib/x86_64-linux-gnu/libGL.so.1",
      "/usr/lib/aarch64-linux-gnu/libGL.so.1",
      "/usr/lib64/libGL.so.1",
      "/usr/lib/libGL.so.1",
    ]
    .iter()
    .any(|p| Path::new(p).exists());
    linux_gl_ok(has_display, has_libgl)
  }
  #[cfg(not(target_os = "linux"))]
  {
    true
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  /// Verbatim `emulator -help-gpu` output on the development machine
  /// (emulator Pkg.Revision 36.2.12, macOS, Apple Silicon).
  const REAL_HELP_GPU: &str = r#"  Use -gpu <mode> to override the mode of hardware OpenGL ES emulation
  indicated by the AVD. The following <mode> values should cover most
  use cases:

     auto (default)       -> Auto-select the renderer.
     auto-no-window       -> Auto-select the renderer when
                             running headless. This will use the same
                             gpu selection mechanism as running without
                             the "-no-window" flag and the "-gpu auto"
                             option. See auto for details on the behavior.
     host                 -> Use the host system's OpenGL driver.
     swiftshader_indirect -> Use SwiftShader software renderer on the
                             host, which can be beneficial if you are
                             experiencing issues with your GPU drivers
                             or need to run on systems without GPUs.
     angle_indirect       -> Use ANGLE, an OpenGL ES to D3D11 renderer
                             (Windows 7 SP1 + Platform update,
                             Windows 8.1+, or Windows 10 only).
     guest                -> Use guest-side software rendering. For
                             advanced users only. Warning: slow!
                             In API 28 and later, guest rendering
                             is not supported, and will fall back
                             automatically to swiftshader_indirect.

  The 'auto' mode is the default. In this mode, the hw.gpu.enabled setting
  in the AVD's hardware-qemu.ini file will determine whether GPU emulation
  is enabled.
"#;

  fn real_modes() -> Vec<String> {
    parse_gpu_modes(REAL_HELP_GPU)
  }

  #[test]
  fn parses_exactly_the_modes_the_local_binary_lists() {
    assert_eq!(
      real_modes(),
      vec![
        "auto",
        "auto-no-window",
        "host",
        "swiftshader_indirect",
        "angle_indirect",
        "guest",
      ]
    );
  }

  #[test]
  fn default_annotation_is_stripped_from_auto() {
    assert!(real_modes().iter().any(|m| m == "auto"));
    assert!(!real_modes().iter().any(|m| m.contains('(')));
  }

  #[test]
  fn description_continuation_lines_are_not_modes() {
    // "running headless. This will use the same" has no arrow and must not
    // become a mode.
    assert!(!real_modes().iter().any(|m| m == "running"));
  }

  #[test]
  fn parsing_empty_help_yields_no_modes() {
    assert!(parse_gpu_modes("").is_empty());
  }

  #[test]
  fn macos_prefers_host_and_never_auto() {
    let rec = recommend_gpu(HostPlatform::MacOs, &real_modes(), true);
    assert_eq!(rec.mode, MODE_HOST);
    assert!(!rec.is_software_fallback);
    assert_ne!(rec.mode, MODE_AUTO);
  }

  #[test]
  fn windows_prefers_host() {
    let rec = recommend_gpu(HostPlatform::Windows, &real_modes(), false);
    assert_eq!(rec.mode, MODE_HOST);
    assert!(!rec.is_software_fallback);
  }

  #[test]
  fn linux_with_working_gl_prefers_host() {
    let rec = recommend_gpu(HostPlatform::Linux, &real_modes(), true);
    assert_eq!(rec.mode, MODE_HOST);
    assert!(!rec.is_software_fallback);
  }

  #[test]
  fn linux_without_gl_falls_back_to_swiftshader_and_explains_itself() {
    let rec = recommend_gpu(HostPlatform::Linux, &real_modes(), false);
    assert_eq!(rec.mode, MODE_SWIFTSHADER);
    assert!(rec.is_software_fallback);
    assert!(rec.reason.contains("libGL"));
    assert!(rec.reason.contains("named fallback"));
  }

  #[test]
  fn headless_mode_is_auto_no_window_when_listed() {
    let rec = recommend_gpu(HostPlatform::MacOs, &real_modes(), true);
    assert_eq!(rec.headless_mode.as_deref(), Some(MODE_HEADLESS_AUTO));
  }

  #[test]
  fn headless_mode_is_none_when_the_binary_does_not_list_it() {
    let modes = vec!["auto".to_string(), "host".to_string()];
    let rec = recommend_gpu(HostPlatform::MacOs, &modes, true);
    assert_eq!(rec.headless_mode, None);
  }

  #[test]
  fn unreadable_help_still_refuses_auto_and_admits_it_guessed() {
    let rec = recommend_gpu(HostPlatform::MacOs, &[], true);
    assert_eq!(rec.mode, MODE_HOST);
    assert!(!rec.modes_enumerated);
    assert!(rec.reason.contains("Could not read"));
  }

  #[test]
  fn unknown_platform_does_not_claim_the_host_gpu() {
    let rec = recommend_gpu(HostPlatform::Unknown, &real_modes(), true);
    assert_eq!(rec.mode, MODE_SWIFTSHADER);
    assert!(rec.is_software_fallback);
  }

  #[test]
  fn without_host_or_swiftshader_it_picks_an_explicit_mode_not_auto() {
    let modes = vec![
      "auto".to_string(),
      "auto-no-window".to_string(),
      "guest".to_string(),
    ];
    let rec = recommend_gpu(HostPlatform::MacOs, &modes, true);
    assert_eq!(rec.mode, "guest");
    assert!(rec.is_software_fallback);
  }

  /// `emulator -help-gpu` is a full emulator process, run from synchronous
  /// commands. It has to be abandoned rather than waited on.
  #[cfg(unix)]
  #[test]
  fn a_hanging_help_gpu_is_abandoned_rather_than_waited_on() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let bin = dir.path().join("emulator");
    crate::runtime::proc::test_stub::install(&bin, "#!/bin/sh\nsleep 30\n");

    let started = std::time::Instant::now();
    let help = super::read_gpu_help_with(&bin, std::time::Duration::from_millis(200));

    assert!(help.is_none(), "a probe that never answers has no answer");
    assert!(
      started.elapsed() < std::time::Duration::from_secs(5),
      "the caller waited {:?}",
      started.elapsed()
    );
  }

  /// Some builds print the mode list to stderr, so the fallback has to survive
  /// the move onto a deadline-bounded runner.
  #[cfg(unix)]
  #[test]
  fn help_gpu_is_still_read_from_stderr() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let bin = dir.path().join("emulator");
    crate::runtime::proc::test_stub::install(
      &bin,
      "#!/bin/sh\necho 'host -> the host driver' >&2\n",
    );

    let help = super::read_gpu_help_with(&bin, std::time::Duration::from_secs(10))
      .expect("stderr is read when stdout is empty");
    assert!(help.contains("host"), "{help}");
  }

  #[test]
  fn linux_gl_needs_both_a_display_and_a_libgl() {
    assert!(linux_gl_ok(true, true));
    assert!(!linux_gl_ok(true, false));
    assert!(!linux_gl_ok(false, true));
    assert!(!linux_gl_ok(false, false));
  }
}
