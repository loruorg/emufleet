//! What has to happen so that both sides are the same again. Pure: it reads
//! three lists and returns steps.
//!
//! The rules:
//! - New and changed files go to the other side.
//! - Both sides changed one file: the newer one gets the name, the other one
//!   stays beside it.
//! - Deleted on the computer: goes away in Android. Deleted in Android: goes
//!   to the trash of the computer. A change on the other side wins over that.
//! - Without a common state that both sides still know, nothing is deleted.

use super::names::{self, Side};
use super::record::{Common, Record, Stat};
use super::tree::{Entry, Tree};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Times that differ by no more than this are the same: FAT keeps two seconds.
const SAME_TIME: i64 = 2;
const NANOS: i64 = 1_000_000_000;

impl Entry {
  pub fn stat(&self) -> Stat {
    Stat {
      size: self.size,
      time: self.time,
    }
  }
}

/// Which sides still know the last common state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trust {
  pub computer: bool,
  pub android: bool,
}

/// What the contents of two files say, when size and time cannot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verdicts {
  pub same: BTreeSet<String>,
  pub different: BTreeSet<String>,
}

/// A file that goes to the other side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
  pub key: String,
  pub from: Entry,
  /// The path on the other side.
  pub to: String,
  /// The file that is there now.
  pub replaces: Option<Stat>,
}

/// A file that changes its name on the side that has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
  /// The key it had, and the key it gets.
  pub was: String,
  pub key: String,
  pub from: Entry,
  pub to: String,
  /// The other side's file with the new name.
  pub other: Option<Stat>,
}

/// A file or folder that goes away on one side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
  pub key: String,
  pub entry: Entry,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
  /// Same file on both sides, not in the record yet.
  pub adopt: Vec<(String, Common)>,
  /// In the record, and on no side any more.
  pub forget: Vec<String>,
  /// Same size, other time: only the contents can tell. Plan again with the
  /// answers.
  pub compare: Vec<String>,
  /// Both changed, and the computer's is newer: Android's file gets another
  /// name first.
  pub aside_android: Vec<(Entry, String)>,
  pub aside_computer: Vec<(Entry, String)>,
  pub move_android: Vec<Rename>,
  pub move_computer: Vec<Rename>,
  /// Whole folders, from and to, that the moves above are a part of.
  pub folders_android: Vec<(String, String)>,
  pub folders_computer: Vec<(String, String)>,
  pub dirs_android: Vec<String>,
  pub dirs_computer: Vec<String>,
  pub to_android: Vec<Copy>,
  pub to_computer: Vec<Copy>,
  pub delete_android: Vec<Removal>,
  pub trash_computer: Vec<Removal>,
  /// Folders to remove when they are empty, deepest first.
  pub rmdir_android: Vec<String>,
  pub rmdir_computer: Vec<String>,
  /// Android's names that this computer cannot store.
  pub refused: Vec<String>,
}

impl Plan {
  pub fn bytes_to_android(&self) -> u64 {
    self.to_android.iter().map(|copy| copy.from.size).sum()
  }

  /// Steps that a person would notice.
  pub fn is_quiet(&self) -> bool {
    self.adopt.is_empty()
      && self.forget.is_empty()
      && self.compare.is_empty()
      && self.aside_android.is_empty()
      && self.aside_computer.is_empty()
      && self.move_android.is_empty()
      && self.move_computer.is_empty()
      && self.dirs_android.is_empty()
      && self.dirs_computer.is_empty()
      && self.to_android.is_empty()
      && self.to_computer.is_empty()
      && self.delete_android.is_empty()
      && self.trash_computer.is_empty()
      && self.rmdir_android.is_empty()
      && self.rmdir_computer.is_empty()
  }
}

/// The folder on the computer has nothing, and it had something before. That
/// is a disk that is not there more often than a wish to delete all. A folder
/// that the user has chosen just now has no identity in the record yet, and
/// may be empty.
pub fn is_suddenly_empty(computer: &Tree, record: &Record) -> bool {
  computer.files.is_empty()
    && computer.closed.is_empty()
    && !record.files.is_empty()
    && !record.identity.is_empty()
}

