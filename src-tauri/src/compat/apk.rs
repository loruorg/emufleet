//! What an APK is, read from the file itself.
//!
//! This works before setup, so a person can add an app at once. Only its
//! icon needs BareAPK. `AndroidManifest.xml` and `resources.arsc` are read
//! with the parsers of [`crate::apps::label`].

use super::model::{Failure, FailureKind, Plan};
use crate::apps::install::Staging;
use crate::apps::label::manifest::{self, Identity, Label};
use crate::apps::label::{label_of, table};
use std::fs::File;
use std::io::{self, Read, Seek};
use std::path::{Path, PathBuf};
use zip::ZipArchive;

const MANIFEST: &str = "AndroidManifest.xml";
const TABLE: &str = "resources.arsc";
/// A larger one is no real one, or does not fit in memory.
const MAX_MANIFEST_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TABLE_BYTES: u64 = 128 * 1024 * 1024;
/// APKs in an archive that are looked at to find the base, and what all of
/// them together may have.
const MAX_LOOKS: usize = 20;
const MAX_UNPACKED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// What the library keeps about an app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
  pub package: String,
  pub label: String,
  pub version: String,
  pub version_code: i64,
  /// A PNG.
  pub icon: Option<Vec<u8>>,
  /// `None` when nobody could look at the signature.
  pub maker: Option<Maker>,
  /// The processor types that it has machine code for. `None` when nobody
  /// could look.
  pub abis: Option<Vec<String>>,
}

/// Who signed an app: SHA-256 of the certificates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Maker {
  /// Empty without a valid signature.
  pub signers: Vec<String>,
  /// Certificates that the maker used before.
  pub lineage: Vec<String>,
}

impl Maker {
  /// The rule of Android: the same certificates, or an old one that the maker
  /// names. An app without a valid signature replaces nothing.
  pub fn may_replace(&self, old: &[String]) -> bool {
    let is_same = self.signers.len() == old.len() && old.iter().all(|s| self.signers.contains(s));
    let is_next = old.iter().all(|s| self.lineage.contains(s));
    !self.signers.is_empty() && !old.is_empty() && (is_same || is_next)
  }
}

/// What one file of a drop is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Kind {
  /// One APK: its manifest, and its label and version for people.
  Apk {
    identity: Identity,
    label: Option<String>,
    version: Option<String>,
  },
  /// An archive with these APKs, the likely base first.
  Archive(Vec<String>),
  NoApp,
}

fn entry(archive: &mut ZipArchive<impl Read + Seek>, name: &str, most: u64) -> Option<Vec<u8>> {
  let entry = archive.by_name(name).ok()?;
  if entry.size() > most {
    return None;
  }
  let mut bytes = Vec::with_capacity(usize::try_from(entry.size()).ok()?);
  entry.take(most).read_to_end(&mut bytes).ok()?;
  Some(bytes)
}

fn look(archive: &mut ZipArchive<impl Read + Seek>) -> Kind {
  if let Some(bytes) = entry(archive, MANIFEST, MAX_MANIFEST_BYTES) {
    let Some(identity) = manifest::identity(&bytes) else {
      return Kind::NoApp;
    };
    let strings = entry(archive, TABLE, MAX_TABLE_BYTES);
    let version = match &identity.version_name {
      Some(Label::Text(text)) => Some(text.clone()),
      Some(Label::Reference(id)) => strings.as_deref().and_then(|t| table::string(t, *id)),
      None => None,
    };
    let label = label_of(&bytes, strings.as_deref());
    return Kind::Apk {
      identity,
      label,
      version,
    };
  }
  let mut apks: Vec<String> = archive
    .file_names()
    // A name that is no text belongs to no APK.
    .filter_map(|name| name.ok().map(|name| name.into_owned()))
    .filter(|name| name.to_ascii_lowercase().ends_with(".apk"))
    .collect();
  if apks.is_empty() {
    return Kind::NoApp;
  }
  // An archive for several stores also has whole APKs for old devices.
  if apks.iter().any(|name| name.starts_with("splits/")) {
    apks.retain(|name| name.starts_with("splits/"));
  }
  let is_base = |name: &str| {
    let leaf = name.rsplit('/').next().unwrap_or(name);
    leaf.starts_with("base") && !leaf.contains("config")
  };
  // The base is most often the largest APK, and named `base` or as the package.
  apks.sort_by_key(|name| {
    (
      !is_base(name),
      name.contains("config") || name.contains("split_"),
    )
  });
  Kind::Archive(apks)
}

