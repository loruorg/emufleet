//! Which folder of this computer an emulator or an app may have.

use super::host;
use std::path::Path;

/// The folder as it is stored, or why it cannot be one.
pub fn check(path: &Path) -> Result<String, String> {
  let name = path
    .file_name()
    .map(|name| name.to_string_lossy().into_owned())
    .unwrap_or_default();
  if !path.is_absolute() {
    return Err("The folder needs a full path.".to_string());
  }
  let real = path
    .canonicalize()
    .map_err(|_| format!("{name} is not there."))?;
  if !real.is_dir() {
    return Err(format!("{name} is not a folder."));
  }
  if real.parent().is_none() {
    return Err("A whole disk cannot be the folder. Choose a folder on it.".to_string());
  }
  let home = dirs::home_dir().and_then(|home| home.canonicalize().ok());
  if home.is_some_and(|home| home.starts_with(&real)) {
    return Err(format!(
      "{name} has the settings and keys of your programs. Choose a folder in it."
    ));
  }
  for own in [crate::paths::config_dir(), crate::paths::cache_dir()] {
    let own = own.canonicalize().unwrap_or(own);
    if own.starts_with(&real) || real.starts_with(&own) {
      return Err(format!(
        "EmuFleet keeps its own files in {name}. Choose another folder."
      ));
    }
  }
  host::identity(&real).map_err(|_| format!("{name} cannot be read."))?;
  path
    .to_str()
    .map(|path| path.trim_end_matches(['/', '\\']).to_string())
    .ok_or_else(|| format!("The path of {name} has letters that EmuFleet cannot store."))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_a_real_folder_can_be_the_folder() {
    let root = tempfile::tempdir().expect("root");
    let file = root.path().join("a.txt");
    std::fs::write(&file, "a").expect("write");
    assert!(check(&file).is_err());
    assert!(check(&root.path().join("missing")).is_err());
    assert!(check(Path::new("relative")).is_err());
    #[cfg(unix)]
    assert!(check(Path::new("/")).is_err());
    let kept = check(&root.path().join("")).expect("folder");
    assert_eq!(kept, root.path().to_string_lossy());
  }

  #[test]
  fn the_home_folder_and_what_is_above_it_cannot_be_the_folder() {
    let Some(home) = dirs::home_dir().filter(|home| home.is_dir()) else {
      return;
    };
    assert!(check(&home).is_err());
    assert!(home.parent().is_none_or(|above| check(above).is_err()));
  }
}
