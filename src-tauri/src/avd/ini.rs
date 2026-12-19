//! Order-preserving patcher for the AVD's `config.ini`.
//!
//! `config.ini` is **not** owned by EmuFleet. The emulator writes
//! `hw.device.hash2`, the `fastboot.*` block, `target=`, `sdcard.size`, and it
//! rewrites `disk.dataPartition.size` itself whenever it applies the 6 GiB
//! floor. Android Studio adds more still (`tag.ids`, `tag.displaynames`,
//! `hw.sensors.*`). A live file from this machine, for reference:
//!
//! ```text
//! AvdId=hoooh
//! disk.dataPartition.size=32G
//! hw.device.hash2=MD5:b5808f7769fd026afce59cb3aa3bb46c
//! hw.initialOrientation=portrait
//! sdcard.size=512M
//! target=android-36
//! ```
//!
//! So an edit must be a *patch*: read the file, replace the values we own, and
//! write every other byte back exactly as it was. Regenerating the file from a
//! fixed key set (which is what `avd_manager::build_config_ini` does, correctly,
//! at creation time) would silently drop all of the above.
//!
//! [`IniFile`] therefore stores each physical line, its exact separator run and
//! its own terminator, so an unmodified round trip is byte-identical for both
//! LF and CRLF files.

use std::fs;
use std::path::{Path, PathBuf};

/// One physical line of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Line {
  /// A `key=value` line. `prefix` is every byte up to and including the `=`
  /// plus any blanks that follow it; `suffix` is the blank run after the
  /// value. Keeping both means `prefix + value + suffix` reproduces the
  /// original bytes for any spacing style.
  Pair {
    key: String,
    prefix: String,
    value: String,
    suffix: String,
    ending: &'static str,
  },
  /// A comment, a blank line, or anything without an `=`.
  Other { raw: String, ending: &'static str },
}

impl Line {
  fn ending(&self) -> &'static str {
    match self {
      Line::Pair { ending, .. } | Line::Other { ending, .. } => ending,
    }
  }

  fn set_ending(&mut self, new_ending: &'static str) {
    match self {
      Line::Pair { ending, .. } | Line::Other { ending, .. } => *ending = new_ending,
    }
  }

  fn write_into(&self, out: &mut String) {
    match self {
      Line::Pair {
        prefix,
        value,
        suffix,
        ending,
        ..
      } => {
        out.push_str(prefix);
        out.push_str(value);
        out.push_str(suffix);
        out.push_str(ending);
      }
      Line::Other { raw, ending } => {
        out.push_str(raw);
        out.push_str(ending);
      }
    }
  }
}

/// A parsed `config.ini` that can be modified and written back without
/// disturbing anything it does not understand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniFile {
  /// A UTF-8 BOM, if the file opened with one. Preserved verbatim.
  bom: bool,
  lines: Vec<Line>,
}

/// Splits a raw chunk from `split_inclusive('\n')` into its body and its
/// terminator.
fn split_terminator(chunk: &str) -> (&str, &'static str) {
  match chunk.strip_suffix('\n') {
    Some(rest) => match rest.strip_suffix('\r') {
      Some(rest) => (rest, "\r\n"),
      None => (rest, "\n"),
    },
    None => (chunk, ""),
  }
}

fn parse_line(body: &str, ending: &'static str) -> Line {
  let trimmed = body.trim_start();
  let is_comment = trimmed.starts_with('#') || trimmed.starts_with(';');
  if is_comment || trimmed.is_empty() {
    return Line::Other {
      raw: body.to_string(),
      ending,
    };
  }
  let Some(equals) = body.find('=') else {
    return Line::Other {
      raw: body.to_string(),
      ending,
    };
  };
  let key = body[..equals].trim();
  if key.is_empty() {
    return Line::Other {
      raw: body.to_string(),
      ending,
    };
  }
  let raw_value = &body[equals + 1..];
  let value = raw_value.trim();
  // Byte offsets, so any spacing (including none) round trips exactly.
  let value_start = equals + 1 + (raw_value.len() - raw_value.trim_start().len());
  let value_end = value_start + value.len();
  Line::Pair {
    key: key.to_string(),
    prefix: body[..value_start].to_string(),
    value: value.to_string(),
    suffix: body[value_end..].to_string(),
    ending,
  }
}

