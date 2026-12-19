//! Growing an existing AVD's `/data` partition.
//!
//! Almost every published recipe for this is wrong. What follows was
//! established by reading the AOSP emulator sources and the real bytes of a
//! live AVD, and re-checked against the tools shipped in this SDK.
//!
//! ## Why the obvious approach does nothing
//!
//! Raising `disk.dataPartition.size` in `config.ini` alone does not resize an
//! AVD that already exists. The emulator's auto-grow in
//! `android-qemu2-glue/main.cpp` is gated on `System::pathIsExt4()`, which
//! reads two bytes at offset 1080 and demands `0x53 0xEF`. On a live AVD the
//! file is QCOW2, not ext4:
//!
//! ```text
//! $ xxd -s 0    -l 8 userdata-qemu.img   ->  5146 49fb 0000 0003   ("QFI\xfb")
//! $ xxd -s 1080 -l 4 userdata-qemu.img   ->  0000 0000
//! ```
//!
//! so the gate returns false and the resize never runs. Worse, on success that
//! path deletes `<datapath>.qcow2` — the overlay holding every guest write —
//! so a working gate would wipe user data. `-partition-size` does not help
//! either: it hits the same dead gate and additionally caps the *system*
//! partition, whose default is only 800 MB.
//!
//! ## The three-file layout
//!
//! ```text
//! userdata.img              1 MiB pristine init copy, backs nothing
//! userdata-qemu.img         the BASE, qcow2
//! userdata-qemu.img.qcow2   the OVERLAY, backing file = the base
//! ```
//!
//! Every guest write lands in the overlay and there is no commit step back to
//! the base. The overlay is recreated from the base whenever the system
//! image's incremental version changes (`drive-share.cpp`, tracked in
//! `version_num.cache`), so the BASE must be grown too or a routine image
//! update silently reverts the size.
//!
//! ## Why the host cannot do the filesystem half
//!
//! `/data` sits behind dm-default-key metadata encryption (`keydirectory=` in
//! `fstab.ranchu`). After the first boot the host sees ciphertext, and
//! `e2fsck` exits 8 with "Bad magic number in super-block". So host-side
//! `e2fsck`/`resize2fs` is only ever offered for an image that has never
//! booted, gated on the same `0x53 0xEF` magic the emulator checks.
//!
//! `vold` rebuilds the encrypted device from the measured size at every boot
//! (`MetadataCrypt.cpp`, `get_number_of_sectors` then `*nr_sec &= ~7`), so
//! growing the qcow2 does enlarge the guest's block device — but AOSP
//! `fs_mgr` has no resize-to-fit logic, so the ext4 must be grown explicitly,
//! in-guest, online, with the `/system/bin/resize2fs` the image ships.
//!
//! ## Shrinking
//!
//! Never. The emulator refuses it, ext4 has no online shrink, and a booted
//! AVD's data is ciphertext. The only honest answer is wipe-and-recreate.

use super::ini::IniFile;
use super::tools;
use crate::runtime::proc::{self, hidden_command};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// `vold` masks the sector count with `&~7`, so anything below a 4096-byte
/// granularity is discarded before the guest ever sees it.
pub const ALIGNMENT_BYTES: u64 = 4096;

/// The hard floor the emulator applies for API >= 24, after which it rewrites
/// `disk.dataPartition.size` in `config.ini` itself.
///
/// Applied for every AVD, not only API >= 24: EmuFleet already writes exactly
/// this value at creation, and no image it can install is older than API 24,
/// so a universal floor cannot reject a size the emulator would have accepted.
pub const MIN_DATA_PARTITION_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// The offset of the ext4 superblock magic, in bytes: superblock at 1024 plus
/// the `s_magic` field at 56.
pub const EXT4_MAGIC_OFFSET: u64 = 1080;

pub const BASE_IMAGE: &str = "userdata-qemu.img";
pub const OVERLAY_IMAGE: &str = "userdata-qemu.img.qcow2";
pub const PRISTINE_IMAGE: &str = "userdata.img";
/// The decrypted device inside the guest. `kDmNameUserdata` is `"userdata"`.
pub const GUEST_DATA_DEVICE: &str = "/dev/block/mapper/userdata";
/// Grace period after `adb root` restarts `adbd`, before the transport is
/// polled. The old socket outlives the command that killed it.
const ADB_RESTART_SETTLE: Duration = Duration::from_secs(2);
const DATA_PARTITION_KEY: &str = "disk.dataPartition.size";

/// Files a wipe removes. Prefix matches, so each covers its `.qcow2` overlay.
const WIPE_PREFIXES: &[&str] = &[BASE_IMAGE, "encryptionkey.img", "cache.img"];

/// Written beside an AVD while a `GrowKeepingData` growth is waiting for its
/// in-guest half, holding the size an undo has to return to.
///
/// This file is what makes a rollback safe. The undo shrinks the live overlay,
/// which is only ever harmless *before* the guest `resize2fs` has run; after it
/// the ext4 spans the new blocks and truncating the qcow2 destroys /data. The
/// window was previously bounded by nothing at all: the size came in over IPC,
/// nothing recorded whether the guest half had already succeeded, and the only
/// protection was a sentence in a doc comment.
pub const PENDING_GROWTH_MARKER: &str = ".emufleet-resize-pending";

/// How the requested growth has to be carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResizeTier {
  /// Grow the qcow2 pair and finish with an online `resize2fs` in the guest.
  /// Keeps every byte of user data.
  GrowKeepingData,
  /// Grow by wiping `/data` and letting the emulator's `firstTimeSetup`
  /// rebuild it. Mandatory on Play Store images, where `adb root` is refused.
  GrowWithWipe,
  /// The AVD has never booted, so there is no disk yet: patching `config.ini`
  /// is the whole job.
  ConfigOnly,
  /// A disk exists but has never been booted, so it is still plaintext ext4
  /// and the bundled `e2fsck`/`resize2fs` can grow it on the host with no
  /// emulator involved at all.
  HostSideExt4,
}

/// The state of one AVD's data partition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskInfo {
  /// What the guest currently sees, in bytes.
  pub current_bytes: u64,
  /// What `config.ini` asks for, when it says anything.
  pub configured_bytes: Option<u64>,
  /// The smallest size a resize may target.
  pub min_bytes: u64,
  /// The smallest size that is actually an increase.
  pub min_growth_bytes: u64,
  pub alignment_bytes: u64,
  pub tier: ResizeTier,
  /// True only for a Play Store image, where `adb root` is refused on the
  /// production build and there is no way to run `resize2fs` in the guest.
  pub wipe_required: bool,
  /// True when the image has never booted and is still plaintext ext4, so the
  /// bundled host-side `e2fsck`/`resize2fs` could grow it directly.
  pub host_side_available: bool,
  pub base_present: bool,
  pub overlay_present: bool,
  /// Shrinking is never offered. Kept explicit so a UI does not have to infer
  /// it from a missing field.
  pub can_shrink: bool,
  /// The size an undo returns to while a growth waits for its in-guest half,
  /// read from [`PENDING_GROWTH_MARKER`]. Set however the growth was started,
  /// from the UI or from the API.
  pub pending_previous_bytes: Option<u64>,
  /// Named snapshots that block a resize until they are deleted.
  pub blocking_snapshots: Vec<String>,
}

/// What a host-phase resize did, and what still has to happen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResizeOutcome {
  pub tier: ResizeTier,
  pub previous_bytes: u64,
  pub target_bytes: u64,
  /// True after a `GrowKeepingData` host phase: the qcow2 pair is bigger but
  /// the ext4 inside it is not, until the guest runs `resize2fs`.
  pub requires_guest_resize: bool,
  pub wiped: bool,
  /// Every command run, in order, for the UI's detail view.
  pub steps: Vec<String>,
}

/// What the in-guest half did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestResizeOutcome {
  pub resized: bool,
  /// True when the guest kernel refused an online resize, so the only way
  /// through is the wipe tier.
  pub needs_wipe: bool,
  /// `/data` as the guest reports it after the resize.
  pub data_bytes: Option<u64>,
  pub detail: String,
  pub steps: Vec<String>,
}

/// A Play Store image runs a production build, where `adbd` refuses to become
/// root, so the in-guest `resize2fs` can never run. Detected from the tag
/// before anything is touched, never halfway through with the disk already
/// grown.
///
/// Every image with Google Play is a production build: the Play Store tags
/// (also the 16 KB page variants such as `google_apis_playstore_ps16k`), Wear
/// OS and Google TV.
pub fn tag_requires_wipe(tag: &str) -> bool {
  tag.contains("playstore") || tag.starts_with("android-wear") || tag.starts_with("google-tv")
}

pub fn align_up(bytes: u64) -> u64 {
  bytes
    .div_ceil(ALIGNMENT_BYTES)
    .saturating_mul(ALIGNMENT_BYTES)
}

pub fn is_aligned(bytes: u64) -> bool {
  bytes.is_multiple_of(ALIGNMENT_BYTES)
}

/// True for the two bytes at [`EXT4_MAGIC_OFFSET`] of a plaintext ext4 image.
pub fn is_ext4_magic(bytes: &[u8]) -> bool {
  bytes.len() >= 2 && bytes[0] == 0x53 && bytes[1] == 0xEF
}

