//! A file that went away under one name and came under another, on the same
//! side, is a rename. The other side renames its own file in place of a copy.
//! Pure, like [`super::plan`].

use super::names;
use super::plan::{CERTAIN, Copy, Plan, Removal, Rename, Verdicts};
use super::record::{Record, Stat};
use super::tree::Tree;
use std::collections::{BTreeMap, HashMap};

/// A new file that looks like one that went away. Only the contents can tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Maybe {
  /// The key it had, and the key it has now.
  pub was: String,
  pub key: String,
  /// Its path on the side that still has the old name.
  pub old: String,
  /// Its path on the side with the new name.
  pub new: String,
}

pub fn find(plan: &mut Plan, record: &Record, verdicts: &Verdicts) {
  let found = pair(
    std::mem::take(&mut plan.to_android),
    std::mem::take(&mut plan.delete_android),
    |key| record.files.get(key).map(|r| r.computer),
    verdicts,
  );
  plan.move_android = found.moves;
  plan.maybe_android = found.maybe;
  plan.to_android = found.copies;
  plan.delete_android = found.gone;

  let found = pair(
    std::mem::take(&mut plan.to_computer),
    std::mem::take(&mut plan.trash_computer),
    |key| record.files.get(key).map(|r| r.android),
    verdicts,
  );
  plan.move_computer = found.moves;
  plan.maybe_computer = found.maybe;
  plan.to_computer = found.copies;
  plan.trash_computer = found.gone;
}

struct Found {
  moves: Vec<Rename>,
  maybe: Vec<Maybe>,
  copies: Vec<Copy>,
  gone: Vec<Removal>,
}

/// Match new files with files that went away, by size and time, and first by
/// name too. `before` is what the side that changed had under a key. Archives
/// give all their files one time, so equal contents are the proof. Only a
/// large file that keeps its name needs none.
fn pair(
  copies: Vec<Copy>,
  gone: Vec<Removal>,
  before: impl Fn(&str) -> Option<Stat>,
  verdicts: &Verdicts,
) -> Found {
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
  let mut maybe = Vec::new();

  for by_name in [true, false] {
    let mut old: BTreeMap<Sign, Vec<String>> = BTreeMap::new();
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
      let pair = (was.clone(), key.clone());
      if verdicts.not_moved.contains(&pair) {
        continue;
      }
      let proven = verdicts.moved.contains(&pair) || (by_name && sign.0 > CERTAIN);
      if let (Some(removal), Some(copy)) = (gone.remove(was), copies.remove(key)) {
        if proven {
          moves.push(Rename {
            was: removal.key,
            key: copy.key,
            other: Some(copy.from.stat()),
            from: removal.entry,
            to: copy.to,
          });
        } else {
          maybe.push(Maybe {
            was: removal.key,
            key: copy.key,
            old: removal.entry.rel,
            new: copy.from.rel,
          });
        }
      }
    }
  }
  moves.sort_by(|a, b| a.key.cmp(&b.key));
  Found {
    moves,
    maybe,
    copies: copies.into_values().collect(),
    gone: gone.into_values().collect(),
  }
}

/// Folders that move with all they have, to a place that is free. One rename
/// does the work of thousands.
pub fn whole_folders(moves: &[Rename], side: &Tree) -> Vec<(String, String)> {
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
