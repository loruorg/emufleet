//! Android's side: listing, and the shell commands that finish a copy.
//!
//! A file goes to [`names::OWN_DIR`] first and gets its name when it is
//! whole, so an app never sees half a file, also when EmuFleet is killed.

use super::names::{self, OWN_DIR, WATCH_PROOF};
use super::record::Stat;
use super::tree::{Entry, Tree};
use super::wire::{self, Files, GoOn};
use crate::adb::serial::Serial;
use crate::adb::shell::quote_arg;
use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

/// The folder, as Android has it.
pub const ROOT: &str = "/sdcard/Computer";
/// Space that stays free, so that Android itself goes on.
pub const RESERVE: u64 = 300 * 1024 * 1024;
/// The first version of Android whose storage tells the media library about
/// each file by itself.
const INDEXES_BY_ITSELF: u32 = 30;
/// How long the disk of a busy computer may take for all that Android has.
const SETTLE: Duration = Duration::from_secs(300);
/// The same for the mark alone.
const MARK: Duration = Duration::from_secs(10);
/// Beyond this many folders the command that watches them is too long.
const MAX_WATCHED: usize = 400;
/// The slowest rate that a file is read with, in bytes a second.
const SLOW_READ: u64 = 20 * 1024 * 1024;
const MAX_DEPTH: usize = 64;
/// How long a file that was deleted on the computer is kept in Android.
const KEPT_SECS: i64 = 30 * 24 * 60 * 60;

/// Where files wait that were deleted on the computer: this could be the last
/// copy. Below it, a folder for each time, and in that their own folders.
fn gone_dir() -> String {
  format!("{ROOT}/{OWN_DIR}/gone")
}

pub fn at(rel: &str) -> String {
  if rel.is_empty() {
    ROOT.to_string()
  } else {
    format!("{ROOT}/{rel}")
  }
}

/// Where files wait until they are whole.
pub fn part_dir() -> String {
  format!("{ROOT}/{OWN_DIR}/part")
}

pub fn mark_file() -> String {
  format!("{ROOT}/{OWN_DIR}/mark")
}

/// Everything in the folder.
pub fn walk(files: &mut Files, go_on: GoOn) -> io::Result<Tree> {
  let mut tree = Tree::default();
  let mut queue = vec![(String::new(), 0usize)];
  let mut own = false;
  while let Some((rel, depth)) = queue.pop() {
    let mut nodes = files.list(&at(&rel), go_on)?;
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    for node in nodes {
      own |= node.name == OWN_DIR && rel.is_empty();
      if names::stays_out(&node.name) {
        continue;
      }
      let path = super::host::join(&rel, &node.name);
      if node.folder && depth < MAX_DEPTH {
        tree.add_dir(path.clone());
        queue.push((path, depth + 1));
      } else if node.file {
        tree.add_file(Entry {
          rel: path,
          size: node.size,
          time: node.time,
        });
      }
    }
  }
  // Our own folder is always there. Without it, the list was not whole.
  if own {
    Ok(tree)
  } else {
    Err(io::Error::other("Android's storage is not ready"))
  }
}

/// Put commands together into as few calls as their length allows.
pub fn batches(commands: impl IntoIterator<Item = String>) -> Vec<String> {
  let mut out: Vec<String> = Vec::new();
  for command in commands {
    match out.last_mut() {
      Some(last) if last.len() + command.len() + 1 < wire::MAX_COMMAND => {
        last.push(';');
        last.push_str(&command);
      }
      _ => out.push(command),
    }
  }
  out
}

pub fn run(
  serial: &Serial,
  commands: impl IntoIterator<Item = String>,
  go_on: GoOn,
) -> io::Result<()> {
  for batch in batches(commands) {
    let said = wire::shell(serial, &batch, go_on)?;
    if !said.trim().is_empty() {
      // Each step is checked by what is there afterwards. These words can
      // hold file names, so only their number goes to the log.
      log::info!("a folder command on {serial} said {} bytes", said.len());
    }
  }
  Ok(())
}

