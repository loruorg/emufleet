//! Runtime permissions: read them from `dumpsys package`, grant and revoke
//! them with `pm grant` and `pm revoke`.
//!
//! Only runtime ("dangerous") permissions can change after install. Install
//! permissions are granted at install time and `pm grant` refuses them, so they
//! are not listed.
//!
//! The dump lists them under the user section of the package:
//!
//! ```text
//!     User 0: ceDataInode=1234 installed=true hidden=false … enabled=0
//!       runtime permissions:
//!         android.permission.POST_NOTIFICATIONS: granted=false, flags=[ USER_SENSITIVE_WHEN_GRANTED|USER_SENSITIVE_WHEN_DENIED]
//!         android.permission.CAMERA: granted=true, flags=[ USER_SET|USER_SENSITIVE_WHEN_GRANTED]
//! ```
//!
//! A permission with `SYSTEM_FIXED` or `POLICY_FIXED` in its flags cannot be
//! changed from the shell, so it is listed as fixed.

use super::AppsError;
use super::packages::{VerbOutcome, shell_failure_message};
use crate::adb::install::validate_package_name;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, SHELL_TIMEOUT};

/// One runtime permission of one app, for user 0.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RuntimePermission {
  pub name: String,
  pub granted: bool,
  /// Set by the system or a device policy. `pm` cannot change it.
  pub fixed: bool,
}

/// Read the runtime permissions of the first package block, user 0. Pure.
pub fn parse_runtime_permissions(text: &str) -> Vec<RuntimePermission> {
  let mut out = Vec::new();
  let mut blocks = 0;
  let mut in_user_zero = false;
  let mut in_list = false;
  for line in text.lines() {
    let trimmed = line.trim();
    if trimmed.starts_with("Package [") {
      blocks += 1;
      if blocks > 1 {
        break;
      }
      continue;
    }
    if trimmed.starts_with("Hidden system packages:") {
      break;
    }
    if trimmed.starts_with("User ") && trimmed.contains(':') {
      in_user_zero = trimmed.starts_with("User 0:");
      in_list = false;
      continue;
    }
    if !in_user_zero {
      continue;
    }
    if trimmed == "runtime permissions:" {
      in_list = true;
      continue;
    }
    if !in_list {
      continue;
    }
    match parse_permission_line(trimmed) {
      Some(permission) => out.push(permission),
      None => in_list = false,
    }
  }
  out.sort_by(|a, b| a.name.cmp(&b.name));
  out
}

/// `android.permission.CAMERA: granted=true, flags=[ USER_SET]`.
fn parse_permission_line(line: &str) -> Option<RuntimePermission> {
  let (name, rest) = line.split_once(": granted=")?;
  if name.is_empty() || name.contains(char::is_whitespace) {
    return None;
  }
  let granted = rest.starts_with("true");
  if !granted && !rest.starts_with("false") {
    return None;
  }
  let fixed = rest.contains("SYSTEM_FIXED") || rest.contains("POLICY_FIXED");
  Some(RuntimePermission {
    name: name.to_string(),
    granted,
    fixed,
  })
}

/// Reject a permission name that is not one, before it reaches `pm`.
pub fn validate_permission_name(name: &str) -> Result<(), AppsError> {
  let valid = !name.is_empty()
    && name.len() <= 255
    && !name.starts_with('-')
    && name
      .chars()
      .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'));
  if valid {
    Ok(())
  } else {
    Err(AppsError::Rejected(format!(
      "{name:?} is not a valid Android permission name."
    )))
  }
}

/// The argv for `pm grant` or `pm revoke`. Pure.
pub fn permission_args(package: &str, permission: &str, grant: bool) -> Vec<String> {
  vec![
    "pm".to_string(),
    if grant { "grant" } else { "revoke" }.to_string(),
    package.to_string(),
    permission.to_string(),
  ]
}

