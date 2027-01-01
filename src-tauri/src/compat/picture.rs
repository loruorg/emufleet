//! Pictures of apps: their names, their folder and what is in a PNG.

use super::model::Failure;
use base64::Engine as _;
use std::path::{Path, PathBuf};

/// The longest part of an app's name in the name of a file.
const MAX_NAME: usize = 48;
const PNG_START: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The folder where a person looks for pictures. A computer without one gets
/// it in the data of EmuFleet.
pub fn default_folder() -> PathBuf {
  dirs::picture_dir().map_or_else(
    || crate::paths::config_dir().join("screenshots"),
    |pictures| pictures.join("EmuFleet"),
  )
}

/// A name as a part of a file name: letters, digits, `_` and `-`. Pure.
fn slug(name: &str) -> String {
  let words = name
    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
    .filter(|word| !word.is_empty());
  let joined = words.collect::<Vec<_>>().join("-");
  let short: String = joined.trim_matches('-').chars().take(MAX_NAME).collect();
  match short.trim_matches('-') {
    "" => "app".to_string(),
    slug => slug.to_string(),
  }
}

/// A path in `folder` that `is_taken` does not know. Pure.
fn free_path(folder: &Path, stem: &str, is_taken: impl Fn(&Path) -> bool) -> PathBuf {
  let numbered = (2..).map(|number| format!("{stem}-{number}.png"));
  std::iter::once(format!("{stem}.png"))
    .chain(numbered)
    .map(|name| folder.join(name))
    .find(|path| !is_taken(path))
    .unwrap_or_else(|| folder.join(format!("{stem}.png")))
}

/// Save a picture of the app `name` in a folder. It never replaces a file.
pub fn save(folder: &Path, name: &str, png: &[u8]) -> Result<PathBuf, Failure> {
  let failed = |path: &Path, error| Failure::io("save the picture", path, &error);
  std::fs::create_dir_all(folder).map_err(|error| failed(folder, error))?;
  let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
  let path = free_path(folder, &format!("{}-{stamp}", slug(name)), Path::exists);
  std::fs::write(&path, png).map_err(|error| failed(&path, error))?;
  Ok(path)
}

/// Width and height from the header of a PNG.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
  let header = png.strip_prefix(PNG_START)?.strip_prefix(&[0, 0, 0, 13])?;
  let header = header.strip_prefix(b"IHDR")?;
  let number = |at: usize| Some(u32::from_be_bytes(header.get(at..at + 4)?.try_into().ok()?));
  Some((number(0)?, number(4)?)).filter(|(width, height)| *width > 0 && *height > 0)
}

pub fn png_data_url(png: &[u8]) -> String {
  let text = base64::engine::general_purpose::STANDARD.encode(png);
  format!("data:image/png;base64,{text}")
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_name_is_safe_in_a_path() {
    assert_eq!(slug("My Notes (work)"), "My-Notes-work");
    assert_eq!(slug("a/../../b"), "a-b");
    assert_eq!(slug("..."), "app");
    assert_eq!(slug("\u{65e5}\u{672c}"), "app");
    assert!(slug(&"long ".repeat(40)).len() <= MAX_NAME);
  }

  #[test]
  fn a_picture_never_replaces_another() {
    let folder = tempfile::tempdir().expect("folder");
    let first = save(folder.path(), "Notes", b"one").expect("first");
    let second = save(folder.path(), "Notes", b"two").expect("second");
    assert_ne!(first, second);
    assert_eq!(std::fs::read(&first).expect("read"), b"one");
    let taken = [folder.path().join("a.png"), folder.path().join("a-2.png")];
    let free = free_path(folder.path(), "a", |path| taken.iter().any(|t| t == path));
    assert_eq!(free, folder.path().join("a-3.png"));
  }

  #[test]
  fn the_size_is_in_the_header() {
    let png = |width: u32, height: u32| {
      let mut bytes = PNG_START.to_vec();
      bytes.extend([0, 0, 0, 13]);
      bytes.extend(b"IHDR");
      bytes.extend(width.to_be_bytes());
      bytes.extend(height.to_be_bytes());
      bytes
    };
    assert_eq!(png_size(&png(1080, 2424)), Some((1080, 2424)));
    assert_eq!(png_size(&png(0, 2424)), None);
    assert_eq!(png_size(b"no picture"), None);
    assert_eq!(png_size(PNG_START), None);
    assert_eq!(png_data_url(b"abc"), "data:image/png;base64,YWJj");
  }
}
