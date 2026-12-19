//! Packet capture, live and at launch.
//!
//! # There are two captures, and only one of them needs a restart
//!
//! The brief for this module assumed capture was launch-time only. It is not,
//! on this emulator. `emulator -help-tcpdump` says so itself:
//!
//! ```text
//!   you can also start/stop the packet capture dynamically through the console;
//!   see the 'network capture start' and 'network capture stop' commands for
//!   details.
//! ```
//!
//! and the verb is really there (`adb -s emulator-5554 emu help network capture`):
//!
//! ```text
//!    network capture start            start network capture
//!    network capture stop             stop network capture
//! ```
//!
//! So:
//!
//! * [`CaptureMode::Live`] — `network capture start <file>` / `network capture
//!   stop`. Takes effect at once, needs no restart, and can be started and
//!   stopped as often as you like. It cannot see anything that happened before
//!   it was started.
//! * [`CaptureMode::FromBoot`] — `-tcpdump <file>` on the launch command line.
//!   The only way to capture the boot itself, and the only one that genuinely
//!   requires a restart.
//!
//! Both write the same thing: "all Ethernet packets, and is not limited to TCP
//! connections" (`-help-tcpdump`), in libpcap format, openable in Wireshark.
//!
//! # `wifi` does not capture
//!
//! Checked directly rather than assumed. The `wifi` verb has exactly three
//! sub-commands and none of them capture:
//!
//! ```text
//!    wifi add              add new WiFi SSID
//!    wifi block            block network access on SSID
//!    wifi unblock          unblock network access on SSID
//! ```
//!
//! `wifi capture` answers `KO:  bad sub-command`. Live capture is
//! `network capture`, never `wifi`.
//!
//! # Verified file format
//!
//! A capture taken from the running emulator on this machine, byte for byte:
//!
//! ```text
//! d4 c3 b2 a1  02 00  04 00  00000000  00000000  ff ff 00 00  01 00 00 00
//! ^magic       ^v2    ^v4    ^thiszone ^sigfigs  ^snaplen     ^linktype 1
//! ```
//!
//! `file(1)` agrees: "pcap capture file, microsecond ts (little-endian) -
//! version 2.4 (Ethernet, capture length 65535)". A capture that caught nothing
//! is **exactly** 24 bytes — the header and no records — which is why
//! [`PcapFile`] reports that as its own state rather than as a broken file.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::{NetError, NetErrorKind};

/// The libpcap global header length, in bytes. Verified above.
pub const PCAP_HEADER_LEN: usize = 24;

/// One libpcap per-record header: `ts_sec`, `ts_usec`, `incl_len`, `orig_len`,
/// four 32-bit fields.
const PCAP_RECORD_HEADER_LEN: usize = 16;

/// Bytes one status call reads to count packets. A count reads only the part
/// of the file it has not seen yet, so a large capture catches up over a few
/// calls instead of blocking one.
pub const COUNT_STEP_BYTES: u64 = 32 * 1024 * 1024;

/// A capture stops when its file grows past this. A forgotten capture would
/// otherwise fill the disk.
pub const MAX_CAPTURE_BYTES: u64 = 1024 * 1024 * 1024;

// ---------------------------------------------------------------------------
// Which capture
// ---------------------------------------------------------------------------

/// Which of the two captures a request means.
///
/// Whether a restart is needed is deliberately *not* a method here. It is
/// [`CaptureStatus::restart_required`], computed from what the running
/// instance was actually started with — a mode alone cannot know whether the
/// device is already capturing, and a constant answer would be wrong half the
/// time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CaptureMode {
  /// `network capture start <file>`. Starts now, no restart.
  Live,
  /// `-tcpdump <file>`. Applies at the next start and captures the boot.
  FromBoot,
}

// ---------------------------------------------------------------------------
// Capture destinations
// ---------------------------------------------------------------------------

/// A validated destination for a capture.
///
/// Constructed only through [`CaptureFile::new`], so anything holding one is
/// holding a path the console can actually receive.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureFile {
  path: PathBuf,
}