fn same_time(computer: Stat, android: Stat) -> bool {
  (computer.time.div_euclid(NANOS) - android.time).abs() <= SAME_TIME
}

/// `windows` says which names the computer can store. `android_ahead` is how
/// many seconds Android's clock is ahead of the computer's.
pub fn plan(
  computer: &Tree,
  android: &Tree,
  record: &Record,
  trust: Trust,
  verdicts: &Verdicts,
  windows: bool,
  android_ahead: i64,
) -> Plan {
  let mut plan = Plan::default();
  let closed = |key: &str| computer.is_closed(key) || android.is_closed(key);
  // A name that is a file on one side and a folder on the other stays as it is.
  let mixed = |key: &str| computer.dirs.contains_key(key) || android.dirs.contains_key(key);
  let storable = |rel: &str| {
    rel
      .split('/')
      .all(|name| names::computer_stores(name, windows))
  };

  let keys: BTreeSet<&String> = computer
    .files
    .keys()
    .chain(android.files.keys())
    .chain(record.files.keys())
    .collect();

  for key in keys {
    if closed(key) || mixed(key) {
      continue;
    }
    let c = computer.files.get(key);
    let a = android.files.get(key);
    let r = record.files.get(key);
    match (c, a, r) {
      (Some(c), Some(a), r) => {
        let c_changed = r.is_none_or(|r| r.computer != c.stat());
        let a_changed = r.is_none_or(|r| r.android != a.stat());
        let up = || Copy {
          key: key.clone(),
          from: c.clone(),
          to: a.rel.clone(),
          replaces: Some(a.stat()),
        };
        let down = || Copy {
          key: key.clone(),
          from: a.clone(),
          to: c.rel.clone(),
          replaces: Some(c.stat()),
        };
        if !c_changed && !a_changed {
          continue;
        }
        let both = Common {
          computer: c.stat(),
          android: a.stat(),
        };
        if r.is_none() && c.size == a.size && same_time(c.stat(), a.stat()) {
          plan.adopt.push((key.clone(), both));
        } else if !a_changed || (a_changed && !trust.android && record.had(key, a.stat())) {
          plan.to_android.push(up());
        } else if !c_changed && trust.android {
          plan.to_computer.push(down());
        } else if verdicts.same.contains(key) {
          plan.adopt.push((key.clone(), both));
        } else if c.size == a.size && !verdicts.different.contains(key) {
          plan.compare.push(key.clone());
        } else {
          let taken = |rel: &str| {
            let key = names::key(rel);
            [&computer.files, &android.files]
              .iter()
              .any(|files| files.contains_key(&key))
              || [&computer.dirs, &android.dirs]
                .iter()
                .any(|dirs| dirs.contains_key(&key))
          };
          if a.time - android_ahead > c.time.div_euclid(NANOS) {
            let aside = names::beside(&c.rel, Side::Computer, taken);
            plan.aside_computer.push((c.clone(), aside));
            plan.to_computer.push(Copy {
              replaces: None,
              ..down()
            });
          } else {
            let aside = names::beside(&a.rel, Side::Android, taken);
            plan.aside_android.push((a.clone(), aside));
            plan.to_android.push(Copy {
              replaces: None,
              ..up()
            });
          }
        }
      }
      (Some(c), None, Some(r)) if trust.android && r.computer == c.stat() => {
        plan.trash_computer.push(Removal {
          key: key.clone(),
          entry: c.clone(),
        });
      }
      (Some(c), None, _) => plan.to_android.push(Copy {
        key: key.clone(),
        from: c.clone(),
        to: c.rel.clone(),
        replaces: None,
      }),
      (None, Some(a), r) => {
        let deleted = trust.computer
          && match r {
            Some(r) => r.android == a.stat() || (!trust.android && record.had(key, a.stat())),
            // Deleted since then, and a snapshot of Android brought it back.
            None => !trust.android && record.had(key, a.stat()),
          };
        if deleted {
          plan.delete_android.push(Removal {
            key: key.clone(),
            entry: a.clone(),
          });
        } else if storable(&a.rel) {
          plan.to_computer.push(Copy {
            key: key.clone(),
            from: a.clone(),
            to: a.rel.clone(),
            replaces: None,
          });
        } else {
          plan.refused.push(a.rel.clone());
        }
      }
      (None, None, Some(_)) => plan.forget.push(key.clone()),
      (None, None, None) => {}
    }
  }

  find_renames(&mut plan, record);
  plan.folders_android = whole_folders(&plan.move_android, android);
  plan.folders_computer = whole_folders(&plan.move_computer, computer);
  plan_dirs(
    &mut plan, computer, android, record, trust, &closed, &storable,
  );
  plan
}

