//! Install a system image from a zip on this computer.
//!
//! For a machine with a slow or no link: the user downloads the archive once,
//! anywhere, and picks it. The package path comes from the image's own
//! `source.properties`, so the image lands where a download of the same
//! package would.

use crate::sdk::api_level::ApiLevel;
use crate::sdk::installer::{
  self, CancellationToken, InstallPhase, InstallProgress, emit, parse_source_properties,
};
use crate::sdk::unpack;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use tauri::AppHandle;

/// The deepest a `source.properties` can sit in an image archive: at the root
/// of a flat archive, or under the one ABI directory.
const MAX_DEPTH: usize = 2;

/// The package path an image's `source.properties` describes. Pure.
pub fn package_from_properties(props: &BTreeMap<String, String>) -> Result<String, String> {
  if let Some(path) = props.get("Pkg.Path")
    && crate::sdk::manager::parse_system_image_package(path).is_some()
  {
    return Ok(path.clone());
  }
  let level = props
    .get("AndroidVersion.ApiLevel")
    .and_then(|value| ApiLevel::parse(value))
    .ok_or("The archive does not name its API level.")?;
  let level = match (
    props.get("AndroidVersion.IsBaseSdk").map(String::as_str),
    props.get("AndroidVersion.ExtensionLevel"),
  ) {
    (Some("false"), Some(extension)) => {
      ApiLevel::parse(&format!("{level}-ext{extension}")).unwrap_or(level)
    }
    _ => level,
  };
  let tag = props
    .get("SystemImage.TagId")
    .filter(|tag| !tag.is_empty())
    .ok_or("The archive does not name its image type.")?;
  let abi = props
    .get("SystemImage.Abi")
    .filter(|abi| !abi.is_empty())
    .ok_or("The archive does not name its CPU type.")?;
  Ok(format!("system-images;{};{tag};{abi}", level.dir_name()))
}

/// Read the package path out of an image archive, and check it holds an image.
pub fn inspect(zip_path: &Path) -> Result<String, String> {
  let file = fs::File::open(zip_path).map_err(|e| format!("open {}: {e}", zip_path.display()))?;
  let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("This is not a zip: {e}"))?;
  let mut properties = None;
  let mut has_image = false;
  for i in 0..archive.len() {
    let mut entry = archive.by_index(i).map_err(|e| format!("zip entry: {e}"))?;
    let Some(name) = entry.enclosed_name() else {
      continue;
    };
    if name.components().count() > MAX_DEPTH {
      continue;
    }
    match name.file_name().and_then(|n| n.to_str()) {
      Some(installer::SOURCE_PROPERTIES) => {
        let mut text = String::new();
        entry
          .read_to_string(&mut text)
          .map_err(|e| format!("read source.properties: {e}"))?;
        properties = Some(parse_source_properties(&text));
      }
      Some("system.img") => has_image = true,
      _ => {}
    }
  }
  let properties =
    properties.ok_or("This zip is not a system image: it has no source.properties.")?;
  if !has_image {
    return Err("This zip is not a system image: it has no system.img.".to_string());
  }
  package_from_properties(&properties)
}

/// Install the image in `zip_path` under `sdk_path`. Returns its package path.
/// Reports on the same event as a download, so every list sees it land.
pub async fn install_local_image(
  app: Option<AppHandle>,
  sdk_path: &Path,
  zip_path: &Path,
) -> Result<String, String> {
  let zip = zip_path.to_path_buf();
  let package = tokio::task::spawn_blocking(move || inspect(&zip))
    .await
    .map_err(|e| format!("inspect task: {e}"))??;
  let cancel = installer::begin_install(&package);
  let result = unpack_into(app.clone(), sdk_path, zip_path, &package, cancel).await;
  installer::end_install(&package);
  let (phase, message) = match &result {
    Ok(()) => (
      InstallPhase::Done,
      "Installed from a local file".to_string(),
    ),
    Err(error) if installer::is_cancellation(error) => {
      (InstallPhase::Cancelled, "Install cancelled".to_string())
    }
    Err(error) => (InstallPhase::Failed, error.clone()),
  };
  emit(
    app.as_ref(),
    InstallProgress {
      package: package.clone(),
      phase,
      bytes: None,
      total: None,
      message,
    },
  );
  result.map(|()| package)
}