impl CaptureFile {
  /// Validate a capture destination.
  ///
  /// Two rules, both from the tools rather than from taste:
  ///
  /// * **Spaces only through a link.** The console splits its arguments on
  ///   whitespace, so `network capture start /Users/my name/x.pcap` becomes a
  ///   capture to `/Users/my`. On macOS and Linux the console gets a link
  ///   with no space that points at the file ([`CaptureFile::console_arg`]).
  ///   Windows has no such link for a normal user, so a space is refused
  ///   there.
  /// * **Absolute.** A relative path is resolved against the *emulator's*
  ///   working directory, not this app's, so the file lands somewhere the user
  ///   cannot predict.
  pub fn new(path: impl Into<PathBuf>) -> Result<Self, NetError> {
    let path = path.into();
    let text = path.to_string_lossy().to_string();
    if text.trim().is_empty() {
      return Err(invalid("Choose a file to save the capture to."));
    }
    if text.chars().any(char::is_control) {
      return Err(invalid(
        "A capture file path cannot contain control characters.",
      ));
    }
    if cfg!(windows) && text.chars().any(char::is_whitespace) {
      return Err(invalid(format!(
        "The emulator console splits its arguments on spaces, so a capture cannot be written to \"{text}\". Choose a folder with no spaces in its name."
      )));
    }
    if !path.is_absolute() {
      return Err(invalid(format!(
        "\"{text}\" is a relative path. A capture path is resolved by the emulator, not by this app, so it has to be a full path."
      )));
    }
    Ok(Self { path })
  }

  /// The path as text, for the launch flag and for display.
  pub fn as_str(&self) -> String {
    self.path.to_string_lossy().to_string()
  }

  /// The path as the console can receive it: the path itself, or a link with
  /// no space in a folder only this user can open, pointing at it.
  pub fn console_arg(&self) -> Result<String, NetError> {
    let text = self.as_str();
    if !text.chars().any(char::is_whitespace) {
      return Ok(text);
    }
    let link = console_link(&self.path)?;
    let link_text = link.to_string_lossy().to_string();
    if link_text.chars().any(char::is_whitespace) {
      return Err(invalid(format!(
        "The emulator console splits its arguments on spaces, so a capture cannot be written to \"{text}\". Choose a folder with no spaces in its name."
      )));
    }
    Ok(link_text)
  }

  /// The destination as a path.
  pub fn path(&self) -> &Path {
    &self.path
  }

  /// The `-tcpdump <file>` pair for a launch command line.
  pub fn launch_flags(&self) -> Vec<String> {
    vec!["-tcpdump".to_string(), self.as_str()]
  }

  /// The directory that has to exist before a capture can start.
  ///
  /// The emulator answers `KO: could not start capture: No such file or
  /// directory` when it does not, which names no path at all.
  pub fn parent(&self) -> Option<&Path> {
    self.path.parent()
  }
}

/// A link with no space, in the temporary folder, to `target`.
#[cfg(unix)]
fn console_link(target: &Path) -> Result<PathBuf, NetError> {
  use std::hash::{DefaultHasher, Hash, Hasher};
  use std::os::unix::fs::DirBuilderExt;
  let dir = std::env::temp_dir().join("emufleet-capture-links");
  let failed = |e: std::io::Error| invalid(format!("Could not make a link for the capture: {e}"));
  std::fs::DirBuilder::new()
    .recursive(true)
    .mode(0o700)
    .create(&dir)
    .map_err(failed)?;
  let mut hasher = DefaultHasher::new();
  target.hash(&mut hasher);
  let link = dir.join(format!("{:016x}.pcap", hasher.finish()));
  let _ = std::fs::remove_file(&link);
  std::os::unix::fs::symlink(target, &link).map_err(failed)?;
  Ok(link)
}

#[cfg(not(unix))]
fn console_link(target: &Path) -> Result<PathBuf, NetError> {
  Err(invalid(format!(
    "The emulator console splits its arguments on spaces, so a capture cannot be written to \"{}\". Choose a folder with no spaces in its name.",
    target.display()
  )))
}

/// Where captures go when the user names no file: the Documents folder.
pub fn default_dir() -> PathBuf {
  dirs::document_dir()
    .map(|dir| dir.join("EmuFleet").join("captures"))
    .unwrap_or_else(|| crate::paths::config_dir().join("captures"))
}

/// A new file name in [`default_dir`] for a capture of `device`.
pub fn default_file(device: &str, stamp: &str) -> PathBuf {
  let name: String = device
    .chars()
    .map(|c| {
      if c.is_ascii_alphanumeric() {
        c.to_ascii_lowercase()
      } else {
        '-'
      }
    })
    .collect();
  let name = name.trim_matches('-');
  let name = if name.is_empty() { "device" } else { name };
  default_dir().join(format!("{name}-{stamp}.pcap"))
}

