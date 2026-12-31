//! Processor types: which libraries an app needs that are not there.
//!
//! The Android files always have those of [`FIRST`]. The others are one more
//! download each, and an app needs one type of those that it was made for.

/// Comes with the Android files.
pub const FIRST: &str = "arm64-v8a";
const ARM_32: &str = "armeabi-v7a";
/// An older name for the same.
const ARM_32_OLD: &str = "armeabi";
const X86_64: &str = "x86_64";

/// The types that apps can run with, the fastest first. On Linux a processor
/// of this type runs its code as it is.
const OFFERED: [&str; 3] = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
  [X86_64, FIRST, ARM_32]
} else {
  [FIRST, ARM_32, X86_64]
};

/// The type with this name, when there are libraries for it.
pub fn offered(name: &str) -> Option<&'static str> {
  let name = if name == ARM_32_OLD { ARM_32 } else { name };
  OFFERED.into_iter().find(|known| *known == name)
}

/// The type to get for an app with machine code for `has`, while the files
/// have `there`. `None` when it can open, and when nothing could help it.
pub fn missing(has: &[String], there: &[String]) -> Option<&'static str> {
  let mut wanted = has.iter().filter_map(|name| offered(name)).peekable();
  wanted.peek()?;
  let wanted: Vec<&str> = wanted.collect();
  if wanted
    .iter()
    .any(|abi| there.iter().any(|known| known == abi))
  {
    return None;
  }
  OFFERED.into_iter().find(|abi| wanted.contains(abi))
}

#[cfg(test)]
mod tests {
  use super::*;

  fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|name| (*name).to_string()).collect()
  }

  #[test]
  fn an_app_gets_one_type_only_when_none_of_its_own_is_there() {
    let first = names(&[FIRST]);
    let need = |has: &[&str]| missing(&names(has), &first);
    assert_eq!(need(&[]), None);
    assert_eq!(need(&["arm64-v8a", "x86_64"]), None);
    assert_eq!(need(&["x86_64"]), Some("x86_64"));
    assert_eq!(need(&["armeabi-v7a"]), Some("armeabi-v7a"));
    assert_eq!(need(&["armeabi", "x86"]), Some("armeabi-v7a"));
    assert_eq!(need(&["x86", "mips"]), None);
    assert!(need(&["armeabi-v7a", "x86_64"]).is_some());

    let more = names(&[FIRST, "armeabi-v7a"]);
    assert_eq!(missing(&names(&["armeabi"]), &more), None);
    assert_eq!(missing(&names(&["armeabi-v7a", "x86_64"]), &more), None);
    assert_eq!(missing(&names(&["x86_64"]), &more), Some("x86_64"));
  }

  #[test]
  fn only_types_with_libraries_can_be_asked_for() {
    assert_eq!(offered("x86_64"), Some("x86_64"));
    assert_eq!(offered("armeabi"), Some("armeabi-v7a"));
    assert_eq!(offered("mips"), None);
  }
}
