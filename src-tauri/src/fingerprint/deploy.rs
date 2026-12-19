use crate::runtime::proc::{self, hidden_command};
use std::path::Path;
use std::time::Duration;

use super::integrity;

/// Magisk module id this app installs. Shared with `commands` so the module
/// that gets built and the one the uninstall step removes cannot drift apart.
pub const MODULE_ID: &str = "emufleet_antidetect";

/// The id used before the rename. A module installed under it is still on
/// disk on any device this app has already touched, and it would keep
/// resetprop-ing its own values alongside the new one. Kept in the removal
/// list for one release so the old module is cleared out, not left to fight
/// the new one.
pub const LEGACY_MODULE_ID: &str = "voidhum_antidetect";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdbOp {
  Push { local: String, remote: String },
  Su(String),
  Reboot,
}

pub struct StagedFile {
  pub local: String,
  pub remote_tmp: String,
  pub final_path: String,
  pub mode: u32,
}

pub fn plan_deploy(
  module_zip_local: &str,
  magisk_apk_local: &str,
  staged: &[StagedFile],
) -> Vec<(String, AdbOp)> {
  let mut plan: Vec<(String, AdbOp)> = Vec::new();
  plan.push(("Verify Magisk root".into(), AdbOp::Su("id".into())));
  plan.push((
    "Push Magisk environment".into(),
    AdbOp::Push {
      local: magisk_apk_local.to_string(),
      remote: "/data/local/tmp/emufleet-magisk.apk".into(),
    },
  ));
  plan.push((
    "Initialize Magisk environment".into(),
    AdbOp::Su(
      "set -e; \
       W=/data/local/tmp/emufleet-magisk-env; \
       M=/data/adb/magisk; \
       ABI=$(getprop ro.product.cpu.abi); \
       test -s /data/local/tmp/emufleet-magisk.apk; \
       rm -rf \"$W\"; \
       mkdir -p \"$W\" \"$M\"; \
       cd \"$W\"; \
       unzip -o /data/local/tmp/emufleet-magisk.apk \
         assets/util_functions.sh assets/boot_patch.sh assets/stub.apk \
         \"lib/$ABI/*\" >/dev/null; \
       cp -f assets/util_functions.sh assets/boot_patch.sh \"$M\"/; \
       cp -f assets/stub.apk \"$M/stub.apk\"; \
       cp -f \"lib/$ABI/libbusybox.so\" \"$M/busybox\"; \
       cp -f \"lib/$ABI/libmagiskboot.so\" \"$M/magiskboot\"; \
       cp -f \"lib/$ABI/libmagiskinit.so\" \"$M/magiskinit\"; \
       cp -f \"lib/$ABI/libmagiskpolicy.so\" \"$M/magiskpolicy\"; \
       cp -f /debug_ramdisk/magisk \"$M/magisk\"; \
       ln -sf ./magisk \"$M/resetprop\"; \
       chmod 755 \"$M\"/*; \
       chown -R 0:0 \"$M\"; \
       /debug_ramdisk/magisk --sqlite \
         \"UPDATE settings SET value=0 WHERE key='bootloop';\"; \
       rm -rf \"$W\""
        .into(),
    ),
  ));

  let module_remote = format!("/data/local/tmp/{MODULE_ID}.zip");
  plan.push((
    "Push spoof module".into(),
    AdbOp::Push {
      local: module_zip_local.to_string(),
      remote: module_remote.clone(),
    },
  ));
  plan.push((
    "Install generated module".into(),
    AdbOp::Su(format!(
      "rm -rf /data/adb/modules/{MODULE_ID} \
         /data/adb/modules_update/{MODULE_ID} \
         /data/adb/modules/{LEGACY_MODULE_ID} \
         /data/adb/modules_update/{LEGACY_MODULE_ID} && \
       /debug_ramdisk/magisk --install-module {module_remote}"
    )),
  ));

  for f in staged {
    plan.push((
      format!("Push {}", f.final_path),
      AdbOp::Push {
        local: f.local.clone(),
        remote: f.remote_tmp.clone(),
      },
    ));
    let dir = f
      .final_path
      .rsplit_once('/')
      .map(|(d, _)| d)
      .unwrap_or("/data/adb");
    plan.push((
      format!("Place {}", f.final_path),
      AdbOp::Su(format!(
        "mkdir -p {dir} && cp {tmp} {final} && chmod {mode:o} {final}",
        dir = dir,
        tmp = f.remote_tmp,
        final = f.final_path,
        mode = f.mode,
      )),
    ));
  }

  plan.push(("Reboot to apply".into(), AdbOp::Reboot));
  plan
}

