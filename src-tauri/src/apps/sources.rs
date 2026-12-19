//! Turn the files of one drop into install sets.
//!
//! A drop can hold a bundle, one APK, an app's base and splits as loose files,
//! several unrelated apps, and files that are not apps at all. Each install
//! takes one set, so the drop is split first:
//!
//! - a bundle (`.apks`, `.xapk`, `.apkm`, `.zip`) is a set of its own;
//! - plain APKs are grouped by the package their manifest names, base first;
//! - an APK whose manifest cannot be read is a set of its own;
//! - anything else is listed as ignored, so the UI can say so.
//!
//! Without `aapt2` no manifest can be read. Then every plain APK goes into one
//! set and the device decides, which is what a manual `install-multiple` does.

use super::AppsError;
use super::apk::{self, ApkManifest, ContainerKind};
use super::install::read_manifests;
use std::path::{Path, PathBuf};

/// One install: a bundle, one APK, or a base and its splits.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct InstallSet {
  /// Host paths. For a split set the base is first.
  pub paths: Vec<String>,
  /// The package, when a manifest names it.
  pub package: Option<String>,
}

/// What a drop holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct SourcePlan {
  pub sets: Vec<InstallSet>,
  /// Files that are not APKs or APK bundles.
  pub ignored: Vec<String>,
}

/// Group the files. `manifests[i]` belongs to `plain[i]`. Pure.
///
/// `reader_available` is false when no APK manifest could be read at all; then
/// every plain APK goes into one set.
pub fn group_sources(
  bundles: Vec<String>,
  plain: Vec<String>,
  manifests: Vec<Option<ApkManifest>>,
  ignored: Vec<String>,
  reader_available: bool,
) -> SourcePlan {
  let mut sets: Vec<InstallSet> = bundles
    .into_iter()
    .map(|path| InstallSet {
      paths: vec![path],
      package: None,
    })
    .collect();

  if !reader_available {
    if !plain.is_empty() {
      sets.push(InstallSet {
        paths: plain,
        package: None,
      });
    }
    return SourcePlan { sets, ignored };
  }

  // Grouped in the order each package was first seen, so the result follows
  // the order of the drop.
  let mut groups: Vec<(String, Vec<(String, bool)>)> = Vec::new();
  for (path, manifest) in plain.into_iter().zip(manifests) {
    let Some(manifest) = manifest else {
      sets.push(InstallSet {
        paths: vec![path],
        package: None,
      });
      continue;
    };
    let Some(package) = manifest.package.clone() else {
      sets.push(InstallSet {
        paths: vec![path],
        package: None,
      });
      continue;
    };
    let split = manifest.is_split();
    match groups.iter_mut().find(|(name, _)| *name == package) {
      Some((_, members)) => members.push((path, split)),
      None => groups.push((package, vec![(path, split)])),
    }
  }
  for (package, mut members) in groups {
    members.sort_by_key(|(_, split)| *split);
    sets.push(InstallSet {
      paths: members.into_iter().map(|(path, _)| path).collect(),
      package: Some(package),
    });
  }
  SourcePlan { sets, ignored }
}

