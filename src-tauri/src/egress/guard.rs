//! Leak guards inside the guest, applied over adb.
//!
//! The gateway carries TCP only. Two guards narrow what can leave around it:
//!
//! - **Encrypted DNS.** When the route's last check reached TCP port 853,
//!   the guest's private DNS is set to `one.one.one.one` in strict mode. DNS
//!   then travels as TLS on port 853 through the gateway. The previous two
//!   settings are recorded and put back when the route goes.
//! - **UDP and IPv6.** On an image where `su 0` works (userdebug), an
//!   iptables chain rejects every UDP packet except DNS to the emulator's
//!   resolver at 10.0.2.3, and an ip6tables chain rejects all IPv6 except
//!   loopback. The chains live in guest memory, so they are applied again
//!   after every boot and every snapshot load.
//!
//! Until the guards are on, UDP, IPv6 and plain DNS leave the guest direct:
//! from the emulator start to the first apply, and for the guest's life on an
//! image with no `su`.
//!
//! `su 0` runs one command as root. `adb root` is not used: it restarts adbd,
//! which breaks every other adb stream to the device.

use super::library::DnsBackup;
use super::model::{DnsCoverage, UdpCoverage};
use crate::adb::Adb;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use std::time::Duration;

/// The resolver the guest uses for encrypted DNS.
pub const DOT_HOST: &str = "one.one.one.one";
/// The iptables chain name, in both families.
const CHAIN: &str = "emufleet_egress";
const SHELL_TIMEOUT: Duration = Duration::from_secs(20);

/// What a route's last check says about encrypted DNS through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DnsThrough {
  /// The check reached `1.1.1.1:853`.
  Reachable,
  Unreachable,
  Unchecked,
}