// ---------------------------------------------------------------------------
// Reading a capture back
// ---------------------------------------------------------------------------

/// The libpcap global header, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcapHeader {
  /// Byte order of the file, as told by the magic.
  pub big_endian: bool,
  /// True for the nanosecond-resolution variant.
  pub nanosecond: bool,
  pub version_major: u16,
  pub version_minor: u16,
  /// Bytes captured per packet. The emulator writes 65535.
  pub snap_len: u32,
  /// libpcap link type. The emulator writes 1, Ethernet.
  pub link_type: u32,
}

impl PcapHeader {
  /// Decode the 24-byte global header. `None` when the bytes are not a pcap.
  ///
  /// Pure, and the only place byte order is decided.
  pub fn parse(bytes: &[u8]) -> Option<Self> {
    if bytes.len() < PCAP_HEADER_LEN {
      return None;
    }
    let magic = [bytes[0], bytes[1], bytes[2], bytes[3]];
    let (big_endian, nanosecond) = match magic {
      [0xd4, 0xc3, 0xb2, 0xa1] => (false, false),
      [0xa1, 0xb2, 0xc3, 0xd4] => (true, false),
      [0x4d, 0x3c, 0xb2, 0xa1] => (false, true),
      [0xa1, 0xb2, 0x3c, 0x4d] => (true, true),
      _ => return None,
    };
    let u16_at = |offset: usize| {
      let raw = [bytes[offset], bytes[offset + 1]];
      if big_endian {
        u16::from_be_bytes(raw)
      } else {
        u16::from_le_bytes(raw)
      }
    };
    let u32_at = |offset: usize| {
      let raw = [
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
      ];
      if big_endian {
        u32::from_be_bytes(raw)
      } else {
        u32::from_le_bytes(raw)
      }
    };
    Some(Self {
      big_endian,
      nanosecond,
      version_major: u16_at(4),
      version_minor: u16_at(6),
      snap_len: u32_at(16),
      link_type: u32_at(20),
    })
  }
}

/// Count the packet records in a whole pcap file. Pure.
///
/// A capture that is still being written ends in a partial record; the walk
/// stops there and returns what it counted rather than failing, because "the
/// file is being appended to right now" is the normal case for a live capture,
/// not an error.
#[cfg(test)]
pub fn count_packets(bytes: &[u8]) -> u64 {
  let Some(header) = PcapHeader::parse(bytes) else {
    return 0;
  };
  count_records(&bytes[PCAP_HEADER_LEN..], header.big_endian).0
}

/// The complete records at the start of `bytes`, and the bytes they take.
fn count_records(bytes: &[u8], big_endian: bool) -> (u64, usize) {
  let mut offset = 0;
  let mut packets = 0u64;
  while offset + PCAP_RECORD_HEADER_LEN <= bytes.len() {
    let raw = [
      bytes[offset + 8],
      bytes[offset + 9],
      bytes[offset + 10],
      bytes[offset + 11],
    ];
    let incl_len = if big_endian {
      u32::from_be_bytes(raw)
    } else {
      u32::from_le_bytes(raw)
    } as usize;
    // A length past the end of the file means the record is still being
    // written, or the file is damaged. Either way there is nothing after it to
    // count.
    let Some(next) = offset
      .checked_add(PCAP_RECORD_HEADER_LEN)
      .and_then(|start| start.checked_add(incl_len))
    else {
      break;
    };
    if next > bytes.len() {
      break;
    }
    packets += 1;
    offset = next;
  }
  (packets, offset)
}

/// What is on disk at a capture's destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcapFile {
  pub path: String,
  /// False when nothing has been written there yet.
  pub exists: bool,
  pub bytes: u64,
  /// Decoded header, when the file really is a pcap.
  pub header: Option<PcapHeader>,
  /// Packets counted, or `None` when the file is not a pcap. On a large file
  /// the count catches up over a few reads; see [`COUNT_STEP_BYTES`].
  pub packets: Option<u64>,
  /// True for a file that is exactly the 24-byte header: the capture ran and
  /// caught nothing. Distinct from a missing or a truncated file, and the
  /// difference is the whole answer to "why is my capture empty".
  pub header_only: bool,
}

impl PcapFile {
  /// Describe a file that has not been written.
  pub fn missing(path: String) -> Self {
    Self {
      path,
      exists: false,
      bytes: 0,
      header: None,
      packets: None,
      header_only: false,
    }
  }