/// The base APK inside an archive. Each APK is unpacked to a file, never to
/// the memory, and an archive that is full of junk ends soon.
fn base_of(archive: &mut ZipArchive<File>, apks: &[String]) -> Result<Kind, Failure> {
  let staging = Staging::create().map_err(|error| Failure::other(error.to_string()))?;
  let file = staging.path.join("inner.apk");
  let mut left = MAX_UNPACKED_BYTES;
  for name in apks.iter().take(MAX_LOOKS) {
    let Ok(inner) = archive.by_name(name) else {
      continue;
    };
    let copied = File::create(&file)
      .and_then(|mut out| io::copy(&mut inner.take(left), &mut out))
      .map_err(|error| Failure::io("unpack the app", &file, &error))?;
    left -= copied;
    if left == 0 {
      break;
    }
    let Some(mut inner) = open(&file) else {
      continue;
    };
    let kind = look(&mut inner);
    if matches!(&kind, Kind::Apk { identity, .. } if identity.split.is_none()) {
      return Ok(kind);
    }
  }
  Ok(Kind::NoApp)
}

fn open(path: &Path) -> Option<ZipArchive<File>> {
  ZipArchive::new(File::open(path).ok()?).ok()
}

fn not_an_app(path: &Path) -> Failure {
  Failure::new(
    FailureKind::NotAnApp,
    format!("{} is not an Android app.", file_name(path)),
  )
}

pub fn file_name(path: &Path) -> String {
  path
    .file_name()
    .unwrap_or(path.as_os_str())
    .to_string_lossy()
    .into_owned()
}

/// Read an app: an APK, a base with its splits, or an archive with them.
pub fn read(files: &[PathBuf]) -> Result<Facts, Failure> {
  let mut base: Option<Facts> = None;
  let mut package: Option<(String, &Path)> = None;
  for path in files {
    let mut archive = open(path).ok_or_else(|| not_an_app(path))?;
    let kind = match look(&mut archive) {
      Kind::Archive(apks) => base_of(&mut archive, &apks)?,
      other => other,
    };
    let Kind::Apk {
      identity,
      label,
      version,
    } = kind
    else {
      return Err(not_an_app(path));
    };
    match &package {
      Some((known, first)) if *known != identity.package => {
        return Err(Failure::new(
          FailureKind::NotAnApp,
          format!(
            "{} and {} belong to different apps. Add them one at a time.",
            file_name(first),
            file_name(path)
          ),
        ));
      }
      Some(_) => {}
      None => package = Some((identity.package.clone(), path)),
    }
    if identity.split.is_none() {
      base = Some(Facts {
        label: label.unwrap_or_else(|| named_after(path, &identity.package)),
        version: version.unwrap_or_else(|| identity.version_code.to_string()),
        version_code: identity.version_code,
        package: identity.package,
        icon: None,
        maker: None,
        abis: None,
      });
    }
  }
  base.ok_or_else(|| {
    Failure::new(
      FailureKind::NotAnApp,
      "This is only a part of an app. Add the main APK together with it.",
    )
  })
}

/// A name for an app that has none that can be read here.
fn named_after(path: &Path, package: &str) -> String {
  path
    .file_stem()
    .map(|stem| stem.to_string_lossy().trim().to_string())
    .filter(|stem| !stem.is_empty())
    .unwrap_or_else(|| package.to_string())
}

/// Sort the files of one drop into apps. An archive is an app of its own, and
/// splits go to the base of their package.
pub fn plan(paths: Vec<String>) -> Plan {
  let mut plan = Plan::default();
  // The package of each app that loose splits can join, by its place.
  let mut open_apps: Vec<(String, bool, usize)> = Vec::new();
  for path in paths {
    let kind = match open(Path::new(&path)) {
      Some(mut archive) => look(&mut archive),
      None => Kind::NoApp,
    };
    let identity = match kind {
      Kind::NoApp => {
        plan.ignored.push(path);
        continue;
      }
      Kind::Archive(_) => {
        plan.apps.push(vec![path]);
        continue;
      }
      Kind::Apk { identity, .. } => identity,
    };
    let is_base = identity.split.is_none();
    let known = open_apps
      .iter_mut()
      .find(|(package, has_base, _)| *package == identity.package && !(is_base && *has_base));
    match known {
      Some((_, has_base, place)) => {
        if is_base {
          *has_base = true;
          plan.apps[*place].insert(0, path);
        } else {
          plan.apps[*place].push(path);
        }
      }
      None => {
        open_apps.push((identity.package, is_base, plan.apps.len()));
        plan.apps.push(vec![path]);
      }
    }
  }
  plan
}