impl IniFile {
  /// Parse an in-memory `config.ini` body.
  pub fn parse(body: &str) -> Self {
    let (bom, body) = match body.strip_prefix('\u{feff}') {
      Some(rest) => (true, rest),
      None => (false, body),
    };
    let lines = body
      .split_inclusive('\n')
      .map(|chunk| {
        let (line, ending) = split_terminator(chunk);
        parse_line(line, ending)
      })
      .collect();
    Self { bom, lines }
  }

  /// Serialise back to bytes. Unmodified input round trips byte-identically.
  pub fn to_string_lossless(&self) -> String {
    let mut out = String::new();
    if self.bom {
      out.push('\u{feff}');
    }
    for line in &self.lines {
      line.write_into(&mut out);
    }
    out
  }

  pub fn load(path: &Path) -> Result<Self, String> {
    let body =
      fs::read_to_string(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    Ok(Self::parse(&body))
  }

  /// Write the file back through a sibling temp file, so a crash mid-write
  /// cannot leave the AVD with a truncated `config.ini`.
  pub fn save(&self, path: &Path) -> Result<(), String> {
    let temp = temp_sibling(path);
    fs::write(&temp, self.to_string_lossless())
      .map_err(|error| format!("write {}: {error}", temp.display()))?;
    fs::rename(&temp, path).map_err(|error| {
      let _ = fs::remove_file(&temp);
      format!("replace {}: {error}", path.display())
    })
  }

  /// The line ending to use for a line appended to this file: whatever the
  /// file's own last terminated line used, else LF.
  fn preferred_ending(&self) -> &'static str {
    self
      .lines
      .iter()
      .rev()
      .map(Line::ending)
      .find(|ending| !ending.is_empty())
      .unwrap_or("\n")
  }

  pub fn get(&self, key: &str) -> Option<&str> {
    self.lines.iter().find_map(|line| match line {
      Line::Pair {
        key: found, value, ..
      } if found == key => Some(value.as_str()),
      _ => None,
    })
  }

  /// Parse a key as an unsigned integer, ignoring a value that is not one.
  pub fn get_u32(&self, key: &str) -> Option<u32> {
    self.get(key)?.parse().ok()
  }

  /// Parse a key as an ini `diskSize`: a byte count, optionally suffixed.
  pub fn get_size(&self, key: &str) -> Option<u64> {
    parse_size(self.get(key)?)
  }

  /// Set `key` to `value`, updating **every** occurrence so the written value
  /// is what the emulator reads whether its parser keeps the first or the last
  /// duplicate. Appends the key when it is absent.
  ///
  /// Rejects a value containing a line break: that would inject a second key
  /// rather than set this one.
  pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
    if value.contains('\n') || value.contains('\r') {
      return Err(format!("value for {key} contains a line break"));
    }
    let mut found = false;
    for line in &mut self.lines {
      if let Line::Pair {
        key: existing,
        value: slot,
        ..
      } = line
        && existing == key
      {
        found = true;
        slot.clear();
        slot.push_str(value);
      }
    }
    if found {
      return Ok(());
    }
    let ending = self.preferred_ending();
    // A file whose last line has no terminator needs one before the append,
    // otherwise the new key lands on the end of the old last line.
    if let Some(last) = self.lines.last_mut()
      && last.ending().is_empty()
    {
      last.set_ending(ending);
    }
    self.lines.push(Line::Pair {
      key: key.to_string(),
      prefix: format!("{key}="),
      value: value.to_string(),
      suffix: String::new(),
      ending,
    });
    Ok(())
  }

  pub fn set_u64(&mut self, key: &str, value: u64) -> Result<(), String> {
    self.set(key, &value.to_string())
  }
}