/// A file that went away under one name and came under another, on the same
/// side, is a rename. The other side renames its own file in place of a copy.
fn find_renames(plan: &mut Plan, record: &Record) {
  let (moves, copies, gone) = pair(
    std::mem::take(&mut plan.to_android),
    std::mem::take(&mut plan.delete_android),
    |key| record.files.get(key).map(|r| r.computer),
  );
  plan.move_android = moves;
  plan.to_android = copies;
  plan.delete_android = gone;

  let (moves, copies, gone) = pair(
    std::mem::take(&mut plan.to_computer),
    std::mem::take(&mut plan.trash_computer),
    |key| record.files.get(key).map(|r| r.android),
  );
  plan.move_computer = moves;
  plan.to_computer = copies;
  plan.trash_computer = gone;
}

/// Match new files with files that went away. `before` is what the side that
/// changed had under a key. Two candidates with the same size and time are
/// told apart by their name, else they are not a rename.
fn pair(
  copies: Vec<Copy>,
  gone: Vec<Removal>,
  before: impl Fn(&str) -> Option<Stat>,
) -> (Vec<Rename>, Vec<Copy>, Vec<Removal>) {
  type Sign = (u64, i64, Option<String>);
  let name = |key: &str| key.rsplit('/').next().unwrap_or(key).to_string();
  let sign = |stat: Stat, name: Option<String>| -> Sign { (stat.size, stat.time, name) };

  let mut gone: BTreeMap<String, Removal> = gone
    .into_iter()
    .map(|removal| (removal.key.clone(), removal))
    .collect();
  let mut copies: BTreeMap<String, Copy> = copies
    .into_iter()
    .map(|copy| (copy.key.clone(), copy))
    .collect();
  let mut moves = Vec::new();

  for by_name in [true, false] {
    let mut old: HashMap<Sign, Vec<String>> = HashMap::new();
    for key in gone.keys() {
      if let Some(stat) = before(key).filter(|stat| stat.size > 0) {
        old
          .entry(sign(stat, by_name.then(|| name(key))))
          .or_default()
          .push(key.clone());
      }
    }
    let mut new: HashMap<Sign, Vec<String>> = HashMap::new();
    for copy in copies.values().filter(|copy| copy.replaces.is_none()) {
      new
        .entry(sign(copy.from.stat(), by_name.then(|| name(&copy.key))))
        .or_default()
        .push(copy.key.clone());
    }
    for (sign, was) in old {
      let (Some([was]), Some([key])) = (Some(was.as_slice()), new.get(&sign).map(Vec::as_slice))
      else {
        continue;
      };
      if let (Some(removal), Some(copy)) = (gone.remove(was), copies.remove(key)) {
        moves.push(Rename {
          was: removal.key,
          key: copy.key,
          other: Some(copy.from.stat()),
          from: removal.entry,
          to: copy.to,
        });
      }
    }
  }
  moves.sort_by(|a, b| a.key.cmp(&b.key));
  (
    moves,
    copies.into_values().collect(),
    gone.into_values().collect(),
  )
}