#[cfg(test)]
pub mod testing {
  use std::io::Write;
  use std::path::{Path, PathBuf};
  use zip::write::SimpleFileOptions;

  pub const MANIFEST: &[u8] = include_bytes!("../apps/label/fixtures/reference.axml");
  pub const TABLE: &[u8] = include_bytes!("../apps/label/fixtures/plain.arsc");

  pub fn zip(path: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
    let mut out = zip::ZipWriter::new(std::fs::File::create(path).expect("create"));
    for (name, bytes) in entries {
      out
        .start_file(*name, SimpleFileOptions::default())
        .expect("entry");
      out.write_all(bytes).expect("write");
    }
    out.finish().expect("finish");
    path.to_path_buf()
  }

  /// A real manifest and table, without code.
  pub fn apk(path: &Path) -> PathBuf {
    zip(
      path,
      &[("AndroidManifest.xml", MANIFEST), ("resources.arsc", TABLE)],
    )
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn an_apk_and_an_archive_with_it_say_the_same() {
    let folder = tempfile::tempdir().expect("folder");
    let apk = testing::apk(&folder.path().join("a.apk"));
    let facts = read(std::slice::from_ref(&apk)).expect("facts");
    assert_eq!(facts.label, "Label Probe");
    assert!(facts.package.contains('.'));

    let inner = std::fs::read(&apk).expect("read");
    let archive = testing::zip(
      &folder.path().join("a.apks"),
      &[("toc.pb", b"x"), ("splits/base-master.apk", &inner)],
    );
    assert_eq!(read(&[archive]).expect("archive"), facts);
  }

  #[test]
  fn a_file_that_is_no_app_is_named() {
    let folder = tempfile::tempdir().expect("folder");
    let text = folder.path().join("letter.apk");
    std::fs::write(&text, "Dear all").expect("write");
    let other = testing::zip(&folder.path().join("photos.zip"), &[("a.jpg", b"x")]);
    for path in [&text, &other] {
      let failure = read(std::slice::from_ref(path)).expect_err("no app");
      assert_eq!(failure.kind, FailureKind::NotAnApp);
      assert!(failure.message.contains(&file_name(path)), "{failure}");
    }
  }

  #[test]
  fn a_drop_is_sorted_into_apps() {
    let folder = tempfile::tempdir().expect("folder");
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    let first = text(testing::apk(&folder.path().join("1.apk")));
    let second = text(testing::apk(&folder.path().join("2.apk")));
    let inner = std::fs::read(&first).expect("read");
    let archive = text(testing::zip(
      &folder.path().join("a.xapk"),
      &[("base.apk", &inner)],
    ));
    let photo = text(folder.path().join("a.jpg"));
    std::fs::write(&photo, "x").expect("write");
    let missing = text(folder.path().join("gone.apk"));
    let plan = plan(vec![
      first.clone(),
      photo.clone(),
      archive.clone(),
      second.clone(),
      missing.clone(),
    ]);
    // Two bases of one package are two versions, not parts of one app.
    assert_eq!(plan.apps, [vec![first], vec![archive], vec![second]]);
    assert_eq!(plan.ignored, [photo, missing]);
  }

  #[test]
  fn only_the_maker_of_an_app_may_replace_it() {
    let maker = |signers: &[&str], lineage: &[&str]| Maker {
      signers: signers.iter().map(|s| s.to_string()).collect(),
      lineage: lineage.iter().map(|s| s.to_string()).collect(),
    };
    let old = |signers: &[&str]| -> Vec<String> { signers.iter().map(|s| s.to_string()).collect() };
    assert!(maker(&["a"], &[]).may_replace(&old(&["a"])));
    assert!(maker(&["a", "b"], &[]).may_replace(&old(&["b", "a"])));
    assert!(maker(&["b"], &["a"]).may_replace(&old(&["a"])));
    assert!(!maker(&["b"], &[]).may_replace(&old(&["a"])));
    assert!(!maker(&["a"], &[]).may_replace(&old(&["a", "b"])));
    assert!(!maker(&["b"], &["a"]).may_replace(&old(&["a", "c"])));
    assert!(!maker(&[], &[]).may_replace(&old(&["a"])));
    assert!(!maker(&[], &[]).may_replace(&[]));
  }
}