/// Make the folder ready, drop what a killed run left and what was deleted
/// long ago. False while the storage is not there yet.
pub fn prepare(serial: &Serial, go_on: GoOn) -> io::Result<bool> {
  let part = part_dir();
  let gone = gone_dir();
  let said = wire::shell(
    serial,
    &format!(
      "mkdir -p {ROOT}/{OWN_DIR} 2>&1 && rm -rf {part} && mkdir {part} && \
       old=$(($(date +%s)-{KEPT_SECS})); for d in {gone}/*; do \
       [ -d \"$d\" ] && [ \"${{d##*/}}\" -lt $old ] && rm -rf \"$d\"; done; \
       [ -d {part} ] && echo ready"
    ),
    go_on,
  )?;
  Ok(said.trim() == "ready")
}

/// Drop all that was deleted on the computer, when the space is needed.
pub fn drop_gone() -> String {
  format!("rm -rf {}", gone_dir())
}

/// Write all that Android has to its disk. False when that did not work.
///
/// Android goes on with this when nobody waits for it any more, for as long as
/// it takes. So nothing else may be in this command.
pub fn settle(serial: &Serial, go_on: GoOn) -> io::Result<bool> {
  let said = wire::shell_within(serial, "sync && echo settled", SETTLE, go_on)?;
  Ok(said.trim() == "settled")
}

/// Put the mark `to` in the place of the mark `from`. False when Android has
/// another one by now.
pub fn replace_mark(
  serial: &Serial,
  from: &str,
  to: &str,
  owner: &str,
  go_on: GoOn,
) -> io::Result<bool> {
  let command = replace_mark_command(from, to, owner);
  let said = wire::shell_within(serial, &command, MARK, go_on)?;
  Ok(said.trim() == "marked")
}

/// The new mark comes in one step: a round can read it at any time.
fn replace_mark_command(from: &str, to: &str, owner: &str) -> String {
  let file = mark_file();
  format!(
    "read -r m o < {file} && [ \"$m\" = {from} ] && echo '{to} {owner}' > {file}.new && \
     mv -f {file}.new {file} && echo marked"
  )
}

/// Android's version, and how many seconds its clock is ahead.
pub fn facts(serial: &Serial, now: i64, go_on: GoOn) -> io::Result<(u32, i64)> {
  let said = wire::shell(serial, "getprop ro.build.version.sdk; date +%s", go_on)?;
  let mut lines = said.lines().map(str::trim);
  let sdk = lines.next().and_then(|line| line.parse().ok()).unwrap_or(0);
  let ahead = lines
    .next()
    .and_then(|line| line.parse::<i64>().ok())
    .map_or(0, |then| then - now);
  // A few seconds are the time that the question took.
  Ok((sdk, if ahead.abs() > 5 { ahead } else { 0 }))
}

/// Free bytes of the shared storage.
pub fn free(serial: &Serial, go_on: GoOn) -> io::Result<u64> {
  let said = wire::shell(serial, "df -k /sdcard", go_on)?;
  parse_free(&said).ok_or_else(|| io::Error::other("Android did not say how much space is free"))
}

/// The fourth column of `df -k`, in bytes. Pure.
fn parse_free(text: &str) -> Option<u64> {
  let kib: u64 = text
    .lines()
    .rfind(|line| !line.trim().is_empty())?
    .split_whitespace()
    .nth(3)?
    .parse()
    .ok()?;
  Some(kib * 1024)
}

/// Tell the media library of an old Android about changed files.
pub fn index(serial: &Serial, sdk: u32, go_on: GoOn) -> io::Result<()> {
  if sdk >= INDEXES_BY_ITSELF {
    return Ok(());
  }
  wire::shell(
    serial,
    "am startservice -n com.android.providers.media/.MediaScannerService --es volume external",
    go_on,
  )?;
  Ok(())
}

/// Give whole files their names. `new` are in one waiting folder and go to
/// one folder, where none of them may replace a file.
pub fn place_new(waiting: &str, rel_dir: &str) -> String {
  let to = quote_arg(&at(rel_dir));
  // Without names in a batch the pattern stays as it is, and `mv` says so.
  format!("mkdir -p {to}; mv -n {waiting}/* {to}/; rm -rf {waiting}")
}

/// Replace a file, when it is still the one that the plan saw.
pub fn place_over(waiting: &str, rel: &str, expected: Stat) -> String {
  let to = quote_arg(&at(rel));
  format!(
    "[ \"$(stat -c '%s %Y' {to})\" = '{} {}' ] && mv -f {waiting} {to}",
    expected.size, expected.time
  )
}