  /// Build the summary from a size and the bytes, when they were read. Pure,
  /// so the whole shape is testable without touching a disk.
  #[cfg(test)]
  pub fn describe(path: String, bytes_len: u64, contents: Option<&[u8]>) -> Self {
    let header = contents.and_then(PcapHeader::parse);
    let packets = contents.map(count_packets);
    Self {
      path,
      exists: true,
      bytes: bytes_len,
      header_only: bytes_len == PCAP_HEADER_LEN as u64 && header.is_some(),
      header,
      packets,
    }
  }

  /// Read a capture destination from disk: its size, its header, and only
  /// the records added since the last read, which are counted.
  ///
  /// Never fails: an unreadable or absent file is a state the UI shows, not an
  /// error that replaces the rest of the status.
  pub fn read(path: &Path) -> Self {
    let display = path.to_string_lossy().to_string();
    let Ok(meta) = std::fs::metadata(path) else {
      return Self::missing(display);
    };
    let len = meta.len();
    let header = read_range(path, 0, PCAP_HEADER_LEN as u64)
      .as_deref()
      .and_then(PcapHeader::parse);
    let packets = header.map(|header| counted(path, header, len));
    Self {
      path: display,
      exists: true,
      bytes: len,
      header_only: len == PCAP_HEADER_LEN as u64 && header.is_some(),
      header,
      packets,
    }
  }
}

/// How far a count has read a file, by path.
#[derive(Clone, Copy)]
struct Counted {
  /// Offset of the first record not counted yet.
  offset: u64,
  packets: u64,
}

/// The packets in `path` so far, reading at most [`COUNT_STEP_BYTES`] past
/// the last read. A file shorter than the last read is a new capture.
fn counted(path: &Path, header: PcapHeader, len: u64) -> u64 {
  use std::collections::HashMap;
  use std::sync::{Mutex, OnceLock};
  static COUNTS: OnceLock<Mutex<HashMap<PathBuf, Counted>>> = OnceLock::new();
  let mut counts = COUNTS
    .get_or_init(Mutex::default)
    .lock()
    .unwrap_or_else(|p| p.into_inner());
  let start = counts
    .get(path)
    .copied()
    .filter(|seen| seen.offset <= len)
    .unwrap_or(Counted {
      offset: PCAP_HEADER_LEN as u64,
      packets: 0,
    });
  let end = len.min(start.offset + COUNT_STEP_BYTES);
  let next = match read_range(path, start.offset, end - start.offset) {
    Some(bytes) => {
      let (packets, used) = count_records(&bytes, header.big_endian);
      Counted {
        offset: start.offset + used as u64,
        packets: start.packets + packets,
      }
    }
    None => start,
  };
  counts.insert(path.to_path_buf(), next);
  next.packets
}

/// `len` bytes of `path` from `offset`, or fewer at the end of the file.
fn read_range(path: &Path, offset: u64, len: u64) -> Option<Vec<u8>> {
  use std::io::{Read, Seek, SeekFrom};
  let mut file = std::fs::File::open(path).ok()?;
  file.seek(SeekFrom::Start(offset)).ok()?;
  let mut buffer = Vec::new();
  file.take(len).read_to_end(&mut buffer).ok()?;
  Some(buffer)
}

// ---------------------------------------------------------------------------
// Stored state
// ---------------------------------------------------------------------------

/// A live capture this app started, as remembered between calls.
///
/// The console has no "is a capture running" verb — only `start` and `stop` —
/// so this record is the only thing that knows. It is deliberately paired with
/// the on-disk file in [`CaptureStatus`], so a stale record is visible as "we
/// think it is running but nothing is being written" rather than trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCapture {
  pub file: CaptureFile,
  /// RFC 3339 instant the capture was started.
  pub started_at: String,
  /// The instance the capture was started on. A device that has been restarted
  /// since has a new instance and is no longer capturing, whatever this says.
  pub instance_id: String,
}

/// What a device's capture is doing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
  /// The live capture this app started, if it believes one is running.
  pub live: Option<LiveCapture>,
  /// The `-tcpdump` destination saved for the next start, if any.
  pub from_boot: Option<CaptureFile>,
  /// True when the device is running and was started with `-tcpdump`.
  pub from_boot_active: bool,
  /// True when a saved `-tcpdump` setting is not what the running device was
  /// started with, so a restart is needed before it means anything.
  pub restart_required: bool,
  /// The file the capture is being written to, read from disk.
  pub file: Option<PcapFile>,
  /// True when the device is not running, in which case no capture can be
  /// started live.
  pub device_running: bool,
  /// A capture stops when its file grows past this many bytes.
  pub limit_bytes: u64,
}