/// Read the ext4 magic from an image, the way `System::pathIsExt4` does.
/// `false` for a QCOW2 file, a ciphertext image, or an unreadable one.
pub fn image_is_plaintext_ext4(path: &Path) -> bool {
  let Ok(mut file) = fs::File::open(path) else {
    return false;
  };
  if file.seek(SeekFrom::Start(EXT4_MAGIC_OFFSET)).is_err() {
    return false;
  }
  let mut magic = [0u8; 2];
  file.read_exact(&mut magic).is_ok() && is_ext4_magic(&magic)
}

/// The image the bundled host-side tools could safely operate on, if any.
///
/// `None` the moment an overlay exists: that proves the AVD has booted, which
/// means `/data` is ciphertext and `e2fsck` would exit 8 with
/// "Bad magic number in super-block".
pub fn host_side_target(avd_dir: &Path) -> Option<PathBuf> {
  if avd_dir.join(OVERLAY_IMAGE).exists() {
    return None;
  }
  for name in [BASE_IMAGE, PRISTINE_IMAGE] {
    let candidate = avd_dir.join(name);
    if candidate.exists() {
      return image_is_plaintext_ext4(&candidate).then_some(candidate);
    }
  }
  None
}

/// Validate a requested growth. Returns the target size when it is allowed.
pub fn plan_growth(current_bytes: u64, requested_bytes: u64) -> Result<u64, String> {
  if !is_aligned(requested_bytes) {
    return Err(format!(
      "{requested_bytes} bytes is not a multiple of {ALIGNMENT_BYTES}. \
       The guest discards anything finer; use {} instead.",
      align_up(requested_bytes)
    ));
  }
  if requested_bytes < MIN_DATA_PARTITION_BYTES {
    return Err(format!(
      "The data partition cannot be smaller than {} GiB; the emulator raises anything below it.",
      MIN_DATA_PARTITION_BYTES / (1024 * 1024 * 1024)
    ));
  }
  if requested_bytes <= current_bytes {
    return Err(format!(
      "The data partition is already {current_bytes} bytes. It can only grow: \
       shrinking is impossible once the AVD has booted, because ext4 has no online \
       shrink and /data is encrypted. Recreate the device to make it smaller."
    ));
  }
  Ok(requested_bytes)
}

/// Record a growth whose in-guest half has not run yet.
fn write_pending_growth(avd_dir: &Path, previous_bytes: u64) -> Result<(), String> {
  let path = avd_dir.join(PENDING_GROWTH_MARKER);
  fs::write(&path, previous_bytes.to_string())
    .map_err(|error| format!("write {}: {error}", path.display()))
}

/// The size a pending undo would return to, when one is pending at all.
pub fn pending_growth(avd_dir: &Path) -> Option<u64> {
  fs::read_to_string(avd_dir.join(PENDING_GROWTH_MARKER))
    .ok()?
    .trim()
    .parse()
    .ok()
}

/// Forget a pending growth: the guest has finished the job, or it has been
/// undone. A marker that is not there is not a failure.
pub fn clear_pending_growth(avd_dir: &Path) -> Result<(), String> {
  let path = avd_dir.join(PENDING_GROWTH_MARKER);
  match fs::remove_file(&path) {
    Ok(()) => Ok(()),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
    Err(error) => Err(format!("remove {}: {error}", path.display())),
  }
}

/// Validate an undo against what the image actually is right now.
///
/// The growth direction has been validated since day one ([`plan_growth`]);
/// the shrink direction had no alignment check, no floor and no comparison with
/// the live size, so any number that arrived over IPC was passed straight to
/// `qemu-img resize --shrink`.
pub fn plan_rollback(previous_bytes: u64, current_bytes: u64) -> Result<u64, String> {
  if !is_aligned(previous_bytes) {
    return Err(format!(
      "{previous_bytes} bytes is not a multiple of {ALIGNMENT_BYTES}, so it is not a size this \
       disk was ever grown from."
    ));
  }
  if previous_bytes < MIN_DATA_PARTITION_BYTES {
    return Err(format!(
      "The data partition cannot be shrunk below {} GiB.",
      MIN_DATA_PARTITION_BYTES / (1024 * 1024 * 1024)
    ));
  }
  if previous_bytes > current_bytes {
    return Err(format!(
      "The disk is already {current_bytes} bytes, which is smaller than the {previous_bytes} \
       asked for. There is nothing to undo."
    ));
  }
  Ok(previous_bytes)
}

/// `virtual-size` out of `qemu-img info --output=json`.
pub fn parse_virtual_size(json: &str) -> Result<u64, String> {
  let value: serde_json::Value =
    serde_json::from_str(json).map_err(|error| format!("parse qemu-img info: {error}"))?;
  value
    .get("virtual-size")
    .and_then(serde_json::Value::as_u64)
    .ok_or_else(|| "qemu-img info reported no virtual-size".to_string())
}

/// Total bytes of `/data` from an Android `df /data`.
///
/// toybox prints 1K blocks in the second column:
/// ```text
/// Filesystem       1K-blocks   Used Available Use% Mounted on
/// /dev/block/dm-6    5959368 123456   5700000   3% /data
/// ```
pub fn parse_df_total_bytes(output: &str) -> Option<u64> {
  output
    .lines()
    .filter_map(|line| {
      let fields: Vec<&str> = line.split_whitespace().collect();
      if fields.len() < 6 || *fields.last()? != "/data" {
        return None;
      }
      fields.get(1)?.parse::<u64>().ok()
    })
    .next_back()
    .map(|blocks| blocks.saturating_mul(1024))
}

/// The exact guest refusal that means the online path is closed and only the
/// wipe tier remains.
pub fn kernel_lacks_online_resize(output: &str) -> bool {
  output.contains("Kernel does not support online resizing")
}

/// `adbd` on a production (Play Store) build refuses to restart as root.
///
/// A thin reading of [`crate::adb::parse::parse_root_outcome`], which is the
/// crate's one classifier for `adb root` output. This module had its own pair
/// of substring checks; keeping two definitions of "what a production build
/// says" is exactly the drift that makes a resize claim a device cannot be
/// grown when it can.
pub fn adb_root_refused(output: &str) -> bool {
  matches!(
    crate::adb::parse::parse_root_outcome(output),
    crate::adb::parse::RootOutcome::ProductionBuild
  )
}

/// Filesystem size in bytes from `tune2fs -l`, as block count times block
/// size. Verbatim shape of the bundled `tune2fs` 1.42.13's output:
///
/// ```text
/// Block count:              131072
/// Block size:               1024
/// ```
pub fn parse_tune2fs_size(output: &str) -> Option<u64> {
  let field = |name: &str| -> Option<u64> {
    output.lines().find_map(|line| {
      let (key, value) = line.split_once(':')?;
      (key.trim() == name).then(|| value.trim().parse().ok())?
    })
  };
  field("Block count")?.checked_mul(field("Block size")?)
}

/// `e2fsck` reports what it did through its exit code. 0 is clean and 1 means
/// it corrected something; both leave a filesystem `resize2fs` will accept.
/// Anything else (4 = uncorrected errors, 8 = operational error, which is what
/// a ciphertext image produces) means stop.
fn e2fsck_is_usable(code: Option<i32>) -> bool {
  matches!(code, Some(0 | 1))
}

fn describe(program: &Path, args: &[&OsStr]) -> String {
  let mut text = program.display().to_string();
  for arg in args {
    text.push(' ');
    text.push_str(&arg.to_string_lossy());
  }
  text
}

/// Longest one image tool may run.
///
/// Not a performance budget — a ceiling on a tool that will never come back.
/// Measured with the e2fsprogs 1.42.13 and `qemu-img` this SDK ships, against
/// an 8 GiB ext4 image on this machine: `e2fsck -f -y` 0.03 s,
/// `qemu-img resize` to 32 GiB 0.05 s, `resize2fs` 0.54 s. What this bounds is
/// the case with no bound at all: an image on a network or removable volume
/// that stops answering, where the tool blocks in the kernel forever.
///
/// These two helpers were the last `.output()` calls in this module, which is
/// the one thing [`crate::runtime::proc`] exists to stop — and unlike the `adb`
/// helper below they are reached from commands that were also synchronous, so
/// a stall wedged the IPC thread with nothing able to end it.
const IMAGE_TOOL_TIMEOUT: Duration = Duration::from_secs(600);

/// Run a tool and return `(exit code, combined output)`. Used where a non-zero
/// exit is meaningful rather than fatal, as it is for `e2fsck`.
fn run_tool_status(program: &Path, args: &[&OsStr]) -> Result<(Option<i32>, String), String> {
  run_tool_status_with(program, args, IMAGE_TOOL_TIMEOUT)
}

/// [`run_tool_status`] with the deadline injected, so it can be tested against
/// a tool that never returns without waiting out [`IMAGE_TOOL_TIMEOUT`].
fn run_tool_status_with(
  program: &Path,
  args: &[&OsStr],
  timeout: Duration,
) -> Result<(Option<i32>, String), String> {
  let mut command = hidden_command(program);
  command.args(args);
  let captured = proc::capture(command, timeout)
    .map_err(|error| format!("run {}: {error}", program.display()))?;
  Ok((captured.code, captured.combined_text()))
}

fn run_tool(program: &Path, args: &[&OsStr]) -> Result<String, String> {
  run_tool_with(program, args, IMAGE_TOOL_TIMEOUT)
}