impl DnsThrough {
  /// DNS coverage until the guard decides: encrypted DNS is not on yet.
  pub fn before_guard(self) -> DnsCoverage {
    match self {
      Self::Reachable => DnsCoverage::NotYet,
      Self::Unreachable => DnsCoverage::NoEncryptedDns,
      Self::Unchecked => DnsCoverage::Unchecked,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardOutcome {
  pub dns: DnsCoverage,
  pub udp: UdpCoverage,
  /// The DNS settings to put back later. `None` when nothing is owed.
  pub backup: Option<DnsBackup>,
}

/// Apply both guards. Encrypted DNS goes on when the route reached port 853
/// in its last check. The firewall goes first: it works before the boot is
/// complete, and the settings provider does not.
pub async fn apply(
  adb: &Adb,
  serial: &Serial,
  dns: DnsThrough,
  backup: Option<DnsBackup>,
) -> GuardOutcome {
  let udp = if !has_root(adb, serial).await {
    UdpCoverage::NoRoot
  } else if as_root(adb, serial, &install_script()).await {
    UdpCoverage::Blocked
  } else {
    UdpCoverage::NotYet
  };
  let (dns, backup) = match dns {
    DnsThrough::Reachable => set_private_dns(adb, serial, backup).await,
    other => (
      other.before_guard(),
      restore_private_dns(adb, serial, backup).await,
    ),
  };
  GuardOutcome { dns, udp, backup }
}

/// The guest finished its boot: `sys.boot_completed` is 1. Before that the
/// settings provider may not answer and the network daemon may still reset
/// the firewall, so a guard applied early is applied again after boot.
pub async fn boot_completed(adb: &Adb, serial: &Serial) -> bool {
  shell::run_text(
    adb,
    serial,
    &["getprop", "sys.boot_completed"],
    SHELL_TIMEOUT,
  )
  .await
  .is_ok_and(|text| text.trim() == "1")
}

/// The guards that `coverage` claims are still in the guest. A reboot or a
/// snapshot load takes them away without a word. A failed read counts as
/// gone, so the caller applies them again.
pub async fn intact(adb: &Adb, serial: &Serial, dns: DnsCoverage, udp: UdpCoverage) -> bool {
  if dns == DnsCoverage::Route {
    let mode = setting(adb, serial, "private_dns_mode").await;
    let specifier = setting(adb, serial, "private_dns_specifier").await;
    if mode != Some(Some("hostname".into())) || specifier != Some(Some(DOT_HOST.into())) {
      return false;
    }
  }
  udp != UdpCoverage::Blocked || as_root(adb, serial, &hooked_script()).await
}

/// Take both guards away. Returns the DNS backup that could not be put back
/// yet, if any.
pub async fn remove(adb: &Adb, serial: &Serial, backup: Option<DnsBackup>) -> Option<DnsBackup> {
  let remaining = restore_private_dns(adb, serial, backup).await;
  if has_root(adb, serial).await {
    as_root(adb, serial, &remove_script()).await;
  }
  remaining
}

async fn set_private_dns(
  adb: &Adb,
  serial: &Serial,
  backup: Option<DnsBackup>,
) -> (DnsCoverage, Option<DnsBackup>) {
  let backup = match backup {
    Some(backup) => backup,
    None => {
      let mode = setting(adb, serial, "private_dns_mode").await;
      let specifier = setting(adb, serial, "private_dns_specifier").await;
      match (mode, specifier) {
        (Some(mode), Some(specifier)) => DnsBackup { mode, specifier },
        // Without the old values there is nothing to put back later, so the
        // settings are not touched.
        _ => return (DnsCoverage::NotYet, None),
      }
    }
  };
  let applied = put_setting(adb, serial, "private_dns_specifier", Some(DOT_HOST)).await
    && put_setting(adb, serial, "private_dns_mode", Some("hostname")).await;
  let coverage = if applied {
    DnsCoverage::Route
  } else {
    DnsCoverage::NotYet
  };
  (coverage, Some(backup))
}

async fn restore_private_dns(
  adb: &Adb,
  serial: &Serial,
  backup: Option<DnsBackup>,
) -> Option<DnsBackup> {
  let backup = backup?;
  let restored = put_setting(adb, serial, "private_dns_mode", backup.mode.as_deref()).await
    && put_setting(
      adb,
      serial,
      "private_dns_specifier",
      backup.specifier.as_deref(),
    )
    .await;
  (!restored).then_some(backup)
}

/// A global setting. The outer `None` is a failed read; the inner one a
/// setting that does not exist.
async fn setting(adb: &Adb, serial: &Serial, key: &str) -> Option<Option<String>> {
  let text = shell::run_text(
    adb,
    serial,
    &["settings", "get", "global", key],
    SHELL_TIMEOUT,
  )
  .await
  .ok()?;
  Some(parse_setting(&text))
}

fn parse_setting(text: &str) -> Option<String> {
  let value = text.trim();
  (!value.is_empty() && value != "null").then(|| value.to_string())
}

async fn put_setting(adb: &Adb, serial: &Serial, key: &str, value: Option<&str>) -> bool {
  let args: Vec<&str> = match value {
    Some(value) => vec!["settings", "put", "global", key, value],
    None => vec!["settings", "delete", "global", key],
  };
  shell::run_text(adb, serial, &args, SHELL_TIMEOUT)
    .await
    .is_ok()
}

async fn has_root(adb: &Adb, serial: &Serial) -> bool {
  let args = ["su".to_string(), "0".to_string(), "id".to_string()];
  shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT)
    .await
    .is_ok_and(|captured| captured.success() && captured.stdout_text().contains("uid=0"))
}

async fn as_root(adb: &Adb, serial: &Serial, script: &str) -> bool {
  let args = [
    "su".to_string(),
    "0".to_string(),
    "sh".to_string(),
    "-c".to_string(),
    script.to_string(),
  ];
  shell::run(adb, serial, &args, Quoting::Quoted, SHELL_TIMEOUT)
    .await
    .is_ok_and(|captured| captured.success())
}

/// Build the chains again from nothing and hook them into OUTPUT once.
fn install_script() -> String {
  [
    "set -e".to_string(),
    format!(
      "for t in iptables ip6tables; do $t -N {CHAIN} 2>/dev/null || true; $t -F {CHAIN}; $t -A {CHAIN} -o lo -j RETURN; done"
    ),
    format!("iptables -A {CHAIN} -p udp -d 10.0.2.3 --dport 53 -j RETURN"),
    format!("iptables -A {CHAIN} -p udp -j REJECT"),
    format!("ip6tables -A {CHAIN} -j REJECT"),
    format!(
      "for t in iptables ip6tables; do $t -C OUTPUT -j {CHAIN} 2>/dev/null || $t -I OUTPUT 1 -j {CHAIN}; done"
    ),
  ]
  .join("; ")
}

/// Succeeds only when both chains are hooked into OUTPUT.
fn hooked_script() -> String {
  format!("iptables -C OUTPUT -j {CHAIN} && ip6tables -C OUTPUT -j {CHAIN}")
}

/// Unhook and delete the chains. Safe when they do not exist.
fn remove_script() -> String {
  format!(
    "for t in iptables ip6tables; do while $t -D OUTPUT -j {CHAIN} 2>/dev/null; do :; done; $t -F {CHAIN} 2>/dev/null; $t -X {CHAIN} 2>/dev/null; done; true"
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_unset_setting_reads_as_none() {
    assert_eq!(parse_setting("null\n"), None);
    assert_eq!(parse_setting(""), None);
    assert_eq!(
      parse_setting("opportunistic\n"),
      Some("opportunistic".into())
    );
  }

  #[test]
  fn the_install_script_allows_only_loopback_and_the_emulator_resolver() {
    let script = install_script();
    assert!(script.starts_with("set -e; "));
    assert!(script.contains("-o lo -j RETURN"));
    assert!(script.contains("-p udp -d 10.0.2.3 --dport 53 -j RETURN"));
    assert!(script.contains("iptables -A emufleet_egress -p udp -j REJECT"));
    assert!(script.contains("ip6tables -A emufleet_egress -j REJECT"));
    // Idempotent: the chain is flushed, and the OUTPUT hook added only once.
    assert!(script.contains("-F emufleet_egress"));
    assert!(script.contains("-C OUTPUT -j emufleet_egress 2>/dev/null ||"));
    assert!(!script.contains('\n'), "one line for the device shell");
  }

  #[test]
  fn the_hook_check_needs_both_families() {
    assert_eq!(
      hooked_script(),
      "iptables -C OUTPUT -j emufleet_egress && ip6tables -C OUTPUT -j emufleet_egress"
    );
  }

  #[test]
  fn the_remove_script_unhooks_every_copy_and_never_fails() {
    let script = remove_script();
    assert!(script.contains("while $t -D OUTPUT -j emufleet_egress"));
    assert!(script.contains("-X emufleet_egress"));
    assert!(script.ends_with("; true"));
  }

  #[test]
  fn the_script_reaches_the_device_as_one_quoted_argument() {
    let args = [
      "su".to_string(),
      "0".to_string(),
      "sh".to_string(),
      "-c".to_string(),
      install_script(),
    ];
    let line = shell::command_line(&args, Quoting::Quoted);
    assert!(line.starts_with("su 0 sh -c 'set -e; "), "{line}");
    assert!(line.ends_with("; done'"), "{line}");
  }
}