impl CaptureStatus {
  /// Assemble the status. Pure: every input is already gathered.
  ///
  /// `live` is dropped when it belongs to a previous instance of the device,
  /// because an emulator that restarted is not capturing whatever its last run
  /// was capturing, and showing that would be a lie the user cannot check.
  pub fn assemble(
    live: Option<LiveCapture>,
    from_boot: Option<CaptureFile>,
    running_instance: Option<&str>,
    launched_from_boot_file: Option<&CaptureFile>,
    file: Option<PcapFile>,
  ) -> Self {
    let live = live.filter(|capture| running_instance == Some(capture.instance_id.as_str()));
    let from_boot_active = launched_from_boot_file.is_some();
    let restart_required = match (&from_boot, launched_from_boot_file) {
      (Some(saved), Some(running)) => saved != running,
      (Some(_), None) => true,
      (None, Some(_)) => true,
      (None, None) => false,
    };
    Self {
      live,
      from_boot,
      from_boot_active,
      restart_required: running_instance.is_some() && restart_required,
      file,
      device_running: running_instance.is_some(),
      limit_bytes: MAX_CAPTURE_BYTES,
    }
  }
}

fn invalid(message: impl Into<String>) -> NetError {
  NetError::new(NetErrorKind::Invalid, message)
}

#[cfg(test)]
mod tests {
  use super::*;

  /// The exact 24 bytes the running emulator wrote, transcribed from `od`.
  const REAL_HEADER: [u8; 24] = [
    0xd4, 0xc3, 0xb2, 0xa1, 0x02, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0xff, 0xff, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
  ];

  /// One 98-byte packet record, as captured: header then payload.
  fn real_capture_with_one_packet() -> Vec<u8> {
    let mut bytes = REAL_HEADER.to_vec();
    bytes.extend_from_slice(&[0x28, 0x36, 0x92, 0x6a]); // ts_sec
    bytes.extend_from_slice(&[0xe3, 0x8e, 0x0c, 0x00]); // ts_usec
    bytes.extend_from_slice(&[0x62, 0x00, 0x00, 0x00]); // incl_len = 98
    bytes.extend_from_slice(&[0x62, 0x00, 0x00, 0x00]); // orig_len = 98
    bytes.extend_from_slice(&[0u8; 98]);
    bytes
  }

  // -- mode -----------------------------------------------------------------

  /// A unix test path as a full path on this OS: Windows needs a drive.
  fn full(path: &str) -> String {
    if cfg!(windows) {
      format!("C:{path}")
    } else {
      path.to_string()
    }
  }

  #[test]
  fn a_mode_serialises_as_the_name_the_ui_sends() {
    assert_eq!(
      serde_json::to_string(&CaptureMode::Live).expect("serialize"),
      "\"live\""
    );
    assert_eq!(
      serde_json::to_string(&CaptureMode::FromBoot).expect("serialize"),
      "\"fromBoot\""
    );
  }

  // -- destination validation ----------------------------------------------

  #[test]
  fn an_absolute_path_with_no_spaces_is_accepted() {
    let file = CaptureFile::new(full("/tmp/captures/run.pcap")).expect("valid");
    assert_eq!(file.as_str(), full("/tmp/captures/run.pcap"));
  }

  /// The console splits arguments on whitespace, so this genuinely cannot work
  /// and the message has to say what to do instead.
  #[test]
  #[cfg(windows)]
  fn a_path_with_a_space_is_refused_and_the_message_explains_why() {
    let error = CaptureFile::new("C:\\Users\\my name\\run.pcap").expect_err("space");
    assert_eq!(error.kind, NetErrorKind::Invalid);
    assert!(error.message.contains("spaces"), "{}", error.message);
    assert!(
      error.message.contains("my name"),
      "the message should quote the path back: {}",
      error.message
    );
  }