/// Folders that move with all they have, to a place that is free. One rename
/// does the work of thousands.
fn whole_folders(moves: &[Rename], side: &Tree) -> Vec<(String, String)> {
  let targets: HashMap<&str, &str> = moves
    .iter()
    .map(|step| (step.from.rel.as_str(), step.to.as_str()))
    .collect();
  let mut found: Vec<(String, String)> = Vec::new();
  for (key, from) in &side.dirs {
    let inside = |outer: &str, rel: &str| {
      rel
        .strip_prefix(outer)
        .is_some_and(|rest| rest.starts_with('/'))
    };
    if found.iter().any(|(done, _)| inside(done, from)) || side.is_closed(key) {
      continue;
    }
    // The first file says where the folder goes, and all others must agree.
    let mut files = side
      .files
      .values()
      .filter(|entry| inside(from, &entry.rel))
      .peekable();
    let Some(to) = files.peek().and_then(|first| {
      targets
        .get(first.rel.as_str())?
        .strip_suffix(first.rel.get(from.len()..)?)
    }) else {
      continue;
    };
    let agree = files.all(|entry| {
      targets
        .get(entry.rel.as_str())
        .is_some_and(|target| target.strip_prefix(to) == entry.rel.get(from.len()..))
    });
    let to_key = names::key(to);
    let free = !to.is_empty()
      && !side.dirs.contains_key(&to_key)
      && !side.files.contains_key(&to_key)
      && !side.closed.iter().any(|closed| inside(key, closed))
      && !inside(from, to);
    if agree && free {
      found.push((from.clone(), to.to_string()));
    }
  }
  found
}

fn plan_dirs(
  plan: &mut Plan,
  computer: &Tree,
  android: &Tree,
  record: &Record,
  trust: Trust,
  closed: &dyn Fn(&str) -> bool,
  storable: &dyn Fn(&str) -> bool,
) {
  // A folder that a file needs is not deleted, whoever deleted it.
  let mut needed: BTreeSet<&str> = BTreeSet::new();
  let leaving: BTreeSet<&str> = plan
    .delete_android
    .iter()
    .chain(&plan.trash_computer)
    .map(|removal| removal.key.as_str())
    .chain(
      plan
        .move_android
        .iter()
        .chain(&plan.move_computer)
        .map(|rename| rename.was.as_str()),
    )
    .collect();
  let staying = computer
    .files
    .keys()
    .chain(android.files.keys())
    .map(String::as_str)
    .filter(|key| !leaving.contains(key))
    .chain(computer.closed.iter().map(String::as_str))
    .chain(android.closed.iter().map(String::as_str));
  for key in staying {
    let mut at = key;
    while let Some((dir, _)) = at.rsplit_once('/') {
      if !needed.insert(dir) {
        break;
      }
      at = dir;
    }
  }

  for (key, rel) in &computer.dirs {
    if android.dirs.contains_key(key) || android.files.contains_key(key) || closed(key) {
      continue;
    }
    if trust.android && record.dirs.contains(key) && !needed.contains(key.as_str()) {
      plan.rmdir_computer.push(rel.clone());
    } else {
      plan.dirs_android.push(rel.clone());
    }
  }
  for (key, rel) in &android.dirs {
    if computer.dirs.contains_key(key) || computer.files.contains_key(key) || closed(key) {
      continue;
    }
    if trust.computer && record.dirs.contains(key) && !needed.contains(key.as_str()) {
      plan.rmdir_android.push(rel.clone());
    } else if storable(rel) {
      plan.dirs_computer.push(rel.clone());
    }
  }
  // Children come after their parents in the maps.
  plan.rmdir_computer.reverse();
  plan.rmdir_android.reverse();
}

#[cfg(test)]
mod tests {
  use super::*;

  const BOTH: Trust = Trust {
    computer: true,
    android: true,
  };
  const ROLLED_BACK: Trust = Trust {
    computer: true,
    android: false,
  };
  const OTHER_FOLDER: Trust = Trust {
    computer: false,
    android: true,
  };

  /// Files as `(path, size, seconds)`, on the computer.
  fn computer(files: &[(&str, u64, i64)]) -> Tree {
    tree(files, NANOS)
  }

  fn android(files: &[(&str, u64, i64)]) -> Tree {
    tree(files, 1)
  }

  fn tree(files: &[(&str, u64, i64)], unit: i64) -> Tree {
    let mut tree = Tree::default();
    for (rel, size, time) in files {
      tree.add_file(Entry {
        rel: (*rel).to_string(),
        size: *size,
        time: time * unit,
      });
      let mut at = *rel;
      while let Some((dir, _)) = at.rsplit_once('/') {
        tree.add_dir(dir.to_string());
        at = dir;
      }
    }
    tree
  }