/// [`run_tool`] with the deadline injected. See [`run_tool_status_with`].
fn run_tool_with(program: &Path, args: &[&OsStr], timeout: Duration) -> Result<String, String> {
  let mut command = hidden_command(program);
  command.args(args);
  let captured = proc::capture(command, timeout)
    .map_err(|error| format!("run {}: {error}", program.display()))?;
  if captured.success() {
    return Ok(captured.stdout_text());
  }
  Err(format!(
    "{} failed: {}",
    program.display(),
    captured.combined_text()
  ))
}

/// `-U` shares the image with a running emulator, which holds a write lock on
/// it. Without it `qemu-img info` fails while the device runs.
fn qemu_img_virtual_size(qemu_img: &Path, image: &Path) -> Result<u64, String> {
  let args = [
    OsStr::new("info"),
    OsStr::new("-U"),
    OsStr::new("--output=json"),
    image.as_os_str(),
  ];
  parse_virtual_size(&run_tool(qemu_img, &args)?)
}

/// How one `qemu-img resize` call differs from the default growth.
#[derive(Debug, Clone, Copy, Default)]
struct ResizeFlags {
  /// `--shrink`, which `qemu-img` demands before it will ever reduce a size.
  shrink: bool,
  /// `-f raw`. Without it `qemu-img` warns that it guessed the format and
  /// restricts writes to block 0, which is where the ext4 superblock lives.
  raw: bool,
}

fn qemu_img_resize(
  qemu_img: &Path,
  image: &Path,
  bytes: u64,
  flags: ResizeFlags,
  steps: &mut Vec<String>,
) -> Result<(), String> {
  let size = bytes.to_string();
  let mut args: Vec<&OsStr> = vec![OsStr::new("resize")];
  if flags.raw {
    args.push(OsStr::new("-f"));
    args.push(OsStr::new("raw"));
  }
  if flags.shrink {
    args.push(OsStr::new("--shrink"));
  }
  args.push(image.as_os_str());
  args.push(OsStr::new(&size));
  steps.push(describe(qemu_img, &args));
  run_tool(qemu_img, &args).map(|_| ())
}

/// What the guest currently sees, in bytes.
///
/// The overlay is authoritative: it is the drive qemu attaches. The base is
/// the fallback for an AVD that has been created but never booted.
fn current_virtual_size(qemu_img: &Path, avd_dir: &Path, config: &IniFile) -> Result<u64, String> {
  for name in [OVERLAY_IMAGE, BASE_IMAGE] {
    let image = avd_dir.join(name);
    if image.exists() {
      return qemu_img_virtual_size(qemu_img, &image);
    }
  }
  Ok(
    config
      .get_size(DATA_PARTITION_KEY)
      .unwrap_or(MIN_DATA_PARTITION_BYTES),
  )
}

/// Inspect one AVD's data partition.
pub fn disk_info(avd_dir: &Path, emulator_dir: &Path, tag: &str) -> Result<DiskInfo, String> {
  let config = IniFile::load(&super::edit::config_ini_path(avd_dir))?;
  let qemu_img = tools::qemu_img(emulator_dir)?;
  let base_present = avd_dir.join(BASE_IMAGE).exists();
  let overlay_present = avd_dir.join(OVERLAY_IMAGE).exists();
  let current_bytes = current_virtual_size(&qemu_img, avd_dir, &config)?;
  let wipe_required = tag_requires_wipe(tag);
  // A plaintext ext4 base is the one case the host can finish on its own, and
  // it beats every other tier: no boot, no adb, no wipe. It is only ever
  // reachable before the first boot, because `host_side_target` refuses the
  // moment an overlay exists.
  let host_side = host_side_target(avd_dir).filter(|image| image.ends_with(BASE_IMAGE));
  let tier = if !base_present && !overlay_present {
    ResizeTier::ConfigOnly
  } else if host_side.is_some() {
    ResizeTier::HostSideExt4
  } else if wipe_required {
    ResizeTier::GrowWithWipe
  } else {
    ResizeTier::GrowKeepingData
  };
  Ok(DiskInfo {
    current_bytes,
    configured_bytes: config.get_size(DATA_PARTITION_KEY),
    min_bytes: MIN_DATA_PARTITION_BYTES,
    min_growth_bytes: align_up(current_bytes.saturating_add(1)).max(MIN_DATA_PARTITION_BYTES),
    alignment_bytes: ALIGNMENT_BYTES,
    tier,
    // The tier is the whole answer: `GrowWithWipe` is the one path that
    // destroys anything. A Play Store tag alone is not enough — the host tier
    // does the job without a wipe, and a never-booted AVD has no /data to
    // erase at all, so warning about one there refused a completely safe
    // config-only resize with a message about erasing everything.
    wipe_required: tier == ResizeTier::GrowWithWipe,
    host_side_available: host_side.is_some(),
    base_present,
    overlay_present,
    can_shrink: false,
    pending_previous_bytes: pending_growth(avd_dir),
    blocking_snapshots: crate::snapshot::invalidate::named_snapshots(avd_dir),
  })
}

/// Grow the data partition. Host phase only: the AVD must be stopped.
///
/// `allow_wipe` has to be `true` before any path that destroys `/data` runs,
/// so a Play Store device can never lose its data without the user having been
/// told first.
pub fn resize_disk(
  avd_dir: &Path,
  emulator_dir: &Path,
  tag: &str,
  requested_bytes: u64,
  allow_wipe: bool,
) -> Result<ResizeOutcome, String> {
  let info = disk_info(avd_dir, emulator_dir, tag)?;
  let target_bytes = plan_growth(info.current_bytes, requested_bytes)?;

  // Decided from the tag up front, never after the disk has been touched.
  if info.wipe_required && !allow_wipe {
    return Err(format!(
      "This is a Play Store image, where adb refuses to run as root, so the in-guest \
       resize2fs that keeps your data cannot run. Growing to {target_bytes} bytes will \
       erase everything in /data. Confirm the wipe to continue."
    ));
  }
  if info.tier != ResizeTier::ConfigOnly {
    let qemu_img = tools::qemu_img(emulator_dir)?;
    crate::snapshot::invalidate::clear_for_change(avd_dir, Some(&qemu_img), "resize its disk")?;
  }

  match info.tier {
    ResizeTier::ConfigOnly => resize_config_only(avd_dir, info.current_bytes, target_bytes),
    ResizeTier::GrowWithWipe => resize_with_wipe(avd_dir, info.current_bytes, target_bytes),
    ResizeTier::HostSideExt4 => {
      resize_host_side(avd_dir, emulator_dir, info.current_bytes, target_bytes)
    }
    ResizeTier::GrowKeepingData => {
      resize_keeping_data(avd_dir, emulator_dir, info.current_bytes, target_bytes)
    }
  }
}

/// Grow a plaintext ext4 image entirely on the host, with the e2fsprogs the
/// emulator package already ships. No boot, no adb, no wipe.
///
/// Verified end to end against the bundled tools on this machine, on a
/// scratch image made with `emulator/bin64/mkfs.ext4`:
///
/// ```text
/// $ e2fsck -f -y userdata.img              -> 11/16384 files, 7460/65536 blocks (rc 0)
/// $ qemu-img resize -f raw userdata.img 134217728  -> Image resized.
/// $ resize2fs userdata.img                 -> now 131072 (1k) blocks long
/// $ tune2fs -l userdata.img                -> Block count 131072, Block size 1024
/// ```
///
/// The `-f raw` is required: without it `qemu-img` warns that it guessed the
/// format and restricts writes to block 0, which is where the superblock is.
fn resize_host_side(
  avd_dir: &Path,
  emulator_dir: &Path,
  previous_bytes: u64,
  target_bytes: u64,
) -> Result<ResizeOutcome, String> {
  let image = host_side_target(avd_dir)
    .filter(|image| image.ends_with(BASE_IMAGE))
    .ok_or(
      "This image is not plaintext ext4, so the host cannot resize it. \
       It has to be grown through the emulator instead.",
    )?;
  let qemu_img = tools::qemu_img(emulator_dir)?;
  let e2fsck = tools::e2fsck(emulator_dir)?;
  let resize2fs = tools::resize2fs(emulator_dir)?;
  let tune2fs = tools::tune2fs(emulator_dir)?;
  let mut steps = Vec::new();

  // resize2fs refuses a filesystem that has not been checked.
  let check_args = [OsStr::new("-f"), OsStr::new("-y"), image.as_os_str()];
  steps.push(describe(&e2fsck, &check_args));
  let (code, text) = run_tool_status(&e2fsck, &check_args)?;
  if !e2fsck_is_usable(code) {
    return Err(format!(
      "e2fsck refused this image (exit {}): {}",
      code.unwrap_or(-1),
      text.trim()
    ));
  }

  qemu_img_resize(
    &qemu_img,
    &image,
    target_bytes,
    ResizeFlags {
      shrink: false,
      raw: true,
    },
    &mut steps,
  )?;

  // No size argument: fill the device.
  let grow_args = [image.as_os_str()];
  steps.push(describe(&resize2fs, &grow_args));
  run_tool(&resize2fs, &grow_args)?;

  let verify_args = [OsStr::new("-l"), image.as_os_str()];
  steps.push(describe(&tune2fs, &verify_args));
  let (_, listing) = run_tool_status(&tune2fs, &verify_args)?;
  match parse_tune2fs_size(&listing) {
    Some(bytes) if bytes >= target_bytes => {
      steps.push(format!("verified: the filesystem is {bytes} bytes"));
    }
    Some(bytes) => {
      return Err(format!(
        "resize2fs left the filesystem at {bytes} bytes, short of the {target_bytes} asked for."
      ));
    }
    None => {
      return Err(format!(
        "could not read the filesystem size back from tune2fs: {}",
        listing.trim()
      ));
    }
  }

  write_partition_size(avd_dir, target_bytes, &mut steps)?;
  Ok(ResizeOutcome {
    tier: ResizeTier::HostSideExt4,
    previous_bytes,
    target_bytes,
    requires_guest_resize: false,
    wiped: false,
    steps,
  })
}