  #[test]
  #[cfg(unix)]
  fn a_path_with_a_space_reaches_the_console_through_a_link() {
    let dir = tempfile::tempdir().expect("tempdir");
    let target = dir.path().join("my captures").join("run.pcap");
    std::fs::create_dir_all(target.parent().expect("parent")).expect("folder");
    let file = CaptureFile::new(&target).expect("a space is fine");
    let arg = file.console_arg().expect("link");
    assert!(!arg.contains(' '), "{arg}");
    std::fs::write(&arg, b"through the link").expect("write via link");
    assert_eq!(std::fs::read(&target).expect("target"), b"through the link");
    assert_eq!(file.launch_flags()[1], target.to_string_lossy());
    let plain = CaptureFile::new(full("/tmp/run.pcap")).expect("plain");
    assert_eq!(plain.console_arg().expect("arg"), "/tmp/run.pcap");
  }

  #[test]
  fn a_count_reads_only_what_was_added() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("grow.pcap");
    let one = real_capture_with_one_packet();
    std::fs::write(&path, &one).expect("write");
    assert_eq!(PcapFile::read(&path).packets, Some(1));
    let record = one[PCAP_HEADER_LEN..].to_vec();
    let mut grown = one.clone();
    grown.extend_from_slice(&record);
    grown.extend_from_slice(&record[..5]);
    std::fs::write(&path, &grown).expect("grow");
    assert_eq!(
      PcapFile::read(&path).packets,
      Some(2),
      "a partial record waits"
    );
    std::fs::write(&path, REAL_HEADER).expect("new capture");
    let fresh = PcapFile::read(&path);
    assert_eq!(fresh.packets, Some(0));
    assert!(fresh.header_only);
  }

  #[test]
  fn the_default_file_is_named_after_the_device() {
    let file = default_file("Pixel 8 Pro", "20261115-1200");
    assert_eq!(
      file.file_name().and_then(|n| n.to_str()),
      Some("pixel-8-pro-20261115-1200.pcap")
    );
  }

  #[test]
  fn a_relative_path_is_refused_because_the_emulator_resolves_it() {
    let error = CaptureFile::new("run.pcap").expect_err("relative");
    assert!(error.message.contains("full path"), "{}", error.message);
  }

  #[test]
  fn an_empty_path_is_refused() {
    assert!(CaptureFile::new("").is_err());
  }

  #[test]
  fn a_path_with_a_newline_is_refused_because_the_console_is_line_based() {
    assert!(CaptureFile::new("/tmp/a.pcap\nkill").is_err());
  }

  #[test]
  fn the_boot_capture_flag_is_the_pair_the_emulator_documents() {
    let file = CaptureFile::new(full("/tmp/x.pcap")).expect("valid");
    assert_eq!(
      file.launch_flags(),
      vec!["-tcpdump".to_string(), full("/tmp/x.pcap")]
    );
  }

  #[test]
  fn a_destination_exposes_the_directory_that_has_to_exist() {
    let file = CaptureFile::new(full("/tmp/captures/x.pcap")).expect("valid");
    assert_eq!(file.parent(), Some(Path::new(&full("/tmp/captures"))));
  }

  // -- pcap header ----------------------------------------------------------

  #[test]
  fn the_real_emulator_header_decodes_to_what_file_reported() {
    let header = PcapHeader::parse(&REAL_HEADER).expect("parse");
    assert!(!header.big_endian, "the emulator writes little-endian");
    assert!(!header.nanosecond, "file(1) said microsecond ts");
    assert_eq!(header.version_major, 2);
    assert_eq!(header.version_minor, 4);
    assert_eq!(header.snap_len, 65535);
    assert_eq!(header.link_type, 1, "1 is Ethernet");
  }

  #[test]
  fn a_big_endian_capture_decodes_with_the_same_field_values() {
    let mut bytes = vec![0xa1, 0xb2, 0xc3, 0xd4];
    bytes.extend_from_slice(&2u16.to_be_bytes());
    bytes.extend_from_slice(&4u16.to_be_bytes());
    bytes.extend_from_slice(&[0u8; 8]);
    bytes.extend_from_slice(&65535u32.to_be_bytes());
    bytes.extend_from_slice(&1u32.to_be_bytes());
    let header = PcapHeader::parse(&bytes).expect("parse");
    assert!(header.big_endian);
    assert_eq!(header.snap_len, 65535);
    assert_eq!(header.link_type, 1);
  }

  #[test]
  fn the_nanosecond_magic_is_recognised() {
    let mut bytes = vec![0x4d, 0x3c, 0xb2, 0xa1];
    bytes.extend_from_slice(&REAL_HEADER[4..]);
    let header = PcapHeader::parse(&bytes).expect("parse");
    assert!(header.nanosecond);
    assert!(!header.big_endian);
  }

  #[test]
  fn a_file_that_is_not_a_pcap_decodes_to_nothing() {
    assert!(PcapHeader::parse(b"not a capture at all!!!!").is_none());
  }

  #[test]
  fn a_file_shorter_than_a_header_decodes_to_nothing() {
    assert!(PcapHeader::parse(&REAL_HEADER[..10]).is_none());
    assert!(PcapHeader::parse(&[]).is_none());
  }

  // -- packet counting ------------------------------------------------------

  /// The measured shape of a capture that ran but saw no traffic.
  #[test]
  fn a_header_only_capture_holds_zero_packets() {
    assert_eq!(REAL_HEADER.len(), PCAP_HEADER_LEN);
    assert_eq!(count_packets(&REAL_HEADER), 0);
  }

  #[test]
  fn one_record_counts_as_one_packet() {
    assert_eq!(count_packets(&real_capture_with_one_packet()), 1);
  }

  #[test]
  fn several_records_are_walked() {
    let mut bytes = REAL_HEADER.to_vec();
    for _ in 0..5 {
      bytes.extend_from_slice(&[0u8; 8]);
      bytes.extend_from_slice(&10u32.to_le_bytes());
      bytes.extend_from_slice(&10u32.to_le_bytes());
      bytes.extend_from_slice(&[0u8; 10]);
    }
    assert_eq!(count_packets(&bytes), 5);
  }

  /// A live capture is appended to while it is read, so the last record is
  /// routinely incomplete. That must not lose the records before it.
  #[test]
  fn a_capture_still_being_written_counts_its_complete_records() {
    let mut bytes = real_capture_with_one_packet();
    bytes.extend_from_slice(&[0u8; 8]);
    bytes.extend_from_slice(&500u32.to_le_bytes()); // claims 500 bytes
    bytes.extend_from_slice(&500u32.to_le_bytes());
    bytes.extend_from_slice(&[0u8; 12]); // only 12 arrived
    assert_eq!(count_packets(&bytes), 1);
  }

  /// A damaged record claiming a huge length must not overflow the offset.
  #[test]
  fn an_absurd_record_length_does_not_panic() {
    let mut bytes = REAL_HEADER.to_vec();
    bytes.extend_from_slice(&[0u8; 8]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(count_packets(&bytes), 0);
  }

  #[test]
  fn a_zero_length_record_is_still_a_packet_and_terminates() {
    let mut bytes = REAL_HEADER.to_vec();
    bytes.extend_from_slice(&[0u8; 16]);
    assert_eq!(count_packets(&bytes), 1);
  }

  #[test]
  fn a_non_pcap_file_counts_no_packets() {
    assert_eq!(count_packets(b"garbage garbage garbage!"), 0);
  }

  // -- file summary ---------------------------------------------------------

  #[test]
  fn an_empty_capture_is_reported_as_header_only_not_as_broken() {
    let summary = PcapFile::describe(full("/tmp/x.pcap"), 24, Some(&REAL_HEADER));
    assert!(summary.exists);
    assert!(summary.header_only, "24 bytes means it caught nothing");
    assert_eq!(summary.packets, Some(0));
    assert!(summary.header.is_some());
  }

  #[test]
  fn a_capture_with_traffic_is_not_header_only() {
    let bytes = real_capture_with_one_packet();
    let summary = PcapFile::describe(full("/tmp/x.pcap"), bytes.len() as u64, Some(&bytes));
    assert!(!summary.header_only);
    assert_eq!(summary.packets, Some(1));
  }

  #[test]
  fn a_missing_capture_is_a_state_not_an_error() {
    let summary = PcapFile::missing(full("/tmp/never.pcap"));
    assert!(!summary.exists);
    assert_eq!(summary.bytes, 0);
    assert_eq!(summary.packets, None);
    assert!(!summary.header_only);
  }

  /// A 24-byte file that is not a pcap must not be called "an empty capture".
  #[test]
  fn twenty_four_bytes_of_junk_is_not_reported_as_an_empty_capture() {
    let junk = [0x00u8; 24];
    let summary = PcapFile::describe(full("/tmp/x"), 24, Some(&junk));
    assert!(!summary.header_only);
    assert!(summary.header.is_none());
  }

  #[test]
  fn reading_a_real_file_from_disk_matches_the_pure_description() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("run.pcap");
    let bytes = real_capture_with_one_packet();
    std::fs::write(&path, &bytes).expect("write");
    let summary = PcapFile::read(&path);
    assert!(summary.exists);
    assert_eq!(summary.bytes, bytes.len() as u64);
    assert_eq!(summary.packets, Some(1));
  }

  #[test]
  fn reading_a_path_that_does_not_exist_reports_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let summary = PcapFile::read(&dir.path().join("nope.pcap"));
    assert!(!summary.exists);
  }

  // -- status assembly ------------------------------------------------------

  fn file(path: &str) -> CaptureFile {
    CaptureFile::new(full(path)).expect(path)
  }

  fn live_on(instance: &str) -> LiveCapture {
    LiveCapture {
      file: file("/tmp/live.pcap"),
      started_at: "2026-08-29T05:00:00Z".to_string(),
      instance_id: instance.to_string(),
    }
  }

  #[test]
  fn a_live_capture_on_the_running_instance_is_reported() {
    let status = CaptureStatus::assemble(
      Some(live_on("Pixel_9a#1")),
      None,
      Some("Pixel_9a#1"),
      None,
      None,
    );
    assert!(status.live.is_some());
    assert!(status.device_running);
  }

  /// A restart gives the device a new instance id. The capture the previous
  /// instance was running is gone, and saying otherwise would be a claim the
  /// user cannot check.
  #[test]
  fn a_live_capture_from_a_previous_instance_is_dropped() {
    let status = CaptureStatus::assemble(
      Some(live_on("Pixel_9a#1")),
      None,
      Some("Pixel_9a#2"),
      None,
      None,
    );
    assert!(status.live.is_none());
  }

  #[test]
  fn a_live_capture_is_dropped_when_the_device_is_not_running() {
    let status = CaptureStatus::assemble(Some(live_on("Pixel_9a#1")), None, None, None, None);
    assert!(status.live.is_none());
    assert!(!status.device_running);
  }

  #[test]
  fn saving_a_boot_capture_on_a_running_device_asks_for_a_restart() {
    let status = CaptureStatus::assemble(
      None,
      Some(file("/tmp/boot.pcap")),
      Some("Pixel_9a#1"),
      None,
      None,
    );
    assert!(status.restart_required);
    assert!(!status.from_boot_active);
  }

  #[test]
  fn a_boot_capture_already_in_effect_needs_no_restart() {
    let saved = file("/tmp/boot.pcap");
    let status = CaptureStatus::assemble(
      None,
      Some(saved.clone()),
      Some("Pixel_9a#1"),
      Some(&saved),
      None,
    );
    assert!(!status.restart_required);
    assert!(status.from_boot_active);
  }

  #[test]
  fn changing_the_boot_capture_destination_asks_for_a_restart() {
    let running = file("/tmp/old.pcap");
    let status = CaptureStatus::assemble(
      None,
      Some(file("/tmp/new.pcap")),
      Some("Pixel_9a#1"),
      Some(&running),
      None,
    );
    assert!(status.restart_required);
  }

  #[test]
  fn clearing_a_boot_capture_that_is_running_asks_for_a_restart() {
    let running = file("/tmp/old.pcap");
    let status = CaptureStatus::assemble(None, None, Some("Pixel_9a#1"), Some(&running), None);
    assert!(status.restart_required);
  }

  /// Nothing can need a restart when there is nothing running to restart.
  #[test]
  fn a_stopped_device_never_reports_a_restart_requirement() {
    let status = CaptureStatus::assemble(None, Some(file("/tmp/boot.pcap")), None, None, None);
    assert!(!status.restart_required);
    assert!(!status.device_running);
  }

  #[test]
  fn the_status_serialises_with_the_keys_the_ui_reads() {
    let status = CaptureStatus::assemble(
      Some(live_on("Pixel_9a#1")),
      Some(file("/tmp/boot.pcap")),
      Some("Pixel_9a#1"),
      None,
      Some(PcapFile::describe(
        full("/tmp/live.pcap"),
        24,
        Some(&REAL_HEADER),
      )),
    );
    let json = serde_json::to_string(&status).expect("serialize");
    assert!(json.contains("\"restartRequired\":true"), "{json}");
    assert!(json.contains("\"headerOnly\":true"), "{json}");
    assert!(json.contains("\"deviceRunning\":true"), "{json}");
  }
}