  fn record(files: &[(&str, u64, i64)]) -> Record {
    let mut record = Record::default();
    let side = computer(files);
    for (rel, size, time) in files {
      record.keep(
        &names::key(rel),
        Common {
          computer: Stat {
            size: *size,
            time: time * NANOS,
          },
          android: Stat {
            size: *size,
            time: *time,
          },
        },
      );
    }
    record.dirs = side.dirs.keys().cloned().collect();
    record
  }

  fn run(c: &Tree, a: &Tree, r: &Record, trust: Trust) -> Plan {
    plan(c, a, r, trust, &Verdicts::default(), false, 0)
  }

  fn keys(copies: &[Copy]) -> Vec<&str> {
    copies.iter().map(|copy| copy.key.as_str()).collect()
  }

  fn adopted(plan: &Plan) -> Vec<&str> {
    plan.adopt.iter().map(|(key, _)| key.as_str()).collect()
  }

  fn gone(removals: &[Removal]) -> Vec<&str> {
    removals
      .iter()
      .map(|removal| removal.key.as_str())
      .collect()
  }

  #[test]
  fn new_and_changed_files_go_both_ways() {
    let r = record(&[("a", 1, 10), ("b", 1, 10)]);
    let plan = run(
      &computer(&[("a", 2, 20), ("b", 1, 10), ("New.txt", 1, 5)]),
      &android(&[("a", 1, 10), ("b", 3, 20), ("shot.png", 9, 30)]),
      &r,
      BOTH,
    );
    assert_eq!(keys(&plan.to_android), ["a", "new.txt"]);
    assert_eq!(keys(&plan.to_computer), ["b", "shot.png"]);
    assert!(plan.delete_android.is_empty() && plan.trash_computer.is_empty());
    assert_eq!(plan.to_android[1].to, "New.txt");
  }

  #[test]
  fn the_same_on_both_sides_is_no_work() {
    let files = [("a", 1, 10), ("d/b", 1, 10)];
    let plan = run(&computer(&files), &android(&files), &record(&files), BOTH);
    assert!(plan.is_quiet(), "{plan:?}");
  }

  #[test]
  fn when_both_changed_the_newer_wins_and_the_other_stays_beside_it() {
    let r = record(&[("Plan.txt", 1, 10)]);
    let newer_here = run(
      &computer(&[("Plan.txt", 5, 100)]),
      &android(&[("Plan.txt", 7, 90)]),
      &r,
      BOTH,
    );
    assert_eq!(newer_here.aside_android[0].1, "Plan (from Android).txt");
    assert_eq!(keys(&newer_here.to_android), ["plan.txt"]);
    assert_eq!(newer_here.to_android[0].replaces, None);
    assert!(newer_here.to_computer.is_empty());

    let newer_there = run(
      &computer(&[("Plan.txt", 5, 80)]),
      &android(&[("Plan.txt", 7, 90)]),
      &r,
      BOTH,
    );
    assert_eq!(newer_there.aside_computer[0].1, "Plan (from computer).txt");
    assert_eq!(keys(&newer_there.to_computer), ["plan.txt"]);
    assert!(newer_there.to_android.is_empty());
  }

  #[test]
  fn a_wrong_clock_in_android_does_not_decide_who_is_newer() {
    let r = record(&[("a", 1, 10)]);
    let plan = plan(
      &computer(&[("a", 5, 100)]),
      &android(&[("a", 7, 3690)]),
      &r,
      BOTH,
      &Verdicts::default(),
      false,
      3600,
    );
    assert_eq!(keys(&plan.to_android), ["a"]);
  }

  #[test]
  fn two_files_of_one_size_are_compared_before_one_of_them_moves() {
    let c = computer(&[("a", 5, 100)]);
    let a = android(&[("a", 5, 300)]);
    let r = Record::default();
    assert_eq!(run(&c, &a, &r, BOTH).compare, ["a"]);
    let same = Verdicts {
      same: ["a".to_string()].into(),
      ..Verdicts::default()
    };
    let known = plan(&c, &a, &r, BOTH, &same, false, 0);
    assert_eq!(adopted(&known), ["a"]);
    assert!(known.compare.is_empty());
    let different = Verdicts {
      different: ["a".to_string()].into(),
      ..Verdicts::default()
    };
    let conflict = plan(&c, &a, &r, BOTH, &different, false, 0);
    assert_eq!(conflict.aside_computer.len(), 1);
  }