fn write_partition_size(avd_dir: &Path, bytes: u64, steps: &mut Vec<String>) -> Result<(), String> {
  let path = super::edit::config_ini_path(avd_dir);
  let mut config = IniFile::load(&path)?;
  config.set_u64(DATA_PARTITION_KEY, bytes)?;
  config.save(&path)?;
  steps.push(format!("config.ini: {DATA_PARTITION_KEY}={bytes}"));
  Ok(())
}

fn resize_config_only(
  avd_dir: &Path,
  previous_bytes: u64,
  target_bytes: u64,
) -> Result<ResizeOutcome, String> {
  let mut steps = Vec::new();
  write_partition_size(avd_dir, target_bytes, &mut steps)?;
  Ok(ResizeOutcome {
    tier: ResizeTier::ConfigOnly,
    previous_bytes,
    target_bytes,
    requires_guest_resize: false,
    wiped: false,
    steps,
  })
}

/// Tier 1. Grow the BASE first so it is never larger than the overlay, and so
/// a later system-image update — which recreates the overlay from the base —
/// cannot silently revert the size.
fn resize_keeping_data(
  avd_dir: &Path,
  emulator_dir: &Path,
  previous_bytes: u64,
  target_bytes: u64,
) -> Result<ResizeOutcome, String> {
  let qemu_img = tools::qemu_img(emulator_dir)?;
  let base = avd_dir.join(BASE_IMAGE);
  let overlay = avd_dir.join(OVERLAY_IMAGE);
  let mut steps = Vec::new();

  if base.exists() {
    qemu_img_resize(
      &qemu_img,
      &base,
      target_bytes,
      ResizeFlags::default(),
      &mut steps,
    )?;
  }
  if overlay.exists()
    && let Err(error) = qemu_img_resize(
      &qemu_img,
      &overlay,
      target_bytes,
      ResizeFlags::default(),
      &mut steps,
    )
  {
    // Undo the base so the pair never disagrees. Safe: nothing has been
    // written into the new space.
    if base.exists() {
      let _ = qemu_img_resize(
        &qemu_img,
        &base,
        previous_bytes,
        ResizeFlags {
          shrink: true,
          raw: false,
        },
        &mut steps,
      );
    }
    return Err(error);
  }

  write_partition_size(avd_dir, target_bytes, &mut steps)?;
  // The disk is bigger and the ext4 inside it is not, until the guest runs
  // `resize2fs`. Record what to go back to, so an undo has a size that came
  // from here rather than from whatever the caller passes, and so it can be
  // refused outright once the guest half has succeeded.
  write_pending_growth(avd_dir, previous_bytes)?;
  steps.push(format!(
    "{PENDING_GROWTH_MARKER}: {previous_bytes} (until the guest resize2fs completes)"
  ));

  Ok(ResizeOutcome {
    tier: ResizeTier::GrowKeepingData,
    previous_bytes,
    target_bytes,
    requires_guest_resize: true,
    wiped: false,
    steps,
  })
}

/// Tier 2. `firstTimeSetup` is `(wipe_data || !path_exists(dataPartition))`,
/// so removing the data partition is the lever that makes the emulator rebuild
/// it at the new size on the next normal start.
fn resize_with_wipe(
  avd_dir: &Path,
  previous_bytes: u64,
  target_bytes: u64,
) -> Result<ResizeOutcome, String> {
  let mut steps = Vec::new();
  write_partition_size(avd_dir, target_bytes, &mut steps)?;
  for removed in wipe_data_files(avd_dir)? {
    steps.push(format!("removed {removed}"));
  }
  Ok(ResizeOutcome {
    tier: ResizeTier::GrowWithWipe,
    previous_bytes,
    target_bytes,
    requires_guest_resize: false,
    wiped: true,
    steps,
  })
}

/// Remove the data, encryption-key and cache images (and their overlays).
///
/// The pristine `userdata.img` is deliberately kept: it is the seed the
/// emulator copies from, and its name does not start with `userdata-qemu.img`.
pub fn wipe_data_files(avd_dir: &Path) -> Result<Vec<String>, String> {
  let entries =
    fs::read_dir(avd_dir).map_err(|error| format!("read {}: {error}", avd_dir.display()))?;
  let mut removed = Vec::new();
  for entry in entries.flatten() {
    let name = entry.file_name().to_string_lossy().into_owned();
    if !WIPE_PREFIXES.iter().any(|prefix| name.starts_with(prefix)) {
      continue;
    }
    fs::remove_file(entry.path())
      .map_err(|error| format!("remove {}: {error}", entry.path().display()))?;
    removed.push(name);
  }
  removed.sort();
  Ok(removed)
}

/// Undo a tier 1 host phase. The AVD must be stopped.
///
/// Only safe while nothing has been written into the new space — that is, while
/// the guest `resize2fs` has NOT run. Once ext4 metadata spans the new blocks,
/// shrinking the qcow2 truncates the filesystem and /data no longer mounts.
///
/// So this refuses to take the caller's word for any of it. There must be a
/// pending-growth marker (written by the host phase, deleted the moment the
/// guest half succeeds), `previous_bytes` must be exactly what that marker
/// records, and every image is measured with `qemu-img info` and checked
/// against [`plan_rollback`] before anything is resized. Previously the size
/// arrived over IPC and was passed to `qemu-img resize --shrink` unexamined:
/// after a *successful* resize, an undo truncated the live overlay and took
/// every byte the user had installed with it.
pub fn rollback_growth(
  avd_dir: &Path,
  emulator_dir: &Path,
  previous_bytes: u64,
) -> Result<Vec<String>, String> {
  let recorded = pending_growth(avd_dir).ok_or(
    "There is no unfinished resize to undo. A growth can only be rolled back before the \
     in-guest resize2fs has run; once it has, shrinking the disk would destroy /data.",
  )?;
  if recorded != previous_bytes {
    return Err(format!(
      "The unfinished resize on this device was grown from {recorded} bytes, not \
       {previous_bytes}. Refusing to resize to a size this disk never had."
    ));
  }

  let qemu_img = tools::qemu_img(emulator_dir)?;
  // A Quick Boot save after the host phase puts a snapshot in the overlay,
  // and `qemu-img resize` refuses an image that holds one.
  crate::snapshot::invalidate::clear_for_change(avd_dir, Some(&qemu_img), "undo the disk resize")?;
  // Measure everything first: a rollback that shrank the overlay and then
  // refused the base would leave the pair disagreeing about the disk size.
  let images: Vec<PathBuf> = [OVERLAY_IMAGE, BASE_IMAGE]
    .iter()
    .map(|name| avd_dir.join(name))
    .filter(|image| image.exists())
    .collect();
  for image in &images {
    let current = qemu_img_virtual_size(&qemu_img, image)?;
    plan_rollback(recorded, current)?;
  }

  let mut steps = Vec::new();
  for image in &images {
    qemu_img_resize(
      &qemu_img,
      image,
      recorded,
      ResizeFlags {
        shrink: true,
        raw: false,
      },
      &mut steps,
    )?;
  }
  write_partition_size(avd_dir, recorded, &mut steps)?;
  clear_pending_growth(avd_dir)?;
  steps.push("the resize is no longer pending".to_string());
  Ok(steps)
}

/// Longest a single `adb` question here may take.
///
/// This module used to call `.output()` with no bound at all, which is the one
/// thing [`crate::runtime::proc`] exists to stop: a wedged adb server left a
/// disk resize hanging with nothing able to end it. The image tools above are
/// bounded by [`IMAGE_TOOL_TIMEOUT`] for the same reason.
const ADB_STEP_TIMEOUT: Duration = Duration::from_secs(60);

fn adb_output(adb: &Path, serial: &str, args: &[&str]) -> Result<(bool, String), String> {
  let mut command = hidden_command(adb);
  command.arg("-s").arg(serial).args(args);
  let captured = proc::capture(command, ADB_STEP_TIMEOUT).map_err(|e| format!("run adb: {e}"))?;
  Ok((captured.success(), captured.combined_text()))
}

/// `adb root` drops the transport and brings it back. Poll `get-state` rather
/// than blocking in `adb wait-for-device`, which has no timeout of its own.
///
/// `settle` is waited out before the first poll. Without it the *old*
/// transport can still answer "device" for a moment after `adb root` returns,
/// and the next command lands on a socket that is about to close.
fn wait_for_transport(
  adb: &Path,
  serial: &str,
  timeout: Duration,
  settle: Duration,
) -> Result<(), String> {
  let deadline = Instant::now() + timeout;
  std::thread::sleep(settle);
  loop {
    if let Ok((true, state)) = adb_output(adb, serial, &["get-state"])
      && state == "device"
    {
      return Ok(());
    }
    if Instant::now() >= deadline {
      return Err(format!(
        "{serial} did not come back within {} seconds of `adb root`.",
        timeout.as_secs()
      ));
    }
    std::thread::sleep(Duration::from_millis(500));
  }
}