fn temp_sibling(path: &Path) -> PathBuf {
  let mut name = path
    .file_name()
    .map(|name| name.to_string_lossy().into_owned())
    .unwrap_or_else(|| "config.ini".to_string());
  name.push_str(".emufleet-tmp");
  path.with_file_name(name)
}

/// Parse an ini `diskSize` value into bytes.
///
/// The emulator writes both forms: `disk.dataPartition.size=6442450944` (what
/// EmuFleet emits at creation) and `disk.dataPartition.size=32G` (what a live
/// Android Studio AVD on this machine carries). A bare number is bytes; the
/// `k`/`m`/`g` suffixes are binary multiples and may carry a trailing `b`.
pub fn parse_size(value: &str) -> Option<u64> {
  let value = value.trim();
  if value.is_empty() {
    return None;
  }
  let lowered = value.to_ascii_lowercase();
  let stripped = lowered.strip_suffix('b').unwrap_or(&lowered);
  let (digits, multiplier) = match stripped.chars().last()? {
    'k' => (&stripped[..stripped.len() - 1], 1024_u64),
    'm' => (&stripped[..stripped.len() - 1], 1024 * 1024),
    'g' => (&stripped[..stripped.len() - 1], 1024 * 1024 * 1024),
    't' => (&stripped[..stripped.len() - 1], 1024_u64.pow(4)),
    _ => (stripped, 1),
  };
  let digits = digits.trim();
  if digits.is_empty() {
    return None;
  }
  // `diskSizeToString` can emit one decimal place ("6.0G"), so accept a
  // fraction rather than rejecting a value the emulator itself wrote.
  match digits.split_once('.') {
    None => digits.parse::<u64>().ok()?.checked_mul(multiplier),
    Some((whole, fraction)) => {
      if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
      }
      let whole: u64 = whole.parse().ok()?;
      let fraction_value: u64 = fraction.parse().ok()?;
      let scale = 10_u64.checked_pow(u32::try_from(fraction.len()).ok()?)?;
      let whole_bytes = whole.checked_mul(multiplier)?;
      let fraction_bytes = fraction_value.checked_mul(multiplier)? / scale;
      whole_bytes.checked_add(fraction_bytes)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  /// The exact shape of a live Android Studio `config.ini` from this machine,
  /// abridged: mixed key styles, a comment, a blank line, a suffixed disk size
  /// and keys EmuFleet never writes.
  const FIXTURE: &str = "\
# a comment the emulator left behind
AvdId=hoooh
PlayStore.enabled=true
disk.dataPartition.size=32G
fastboot.chosenSnapshotFile=

hw.device.hash2=MD5:b5808f7769fd026afce59cb3aa3bb46c
hw.initialOrientation=portrait
hw.lcd.height = 2424
sdcard.size=512M
target=android-36
";

  #[test]
  fn unmodified_lf_file_round_trips_byte_for_byte() {
    let parsed = IniFile::parse(FIXTURE);
    assert_eq!(parsed.to_string_lossless(), FIXTURE);
  }

  #[test]
  fn unmodified_crlf_file_round_trips_byte_for_byte() {
    let crlf = FIXTURE.replace('\n', "\r\n");
    let parsed = IniFile::parse(&crlf);
    assert_eq!(parsed.to_string_lossless(), crlf);
  }

  #[test]
  fn a_file_without_a_trailing_newline_round_trips() {
    let body = "AvdId=x\nhw.ramSize=2048";
    assert_eq!(IniFile::parse(body).to_string_lossless(), body);
  }

  #[test]
  fn an_empty_file_round_trips() {
    assert_eq!(IniFile::parse("").to_string_lossless(), "");
  }

  #[test]
  fn a_bom_survives_the_round_trip() {
    let body = "\u{feff}AvdId=x\n";
    let parsed = IniFile::parse(body);
    assert_eq!(parsed.get("AvdId"), Some("x"));
    assert_eq!(parsed.to_string_lossless(), body);
  }

  #[test]
  fn mixed_line_endings_round_trip_each_line_as_it_was() {
    let body = "a=1\r\nb=2\nc=3\r\n";
    assert_eq!(IniFile::parse(body).to_string_lossless(), body);
  }

  #[test]
  fn values_are_read_back_trimmed() {
    let parsed = IniFile::parse(FIXTURE);
    assert_eq!(parsed.get("hw.lcd.height"), Some("2424"));
    assert_eq!(parsed.get_u32("hw.lcd.height"), Some(2424));
    assert_eq!(parsed.get("fastboot.chosenSnapshotFile"), Some(""));
    assert_eq!(parsed.get("nope"), None);
    assert_eq!(parsed.get("target"), Some("android-36"));
    assert_eq!(parsed.get_u32("target"), None, "not an integer");
  }

  #[test]
  fn setting_a_value_preserves_the_original_spacing() {
    let mut parsed = IniFile::parse(FIXTURE);
    parsed.set("hw.lcd.height", "1840").expect("set");
    let out = parsed.to_string_lossless();
    assert!(out.contains("hw.lcd.height = 1840\n"), "{out}");
  }

  #[test]
  fn setting_a_value_touches_nothing_else() {
    let mut parsed = IniFile::parse(FIXTURE);
    parsed
      .set("hw.initialOrientation", "landscape")
      .expect("set");
    let out = parsed.to_string_lossless();
    assert_eq!(out, FIXTURE.replace("portrait", "landscape"));
  }

  #[test]
  fn an_absent_key_is_appended_with_the_files_own_ending() {
    let crlf = "AvdId=x\r\n";
    let mut parsed = IniFile::parse(crlf);
    parsed.set("hw.ramSize", "4096").expect("set");
    assert_eq!(
      parsed.to_string_lossless(),
      "AvdId=x\r\nhw.ramSize=4096\r\n"
    );
  }

  #[test]
  fn appending_to_an_unterminated_file_terminates_the_old_last_line() {
    let mut parsed = IniFile::parse("AvdId=x");
    parsed.set("hw.ramSize", "4096").expect("set");
    assert_eq!(parsed.to_string_lossless(), "AvdId=x\nhw.ramSize=4096\n");
  }

  #[test]
  fn every_duplicate_of_a_key_is_updated() {
    let mut parsed = IniFile::parse("hw.ramSize=1024\nother=1\nhw.ramSize=2048\n");
    parsed.set("hw.ramSize", "4096").expect("set");
    assert_eq!(
      parsed.to_string_lossless(),
      "hw.ramSize=4096\nother=1\nhw.ramSize=4096\n"
    );
  }

  #[test]
  fn a_value_with_a_line_break_is_refused() {
    let mut parsed = IniFile::parse("a=1\n");
    let error = parsed.set("a", "1\nb=2").expect_err("must refuse");
    assert!(error.contains("line break"), "{error}");
    assert_eq!(parsed.to_string_lossless(), "a=1\n");
  }

  #[test]
  fn comments_and_blank_lines_are_never_parsed_as_pairs() {
    let parsed = IniFile::parse("# k=v\n; k2=v2\n\n  \nreal=1\n");
    assert_eq!(parsed.get("# k"), None);
    assert_eq!(parsed.get("k"), None);
    assert_eq!(parsed.get("k2"), None);
    assert_eq!(parsed.get("real"), Some("1"));
  }

  #[test]
  fn a_line_without_an_equals_is_preserved_verbatim() {
    let body = "garbage line\nreal=1\n";
    let mut parsed = IniFile::parse(body);
    parsed.set("real", "2").expect("set");
    assert_eq!(parsed.to_string_lossless(), "garbage line\nreal=2\n");
  }

  #[test]
  fn a_value_may_itself_contain_an_equals_sign() {
    let parsed = IniFile::parse("hw.device.hash2=MD5:ab=cd\n");
    assert_eq!(parsed.get("hw.device.hash2"), Some("MD5:ab=cd"));
    assert_eq!(parsed.to_string_lossless(), "hw.device.hash2=MD5:ab=cd\n");
  }

  #[test]
  fn load_and_save_round_trip_on_disk() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("config.ini");
    fs::write(&path, FIXTURE).expect("write");

    let parsed = IniFile::load(&path).expect("load");
    parsed.save(&path).expect("save");
    assert_eq!(fs::read_to_string(&path).expect("read"), FIXTURE);
    assert!(
      !dir.path().join("config.ini.emufleet-tmp").exists(),
      "the temp file must be renamed away"
    );
  }

  #[test]
  fn save_works_through_a_path_containing_a_space() {
    // The default devices dir on macOS lives under "Application Support".
    let dir = TempDir::new().expect("tempdir");
    let nested = dir
      .path()
      .join("Application Support")
      .join("emufleet_a.avd");
    fs::create_dir_all(&nested).expect("mkdir");
    let path = nested.join("config.ini");
    fs::write(&path, FIXTURE).expect("write");

    let mut parsed = IniFile::load(&path).expect("load");
    parsed.set("hw.ramSize", "3072").expect("set");
    parsed.save(&path).expect("save");
    assert!(
      fs::read_to_string(&path)
        .expect("read")
        .contains("hw.ramSize=3072")
    );
  }

  #[test]
  fn disk_sizes_parse_in_both_forms_the_emulator_writes() {
    assert_eq!(parse_size("6442450944"), Some(6_442_450_944));
    assert_eq!(parse_size("32G"), Some(34_359_738_368));
    assert_eq!(parse_size("512M"), Some(536_870_912));
    assert_eq!(parse_size("1024k"), Some(1_048_576));
    assert_eq!(parse_size("6g"), Some(6_442_450_944));
    assert_eq!(parse_size("8GB"), Some(8_589_934_592));
    assert_eq!(parse_size(" 2G "), Some(2_147_483_648));
    assert_eq!(parse_size("6.0G"), Some(6_442_450_944));
    assert_eq!(parse_size("6.5G"), Some(6_979_321_856));
  }

  #[test]
  fn a_nonsense_disk_size_is_rejected_rather_than_guessed() {
    assert_eq!(parse_size(""), None);
    assert_eq!(parse_size("  "), None);
    assert_eq!(parse_size("G"), None);
    assert_eq!(parse_size("-1"), None);
    assert_eq!(parse_size("lots"), None);
    assert_eq!(parse_size("6.G"), None);
    assert_eq!(parse_size("6.xG"), None);
  }

  #[test]
  fn an_overflowing_disk_size_is_rejected_rather_than_wrapping() {
    assert_eq!(parse_size("99999999999999999999G"), None);
    assert_eq!(parse_size("18446744073709551615T"), None);
  }

  #[test]
  fn get_size_reads_the_live_suffixed_form() {
    let parsed = IniFile::parse(FIXTURE);
    assert_eq!(
      parsed.get_size("disk.dataPartition.size"),
      Some(34_359_738_368)
    );
    assert_eq!(parsed.get_size("sdcard.size"), Some(536_870_912));
  }

  #[test]
  fn set_u64_writes_a_plain_byte_count() {
    let mut parsed = IniFile::parse(FIXTURE);
    parsed
      .set_u64("disk.dataPartition.size", 8_589_934_592)
      .expect("set");
    assert_eq!(
      parsed.get("disk.dataPartition.size"),
      Some("8589934592"),
      "a bare byte count is unambiguous to the emulator's diskSize parser"
    );
  }
}