  #[test]
  fn a_file_deleted_on_the_computer_goes_away_in_android() {
    let r = record(&[("a", 1, 10), ("b", 1, 10)]);
    let plan = run(
      &computer(&[("b", 1, 10)]),
      &android(&[("a", 1, 10), ("b", 1, 10)]),
      &r,
      BOTH,
    );
    assert_eq!(gone(&plan.delete_android), ["a"]);
    assert!(plan.to_computer.is_empty());
  }

  #[test]
  fn a_file_deleted_in_android_goes_to_the_trash() {
    let r = record(&[("a", 1, 10), ("b", 1, 10)]);
    let plan = run(
      &computer(&[("a", 1, 10), ("b", 1, 10)]),
      &android(&[("b", 1, 10)]),
      &r,
      BOTH,
    );
    assert_eq!(gone(&plan.trash_computer), ["a"]);
    assert!(plan.to_android.is_empty());
  }

  #[test]
  fn a_change_wins_over_a_deletion_on_the_other_side() {
    let r = record(&[("a", 1, 10), ("b", 1, 10)]);
    let plan = run(
      &computer(&[("a", 2, 20)]),
      &android(&[("b", 2, 20)]),
      &r,
      BOTH,
    );
    assert_eq!(keys(&plan.to_android), ["a"]);
    assert_eq!(keys(&plan.to_computer), ["b"]);
    assert!(plan.delete_android.is_empty() && plan.trash_computer.is_empty());
  }

  #[test]
  fn a_first_meeting_deletes_nothing_and_joins_both_sides() {
    let plan = run(
      &computer(&[("a", 1, 10), ("both", 3, 50)]),
      &android(&[("b", 1, 10), ("both", 3, 51)]),
      &Record::default(),
      BOTH,
    );
    assert_eq!(keys(&plan.to_android), ["a"]);
    assert_eq!(keys(&plan.to_computer), ["b"]);
    assert_eq!(adopted(&plan), ["both"]);
    assert!(plan.delete_android.is_empty() && plan.trash_computer.is_empty());
  }

  #[test]
  fn a_wiped_android_gets_all_files_again() {
    let r = record(&[("a", 1, 10), ("d/b", 1, 10)]);
    let plan = run(
      &computer(&[("a", 1, 10), ("d/b", 1, 10)]),
      &Tree::default(),
      &r,
      ROLLED_BACK,
    );
    assert_eq!(keys(&plan.to_android), ["a", "d/b"]);
    assert!(plan.trash_computer.is_empty() && plan.rmdir_computer.is_empty());
  }

  #[test]
  fn a_snapshot_brings_no_old_version_back_to_the_computer() {
    let mut r = record(&[("a", 1, 10), ("old", 1, 10)]);
    r.keep(
      "a",
      Common {
        computer: Stat {
          size: 2,
          time: 20 * NANOS,
        },
        android: Stat { size: 2, time: 20 },
      },
    );
    r.forget("old");
    let plan = run(
      &computer(&[("a", 2, 20)]),
      &android(&[("a", 1, 10), ("old", 1, 10), ("mine", 4, 15)]),
      &r,
      ROLLED_BACK,
    );
    assert_eq!(keys(&plan.to_android), ["a"]);
    assert_eq!(gone(&plan.delete_android), ["old"]);
    assert_eq!(keys(&plan.to_computer), ["mine"]);
    assert!(plan.aside_android.is_empty() && plan.aside_computer.is_empty());
  }

  /// The copy after a snapshot can fail, or wait for a file that is still
  /// being written. The round after that has the trust back.
  #[test]
  fn a_copy_that_failed_after_a_snapshot_is_not_a_deletion_later() {
    let mut r = record(&[("a", 1, 10), ("b", 1, 10)]);
    let c = computer(&[("a", 1, 10), ("b", 1, 10)]);
    let a = android(&[("b", 1, 10)]);
    assert_eq!(keys(&run(&c, &a, &r, ROLLED_BACK).to_android), ["a"]);
    r.keep_proven(&c, &a);
    let next = run(&c, &a, &r, BOTH);
    assert!(next.trash_computer.is_empty());
    assert_eq!(keys(&next.to_android), ["a"]);
    assert!(r.files.contains_key("b"));
  }