/// Read what each dropped file is and group the files into install sets.
pub async fn plan_sources(paths: &[String]) -> Result<SourcePlan, AppsError> {
  let mut bundles = Vec::new();
  let mut plain = Vec::new();
  let mut ignored = Vec::new();
  for path in paths {
    let name = Path::new(path)
      .file_name()
      .map(|n| n.to_string_lossy().into_owned())
      .unwrap_or_default();
    let is_file = std::fs::metadata(path).is_ok_and(|meta| meta.is_file());
    match apk::classify_container(&name) {
      _ if !is_file => ignored.push(path.clone()),
      ContainerKind::Unsupported => ignored.push(path.clone()),
      ContainerKind::Apk => plain.push(path.clone()),
      _ => bundles.push(path.clone()),
    }
  }
  if plain.len() < 2 {
    // Nothing to group: one APK is a set by itself.
    return Ok(group_sources(
      bundles,
      plain.clone(),
      vec![None; plain.len()],
      ignored,
      false,
    ));
  }
  let sdk = crate::sdk::detect_sdk();
  let reader = sdk.as_deref().and_then(apk::find_manifest_reader);
  let available = reader.is_some();
  let files: Vec<PathBuf> = plain.iter().map(PathBuf::from).collect();
  let manifests = read_manifests(&reader, &files)
    .await
    .into_iter()
    .map(Result::ok)
    .collect();
  Ok(group_sources(bundles, plain, manifests, ignored, available))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn manifest(package: &str, split: Option<&str>) -> Option<ApkManifest> {
    Some(ApkManifest {
      package: Some(package.to_string()),
      split: split.map(str::to_string),
      ..ApkManifest::default()
    })
  }

  fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_string()).collect()
  }

  #[test]
  fn loose_splits_join_their_base_and_the_base_goes_first() {
    let plan = group_sources(
      Vec::new(),
      strings(&["/d/arm.apk", "/d/base.apk", "/d/en.apk"]),
      vec![
        manifest("com.a", Some("config.arm64_v8a")),
        manifest("com.a", None),
        manifest("com.a", Some("config.en")),
      ],
      Vec::new(),
      true,
    );
    assert_eq!(plan.sets.len(), 1);
    assert_eq!(plan.sets[0].paths[0], "/d/base.apk");
    assert_eq!(plan.sets[0].paths.len(), 3);
    assert_eq!(plan.sets[0].package.as_deref(), Some("com.a"));
  }

  #[test]
  fn two_apps_become_two_sets_and_a_bundle_stays_alone() {
    let plan = group_sources(
      strings(&["/d/c.apks"]),
      strings(&["/d/a.apk", "/d/b.apk"]),
      vec![manifest("com.a", None), manifest("com.b", None)],
      strings(&["/d/notes.txt"]),
      true,
    );
    let paths: Vec<Vec<String>> = plan.sets.iter().map(|set| set.paths.clone()).collect();
    assert_eq!(
      paths,
      vec![
        strings(&["/d/c.apks"]),
        strings(&["/d/a.apk"]),
        strings(&["/d/b.apk"])
      ]
    );
    assert_eq!(plan.ignored, strings(&["/d/notes.txt"]));
  }

  #[test]
  fn an_unreadable_apk_is_installed_on_its_own() {
    let plan = group_sources(
      Vec::new(),
      strings(&["/d/a.apk", "/d/broken.apk"]),
      vec![manifest("com.a", None), None],
      Vec::new(),
      true,
    );
    assert_eq!(plan.sets.len(), 2);
    assert_eq!(plan.sets[0].paths, strings(&["/d/broken.apk"]));
    assert_eq!(plan.sets[1].paths, strings(&["/d/a.apk"]));
  }

  /// Without aapt2 nothing can be grouped, so the plain APKs go as one set and
  /// the device judges them.
  #[test]
  fn without_a_manifest_reader_every_plain_apk_is_one_set() {
    let plan = group_sources(
      Vec::new(),
      strings(&["/d/a.apk", "/d/b.apk"]),
      vec![None, None],
      Vec::new(),
      false,
    );
    assert_eq!(plan.sets.len(), 1);
    assert_eq!(plan.sets[0].paths.len(), 2);
  }

  #[tokio::test]
  async fn files_that_are_not_apps_are_reported_as_ignored() {
    let dir = tempfile::tempdir().expect("tempdir");
    let notes = dir.path().join("notes.txt");
    std::fs::write(&notes, b"x").expect("write");
    let apk = dir.path().join("app.apk");
    std::fs::write(&apk, b"x").expect("write");
    let missing = dir.path().join("gone.apk").display().to_string();
    let plan = plan_sources(&[
      notes.display().to_string(),
      apk.display().to_string(),
      missing.clone(),
    ])
    .await
    .expect("plan");
    assert_eq!(plan.sets.len(), 1);
    assert_eq!(plan.sets[0].paths, vec![apk.display().to_string()]);
    assert_eq!(
      plan.ignored,
      vec![notes.display().to_string(), missing],
      "a file that is gone cannot be installed either"
    );
  }
}
