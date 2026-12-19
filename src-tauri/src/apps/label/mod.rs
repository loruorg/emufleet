//! The name an app shows under its icon, read from its installed APK.
//!
//! No `pm` or `dumpsys` output has it. It is `android:label` of
//! `<application>` in the binary `AndroidManifest.xml` ([`manifest`]), and
//! usually a string resource that `resources.arsc` holds ([`table`]). Both
//! come from the base APK on the device with `unzip -p`, which Android has
//! (`/system/bin/unzip` is `ziptool` on the Android 36 image).
//!
//! Measured on that image: the manifest takes about 0.07 s. The table is the
//! large part: 1.2 MB for the Play Store, 19 MB for Chrome (0.6 s), 59 MB for
//! Settings (1.8 s). So labels are read only for the rows on screen, two apps
//! at a time, and kept by package and version code ([`Labels`]). A table over
//! the capture limit (64 MB) gives no label.

mod chunk;
pub mod manifest;
pub mod table;

use super::AppsError;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use crate::adb::{Adb, AdbError};
use manifest::Label;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use tokio::sync::Semaphore;

/// The first bytes of a binary XML file and of a resource table.
const XML_MAGIC: &[u8] = &[0x03, 0x00, 0x08, 0x00];
const TABLE_MAGIC: &[u8] = &[0x02, 0x00, 0x0c, 0x00];

/// Longest wait for one entry: a 64 MB table at 30 MB/s, with room.
const READ_TIMEOUT: Duration = Duration::from_secs(20);

/// How many apps are read at the same time.
const PARALLEL_READS: usize = 2;

/// The most apps one call may ask for: more than a screen of rows.
pub const MAX_APPS: usize = 64;

/// One app to name.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct LabelRequest {
  pub package: String,
  pub apk_path: String,
  pub version_code: Option<u64>,
}

/// An app's name. `label` is `None` when the APK has none that can be read.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AppLabel {
  pub package: String,
  pub label: Option<String>,
}

/// Refuse an APK path that `pm list packages -f` would not print.
pub fn check_apk_path(path: &str) -> Result<(), AppsError> {
  if path.starts_with('/') && path.ends_with(".apk") && !path.chars().any(char::is_control) {
    Ok(())
  } else {
    Err(AppsError::Rejected(format!(
      "{path:?} is not the path of an installed APK."
    )))
  }
}

/// The label from a manifest and, for a resource label, its table. A blank
/// label counts as none. Pure.
pub fn label_of(manifest: &[u8], table: Option<&[u8]>) -> Option<String> {
  let text = match manifest::application_label(manifest)? {
    Label::Text(text) => text,
    Label::Reference(id) => table::string(table?, id)?,
  };
  let text = text.trim();
  (!text.is_empty()).then(|| text.to_string())
}

/// One entry of an APK on the device.
async fn entry(
  adb: &Adb,
  serial: &Serial,
  apk_path: &str,
  name: &str,
  magic: &[u8],
) -> Result<Vec<u8>, AdbError> {
  let args = vec![
    "unzip".to_string(),
    "-p".to_string(),
    apk_path.to_string(),
    name.to_string(),
  ];
  let captured = shell::exec_out(adb, serial, &args, Quoting::Quoted, READ_TIMEOUT).await?;
  shell::require_magic(&captured, magic, name)?;
  Ok(captured.stdout)
}

/// Read the label of one installed APK.
pub async fn read(adb: &Adb, serial: &Serial, apk_path: &str) -> Result<Option<String>, AppsError> {
  check_apk_path(apk_path)?;
  let manifest = entry(adb, serial, apk_path, "AndroidManifest.xml", XML_MAGIC).await?;
  if !matches!(
    manifest::application_label(&manifest),
    Some(Label::Reference(_))
  ) {
    return Ok(label_of(&manifest, None));
  }
  let table = entry(adb, serial, apk_path, "resources.arsc", TABLE_MAGIC).await?;
  Ok(label_of(&manifest, Some(&table)))
}

/// Labels already read, by package and version code. A new version may have
/// a new name, so it is read again.
#[derive(Default)]
pub struct Labels {
  known: Mutex<HashMap<AppVersion, Option<String>>>,
}

/// A package at one version code.
type AppVersion = (String, Option<u64>);

impl Labels {
  fn get(&self, request: &LabelRequest) -> Option<Option<String>> {
    let known = self.known.lock().unwrap_or_else(|e| e.into_inner());
    known
      .get(&(request.package.clone(), request.version_code))
      .cloned()
  }

  fn put(&self, request: &LabelRequest, label: Option<String>) {
    let mut known = self.known.lock().unwrap_or_else(|e| e.into_inner());
    known.insert((request.package.clone(), request.version_code), label);
  }

  /// The label of each app, from the cache or the device. An app that could
  /// not be read gets `None` and is tried again on the next call.
  pub async fn read_all(
    &self,
    adb: &Adb,
    serial: &Serial,
    requests: Vec<LabelRequest>,
  ) -> Vec<AppLabel> {
    let gate = Semaphore::new(PARALLEL_READS);
    let reads = requests.into_iter().map(|request| {
      let gate = &gate;
      async move {
        if let Some(label) = self.get(&request) {
          return AppLabel {
            package: request.package,
            label,
          };
        }
        let _turn = gate.acquire().await.ok();
        let label = match read(adb, serial, &request.apk_path).await {
          Ok(label) => {
            self.put(&request, label.clone());
            label
          }
          Err(error) => {
            log::warn!("no label for {}: {error}", request.package);
            None
          }
        };
        AppLabel {
          package: request.package,
          label,
        }
      }
    });
    futures_util::future::join_all(reads).await
  }
}

/// The process-wide label cache.
pub fn labels() -> &'static Labels {
  static LABELS: OnceLock<Labels> = OnceLock::new();
  LABELS.get_or_init(Labels::default)
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_resource_label_needs_the_table_and_a_literal_does_not() {
    let reference = include_bytes!("fixtures/reference.axml");
    let table = include_bytes!("fixtures/plain.arsc");
    assert_eq!(
      label_of(reference, Some(table)).as_deref(),
      Some("Label Probe")
    );
    assert_eq!(label_of(reference, None), None);
    assert_eq!(
      label_of(include_bytes!("fixtures/literal.axml"), None).as_deref(),
      Some("Plain Name")
    );
  }

  #[test]
  fn only_an_installed_apk_path_is_accepted() {
    assert!(check_apk_path("/data/app/~~a==/com.a-b==/base.apk").is_ok());
    assert!(check_apk_path("/system/app/Chrome/Chrome.apk").is_ok());
    assert!(check_apk_path("relative/base.apk").is_err());
    assert!(check_apk_path("/data/app/base.apk\n/etc/passwd").is_err());
    assert!(check_apk_path("/data/app/notes.txt").is_err());
  }

  #[test]
  fn a_label_is_kept_by_package_and_version() {
    let cache = Labels::default();
    let request = |version| LabelRequest {
      package: "com.a".to_string(),
      apk_path: "/data/app/a/base.apk".to_string(),
      version_code: Some(version),
    };
    assert_eq!(cache.get(&request(1)), None);
    cache.put(&request(1), Some("A".to_string()));
    assert_eq!(cache.get(&request(1)), Some(Some("A".to_string())));
    assert_eq!(cache.get(&request(2)), None);
  }
}