/// Replace a file with one that is empty. The one with contents is kept.
pub fn place_empty(waiting: &str, rel: &str, now: i64) -> Vec<String> {
  let mut commands = put_away([rel], now);
  let to = quote_arg(&at(rel));
  commands.push(format!("[ -e {to} ] || mv {waiting} {to}"));
  commands
}

/// Give a file or folder another name, when nothing has it.
pub fn rename(from: &str, to: &str) -> String {
  let to = quote_arg(&at(to));
  // `mv` would put a folder into another one of that name.
  format!("[ -e {to} ] || mv {} {to}", quote_arg(&at(from)))
}

/// Delete copies whose originals are on the computer.
pub fn remove<'a>(rels: impl IntoIterator<Item = &'a str>) -> Vec<String> {
  one_call("rm -f", rels, "")
}

/// Take files away that were deleted on the computer. They are kept for a
/// while, below the time `now`.
pub fn put_away<'a>(rels: impl IntoIterator<Item = &'a str>, now: i64) -> Vec<String> {
  let mut folders: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
  for rel in rels {
    let dir = rel.rsplit_once('/').map_or("", |(dir, _)| dir);
    folders.entry(dir).or_default().push(rel);
  }
  let mut commands = Vec::new();
  for (dir, files) in folders {
    let to = format!("{}/{now}/{dir}", gone_dir());
    let to = quote_arg(to.trim_end_matches('/'));
    commands.push(format!("mkdir -p {to}"));
    commands.extend(one_call("mv -n", files, &format!(" {to}/")));
  }
  commands
}

pub fn make_dirs<'a>(rels: impl IntoIterator<Item = &'a str>) -> Vec<String> {
  one_call("mkdir -p", rels, "")
}

/// Move files into a folder under the names that they have.
pub fn move_into<'a>(rels: impl IntoIterator<Item = &'a str>, dir: &str) -> Vec<String> {
  one_call("mv -n", rels, &format!(" {}/", quote_arg(&at(dir))))
}

/// One start of a program for many paths, as far as a command can be long.
fn one_call<'a>(program: &str, rels: impl IntoIterator<Item = &'a str>, end: &str) -> Vec<String> {
  let mut commands: Vec<String> = Vec::new();
  let mut line = String::new();
  for rel in rels {
    let path = quote_arg(&at(rel));
    if !line.is_empty() && line.len() + path.len() + end.len() + 2 > wire::MAX_COMMAND / 2 {
      commands.push(format!("{line}{end}"));
      line.clear();
    }
    if line.is_empty() {
      line.push_str(program);
    }
    line.push(' ');
    line.push_str(&path);
  }
  if !line.is_empty() {
    commands.push(format!("{line}{end}"));
  }
  commands
}

pub fn remove_dir(rel: &str) -> String {
  format!("rmdir {} 2>/dev/null", quote_arg(&at(rel)))
}

/// The SHA-256 of files, by path. A file that cannot be read is left out.
pub fn digests<'a>(
  serial: &Serial,
  files: impl IntoIterator<Item = (&'a str, u64)>,
  go_on: GoOn,
) -> io::Result<BTreeMap<String, String>> {
  let mut found = BTreeMap::new();
  let mut rels = Vec::new();
  let mut bytes = 0u64;
  for (rel, size) in files {
    rels.push(rel);
    bytes = bytes.max(size);
  }
  // One line comes for each file, so the largest one sets the longest silence.
  let silence = Duration::from_secs(60 + bytes / SLOW_READ);
  for command in one_call("sha256sum", rels, " 2>/dev/null") {
    let said = wire::shell_within(serial, &command, silence, go_on)?;
    found.extend(read_digests(&said));
  }
  Ok(found)
}

/// Lines of `sha256sum`: 64 digits, two spaces and the path. Pure.
fn read_digests(text: &str) -> Vec<(String, String)> {
  text
    .lines()
    .filter_map(|line| {
      let (digest, path) = line.trim_end_matches('\r').split_once("  ")?;
      let rel = path.strip_prefix(ROOT)?.strip_prefix('/')?;
      (digest.len() == 64).then(|| (rel.to_string(), digest.to_ascii_lowercase()))
    })
    .collect()
}