  #[test]
  fn a_copy_that_failed_after_a_new_folder_is_not_a_deletion_later() {
    let mut r = record(&[("a", 1, 10), ("d/b", 1, 10)]);
    let c = computer(&[("a", 1, 10)]);
    let a = android(&[("a", 1, 10), ("d/b", 1, 10)]);
    assert_eq!(keys(&run(&c, &a, &r, OTHER_FOLDER).to_computer), ["d/b"]);
    r.keep_proven(&c, &a);
    let next = run(&c, &a, &r, BOTH);
    assert!(next.delete_android.is_empty() && next.rmdir_android.is_empty());
    assert_eq!(keys(&next.to_computer), ["d/b"]);
  }

  #[test]
  fn another_folder_at_the_path_deletes_nothing_in_android() {
    let r = record(&[("a", 1, 10), ("b", 1, 10)]);
    let plan = run(
      &computer(&[("b", 1, 10)]),
      &android(&[("a", 1, 10), ("b", 1, 10)]),
      &r,
      OTHER_FOLDER,
    );
    assert!(plan.delete_android.is_empty());
    assert_eq!(keys(&plan.to_computer), ["a"]);
  }

  #[test]
  fn an_empty_folder_that_had_files_is_not_a_deletion() {
    let mut r = record(&[("a", 1, 10)]);
    assert!(!is_suddenly_empty(&Tree::default(), &r), "chosen just now");
    r.identity = "42".into();
    assert!(is_suddenly_empty(&Tree::default(), &r));
    assert!(!is_suddenly_empty(&computer(&[("b", 1, 1)]), &r));
    assert!(!is_suddenly_empty(&Tree::default(), &Record::default()));
  }

  #[test]
  fn a_part_that_cannot_be_read_is_left_alone() {
    let r = record(&[("locked/a", 1, 10), ("b", 1, 10)]);
    let mut c = computer(&[("b", 1, 10)]);
    c.close("locked");
    let plan = run(&c, &android(&[("locked/a", 1, 10), ("b", 1, 10)]), &r, BOTH);
    assert!(plan.is_quiet(), "{plan:?}");
  }

  #[test]
  fn a_rename_is_a_rename_and_not_a_copy_with_a_deletion() {
    let r = record(&[("a/Film.mp4", 900, 10), ("b", 1, 10)]);
    let here = run(
      &computer(&[("a/Holiday.mp4", 900, 10), ("b", 1, 10)]),
      &android(&[("a/Film.mp4", 900, 10), ("b", 1, 10)]),
      &r,
      BOTH,
    );
    assert_eq!(here.move_android.len(), 1);
    assert_eq!(here.move_android[0].from.rel, "a/Film.mp4");
    assert_eq!(here.move_android[0].to, "a/Holiday.mp4");
    assert!(here.to_android.is_empty() && here.delete_android.is_empty());

    let there = run(
      &computer(&[("a/Film.mp4", 900, 10), ("b", 1, 10)]),
      &android(&[("c/Film.mp4", 900, 10), ("b", 1, 10)]),
      &r,
      BOTH,
    );
    assert_eq!(there.move_computer[0].to, "c/Film.mp4");
    assert!(there.trash_computer.is_empty() && there.to_computer.is_empty());
    assert_eq!(there.rmdir_computer, ["a"]);
  }

  #[test]
  fn twins_are_a_rename_only_when_their_name_tells() {
    let r = record(&[("x/1", 5, 10), ("x/2", 5, 10)]);
    let moved_folder = run(
      &computer(&[("y/1", 5, 10), ("y/2", 5, 10)]),
      &android(&[("x/1", 5, 10), ("x/2", 5, 10)]),
      &r,
      BOTH,
    );
    let moves: Vec<_> = moved_folder
      .move_android
      .iter()
      .map(|m| (m.was.as_str(), m.to.as_str()))
      .collect();
    assert_eq!(moves, [("x/1", "y/1"), ("x/2", "y/2")]);
    assert_eq!(moved_folder.rmdir_android, ["x"]);

    let unclear = run(
      &computer(&[("8", 5, 10), ("9", 5, 10)]),
      &android(&[("x/1", 5, 10), ("x/2", 5, 10)]),
      &r,
      BOTH,
    );
    assert!(unclear.move_android.is_empty());
    assert_eq!(unclear.to_android.len(), 2);
    assert_eq!(unclear.delete_android.len(), 2);
  }

