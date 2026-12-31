//! Which files take part, and which names each side can store.

use unicode_normalization::UnicodeNormalization;

/// EmuFleet's own folder inside the shared one, in Android. It holds the mark
/// of the last common state and the files that are on their way.
pub const OWN_DIR: &str = ".emufleet";
/// Made in Android again and again until the watch there reports it.
pub const WATCH_PROOF: &str = ".emufleet-watch";
/// Start of the name of a file that is on its way to the computer.
pub const PART_PREFIX: &str = ".emufleet-";

/// The longest file name of Android's file system, in bytes.
const ANDROID_NAME_BYTES: usize = 255;

/// Files that a file manager makes for itself.
const JUNK: &[&str] = &[
  ".ds_store",
  "thumbs.db",
  "ehthumbs.db",
  "desktop.ini",
  "icon\r",
  "$recycle.bin",
  "system volume information",
  "lost+found",
];

/// Endings of files that a browser or another program is still writing.
const UNFINISHED: &[&str] = &[
  ".crdownload",
  ".part",
  ".partial",
  ".download",
  ".opdownload",
  ".tmp",
];

/// A file that a file manager makes for itself. It does not keep a folder
/// alive that is otherwise empty.
pub fn is_junk(name: &str) -> bool {
  JUNK.contains(&name.to_lowercase().as_str())
}

/// Stays where it is: hidden, made by a file manager, or not finished.
pub fn stays_out(name: &str) -> bool {
  let lower = name.to_lowercase();
  name.starts_with('.')
    || name.starts_with("~$")
    || is_junk(name)
    || UNFINISHED.iter().any(|end| lower.ends_with(end))
}

/// One path on both sides. `/sdcard` ignores the case of a name, and so do
/// macOS and Windows. A Mac can also store the letters of a name decomposed.
pub fn key(rel: &str) -> String {
  rel.nfc().collect::<String>().to_lowercase()
}

/// Android's shared storage takes this name.
pub fn android_stores(name: &str) -> bool {
  name.len() <= ANDROID_NAME_BYTES
    && !name
      .chars()
      .any(|c| c.is_control() || matches!(c, '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|'))
}

/// A computer with this system takes this name.
pub fn computer_stores(name: &str, windows: bool) -> bool {
  if name.contains(['/', '\0']) || name.chars().any(char::is_control) {
    return false;
  }
  if !windows {
    return name.len() <= ANDROID_NAME_BYTES;
  }
  let stem = name.split('.').next().unwrap_or(name).trim_end();
  let device = matches!(
    stem.to_ascii_uppercase().as_str(),
    "CON" | "PRN" | "AUX" | "NUL"
  ) || (stem.len() == 4
    && stem.is_char_boundary(3)
    && matches!(stem[..3].to_ascii_uppercase().as_str(), "COM" | "LPT")
    && stem.ends_with(|c: char| ('1'..='9').contains(&c)));
  !device
    && !name.ends_with(['.', ' '])
    && name.encode_utf16().count() <= 255
    && !name.contains(['"', '*', ':', '<', '>', '?', '\\', '|'])
}

/// The name of the version that lost, beside the one that won: `Plan.txt`
/// becomes `Plan (from Android).txt`. `taken` says which paths exist.
pub fn beside(rel: &str, from: Side, taken: impl Fn(&str) -> bool) -> String {
  let (dir, name) = match rel.rsplit_once('/') {
    Some((dir, name)) => (format!("{dir}/"), name),
    None => (String::new(), rel),
  };
  let (stem, end) = match name.rfind('.') {
    Some(at) if at > 0 => name.split_at(at),
    _ => (name, ""),
  };
  let from = match from {
    Side::Android => "from Android",
    Side::Computer => "from computer",
  };
  let name = |count: usize| {
    let note = if count < 2 {
      format!(" ({from})")
    } else {
      format!(" ({from} {count})")
    };
    let room = ANDROID_NAME_BYTES.saturating_sub(note.len() + end.len());
    let mut cut = stem.len().min(room);
    while !stem.is_char_boundary(cut) {
      cut -= 1;
    }
    format!("{dir}{}{note}{end}", &stem[..cut])
  };
  (1..)
    .map(name)
    .find(|candidate| !taken(candidate))
    .unwrap_or_else(|| rel.to_string())
}

/// Where a version of a file came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
  Computer,
  Android,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn hidden_unfinished_and_file_manager_files_stay_out() {
    for name in [
      ".hidden",
      ".DS_Store",
      "Thumbs.db",
      "desktop.ini",
      "film.mp4.crdownload",
      "Setup.PART",
      "~$Report.docx",
      ".emufleet-1.part",
    ] {
      assert!(stays_out(name), "{name}");
    }
    for name in ["photo.jpg", "part", "a.partition", "~notes.txt", "download"] {
      assert!(!stays_out(name), "{name}");
    }
  }

  #[test]
  fn case_and_composition_do_not_make_two_files() {
    assert_eq!(key("Fotos/\u{dc}ber.JPG"), key("fotos/U\u{308}ber.jpg"));
    assert_ne!(key("a.txt"), key("b.txt"));
  }

  #[test]
  fn android_refuses_what_its_storage_refuses() {
    for name in ["a:b", "what?.txt", "a*b", "a\"b", "a|b", "a\\b", "a\nb"] {
      assert!(!android_stores(name), "{name}");
    }
    assert!(!android_stores(&"\u{4e2d}".repeat(86)));
    for name in ["\u{fc} \u{e9}.txt", "\u{1f600} x.txt", "it's.txt", "a b"] {
      assert!(android_stores(name), "{name}");
    }
  }

  #[test]
  fn windows_refuses_device_names_and_trailing_dots() {
    for name in ["CON", "nul.txt", "Com1", "end.", "end ", "a:b"] {
      assert!(!computer_stores(name, true), "{name}");
    }
    for name in ["CON", "end.", "a:b"] {
      assert!(computer_stores(name, false), "{name}");
    }
    assert!(computer_stores("Console.txt", true));
    assert!(computer_stores("com\u{e9}", true));
  }

  #[test]
  fn the_losing_version_has_a_free_name_that_says_where_it_is_from() {
    assert_eq!(
      beside("a/Plan.v2.txt", Side::Android, |_| false),
      "a/Plan.v2 (from Android).txt"
    );
    assert_eq!(
      beside("Plan", Side::Computer, |name| name
        == "Plan (from computer)"),
      "Plan (from computer 2)"
    );
    let long = format!("{}.txt", "\u{fc}".repeat(125));
    assert!(beside(&long, Side::Android, |_| false).len() <= ANDROID_NAME_BYTES);
  }
}