pub fn integrity_destinations() -> Vec<(&'static str, &'static str, u32)> {
  vec![
    (
      integrity::PIF_JSON_PATH,
      "/data/local/tmp/custom.pif.json",
      0o644,
    ),
    (
      integrity::TARGET_TXT_PATH,
      "/data/local/tmp/target.txt",
      0o644,
    ),
    (
      integrity::SECURITY_PATCH_TXT_PATH,
      "/data/local/tmp/security_patch.txt",
      0o644,
    ),
    (integrity::KEYBOX_PATH, "/data/local/tmp/keybox.xml", 0o600),
  ]
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct StepResult {
  pub label: String,
  pub ok: bool,
  pub output: String,
}

/// Longest one deployment step may take.
///
/// The `adb push` of the Magisk environment is the slow one; the `su` shell
/// steps and the final `adb reboot` return at once. This used to be an
/// unbounded `.output()` — the one thing [`crate::runtime::proc`] exists to
/// stop — so a push against a wedged transport left the whole deployment in
/// `wait` with nothing able to end it.
const STEP_TIMEOUT: Duration = Duration::from_secs(300);

fn run(adb: &Path, serial: &str, op: &AdbOp) -> (bool, String) {
  run_with(adb, serial, op, STEP_TIMEOUT)
}

/// [`run`] with the deadline injected, so a step that never returns can be
/// tested without waiting out [`STEP_TIMEOUT`].
fn run_with(adb: &Path, serial: &str, op: &AdbOp, timeout: Duration) -> (bool, String) {
  let mut cmd = hidden_command(adb);
  cmd.arg("-s").arg(serial);
  match op {
    AdbOp::Push { local, remote } => {
      cmd.arg("push").arg(local).arg(remote);
    }
    AdbOp::Su(script) => {
      let quoted = script.replace('\'', "'\"'\"'");
      cmd.arg("shell").arg(format!(
        "/system/xbin/su 0 sh -c 'PATH=/debug_ramdisk:$PATH {quoted}'"
      ));
    }
    AdbOp::Reboot => {
      cmd.arg("reboot");
    }
  }
  match proc::capture(cmd, timeout) {
    Ok(captured) => (captured.success(), captured.combined_text()),
    Err(e) => (false, format!("adb step failed: {e}")),
  }
}

pub fn execute(
  adb: &Path,
  serial: &str,
  plan: &[(String, AdbOp)],
) -> Result<Vec<StepResult>, String> {
  let mut results = Vec::with_capacity(plan.len());
  for (label, op) in plan {
    let (ok, output) = run(adb, serial, op);
    results.push(StepResult {
      label: label.clone(),
      ok,
      output: output.clone(),
    });
    if !ok {
      return Err(format!("deployment failed at {label}: {output}"));
    }
  }
  Ok(results)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn plan_starts_with_root_check_and_ends_with_reboot() {
    let plan = plan_deploy("/host/module.zip", "/host/Magisk.apk", &[]);
    assert_eq!(plan.first().unwrap().1, AdbOp::Su("id".into()));
    assert_eq!(plan.last().unwrap().1, AdbOp::Reboot);
  }

  #[test]
  fn plan_pushes_and_installs_the_module() {
    let plan = plan_deploy("/host/module.zip", "/host/Magisk.apk", &[]);
    let has_push = plan
      .iter()
      .any(|(_, op)| matches!(op, AdbOp::Push { local, .. } if local == "/host/module.zip"));
    let has_install = plan
      .iter()
      .any(|(_, op)| matches!(op, AdbOp::Su(s) if s.contains("magisk --install-module")));
    assert!(has_push, "should push module zip");
    assert!(has_install, "should install via magisk");
  }

  #[test]
  fn plan_initializes_complete_magisk_environment() {
    let plan = plan_deploy("/host/module.zip", "/host/Magisk.apk", &[]);
    let setup = plan
      .iter()
      .find_map(|(_, op)| match op {
        AdbOp::Su(script) if script.contains("emufleet-magisk-env") => Some(script),
        _ => None,
      })
      .unwrap();
    assert!(setup.contains("util_functions.sh"));
    assert!(setup.contains("lib/$ABI/libmagiskpolicy.so"));
    assert!(setup.contains("/debug_ramdisk/magisk"));
  }

  #[test]
  fn install_removes_both_the_current_and_the_legacy_module_id() {
    let plan = plan_deploy("/host/module.zip", "/host/Magisk.apk", &[]);
    let install = plan
      .iter()
      .find_map(|(_, op)| match op {
        AdbOp::Su(script) if script.contains("magisk --install-module") => Some(script.clone()),
        _ => None,
      })
      .expect("install step present");
    for id in [MODULE_ID, LEGACY_MODULE_ID] {
      assert!(
        install.contains(&format!("/data/adb/modules/{id}")),
        "{id} must be removed from modules: {install}"
      );
      assert!(
        install.contains(&format!("/data/adb/modules_update/{id}")),
        "{id} must be removed from modules_update: {install}"
      );
    }
    assert!(install.starts_with("rm -rf "), "removal precedes install");
  }

  #[test]
  fn staged_files_are_pushed_then_placed_with_mode() {
    let staged = vec![StagedFile {
      local: "/host/keybox.xml".into(),
      remote_tmp: "/data/local/tmp/keybox.xml".into(),
      final_path: "/data/adb/tricky_store/keybox.xml".into(),
      mode: 0o600,
    }];
    let plan = plan_deploy("/host/module.zip", "/host/Magisk.apk", &staged);
    assert!(plan.iter().any(|(_, op)| matches!(
      op,
      AdbOp::Push { remote, .. } if remote == "/data/local/tmp/keybox.xml"
    )));
    let place = plan
      .iter()
      .find_map(|(_, op)| match op {
        AdbOp::Su(s) if s.contains("/data/adb/tricky_store/keybox.xml") => Some(s.clone()),
        _ => None,
      })
      .expect("place step present");
    assert!(place.contains("mkdir -p /data/adb/tricky_store"));
    assert!(place.contains("chmod 600"));
  }

  /// Every step here used `Command::output()`, which waits with no bound at
  /// all, and the plan ends in an `adb reboot`. A push against a wedged
  /// transport left the deployment in `wait` for the life of the app. A step
  /// that never returns must now come back as a failed step, with the child
  /// killed and reaped.
  #[cfg(unix)]
  #[test]
  fn a_step_that_never_returns_is_killed_at_its_deadline() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let adb = dir.path().join("adb");
    crate::runtime::proc::test_stub::install(&adb, "#!/bin/sh\nsleep 30\n");

    let started = std::time::Instant::now();
    let (ok, output) = run_with(
      &adb,
      "emulator-5554",
      &AdbOp::Reboot,
      Duration::from_millis(200),
    );
    assert!(!ok, "a step that never answered is not a step that worked");
    assert!(
      output.contains("adb step failed"),
      "the failure should say what happened: {output}"
    );
    assert!(
      started.elapsed() < Duration::from_secs(5),
      "the caller waited {:?}",
      started.elapsed()
    );
  }

  /// And the deadline costs the ordinary path nothing: a step that answers is
  /// still reported with both of its streams, because `adb` splits its
  /// messages across them.
  #[cfg(unix)]
  #[test]
  fn a_step_that_answers_keeps_both_of_its_streams() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let adb = dir.path().join("adb");
    crate::runtime::proc::test_stub::install(&adb, "#!/bin/sh\necho out\necho err >&2\nexit 0");

    let (ok, output) = run_with(
      &adb,
      "emulator-5554",
      &AdbOp::Reboot,
      Duration::from_secs(30),
    );
    assert!(ok);
    assert!(output.contains("out"), "{output}");
    assert!(output.contains("err"), "{output}");
  }

  /// `.output()` waits with no bound at all, and this module is reached from a
  /// Tauri command.
  #[test]
  fn nothing_in_this_module_waits_on_a_child_without_a_deadline() {
    // Only the code above this test module, and only real code: the assertion
    // below names the very call it forbids, and the comments above explain why
    // it was removed, so both would otherwise match.
    let offending: Vec<&str> = include_str!("deploy.rs")
      .split("\n#[cfg(test)]\nmod tests")
      .next()
      .expect("the file has a body")
      .lines()
      .filter(|line| !line.trim_start().starts_with("//"))
      .filter(|line| line.contains(".output()"))
      .collect();
    assert!(
      offending.is_empty(),
      "every spawn here goes through crate::runtime::proc, which enforces a deadline: \
       {offending:?}"
    );
  }

  #[test]
  fn integrity_destinations_cover_pif_target_patch_keybox() {
    let d = integrity_destinations();
    let finals: Vec<&str> = d.iter().map(|(f, _, _)| *f).collect();
    assert!(finals.contains(&integrity::PIF_JSON_PATH));
    assert!(finals.contains(&integrity::TARGET_TXT_PATH));
    assert!(finals.contains(&integrity::SECURITY_PATCH_TXT_PATH));
    assert!(finals.contains(&integrity::KEYBOX_PATH));
    let keybox_mode = d
      .iter()
      .find(|(f, _, _)| *f == integrity::KEYBOX_PATH)
      .unwrap()
      .2;
    assert_eq!(keybox_mode, 0o600);
  }
}