/// Move what is left of another folder out of the way, to `Download`.
pub fn set_apart(name: &str) -> String {
  let to = quote_arg(&format!("/sdcard/Download/{name}"));
  format!(
    "rm -rf {ROOT}/{OWN_DIR}/part {ROOT}/{OWN_DIR}/mark; cd {ROOT} && {{ d={to}; n=2; \
     while [ -e \"$d\" ]; do d={to}\" $n\"; n=$((n+1)); done; \
     for f in * .[!.]*; do [ -e \"$f\" ] && [ \"$f\" != {OWN_DIR} ] && mkdir -p \"$d\" && mv -n \"$f\" \"$d\"/; done; \
     cd /; rmdir {ROOT}/{OWN_DIR} {ROOT} 2>/dev/null; }}"
  )
}

/// The command that prints a line for each change in these folders. It makes
/// [`WATCH_PROOF`] until it gets a line of input, so that the caller knows when
/// the watch works: the folder itself is watched last. It ends when its input
/// does, which is when EmuFleet or the connection is gone. `None` when there
/// are too many folders.
pub fn watch_command(tree: &Tree) -> Option<String> {
  if tree.dirs.len() > MAX_WATCHED {
    return None;
  }
  let mut command = "inotifyd -".to_string();
  for rel in tree
    .dirs
    .values()
    .map(String::as_str)
    .chain(std::iter::once(""))
  {
    // Changed, closed after writing, moved in and out, new, deleted.
    command.push(' ');
    command.push_str(&quote_arg(&format!("{}:cwmynd", at(rel))));
  }
  command.push_str(&format!(
    " & p=$!; n=0; while [ $n -lt 100 ] && ! read -t 0.1 x; do \
     : > {ROOT}/{WATCH_PROOF}; n=$((n+1)); done; rm -f {ROOT}/{WATCH_PROOF}; \
     cat >/dev/null; kill $p"
  ));
  (command.len() < 4 * wire::MAX_COMMAND - 1024).then_some(command)
}

/// What a line of [`watch_command`] says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
  /// A file that takes part changed.
  Change,
  /// All folders are watched now.
  Ready,
  Nothing,
}