  #[test]
  fn a_renamed_folder_moves_in_one_piece() {
    let r = record(&[("old/a", 5, 10), ("old/sub/b", 6, 10), ("c", 7, 10)]);
    let c = computer(&[("new/a", 5, 10), ("new/sub/b", 6, 10), ("c", 7, 10)]);
    let a = android(&[("old/a", 5, 10), ("old/sub/b", 6, 10), ("c", 7, 10)]);
    let whole = run(&c, &a, &r, BOTH);
    assert_eq!(
      whole.folders_android,
      [("old".to_string(), "new".to_string())]
    );
    assert_eq!(whole.move_android.len(), 2);

    // One file stays behind, so each file moves alone.
    let mut a = a;
    a.add_file(Entry {
      rel: "old/mine".into(),
      size: 1,
      time: 20,
    });
    let split = run(&c, &a, &r, BOTH);
    assert_eq!(
      split.folders_android,
      [("old/sub".to_string(), "new/sub".to_string())]
    );
  }

  #[test]
  fn a_folder_does_not_move_onto_another_one() {
    let r = record(&[("old/a", 5, 10), ("new/b", 6, 10)]);
    let plan = run(
      &computer(&[("new/a", 5, 10), ("new/b", 6, 10)]),
      &android(&[("old/a", 5, 10), ("new/b", 6, 10)]),
      &r,
      BOTH,
    );
    assert!(plan.folders_android.is_empty());
    assert_eq!(plan.move_android.len(), 1);
  }

  #[test]
  fn folders_go_with_their_files_and_a_new_file_keeps_its_folder() {
    let r = record(&[("d/sub/a", 1, 10), ("e/a", 1, 10)]);
    let mut a = android(&[("d/sub/a", 1, 10), ("e/a", 1, 10), ("e/new", 1, 20)]);
    a.add_dir("fresh".into());
    let plan = run(&Tree::default(), &a, &r, BOTH);
    assert_eq!(plan.rmdir_android, ["d/sub", "d"]);
    assert_eq!(plan.dirs_computer, ["e", "fresh"]);
    assert_eq!(keys(&plan.to_computer), ["e/new"]);
  }

  #[test]
  fn a_name_that_windows_cannot_store_stays_in_android() {
    let a = android(&[("aux.txt", 1, 1), ("ok.txt", 1, 1)]);
    let refused = plan(
      &Tree::default(),
      &a,
      &Record::default(),
      BOTH,
      &Verdicts::default(),
      true,
      0,
    );
    assert_eq!(refused.refused, ["aux.txt"]);
    assert_eq!(keys(&refused.to_computer), ["ok.txt"]);
  }

  #[test]
  fn a_file_and_a_folder_of_one_name_stay_as_they_are() {
    let plan = run(
      &computer(&[("x", 1, 1)]),
      &android(&[("x/inside", 1, 1)]),
      &Record::default(),
      BOTH,
    );
    assert!(plan.to_android.is_empty());
    assert!(plan.dirs_computer.is_empty());
  }

  #[test]
  fn a_mac_that_stores_letters_decomposed_has_the_same_file() {
    let files = [("Mu\u{308}ller.txt", 1, 10)];
    let r = record(&files);
    let plan = run(
      &computer(&files),
      &android(&[("M\u{fc}ller.txt", 1, 10)]),
      &r,
      BOTH,
    );
    assert!(plan.is_quiet(), "{plan:?}");
  }

  #[test]
  fn what_is_gone_on_both_sides_is_forgotten() {
    let r = record(&[("a", 1, 10)]);
    let plan = run(
      &computer(&[("b", 1, 1)]),
      &android(&[("b", 1, 1)]),
      &r,
      BOTH,
    );
    assert_eq!(plan.forget, ["a"]);
  }
}