/// The in-guest half of tier 1, run once the AVD is back up.
///
/// This step is REQUIRED: AOSP `fs_mgr` has no resize-to-fit logic (its only
/// `resize2fs` call is inside `tune_metadata_csum`), so growing the block
/// device alone leaves the ext4 at its old size.
pub fn finish_guest_resize(
  adb: &Path,
  serial: &str,
  timeout: Duration,
) -> Result<GuestResizeOutcome, String> {
  let mut steps = Vec::new();

  steps.push(format!("adb -s {serial} root"));
  let (_, root_text) = adb_output(adb, serial, &["root"])?;
  if adb_root_refused(&root_text) {
    return Ok(GuestResizeOutcome {
      resized: false,
      needs_wipe: true,
      data_bytes: None,
      detail: format!(
        "adb refused to run as root on this production build ({root_text}). \
         Only the wipe path can grow this device."
      ),
      steps,
    });
  }
  // Only a real restart drops the transport. "adbd is already running as root"
  // means nothing went away, so there is no reconnection to wait out.
  // `needs_reconnect` is the shared answer to that question.
  let restarted_as_root = crate::adb::parse::parse_root_outcome(&root_text).needs_reconnect();
  let settle = if restarted_as_root {
    ADB_RESTART_SETTLE
  } else {
    Duration::ZERO
  };
  wait_for_transport(adb, serial, timeout, settle)?;

  let outcome = grow_guest_filesystem(adb, serial, steps);
  // Put adbd back the way it was, whatever the resize did. Root changes what
  // apps and tools see, and only this step asked for it.
  if restarted_as_root {
    let mut outcome = outcome?;
    outcome.steps.push(format!("adb -s {serial} unroot"));
    let (_, unroot_text) = adb_output(adb, serial, &["unroot"])?;
    if crate::adb::parse::parse_unroot_outcome(&unroot_text).needs_reconnect() {
      wait_for_transport(adb, serial, timeout, ADB_RESTART_SETTLE)?;
    }
    return Ok(outcome);
  }
  outcome
}

