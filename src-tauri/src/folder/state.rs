//! What the interface, the API and the MCP server see of a folder.

use serde::Serialize;

/// Sent with a [`DeviceFolder`] when it changes.
pub const EVENT: &str = "device-folder";
/// How many names a message carries.
const NAMES: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(
  tag = "kind",
  rename_all = "camelCase",
  rename_all_fields = "camelCase"
)]
pub enum Status {
  /// Nothing to tell: both sides are the same, or the emulator is off.
  #[default]
  Idle,
  Copying {
    done: usize,
    total: usize,
    bytes: u64,
    total_bytes: u64,
  },
  /// The folder is not there.
  Gone,
  Denied,
  /// It had files, and has none now. Nothing is deleted in Android.
  Empty,
  TooMany {
    limit: usize,
  },
  /// Asked before a large first copy.
  Large {
    bytes: u64,
    free: u64,
  },
  /// This many files did not fit in Android.
  Full {
    count: usize,
  },
  /// Names that one side cannot store.
  Names {
    count: usize,
    names: Vec<String>,
  },
  /// Files that could not be copied.
  Unread {
    count: usize,
    names: Vec<String>,
  },
  /// Deleted in Android, but this computer has no trash for them.
  Staying {
    count: usize,
    names: Vec<String>,
  },
}

/// What the user says to a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
  Yes,
  /// The folder is empty on purpose: delete its files in Android too.
  Delete,
}

impl Status {
  pub fn names(all: &[String]) -> Self {
    Self::Names {
      count: all.len(),
      names: all.iter().take(NAMES).cloned().collect(),
    }
  }

  pub fn unread(all: &[String]) -> Self {
    Self::Unread {
      count: all.len(),
      names: all.iter().take(NAMES).cloned().collect(),
    }
  }

  pub fn staying(all: &[String]) -> Self {
    Self::Staying {
      count: all.len(),
      names: all.iter().take(NAMES).cloned().collect(),
    }
  }

  /// One sentence for a caller that has no interface. `None` when all is well.
  pub fn sentence(&self) -> Option<String> {
    Some(match self {
      Self::Idle => return None,
      Self::Copying { done, total, .. } => format!("Copying {done} of {total}."),
      Self::Gone => "The folder is not there. Connect its disk or choose another one.".into(),
      Self::Denied => "This computer does not let EmuFleet read the folder.".into(),
      Self::Empty => {
        "The folder is empty now. Its files are still in Android. Call with confirm to copy them back, or with delete_in_android to delete them there too."
          .into()
      }
      Self::TooMany { limit } => format!("The folder has more than {limit} files."),
      Self::Large { bytes, free } => format!(
        "The folder has {}, and Android has {} free. Call with confirm to copy it.",
        gigabytes(*bytes),
        gigabytes(*free)
      ),
      Self::Full { count } => format!("{count} files did not fit in Android."),
      Self::Names { names, .. } => format!(
        "The other side cannot store these names: {}",
        names.join(", ")
      ),
      Self::Unread { names, .. } => {
        format!("EmuFleet cannot copy these files: {}", names.join(", "))
      }
      Self::Staying { names, .. } => format!(
        "Deleted in Android, but this computer has no trash for them, so they stay here: {}",
        names.join(", ")
      ),
    })
  }
}

fn gigabytes(bytes: u64) -> String {
  let tenths = bytes / 100_000_000;
  format!("{}.{} GB", tenths / 10, tenths % 10)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceFolder {
  pub device_id: String,
  /// The folder on this computer, or `None`.
  pub path: Option<String>,
  /// Where it is in Android.
  pub android_path: &'static str,
  pub status: Status,
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn the_shape_is_what_the_interface_reads() {
    let folder = DeviceFolder {
      device_id: "a".into(),
      path: Some("/home/a/Photos".into()),
      android_path: "/sdcard/Computer",
      status: Status::Copying {
        done: 12,
        total: 48,
        bytes: 1,
        total_bytes: 2,
      },
    };
    assert_eq!(
      serde_json::to_value(&folder).expect("json"),
      serde_json::json!({
        "deviceId": "a",
        "path": "/home/a/Photos",
        "androidPath": "/sdcard/Computer",
        "status": {
          "kind": "copying", "done": 12, "total": 48, "bytes": 1, "totalBytes": 2
        }
      })
    );
  }

  #[test]
  fn a_long_list_of_names_is_cut_and_counted() {
    let all: Vec<_> = (0..50).map(|n| format!("a:{n}")).collect();
    let Status::Names { count, names } = Status::names(&all) else {
      panic!("names");
    };
    assert_eq!((count, names.len()), (50, NAMES));
  }

  #[test]
  fn only_a_quiet_folder_has_no_sentence() {
    assert_eq!(Status::Idle.sentence(), None);
    assert_eq!(
      Status::Large {
        bytes: 12_340_000_000,
        free: 4_000_000_000
      }
      .sentence()
      .expect("sentence"),
      "The folder has 12.3 GB, and Android has 4.0 GB free. Call with confirm to copy it."
    );
  }
}