/// Grant or revoke one runtime permission.
///
/// `pm grant` prints nothing and exits 0 when it works. A refusal is a Java
/// exception on stderr, such as `java.lang.SecurityException: Permission
/// android.permission.INTERNET requested by com.a is not a changeable
/// permission type`.
pub async fn set_permission(
  adb: &Adb,
  serial: &Serial,
  package: &str,
  permission: &str,
  grant: bool,
) -> Result<VerbOutcome, AppsError> {
  validate_package_name(package)?;
  validate_permission_name(permission)?;
  let args = permission_args(package, permission, grant);
  let captured = shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT).await?;
  let text = captured.combined_text();
  let failed = captured.code != Some(0) || text.contains("Exception");
  let short = permission.rsplit('.').next().unwrap_or(permission);
  Ok(VerbOutcome {
    succeeded: !failed,
    message: match (failed, grant) {
      (false, true) => format!("{package} now has {short}."),
      (false, false) => format!("{package} no longer has {short}."),
      (true, true) => shell_failure_message("Granting", package, &text),
      (true, false) => shell_failure_message("Revoking", package, &text),
    },
    raw: text,
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  const DUMP: &str = "Packages:
  Package [com.a] (1):
    codePath=/data/app/~~x==/com.a-y==
    install permissions:
      android.permission.INTERNET: granted=true
    User 0: ceDataInode=1 installed=true hidden=false enabled=0
      gids=[3003]
      runtime permissions:
        android.permission.POST_NOTIFICATIONS: granted=false, flags=[ USER_SENSITIVE_WHEN_GRANTED|USER_SENSITIVE_WHEN_DENIED]
        android.permission.CAMERA: granted=true, flags=[ USER_SET|USER_SENSITIVE_WHEN_GRANTED]
        android.permission.ACCESS_FINE_LOCATION: granted=true, flags=[ SYSTEM_FIXED|GRANTED_BY_DEFAULT]
      enabledComponents:
    User 10: ceDataInode=2 installed=true
      runtime permissions:
        android.permission.READ_CONTACTS: granted=true, flags=[ ]
";

  #[test]
  fn only_user_zero_runtime_permissions_are_read() {
    let permissions = parse_runtime_permissions(DUMP);
    let names: Vec<&str> = permissions.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(
      names,
      vec![
        "android.permission.ACCESS_FINE_LOCATION",
        "android.permission.CAMERA",
        "android.permission.POST_NOTIFICATIONS"
      ],
      "install permissions and other users are not listed"
    );
    assert!(permissions[1].granted);
    assert!(!permissions[2].granted);
    assert!(permissions[0].fixed, "SYSTEM_FIXED cannot be changed");
    assert!(!permissions[1].fixed);
  }

  #[test]
  fn the_factory_copy_of_an_updated_app_is_not_read() {
    let text = "Packages:\n  Package [com.a] (1):\n    User 0: installed=true\n      runtime \
                permissions:\n        android.permission.CAMERA: granted=true, flags=[ ]\n\nHidden \
                system packages:\n  Package [com.a] (2):\n    User 0: installed=true\n      \
                runtime permissions:\n        android.permission.READ_SMS: granted=true, flags=[ \
                ]\n";
    let permissions = parse_runtime_permissions(text);
    assert_eq!(permissions.len(), 1);
    assert_eq!(permissions[0].name, "android.permission.CAMERA");
  }

  #[test]
  fn junk_never_panics_and_yields_nothing() {
    for text in [
      "",
      "runtime permissions:",
      "User 0:\n runtime permissions:\n : granted=",
    ] {
      assert!(parse_runtime_permissions(text).is_empty(), "{text:?}");
    }
  }

  #[test]
  fn the_argv_names_the_verb_package_and_permission() {
    assert_eq!(
      permission_args("com.a", "android.permission.CAMERA", true),
      vec!["pm", "grant", "com.a", "android.permission.CAMERA"]
    );
    assert_eq!(
      permission_args("com.a", "android.permission.CAMERA", false)[1],
      "revoke"
    );
  }

  #[test]
  fn a_permission_name_with_shell_text_is_refused() {
    assert!(validate_permission_name("android.permission.CAMERA").is_ok());
    for bad in ["", "-x", "a b", "a;rm", "a$(x)"] {
      assert!(validate_permission_name(bad).is_err(), "{bad:?}");
    }
  }
}
