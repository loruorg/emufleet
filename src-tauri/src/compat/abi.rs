//! Processor types: which libraries an app needs that are not there.
//!
//! The Android files always have those of [`FIRST`]. The others are one more
//! download each, and an app needs one type of those that it was made for.

/// Comes with the Android files.
pub const FIRST: &str = "arm64-v8a";
const ARM_32: &str = "armeabi-v7a";
/// An older name for the same.
const ARM_32_OLD: &str = "armeabi";

/// The types that phones have, in their order.
const OFFERED: [&str; 2] = [FIRST, ARM_32];

/// The type with this name, when there are libraries for it.
pub fn offered(name: &str) -> Option<&'static str> {
  let name = if name == ARM_32_OLD { ARM_32 } else { name };
  OFFERED.into_iter().find(|known| *known == name)
}

/// True when a phone with a processor for `phone` runs an app with machine code
/// for `app`. An app without any runs on each phone.
pub fn runs_on(app: &[String], phone: &[&str]) -> bool {
  let now = |name: &str| if name == ARM_32_OLD { ARM_32 } else { name }.to_string();
  app.is_empty() || app.iter().any(|abi| phone.contains(&now(abi).as_str()))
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
    assert_eq!(need(&["armeabi-v7a", "x86_64"]), Some("armeabi-v7a"));
    assert_eq!(need(&["armeabi", "x86"]), Some("armeabi-v7a"));
    // No phone has one of these.
    assert_eq!(need(&["x86_64", "mips"]), None);

    let more = names(&[FIRST, "armeabi-v7a"]);
    assert_eq!(missing(&names(&["armeabi"]), &more), None);
  }

  #[test]
  fn an_app_fits_a_phone_with_one_of_its_types() {
    let new_phone = [FIRST];
    let old_phone = [FIRST, ARM_32];
    assert!(runs_on(&[], &new_phone));
    assert!(runs_on(&names(&["x86", FIRST]), &new_phone));
    assert!(!runs_on(&names(&[ARM_32]), &new_phone));
    assert!(runs_on(&names(&[ARM_32_OLD]), &old_phone));
    assert!(!runs_on(&names(&["x86_64"]), &old_phone));
  }

  #[test]
  fn only_types_with_libraries_can_be_asked_for() {
    assert_eq!(offered("armeabi"), Some("armeabi-v7a"));
    assert_eq!(offered("x86_64"), None);
  }
}