pub fn read_watch(line: &str) -> Said {
  let mut parts = line.trim_end_matches(['\r', '\n']).split('\t');
  let (Some(_), Some(_)) = (parts.next(), parts.next()) else {
    return Said::Nothing;
  };
  match parts.next() {
    Some(WATCH_PROOF) => Said::Ready,
    Some(name) if names::stays_out(name) => Said::Nothing,
    _ => Said::Change,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn every_name_is_quoted() {
    assert_eq!(
      remove(["it's $HOME `x`.png", "b"]),
      [r"rm -f '/sdcard/Computer/it'\''s $HOME `x`.png' /sdcard/Computer/b"]
    );
    assert_eq!(
      place_over(
        "/w/1",
        "a b.txt",
        Stat {
          size: 3,
          time: 1_700_000_000
        }
      ),
      "[ \"$(stat -c '%s %Y' '/sdcard/Computer/a b.txt')\" = '3 1700000000' ] \
       && mv -f /w/1 '/sdcard/Computer/a b.txt'"
    );
  }

  #[test]
  fn commands_are_joined_up_to_the_limit() {
    let commands: Vec<_> = (0..2000).map(|n| rename(&format!("a {n}"), "b")).collect();
    let calls = batches(commands.clone());
    assert!(calls.len() > 1 && calls.len() < 20, "{}", calls.len());
    assert!(calls.iter().all(|call| call.len() <= wire::MAX_COMMAND));
    let joined: usize = calls.iter().map(|call| call.split(';').count()).sum();
    assert_eq!(joined, commands.len());

    let names: Vec<String> = (0..2000).map(|n| format!("file {n}")).collect();
    let moves = move_into(names.iter().map(String::as_str), "to here");
    assert!(moves.len() > 1 && moves.len() < 20, "{}", moves.len());
    assert!(moves.iter().all(|call| {
      call.starts_with("mv -n '/sdcard/Computer/file ")
        && call.ends_with(" '/sdcard/Computer/to here'/")
        && call.len() <= wire::MAX_COMMAND
    }));
    let moved: usize = moves
      .iter()
      .map(|call| call.matches("/file ").count())
      .sum();
    assert_eq!(moved, names.len());
  }

  #[test]
  fn the_free_space_of_both_forms_of_df_is_read() {
    let new = "Filesystem     1K-blocks   Used Available Use% Mounted on\n\
               /dev/fuse        6082144 892460   5047472  16% /storage/emulated\n";
    assert_eq!(parse_free(new), Some(5_047_472 * 1024));
    let old = "Filesystem     1K-blocks  Used Available Use% Mounted on\r\n\
               /data/media      6094400 63752   6014264   2% /storage/emulated\r\n";
    assert_eq!(parse_free(old), Some(6_014_264 * 1024));
    assert_eq!(parse_free("df: /sdcard: No such file or directory"), None);
  }

  #[test]
  fn deleted_files_are_put_away_with_their_folders() {
    assert_eq!(
      put_away(
        ["a.txt", "My photos/1.jpg", "My photos/2.jpg"],
        1_700_000_000
      ),
      [
        "mkdir -p /sdcard/Computer/.emufleet/gone/1700000000",
        "mv -n /sdcard/Computer/a.txt /sdcard/Computer/.emufleet/gone/1700000000/",
        "mkdir -p '/sdcard/Computer/.emufleet/gone/1700000000/My photos'",
        "mv -n '/sdcard/Computer/My photos/1.jpg' '/sdcard/Computer/My photos/2.jpg' \
         '/sdcard/Computer/.emufleet/gone/1700000000/My photos'/",
      ]
    );
  }

  #[cfg(unix)]
  #[test]
  fn a_mark_replaces_only_the_one_that_it_follows() {
    let dir = tempfile::tempdir().expect("dir");
    let folder = dir.path().to_str().expect("path");
    std::fs::create_dir(dir.path().join(OWN_DIR)).expect("folder");
    let mark = dir.path().join(OWN_DIR).join("mark");
    let run = |from, to| {
      let command = replace_mark_command(from, to, "owner").replace(ROOT, folder);
      let out = std::process::Command::new("sh")
        .args(["-c", &command])
        .output()
        .expect("sh");
      String::from_utf8_lossy(&out.stdout).trim() == "marked"
    };
    let now = || std::fs::read_to_string(&mark).unwrap_or_default();

    assert!(!run("one", "two"), "there is no mark");
    std::fs::write(&mark, "one owner\n").expect("mark");
    assert!(run("one", "two"));
    assert_eq!(now(), "two owner\n");
    assert!(!run("one", "three"), "it comes too late");
    assert_eq!(now(), "two owner\n");
  }

  #[test]
  fn digests_are_read_with_their_paths() {
    let digest = "a".repeat(64);
    let text =
      format!("{digest}  /sdcard/Computer/My  photos/ü 1.png\r\nsha256sum: x: No such file\n");
    assert_eq!(
      read_digests(&text),
      [("My  photos/ü 1.png".to_string(), digest)]
    );
  }

  #[test]
  fn events_of_hidden_files_do_not_count() {
    let said = |line| read_watch(line);
    assert_eq!(said("n\t/sdcard/Computer\ta.txt\n"), Said::Change);
    assert_eq!(said("y\t/sdcard/Computer/sub\tü 1.png\r\n"), Said::Change);
    assert_eq!(
      said("n\t/sdcard/Computer\t.pending-1-a.jpg\n"),
      Said::Nothing
    );
    assert_eq!(said("n\t/sdcard/Computer\t.emufleet-watch\n"), Said::Ready);
    assert_eq!(said("inotifyd: not found"), Said::Nothing);
  }

  #[test]
  fn the_watch_covers_the_folder_and_the_folders_in_it() {
    let mut tree = Tree::default();
    tree.add_dir("My photos".into());
    let command = watch_command(&tree).expect("command");
    assert!(command.starts_with(
      "inotifyd - '/sdcard/Computer/My photos:cwmynd' /sdcard/Computer:cwmynd & p=$!"
    ));
    for n in 0..500 {
      tree.add_dir(format!("d{n}"));
    }
    assert_eq!(watch_command(&tree), None);
  }
}
