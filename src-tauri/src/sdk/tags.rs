//! System-image tag table: which `sys-img/<dir>/sys-img2-3.xml` manifest
//! actually serves a given package-path tag.
//!
//! A system-image package id looks like
//! `system-images;android-34;google_apis_ps16k;arm64-v8a`. The third segment is
//! the *path tag*. Deriving the manifest URL from that segment directly is
//! wrong for six of the tags Google publishes, because several tags are served
//! from a sibling directory:
//!
//! ```text
//! sys-img/android/sys-img2-3.xml               -> default
//! sys-img/google_apis/sys-img2-3.xml           -> google_apis, google_apis_ps16k
//! sys-img/google_apis_playstore/…              -> google_apis_playstore, …_ps16k
//! sys-img/android-wear/…                       -> android-wear, android-wear-signed
//! sys-img/google-tv/…                          -> google-tv, google-tv-ps16k, google-xr
//! sys-img/android-automotive/…                 -> android-automotive, …-playstore
//! ```
//!
//! Every entry below was verified live against
//! `https://dl.google.com/android/repository/` on 2026-08-29: each
//! [`manifest_dir`](SysImgTag::manifest_dir) returns HTTP 200, and each
//! [`path_tag`](SysImgTag::path_tag) was found as the third `;` segment of a
//! `<remotePackage path="system-images;…">` inside that manifest.
//!
//! `google_apis_atd` is deliberately absent: it is a permanent 404 in every
//! directory and only ever cost a wasted request plus a warning line on each
//! refresh.

/// Base URL every repository artifact is resolved against.
pub const REPOSITORY_BASE: &str = "https://dl.google.com/android/repository/";

/// One system-image tag and the manifest directory that serves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SysImgTag {
  /// Third `;` segment of the package path, e.g. `google_apis_ps16k`.
  pub path_tag: &'static str,
  /// Directory under `sys-img/` whose `sys-img2-3.xml` lists this tag.
  pub manifest_dir: &'static str,
}

/// Every known system-image tag, paired with the manifest that serves it.
///
/// Ordered most-used first so the parallel fetch starts the manifests users
/// care about before the niche form factors.
pub const SYS_IMG_TAGS: &[SysImgTag] = &[
  SysImgTag {
    path_tag: "google_apis",
    manifest_dir: "google_apis",
  },
  SysImgTag {
    path_tag: "google_apis_ps16k",
    manifest_dir: "google_apis",
  },
  SysImgTag {
    path_tag: "google_apis_playstore",
    manifest_dir: "google_apis_playstore",
  },
  SysImgTag {
    path_tag: "google_apis_playstore_ps16k",
    manifest_dir: "google_apis_playstore",
  },
  // AOSP images. The tag is `default`; the manifest lives under `android`.
  SysImgTag {
    path_tag: "default",
    manifest_dir: "android",
  },
  SysImgTag {
    path_tag: "android-tv",
    manifest_dir: "android-tv",
  },
  SysImgTag {
    path_tag: "google-tv",
    manifest_dir: "google-tv",
  },
  SysImgTag {
    path_tag: "google-tv-ps16k",
    manifest_dir: "google-tv",
  },
  SysImgTag {
    // Present in the google-tv manifest, but every google-xr package is on
    // channel-2 (dev) today, so `select_stable` filters them all out. Mapping
    // it costs nothing — it shares a manifest we already fetch — and the tag
    // starts working the moment Google promotes it to stable.
    path_tag: "google-xr",
    manifest_dir: "google-tv",
  },
  SysImgTag {
    path_tag: "android-wear",
    manifest_dir: "android-wear",
  },
  SysImgTag {
    path_tag: "android-wear-signed",
    manifest_dir: "android-wear",
  },
  SysImgTag {
    path_tag: "android-wear-cn",
    manifest_dir: "android-wear-cn",
  },
  SysImgTag {
    path_tag: "android-desktop",
    manifest_dir: "android-desktop",
  },
  SysImgTag {
    path_tag: "android-automotive",
    manifest_dir: "android-automotive",
  },
  SysImgTag {
    path_tag: "android-automotive-playstore",
    manifest_dir: "android-automotive",
  },
  SysImgTag {
    path_tag: "google_atd",
    manifest_dir: "google_atd",
  },
  SysImgTag {
    path_tag: "aosp_atd",
    manifest_dir: "aosp_atd",
  },
];