/// `resize2fs` on the guest's data device, then `df /data`. adbd must be root.
fn grow_guest_filesystem(
  adb: &Path,
  serial: &str,
  mut steps: Vec<String>,
) -> Result<GuestResizeOutcome, String> {
  steps.push(format!(
    "adb -s {serial} shell resize2fs {GUEST_DATA_DEVICE}"
  ));
  let (ok, resize_text) = adb_output(adb, serial, &["shell", "resize2fs", GUEST_DATA_DEVICE])?;
  if kernel_lacks_online_resize(&resize_text) {
    return Ok(GuestResizeOutcome {
      resized: false,
      needs_wipe: true,
      data_bytes: None,
      detail: "This guest kernel cannot resize a mounted filesystem, so the data \
               partition can only grow by wiping it."
        .to_string(),
      steps,
    });
  }
  if !ok {
    return Ok(GuestResizeOutcome {
      resized: false,
      needs_wipe: false,
      data_bytes: None,
      detail: format!("resize2fs failed in the guest: {resize_text}"),
      steps,
    });
  }

  steps.push(format!("adb -s {serial} shell df /data"));
  let (_, df_text) = adb_output(adb, serial, &["shell", "df", "/data"])?;
  let data_bytes = parse_df_total_bytes(&df_text);
  Ok(GuestResizeOutcome {
    resized: true,
    needs_wipe: false,
    data_bytes,
    detail: match data_bytes {
      Some(bytes) => format!("/data is now {bytes} bytes."),
      None => format!("resize2fs succeeded but `df /data` was unreadable: {df_text}"),
    },
    steps,
  })
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  const SIX_GIB: u64 = 6 * 1024 * 1024 * 1024;
  const EIGHT_GIB: u64 = 8 * 1024 * 1024 * 1024;

  fn seed_avd(dir: &Path, partition: &str) -> PathBuf {
    let avd = dir.join("emufleet_abc.avd");
    fs::create_dir_all(&avd).expect("mkdir");
    fs::write(
      avd.join("config.ini"),
      format!("AvdId=emufleet_abc\n{DATA_PARTITION_KEY}={partition}\nhw.ramSize=4096\n"),
    )
    .expect("write config");
    avd
  }

  /// A stub `qemu-img` at the emulator root, matching where the real one sits.
  #[cfg(unix)]
  fn stub_qemu_img(emulator_dir: &Path, script: &str) {
    stub_tool(emulator_dir, "qemu-img", script);
  }

  /// Put an executable stub where `tools::find_bundled_executable` looks:
  /// `qemu-img` at the emulator root, e2fsprogs in `bin64/`, exactly as the
  /// real package lays them out.
  #[cfg(unix)]
  fn stub_tool(emulator_dir: &Path, name: &str, script: &str) {
    let dir = if name == "qemu-img" {
      emulator_dir.to_path_buf()
    } else {
      emulator_dir.join("bin64")
    };
    fs::create_dir_all(&dir).expect("mkdir");
    crate::runtime::proc::test_stub::install(&dir.join(name), script);
  }

  /// A raw ext4 image as far as the two bytes the gate reads are concerned.
  #[cfg(unix)]
  fn write_plaintext_ext4(path: &Path, len: usize) {
    let mut body = vec![0u8; len.max(EXT4_MAGIC_OFFSET as usize + 2)];
    body[EXT4_MAGIC_OFFSET as usize] = 0x53;
    body[EXT4_MAGIC_OFFSET as usize + 1] = 0xEF;
    fs::write(path, &body).expect("write");
  }

  #[test]
  fn a_play_store_tag_forces_the_wipe_tier() {
    assert!(tag_requires_wipe("google_apis_playstore"));
    assert!(tag_requires_wipe("google_apis_playstore_ps16k"));
    assert!(tag_requires_wipe("android-wear"));
    assert!(tag_requires_wipe("google-tv-ps16k"));
    assert!(!tag_requires_wipe("google_apis_ps16k"));
    assert!(!tag_requires_wipe("google_apis"));
    assert!(!tag_requires_wipe("default"));
    assert!(!tag_requires_wipe("aosp_atd"));
  }

  #[test]
  fn alignment_follows_the_guests_own_sector_masking() {
    assert!(is_aligned(SIX_GIB));
    assert!(is_aligned(0));
    assert!(!is_aligned(4095));
    assert_eq!(align_up(1), 4096);
    assert_eq!(align_up(4096), 4096);
    assert_eq!(align_up(4097), 8192);
    assert_eq!(align_up(SIX_GIB), SIX_GIB);
  }

  #[test]
  fn growth_must_be_aligned_and_the_message_names_the_fix() {
    let error = plan_growth(SIX_GIB, SIX_GIB + 1).expect_err("must refuse");
    assert!(error.contains("multiple of 4096"), "{error}");
    assert!(error.contains(&(SIX_GIB + 4096).to_string()), "{error}");
  }

  #[test]
  fn growth_must_clear_the_six_gib_floor() {
    let error = plan_growth(1024, 4 * 1024 * 1024 * 1024).expect_err("must refuse");
    assert!(error.contains("6 GiB"), "{error}");
  }

  #[test]
  fn shrinking_is_refused_and_says_why() {
    let error = plan_growth(EIGHT_GIB, SIX_GIB).expect_err("must refuse");
    assert!(error.contains("only grow"), "{error}");
    assert!(error.contains("Recreate the device"), "{error}");
    // Equal is not growth either.
    assert!(plan_growth(EIGHT_GIB, EIGHT_GIB).is_err());
  }

  #[test]
  fn a_legitimate_growth_is_accepted() {
    assert_eq!(plan_growth(SIX_GIB, EIGHT_GIB), Ok(EIGHT_GIB));
  }

  #[test]
  fn the_ext4_magic_is_the_two_bytes_the_emulator_checks() {
    assert!(is_ext4_magic(&[0x53, 0xEF]));
    assert!(is_ext4_magic(&[0x53, 0xEF, 0x00]));
    // What a live QCOW2 userdata-qemu.img actually holds at offset 1080.
    assert!(!is_ext4_magic(&[0x00, 0x00]));
    assert!(!is_ext4_magic(&[0xEF, 0x53]));
    assert!(!is_ext4_magic(&[0x53]));
    assert!(!is_ext4_magic(&[]));
  }

  #[test]
  fn a_plaintext_ext4_image_is_recognised_at_offset_1080() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("userdata.img");
    let mut body = vec![0u8; 2048];
    body[EXT4_MAGIC_OFFSET as usize] = 0x53;
    body[EXT4_MAGIC_OFFSET as usize + 1] = 0xEF;
    fs::write(&path, &body).expect("write");
    assert!(image_is_plaintext_ext4(&path));
  }

  #[test]
  fn a_qcow2_image_is_not_mistaken_for_plaintext_ext4() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("userdata-qemu.img");
    let mut body = vec![0u8; 2048];
    // "QFI\xfb", exactly as the live file starts.
    body[..4].copy_from_slice(&[0x51, 0x46, 0x49, 0xfb]);
    fs::write(&path, &body).expect("write");
    assert!(!image_is_plaintext_ext4(&path));
  }

  #[test]
  fn a_truncated_or_missing_image_is_not_plaintext_ext4() {
    let dir = TempDir::new().expect("tempdir");
    let short = dir.path().join("short.img");
    fs::write(&short, vec![0u8; 16]).expect("write");
    assert!(!image_is_plaintext_ext4(&short));
    assert!(!image_is_plaintext_ext4(&dir.path().join("absent.img")));
  }

  #[test]
  fn the_host_side_path_closes_as_soon_as_an_overlay_exists() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let mut ext4 = vec![0u8; 2048];
    ext4[EXT4_MAGIC_OFFSET as usize] = 0x53;
    ext4[EXT4_MAGIC_OFFSET as usize + 1] = 0xEF;
    fs::write(avd.join(PRISTINE_IMAGE), &ext4).expect("write");
    assert_eq!(host_side_target(&avd), Some(avd.join(PRISTINE_IMAGE)));

    // Booting produces the overlay, and after that /data is ciphertext.
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");
    assert_eq!(host_side_target(&avd), None);
  }

  #[test]
  fn the_host_side_path_is_closed_for_a_qcow2_base() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let mut qcow = vec![0u8; 2048];
    qcow[..4].copy_from_slice(&[0x51, 0x46, 0x49, 0xfb]);
    fs::write(avd.join(BASE_IMAGE), &qcow).expect("write");
    assert_eq!(host_side_target(&avd), None);
  }

  #[test]
  fn qemu_img_json_is_parsed_from_the_real_output_shape() {
    // Verbatim from `qemu-img info --output=json` on this machine
    // (qemu-img version 2.12.0, bundled with emulator 36.x).
    let json = r#"{
    "virtual-size": 8589934592,
    "filename": "/tmp/qtest/base.img.qcow2",
    "cluster-size": 65536,
    "format": "qcow2",
    "actual-size": 200704,
    "full-backing-filename": "/tmp/qtest/base.img",
    "backing-filename": "/tmp/qtest/base.img",
    "dirty-flag": false
}"#;
    assert_eq!(parse_virtual_size(json), Ok(8_589_934_592));
  }

  #[test]
  fn malformed_qemu_img_output_is_an_error_not_a_guess() {
    assert!(parse_virtual_size("not json").is_err());
    assert!(parse_virtual_size("{}").is_err());
    assert!(parse_virtual_size(r#"{"virtual-size": "big"}"#).is_err());
  }

  #[test]
  fn df_output_is_read_in_one_kilobyte_blocks() {
    let output = "Filesystem       1K-blocks    Used Available Use% Mounted on\n\
                  /dev/block/dm-6    5959368  123456   5700000   3% /data\n";
    assert_eq!(parse_df_total_bytes(output), Some(5_959_368 * 1024));
  }

  #[test]
  fn df_ignores_every_mount_that_is_not_data() {
    let output = "Filesystem       1K-blocks    Used Available Use% Mounted on\n\
                  /dev/block/dm-4    1000000  100000    900000  10% /\n\
                  /dev/block/dm-6    5959368  123456   5700000   3% /data\n\
                  tmpfs               100000       0    100000   0% /data_mirror\n";
    assert_eq!(parse_df_total_bytes(output), Some(5_959_368 * 1024));
  }

  #[test]
  fn unreadable_df_output_yields_nothing_rather_than_a_wrong_number() {
    assert_eq!(parse_df_total_bytes(""), None);
    assert_eq!(
      parse_df_total_bytes("df: /data: No such file or directory"),
      None
    );
    assert_eq!(
      parse_df_total_bytes("Filesystem 1K-blocks Used Available Use% Mounted on"),
      None
    );
    // `df -h` output must not be misread as blocks.
    assert_eq!(
      parse_df_total_bytes("/dev/block/dm-6  5.7G  120M  5.4G   3% /data"),
      None
    );
  }

  #[test]
  fn the_kernel_refusal_is_matched_on_its_exact_wording() {
    assert!(kernel_lacks_online_resize(
      "resize2fs 1.46.6\nFilesystem at /dev/block/mapper/userdata is mounted on /data; on-line resizing required\nKernel does not support online resizing"
    ));
    assert!(!kernel_lacks_online_resize(
      "The filesystem is already 1572864 blocks long."
    ));
  }

  #[test]
  fn a_production_builds_adb_root_refusal_is_recognised() {
    assert!(adb_root_refused(
      "adbd cannot run as root in production builds"
    ));
    assert!(!adb_root_refused("restarting adbd as root"));
    assert!(!adb_root_refused("adbd is already running as root"));
  }

  /// Only a real restart drops the transport, so only a real restart is
  /// waited out. The answer comes from `adb::parse` now rather than from a
  /// substring check of this module's own.
  #[test]
  fn only_a_real_restart_needs_the_transport_to_settle() {
    use crate::adb::parse::parse_root_outcome;
    assert!(parse_root_outcome("restarting adbd as root").needs_reconnect());
    // Already root: nothing goes away, so there is nothing to wait for.
    assert!(!parse_root_outcome("adbd is already running as root").needs_reconnect());
    assert!(!parse_root_outcome("").needs_reconnect());
    // And a production build is a refusal, not a restart.
    assert!(!parse_root_outcome("adbd cannot run as root in production builds").needs_reconnect());
  }

  #[test]
  fn tune2fs_reports_the_size_as_block_count_times_block_size() {
    // Verbatim shape of the bundled tune2fs 1.42.13 output, after the
    // scratch-image resize run against the real tools.
    let listing = "tune2fs 1.42.13 (17-May-2015)\n\
                   Filesystem volume name:   <none>\n\
                   Filesystem state:         clean\n\
                   Block count:              131072\n\
                   Reserved block count:     6553\n\
                   Block size:               1024\n\
                   Fragment size:            1024\n";
    assert_eq!(parse_tune2fs_size(listing), Some(134_217_728));
  }

  #[test]
  fn an_unreadable_tune2fs_listing_yields_nothing() {
    assert_eq!(parse_tune2fs_size(""), None);
    assert_eq!(
      parse_tune2fs_size("tune2fs: Bad magic number in super-block"),
      None
    );
    // A block count with no block size is not enough to compute a size.
    assert_eq!(parse_tune2fs_size("Block count:  131072\n"), None);
    assert_eq!(
      parse_tune2fs_size("Block count:  many\nBlock size: 1024\n"),
      None
    );
  }

  #[test]
  fn e2fsck_exit_codes_follow_its_documented_meanings() {
    assert!(e2fsck_is_usable(Some(0)), "clean");
    assert!(e2fsck_is_usable(Some(1)), "errors corrected");
    assert!(!e2fsck_is_usable(Some(4)), "uncorrected errors");
    // 8 is what a ciphertext /data image produces: "Bad magic number in
    // super-block".
    assert!(!e2fsck_is_usable(Some(8)), "operational error");
    assert!(!e2fsck_is_usable(None), "killed by a signal");
  }

  #[test]
  fn wiping_removes_the_data_and_key_images_but_keeps_the_pristine_seed() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    for name in [
      BASE_IMAGE,
      OVERLAY_IMAGE,
      PRISTINE_IMAGE,
      "encryptionkey.img",
      "encryptionkey.img.qcow2",
      "cache.img",
      "cache.img.qcow2",
      "sdcard.img",
    ] {
      fs::write(avd.join(name), b"x").expect("write");
    }

    let removed = wipe_data_files(&avd).expect("wipe");
    assert!(removed.contains(&BASE_IMAGE.to_string()));
    assert!(removed.contains(&OVERLAY_IMAGE.to_string()));
    assert!(removed.contains(&"encryptionkey.img.qcow2".to_string()));
    assert!(removed.contains(&"cache.img".to_string()));
    assert!(
      !removed.contains(&PRISTINE_IMAGE.to_string()),
      "the pristine seed the emulator copies from must survive"
    );
    assert!(avd.join(PRISTINE_IMAGE).exists());
    assert!(avd.join("sdcard.img").exists(), "the SD card is not /data");
    assert!(avd.join("config.ini").exists());
    assert!(!avd.join(BASE_IMAGE).exists());
  }

  #[test]
  fn wiping_an_untouched_avd_removes_nothing_and_does_not_fail() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    assert_eq!(wipe_data_files(&avd).expect("wipe"), Vec::<String>::new());
  }

  #[cfg(unix)]
  #[test]
  fn disk_info_reads_the_overlays_virtual_size() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "32G");
    let emulator = dir.path().join("Android Sdk").join("emulator");
    stub_qemu_img(
      &emulator,
      "#!/bin/sh\necho '{\"virtual-size\": 34359738368}'\n",
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");

    let info = disk_info(&avd, &emulator, "google_apis").expect("info");
    assert_eq!(info.current_bytes, 34_359_738_368);
    assert_eq!(info.configured_bytes, Some(34_359_738_368));
    assert_eq!(info.tier, ResizeTier::GrowKeepingData);
    assert!(!info.wipe_required);
    assert!(!info.can_shrink);
    assert!(info.base_present && info.overlay_present);
    assert!(!info.host_side_available);
    assert_eq!(info.min_growth_bytes, 34_359_738_368 + 4096);
  }

  #[cfg(unix)]
  #[test]
  fn disk_info_on_a_play_store_image_reports_the_wipe_tier() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    stub_qemu_img(
      &emulator,
      "#!/bin/sh\necho '{\"virtual-size\": 6442450944}'\n",
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");

    let info = disk_info(&avd, &emulator, "google_apis_playstore").expect("info");
    assert_eq!(info.tier, ResizeTier::GrowWithWipe);
    assert!(info.wipe_required);
  }

  /// The host-side tier, driven through stubs that record every invocation.
  /// The real command sequence was verified by hand against the bundled
  /// tools; see the transcript on `resize_host_side`.
  #[cfg(unix)]
  #[test]
  fn the_host_side_tier_checks_grows_and_verifies_in_that_order() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("Android Sdk").join("emulator");
    let log = dir.path().join("tools.log");
    write_plaintext_ext4(&avd.join(BASE_IMAGE), 2048);

    let record = format!("echo \"$(basename \"$0\") $*\" >> '{}'\n", log.display());
    stub_tool(
      &emulator,
      "qemu-img",
      &format!(
        "#!/bin/sh\n{record}\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 6442450944}}'; fi\nexit 0\n"
      ),
    );
    stub_tool(&emulator, "e2fsck", &format!("#!/bin/sh\n{record}exit 1\n"));
    stub_tool(
      &emulator,
      "resize2fs",
      &format!("#!/bin/sh\n{record}exit 0\n"),
    );
    stub_tool(
      &emulator,
      "tune2fs",
      &format!("#!/bin/sh\n{record}echo 'Block count:  2097152'\necho 'Block size:   4096'\n"),
    );

    let info = disk_info(&avd, &emulator, "google_apis_playstore").expect("info");
    assert_eq!(info.tier, ResizeTier::HostSideExt4);
    assert!(
      !info.wipe_required,
      "a Play Store tag must not force a wipe when the host can do the whole job"
    );
    assert!(info.host_side_available);

    let outcome =
      resize_disk(&avd, &emulator, "google_apis_playstore", EIGHT_GIB, false).expect("resize");
    assert_eq!(outcome.tier, ResizeTier::HostSideExt4);
    assert!(!outcome.requires_guest_resize);
    assert!(!outcome.wiped);

    let calls: Vec<String> = fs::read_to_string(&log)
      .expect("read log")
      .lines()
      .filter(|line| !line.starts_with("qemu-img info"))
      .map(str::to_string)
      .collect();
    assert_eq!(calls.len(), 4, "{calls:?}");
    assert!(calls[0].starts_with("e2fsck -f -y "), "{calls:?}");
    assert!(
      calls[1].starts_with("qemu-img resize -f raw ") && calls[1].ends_with(&EIGHT_GIB.to_string()),
      "-f raw is required or qemu-img restricts writes to block 0: {calls:?}"
    );
    assert!(calls[2].starts_with("resize2fs "), "{calls:?}");
    assert!(
      !calls[2].contains(&EIGHT_GIB.to_string()),
      "resize2fs takes no size: it fills the device: {calls:?}"
    );
    assert!(calls[3].starts_with("tune2fs -l "), "{calls:?}");
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains(&format!("{DATA_PARTITION_KEY}={EIGHT_GIB}"))
    );
  }

  /// Exit 8 is what a ciphertext `/data` produces ("Bad magic number in
  /// super-block"). Nothing may be resized after that.
  #[cfg(unix)]
  #[test]
  fn a_refused_e2fsck_stops_the_host_side_tier_before_any_resize() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    let log = dir.path().join("tools.log");
    write_plaintext_ext4(&avd.join(BASE_IMAGE), 2048);

    let record = format!("echo \"$(basename \"$0\") $*\" >> '{}'\n", log.display());
    stub_tool(
      &emulator,
      "qemu-img",
      &format!(
        "#!/bin/sh\n{record}\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 6442450944}}'; fi\nexit 0\n"
      ),
    );
    stub_tool(
      &emulator,
      "e2fsck",
      &format!("#!/bin/sh\n{record}echo 'Bad magic number in super-block' >&2\nexit 8\n"),
    );
    stub_tool(&emulator, "resize2fs", "#!/bin/sh\nexit 0\n");
    stub_tool(&emulator, "tune2fs", "#!/bin/sh\nexit 0\n");
    let before = fs::read_to_string(avd.join("config.ini")).expect("read");

    let error =
      resize_disk(&avd, &emulator, "google_apis", EIGHT_GIB, false).expect_err("must refuse");
    assert!(error.contains("exit 8"), "{error}");
    assert!(error.contains("Bad magic number"), "{error}");

    let calls = fs::read_to_string(&log).expect("read log");
    assert!(
      !calls.contains("qemu-img resize"),
      "nothing may be resized after e2fsck refuses: {calls}"
    );
    assert_eq!(
      fs::read_to_string(avd.join("config.ini")).expect("read"),
      before
    );
  }

  #[cfg(unix)]
  #[test]
  fn a_never_booted_avd_only_needs_its_config_patched() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    stub_qemu_img(&emulator, "#!/bin/sh\nexit 1\n");

    let info = disk_info(&avd, &emulator, "google_apis").expect("info");
    assert_eq!(info.tier, ResizeTier::ConfigOnly);
    assert_eq!(info.current_bytes, SIX_GIB);

    let outcome = resize_disk(&avd, &emulator, "google_apis", EIGHT_GIB, false).expect("resize");
    assert_eq!(outcome.tier, ResizeTier::ConfigOnly);
    assert!(!outcome.requires_guest_resize);
    assert!(!outcome.wiped);
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains(&format!("{DATA_PARTITION_KEY}={EIGHT_GIB}"))
    );
  }

  #[cfg(unix)]
  #[test]
  fn a_play_store_resize_is_refused_until_the_wipe_is_confirmed() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    stub_qemu_img(
      &emulator,
      "#!/bin/sh\necho '{\"virtual-size\": 6442450944}'\n",
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");
    let before = fs::read_to_string(avd.join("config.ini")).expect("read");

    let error = resize_disk(&avd, &emulator, "google_apis_playstore", EIGHT_GIB, false)
      .expect_err("must refuse");
    assert!(error.contains("erase"), "{error}");
    assert_eq!(
      fs::read_to_string(avd.join("config.ini")).expect("read"),
      before,
      "a refused resize must not have touched anything"
    );
    assert!(avd.join(BASE_IMAGE).exists(), "and must not have wiped");
  }

  #[cfg(unix)]
  #[test]
  fn a_confirmed_play_store_resize_wipes_and_patches() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    stub_qemu_img(
      &emulator,
      "#!/bin/sh\necho '{\"virtual-size\": 6442450944}'\n",
    );
    for name in [BASE_IMAGE, OVERLAY_IMAGE, "encryptionkey.img", "cache.img"] {
      fs::write(avd.join(name), b"x").expect("write");
    }

    let outcome =
      resize_disk(&avd, &emulator, "google_apis_playstore", EIGHT_GIB, true).expect("resize");
    assert_eq!(outcome.tier, ResizeTier::GrowWithWipe);
    assert!(outcome.wiped);
    assert!(!outcome.requires_guest_resize);
    assert!(!avd.join(BASE_IMAGE).exists());
    assert!(!avd.join("encryptionkey.img").exists());
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains(&format!("{DATA_PARTITION_KEY}={EIGHT_GIB}"))
    );
  }

  /// Growing the base FIRST is what stops a later system-image update — which
  /// recreates the overlay from the base — from silently reverting the size.
  #[cfg(unix)]
  #[test]
  fn tier_one_grows_the_base_before_the_overlay() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    let log = dir.path().join("qemu-img.log");
    stub_qemu_img(
      &emulator,
      &format!(
        "#!/bin/sh\n\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 6442450944}}'; exit 0; fi\n\
         echo \"$@\" >> '{}'\n\
         exit 0\n",
        log.display()
      ),
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");

    let outcome = resize_disk(&avd, &emulator, "google_apis", EIGHT_GIB, false).expect("resize");
    assert_eq!(outcome.tier, ResizeTier::GrowKeepingData);
    assert!(
      outcome.requires_guest_resize,
      "the guest must still resize2fs"
    );
    assert!(!outcome.wiped);

    let calls = fs::read_to_string(&log).expect("read log");
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines.len(), 2, "{calls}");
    assert!(lines[0].contains(BASE_IMAGE), "{calls}");
    assert!(lines[1].contains(OVERLAY_IMAGE), "{calls}");
    assert!(
      lines
        .iter()
        .all(|line| line.contains(&EIGHT_GIB.to_string()))
    );
    assert!(
      lines.iter().all(|line| !line.contains("--shrink")),
      "growth must never pass --shrink: {calls}"
    );
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains(&format!("{DATA_PARTITION_KEY}={EIGHT_GIB}"))
    );
  }

  /// A failure on the overlay must put the base back, so the pair never
  /// disagrees about how big the disk is.
  #[cfg(unix)]
  #[test]
  fn a_failed_overlay_resize_rolls_the_base_back() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    let log = dir.path().join("qemu-img.log");
    stub_qemu_img(
      &emulator,
      &format!(
        "#!/bin/sh\n\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 6442450944}}'; exit 0; fi\n\
         echo \"$@\" >> '{}'\n\
         case \"$*\" in *userdata-qemu.img.qcow2*) echo 'qemu-img: boom' >&2; exit 1;; esac\n\
         exit 0\n",
        log.display()
      ),
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");
    let before = fs::read_to_string(avd.join("config.ini")).expect("read");

    let error =
      resize_disk(&avd, &emulator, "google_apis", EIGHT_GIB, false).expect_err("must fail");
    assert!(error.contains("boom"), "{error}");

    let calls = fs::read_to_string(&log).expect("read log");
    let lines: Vec<&str> = calls.lines().collect();
    assert_eq!(lines.len(), 3, "{calls}");
    assert!(
      lines[2].contains("--shrink") && lines[2].contains(&SIX_GIB.to_string()),
      "the base must be put back: {calls}"
    );
    assert_eq!(
      fs::read_to_string(avd.join("config.ini")).expect("read"),
      before,
      "config.ini must not record a size the disk does not have"
    );
  }

  #[cfg(unix)]
  #[test]
  fn rollback_shrinks_both_files_and_restores_the_config_value() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "8589934592");
    let emulator = dir.path().join("emulator");
    let log = dir.path().join("qemu-img.log");
    stub_qemu_img(
      &emulator,
      &format!(
        "#!/bin/sh\n\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 8589934592}}'; exit 0; fi\n\
         echo \"$@\" >> '{}'\nexit 0\n",
        log.display()
      ),
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");
    write_pending_growth(&avd, SIX_GIB).expect("marker");

    rollback_growth(&avd, &emulator, SIX_GIB).expect("rollback");
    let calls = fs::read_to_string(&log).expect("read log");
    assert_eq!(calls.lines().count(), 2, "{calls}");
    assert!(
      calls.lines().all(|line| line.contains("--shrink")),
      "{calls}"
    );
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains(&format!("{DATA_PARTITION_KEY}={SIX_GIB}"))
    );
    assert_eq!(
      pending_growth(&avd),
      None,
      "an undo that ran is no longer pending"
    );
  }

  /// The one that destroys data: an undo after the guest `resize2fs` has
  /// already grown the filesystem into the new space. Nothing but the marker
  /// can tell the two situations apart, so its absence has to be a refusal.
  #[cfg(unix)]
  #[test]
  fn a_rollback_with_no_pending_growth_is_refused_before_any_resize() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "17179869184");
    let emulator = dir.path().join("emulator");
    let log = dir.path().join("qemu-img.log");
    stub_qemu_img(
      &emulator,
      &format!(
        "#!/bin/sh\n\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 17179869184}}'; exit 0; fi\n\
         echo \"$@\" >> '{}'\nexit 0\n",
        log.display()
      ),
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");
    let before = fs::read_to_string(avd.join("config.ini")).expect("read");

    let error = rollback_growth(&avd, &emulator, SIX_GIB).expect_err("must refuse");
    assert!(error.contains("no unfinished resize"), "{error}");
    assert!(
      !log.exists(),
      "nothing may be resized: {}",
      fs::read_to_string(&log).unwrap_or_default()
    );
    assert_eq!(
      fs::read_to_string(avd.join("config.ini")).expect("read"),
      before
    );
  }

  #[cfg(unix)]
  #[test]
  fn a_rollback_to_a_size_the_disk_never_had_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "17179869184");
    let emulator = dir.path().join("emulator");
    let log = dir.path().join("qemu-img.log");
    stub_qemu_img(
      &emulator,
      &format!(
        "#!/bin/sh\n\
         if [ \"$1\" = info ]; then echo '{{\"virtual-size\": 17179869184}}'; exit 0; fi\n\
         echo \"$@\" >> '{}'\nexit 0\n",
        log.display()
      ),
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");
    write_pending_growth(&avd, SIX_GIB).expect("marker");

    // Anything the marker does not name, including the zero and the tiny
    // values the command used to pass straight to `qemu-img --shrink`.
    for asked in [0, 4096, SIX_GIB - 4096, EIGHT_GIB] {
      let error = rollback_growth(&avd, &emulator, asked).expect_err("must refuse");
      assert!(error.contains("was grown from"), "{asked}: {error}");
    }
    assert!(!log.exists(), "nothing may be resized");
    assert_eq!(
      pending_growth(&avd),
      Some(SIX_GIB),
      "the undo is still open"
    );
  }

  #[test]
  fn a_rollback_target_must_be_a_size_the_disk_could_have_had() {
    assert_eq!(plan_rollback(SIX_GIB, EIGHT_GIB), Ok(SIX_GIB));
    assert_eq!(plan_rollback(EIGHT_GIB, EIGHT_GIB), Ok(EIGHT_GIB));

    let unaligned = plan_rollback(SIX_GIB + 1, EIGHT_GIB).expect_err("must refuse");
    assert!(unaligned.contains("multiple of 4096"), "{unaligned}");

    for tiny in [0, 4096, SIX_GIB - 4096] {
      let error = plan_rollback(tiny, EIGHT_GIB).expect_err("must refuse");
      assert!(error.contains("6 GiB"), "{tiny}: {error}");
    }

    let bigger = plan_rollback(EIGHT_GIB, SIX_GIB).expect_err("must refuse");
    assert!(bigger.contains("nothing to undo"), "{bigger}");
  }

  /// The pending marker is written by the growth and is what a later undo is
  /// measured against.
  #[cfg(unix)]
  #[test]
  fn a_tier_one_growth_records_what_an_undo_would_return_to() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    stub_qemu_img(
      &emulator,
      "#!/bin/sh\nif [ \"$1\" = info ]; then echo '{\"virtual-size\": 6442450944}'; fi\nexit 0\n",
    );
    fs::write(avd.join(BASE_IMAGE), b"QFI\xfb").expect("write");
    fs::write(avd.join(OVERLAY_IMAGE), b"QFI\xfb").expect("write");

    let outcome = resize_disk(&avd, &emulator, "google_apis", EIGHT_GIB, false).expect("resize");
    assert_eq!(outcome.tier, ResizeTier::GrowKeepingData);
    assert_eq!(pending_growth(&avd), Some(SIX_GIB));

    // What `finish_disk_resize` does once the guest has grown the filesystem.
    clear_pending_growth(&avd).expect("clear");
    assert_eq!(pending_growth(&avd), None);
    clear_pending_growth(&avd).expect("clearing twice is not a failure");
  }

  /// A wipe warning on a device with no /data to wipe. The tier is the only
  /// thing that decides whether anything is destroyed.
  #[cfg(unix)]
  #[test]
  fn a_never_booted_play_store_avd_is_not_warned_about_a_wipe() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    stub_qemu_img(&emulator, "#!/bin/sh\nexit 1\n");

    let info = disk_info(&avd, &emulator, "google_apis_playstore").expect("info");
    assert_eq!(info.tier, ResizeTier::ConfigOnly);
    assert!(
      !info.wipe_required,
      "there is no /data yet, so nothing can be erased"
    );

    let outcome = resize_disk(&avd, &emulator, "google_apis_playstore", EIGHT_GIB, false)
      .expect("a config-only resize destroys nothing and needs no confirmation");
    assert_eq!(outcome.tier, ResizeTier::ConfigOnly);
    assert!(!outcome.wiped);
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains(&format!("{DATA_PARTITION_KEY}={EIGHT_GIB}"))
    );
  }

  /// `run_tool` and `run_tool_status` used `Command::output()`, which waits
  /// with no bound at all — and they are reached from `disk_info`,
  /// `resize_disk` and `rollback_disk_resize`. An image on a volume that stops
  /// answering left the caller in `wait` forever with nothing able to end it.
  /// Both must now come back at their deadline with the child killed and
  /// reaped.
  #[cfg(unix)]
  #[test]
  fn an_image_tool_that_never_returns_is_killed_at_its_deadline() {
    let dir = TempDir::new().expect("tempdir");
    let tool = dir.path().join("wedged-qemu-img");
    crate::runtime::proc::test_stub::install(&tool, "#!/bin/sh\nsleep 30\n");
    let args = [OsStr::new("info")];

    for label in ["run_tool", "run_tool_status"] {
      let started = std::time::Instant::now();
      let error = match label {
        "run_tool" => run_tool_with(&tool, &args, Duration::from_millis(200)).err(),
        _ => run_tool_status_with(&tool, &args, Duration::from_millis(200)).err(),
      };
      assert!(
        error.is_some(),
        "{label} reported success for a wedged tool"
      );
      assert!(
        started.elapsed() < Duration::from_secs(5),
        "{label} waited {:?} on a tool that never exits",
        started.elapsed()
      );
    }
  }

  /// The deadline only helps if every spawn actually goes through
  /// `runtime::proc`. `.output()` is the exact call that has to stay gone from
  /// this module — the adb helper was moved off it and these two were left
  /// behind, which is how the module ended up half-bounded.
  #[test]
  fn nothing_in_this_module_waits_on_a_child_without_a_deadline() {
    // Only the code above this test module, and only real code: the assertion
    // below names the very call it forbids, and the comments above explain why
    // it was removed, so both would otherwise match.
    let offending: Vec<&str> = include_str!("disk.rs")
      .split("\n#[cfg(test)]\nmod tests")
      .next()
      .expect("the file has a body")
      .lines()
      .filter(|line| !line.trim_start().starts_with("//"))
      .filter(|line| line.contains(".output()"))
      .collect();
    assert!(
      offending.is_empty(),
      "every spawn here goes through crate::runtime::proc, which enforces a deadline: \
       {offending:?}"
    );
  }

  #[cfg(unix)]
  #[test]
  fn a_missing_qemu_img_is_reported_rather_than_falling_back_to_path() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path(), "6442450944");
    let emulator = dir.path().join("emulator");
    fs::create_dir_all(&emulator).expect("mkdir");
    let error = disk_info(&avd, &emulator, "google_apis").expect_err("must fail");
    assert!(error.contains("qemu-img"), "{error}");
  }
}