async fn unpack_into(
  app: Option<AppHandle>,
  sdk_path: &Path,
  zip_path: &Path,
  package: &str,
  cancel: CancellationToken,
) -> Result<(), String> {
  let target = installer::install_target_dir(sdk_path, package);
  let zip = zip_path.to_path_buf();
  let name = package.to_string();
  tokio::task::spawn_blocking(move || {
    unpack::extract_and_swap(&zip, &target, &cancel, &mut |done, total| {
      emit(
        app.as_ref(),
        InstallProgress {
          package: name.clone(),
          phase: InstallPhase::Extract,
          bytes: Some(done),
          total: Some(total),
          message: "Unpacking".to_string(),
        },
      );
    })
  })
  .await
  .map_err(|e| format!("unpack task: {e}"))?
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::sdk::unpack::tests::make_fake_zip;
  use tempfile::TempDir;

  fn props(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
      .iter()
      .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
      .collect()
  }

  #[test]
  fn the_package_comes_from_the_image_properties() {
    let base = props(&[
      ("AndroidVersion.ApiLevel", "36.1"),
      ("SystemImage.TagId", "google_apis"),
      ("SystemImage.Abi", "arm64-v8a"),
      ("AndroidVersion.ExtensionLevel", "19"),
      ("AndroidVersion.IsBaseSdk", "true"),
    ]);
    assert_eq!(
      package_from_properties(&base).expect("package"),
      "system-images;android-36.1;google_apis;arm64-v8a"
    );
    let extension = props(&[
      ("AndroidVersion.ApiLevel", "35"),
      ("SystemImage.TagId", "google_apis"),
      ("SystemImage.Abi", "x86_64"),
      ("AndroidVersion.ExtensionLevel", "15"),
      ("AndroidVersion.IsBaseSdk", "false"),
    ]);
    assert_eq!(
      package_from_properties(&extension).expect("package"),
      "system-images;android-35-ext15;google_apis;x86_64"
    );
    let named = props(&[("Pkg.Path", "system-images;android-34;default;x86_64")]);
    assert_eq!(
      package_from_properties(&named).expect("package"),
      "system-images;android-34;default;x86_64"
    );
    assert!(package_from_properties(&props(&[("SystemImage.Abi", "x86_64")])).is_err());
  }

  #[tokio::test]
  async fn a_local_image_lands_where_a_download_would() {
    let dir = TempDir::new().expect("tempdir");
    let zip = make_fake_zip(
      dir.path(),
      "arm64-v8a",
      &[
        (
          "source.properties",
          b"AndroidVersion.ApiLevel=36\nSystemImage.TagId=google_apis\nSystemImage.Abi=arm64-v8a\n",
        ),
        ("system.img", b"img"),
      ],
    );
    let sdk = dir.path().join("sdk");
    let package = install_local_image(None, &sdk, &zip)
      .await
      .expect("installed");
    assert_eq!(package, "system-images;android-36;google_apis;arm64-v8a");
    assert!(
      sdk
        .join("system-images/android-36/google_apis/arm64-v8a/system.img")
        .is_file()
    );
  }

  #[test]
  fn a_zip_without_an_image_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let zip = make_fake_zip(dir.path(), "emulator", &[("emulator", b"bin")]);
    assert!(
      inspect(&zip)
        .expect_err("not an image")
        .contains("source.properties")
    );
    let not_zip = dir.path().join("x.zip");
    fs::write(&not_zip, b"plain").expect("write");
    assert!(inspect(&not_zip).is_err());
  }
}