/// Manifest directory serving `path_tag`, or `None` when the tag is unknown.
pub fn manifest_dir_for_path_tag(path_tag: &str) -> Option<&'static str> {
  SYS_IMG_TAGS
    .iter()
    .find(|t| t.path_tag == path_tag)
    .map(|t| t.manifest_dir)
}

/// The distinct manifest directories to fetch, in first-seen order. Shorter
/// than [`SYS_IMG_TAGS`] because several tags share a manifest.
pub fn manifest_dirs() -> Vec<&'static str> {
  let mut dirs: Vec<&'static str> = Vec::new();
  for tag in SYS_IMG_TAGS {
    if !dirs.contains(&tag.manifest_dir) {
      dirs.push(tag.manifest_dir);
    }
  }
  dirs
}

/// Absolute URL of one system-image manifest.
pub fn manifest_url(manifest_dir: &str) -> String {
  format!("{REPOSITORY_BASE}sys-img/{manifest_dir}/sys-img2-3.xml")
}

/// Path tags served by `manifest_dir`. Used to attribute a parse back to the
/// tags it was supposed to cover when a fetch fails.
pub fn path_tags_in(manifest_dir: &str) -> Vec<&'static str> {
  SYS_IMG_TAGS
    .iter()
    .filter(|t| t.manifest_dir == manifest_dir)
    .map(|t| t.path_tag)
    .collect()
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashSet;

  /// Directories verified to return HTTP 200 on 2026-08-29. The table must
  /// never point at anything outside this set; a new directory has to be
  /// curl-checked and added here in the same change.
  const VERIFIED_200_DIRS: &[&str] = &[
    "android",
    "google_apis",
    "google_apis_playstore",
    "android-tv",
    "google-tv",
    "android-wear",
    "android-wear-cn",
    "android-desktop",
    "android-automotive",
    "google_atd",
    "aosp_atd",
  ];

  /// Tags that are NOT their own directory: requesting `sys-img/<tag>/` 404s.
  /// These are exactly the ones the old "derive the URL from the path tag"
  /// code could never install.
  const VERIFIED_404_AS_DIR: &[&str] = &[
    "default",
    "android-wear-signed",
    "google_apis_ps16k",
    "google_apis_playstore_ps16k",
    "android-automotive-playstore",
    "google-tv-ps16k",
    "google-xr",
  ];

  #[test]
  fn path_tags_are_unique() {
    let mut seen = HashSet::new();
    for tag in SYS_IMG_TAGS {
      assert!(
        seen.insert(tag.path_tag),
        "duplicate path tag {}",
        tag.path_tag
      );
    }
  }

  #[test]
  fn every_manifest_dir_is_curl_verified() {
    for tag in SYS_IMG_TAGS {
      assert!(
        VERIFIED_200_DIRS.contains(&tag.manifest_dir),
        "{} points at unverified manifest dir {}",
        tag.path_tag,
        tag.manifest_dir
      );
    }
  }

  #[test]
  fn every_verified_dir_is_reachable_from_some_tag() {
    let used: HashSet<&str> = SYS_IMG_TAGS.iter().map(|t| t.manifest_dir).collect();
    for dir in VERIFIED_200_DIRS {
      assert!(used.contains(dir), "manifest dir {dir} is never fetched");
    }
  }

  #[test]
  fn tags_that_404_as_a_directory_are_redirected_elsewhere() {
    for tag in VERIFIED_404_AS_DIR {
      let dir = manifest_dir_for_path_tag(tag)
        .unwrap_or_else(|| panic!("{tag} missing from the tag table"));
      assert_ne!(
        dir, *tag,
        "{tag} must not resolve to its own (404) directory"
      );
    }
  }

  #[test]
  fn aosp_default_images_resolve_to_the_android_manifest() {
    assert_eq!(manifest_dir_for_path_tag("default"), Some("android"));
  }

  #[test]
  fn ps16k_tags_resolve_to_their_parent_manifest() {
    assert_eq!(
      manifest_dir_for_path_tag("google_apis_ps16k"),
      Some("google_apis")
    );
    assert_eq!(
      manifest_dir_for_path_tag("google_apis_playstore_ps16k"),
      Some("google_apis_playstore")
    );
    assert_eq!(
      manifest_dir_for_path_tag("google-tv-ps16k"),
      Some("google-tv")
    );
  }

  #[test]
  fn wear_signed_resolves_to_the_wear_manifest() {
    // Verified live: android-wear-signed appears in sys-img/android-wear, and
    // NOT in sys-img/android.
    assert_eq!(
      manifest_dir_for_path_tag("android-wear-signed"),
      Some("android-wear")
    );
  }

  #[test]
  fn automotive_playstore_resolves_to_the_automotive_manifest() {
    assert_eq!(
      manifest_dir_for_path_tag("android-automotive-playstore"),
      Some("android-automotive")
    );
  }

  #[test]
  fn permanently_404_tag_is_not_in_the_table() {
    // google_apis_atd 404s in every directory; fetching it only ever produced
    // a wasted request and a warning line on each refresh.
    assert_eq!(manifest_dir_for_path_tag("google_apis_atd"), None);
    assert!(!SYS_IMG_TAGS.iter().any(|t| t.path_tag == "google_apis_atd"));
  }

  #[test]
  fn newly_added_form_factor_tags_are_present() {
    for tag in [
      "google-tv",
      "android-desktop",
      "android-automotive",
      "android-wear-cn",
    ] {
      assert!(
        manifest_dir_for_path_tag(tag).is_some(),
        "{tag} missing from the tag table"
      );
    }
  }

  #[test]
  fn unknown_tag_resolves_to_none() {
    assert_eq!(manifest_dir_for_path_tag("not_a_tag"), None);
    assert_eq!(manifest_dir_for_path_tag(""), None);
  }

  #[test]
  fn manifest_dirs_are_deduplicated() {
    let dirs = manifest_dirs();
    let unique: HashSet<&str> = dirs.iter().copied().collect();
    assert_eq!(dirs.len(), unique.len(), "manifest_dirs must not repeat");
    assert_eq!(dirs.len(), VERIFIED_200_DIRS.len());
    // Six tags share a manifest with another tag, so we fetch fewer manifests
    // than there are tags.
    assert!(dirs.len() < SYS_IMG_TAGS.len());
  }

  #[test]
  fn manifest_url_is_the_documented_shape() {
    assert_eq!(
      manifest_url("google_apis"),
      "https://dl.google.com/android/repository/sys-img/google_apis/sys-img2-3.xml"
    );
    assert_eq!(
      manifest_url("android"),
      "https://dl.google.com/android/repository/sys-img/android/sys-img2-3.xml"
    );
  }

  #[test]
  fn path_tags_in_groups_shared_manifests() {
    let mut google_apis = path_tags_in("google_apis");
    google_apis.sort_unstable();
    assert_eq!(google_apis, vec!["google_apis", "google_apis_ps16k"]);

    let mut wear = path_tags_in("android-wear");
    wear.sort_unstable();
    assert_eq!(wear, vec!["android-wear", "android-wear-signed"]);

    assert!(path_tags_in("nope").is_empty());
  }

  #[test]
  fn table_covers_every_tag_the_old_hardcoded_list_had_except_the_dead_one() {
    // The pre-fix list, minus google_apis_atd which is a permanent 404.
    for tag in [
      "google_apis",
      "google_apis_playstore",
      "android-tv",
      "android-wear",
      "google_atd",
      "aosp_atd",
    ] {
      assert!(manifest_dir_for_path_tag(tag).is_some(), "lost tag {tag}");
    }
    // `android` was listed as a *path tag* before, but no package uses it;
    // the real AOSP tag is `default`.
    assert_eq!(manifest_dir_for_path_tag("android"), None);
  }
}
