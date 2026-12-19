//! Running N emulators from ONE AVD, and recovering the locks a crash leaves.
//!
//! The emulator supports this directly. From this machine's
//! `emulator -help-all`:
//!
//! ```text
//! -read-only    allow running multiple instances of emulators on the same AVD, but cannot save snapshot.
//! ```
//!
//! and `emulator -help-id`:
//!
//! ```text
//!   '-id <name>' specifies the ID of the virtual device
//!   separate from the AVD name. If not specified, the ID
//!   defaults to the AVD name.
//!   This can be useful when running multiple clones of the same device.
//!   The ID associated with $device_serial can be queried via
//!   adb -s $device_serial emu avd id
//! ```
//!
//! # The shape of a fan-out
//!
//! The **first** instance is writable and is the device's own record: it owns
//! the AVD's disks, the [`crate::device::Device`] row, and the boot watcher.
//! Every **later** instance adds `-read-only`, which makes the emulator layer
//! copy-on-write QCOW2 overlays over those same disks and throw them away on
//! exit. Each instance gets its own `-id` (already passed by
//! [`crate::emulator::EmulatorStore`]), its own `-ports` pair from
//! [`crate::runtime::port_pool`], and its own `-wifi-mac-address`.
//!
//! # Snapshots are not available on a fan-out instance
//!
//! `-read-only`'s own help says it: *"but cannot save snapshot"*. The console
//! answers `KO: ... is disabled because "-read-only" was specified` to every
//! `avd snapshot save|load|del`. That is not a bug to route around, and it is
//! encoded in the types here rather than left as a comment: a snapshot command
//! takes a [`SnapshotTarget`], whose only constructor refuses an instance whose
//! [`InstanceRole`] is [`InstanceRole::ReadOnly`]. A read-only tile therefore
//! cannot be offered a snapshot control, because the call does not typecheck.
//!
//! # Stale locks
//!
//! A crashed instance leaves `hardware-qemu.ini.lock` and `multiinstance.lock`
//! behind, and the next launch refuses. Refusing on the lock's *presence* would
//! make the feature unusable, because a stale lock with no live process is the
//! normal aftermath of a kill. So the presence is never the answer here — the
//! evidence is. The lock format was read off live AVDs on this machine:
//!
//! ```text
//! $ xxd ~/.android/avd/Medium_Phone.avd/hardware-qemu.ini.lock
//! 00000000: 3333 3330 3200                           33302.
//! $ cat ~/.android/avd/Pixel_9a_2.avd/hardware-qemu.ini.lock ; ps -p 99448 -o command=
//! 99448
//! …/emulator/qemu/darwin-aarch64/qemu-system-aarch64-headless -avd Pixel_9a …
//! ```
//!
//! So `hardware-qemu.ini.lock` holds the owning process's pid as ASCII digits
//! terminated by a NUL, and `multiinstance.lock` is empty. [`decide`] turns
//! that pid, a process probe and this app's own knowledge into a
//! [`LockVerdict`], and only a proven-[`LockVerdict::Stale`] one is removed
//! without the user confirming.

use super::FleetError;
use crate::runtime::proc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// The most instances one fan-out call will start.
///
/// The real ceiling is the port pool (65 console/adb pairs) and the host's RAM;
/// this is a guard against a typo turning into 500 QEMU processes. A user who
/// wants more calls fan-out again.
pub const MAX_FAN_OUT: u16 = 32;

/// Deadline for the `ps` / `tasklist` probe that decides whether a lock is
/// stale. Short: it is a local process-table lookup, and a slow answer must not
/// hold up a launch.
pub const PID_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

// ---------------------------------------------------------------------------
// Roles, and the snapshot constraint
// ---------------------------------------------------------------------------

/// What kind of instance this is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InstanceRole {
  /// Writable, owns the AVD's disks, and is the device's own record. Exactly
  /// one of these per AVD at a time.
  Primary,
  /// Launched with `-read-only`, over copy-on-write overlays. Any number of
  /// these, and none of them can touch a snapshot.
  ReadOnly,
}

/// Whether an instance may be given a snapshot command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SnapshotSupport {
  Available,
  /// `-read-only` was passed, and the emulator answers
  /// `KO: ... is disabled because "-read-only" was specified`.
  DisabledByReadOnly,
}

impl InstanceRole {
  pub fn snapshot_support(self) -> SnapshotSupport {
    match self {
      Self::Primary => SnapshotSupport::Available,
      Self::ReadOnly => SnapshotSupport::DisabledByReadOnly,
    }
  }

  /// True when this instance needs `-read-only` on the command line.
  pub fn is_read_only(self) -> bool {
    matches!(self, Self::ReadOnly)
  }
}

/// Why a snapshot command was refused, in the user's words.
pub const SNAPSHOT_READ_ONLY_MESSAGE: &str = "This is a read-only fan-out instance, so it cannot use snapshots. The emulator's own \
   -read-only flag says \"cannot save snapshot\", and the console refuses with \"is disabled \
   because -read-only was specified\". Use the device's primary instance instead.";

/// Proof that an instance is allowed a snapshot command.
///
/// The single constructor refuses a read-only instance, so nothing in the app
/// can reach the snapshot verbs for one. This is the hard constraint expressed
/// as a type rather than as a runtime check somebody can forget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotTarget {
  instance_id: String,
  console_port: u16,
}

impl SnapshotTarget {
  /// `Err` for anything launched with `-read-only`.
  pub fn of(role: InstanceRole, instance_id: &str, console_port: u16) -> Result<Self, FleetError> {
    match role.snapshot_support() {
      SnapshotSupport::Available => Ok(Self {
        instance_id: instance_id.to_string(),
        console_port,
      }),
      SnapshotSupport::DisabledByReadOnly => Err(FleetError::rejected(SNAPSHOT_READ_ONLY_MESSAGE)),
    }
  }

  pub fn instance_id(&self) -> &str {
    &self.instance_id
  }

  pub fn console_port(&self) -> u16 {
    self.console_port
  }
}

// ---------------------------------------------------------------------------
// MAC addresses
// ---------------------------------------------------------------------------

/// Format six bytes the way the emulator's own example does:
/// `-wifi-mac-address 00:11:22:33:44:55`. Pure.
pub fn format_mac(bytes: [u8; 6]) -> String {
  bytes
    .iter()
    .map(|byte| format!("{byte:02x}"))
    .collect::<Vec<_>>()
    .join(":")
}

/// A deterministic, per-instance wlan0 MAC. Pure.
///
/// The first byte is `0x02`: bit 1 set marks a *locally administered* address
/// and bit 0 clear marks it *unicast*, so these can never collide with a real
/// vendor-assigned NIC. Bytes 2-4 are an FNV-1a hash of the AVD name, so two
/// different AVDs fanned out at the same time do not share addresses, and the
/// last two bytes are the instance index, so uniqueness **within** one AVD's
/// fan-out is guaranteed by construction rather than by hoping a hash does not
/// collide.
pub fn mac_for(avd_name: &str, index: u16) -> String {
  let hash = fnv1a(avd_name.as_bytes());
  let index = index.to_be_bytes();
  format_mac([
    0x02,
    (hash >> 16) as u8,
    (hash >> 8) as u8,
    hash as u8,
    index[0],
    index[1],
  ])
}

/// FNV-1a, 32-bit. Small, dependency-free, and only ever used to spread AVD
/// names across three bytes of a locally administered MAC.
fn fnv1a(bytes: &[u8]) -> u32 {
  let mut hash: u32 = 0x811c_9dc5;
  for byte in bytes {
    hash ^= u32::from(*byte);
    hash = hash.wrapping_mul(0x0100_0193);
  }
  hash
}

/// True for a string the emulator will accept after `-wifi-mac-address`. Pure.
pub fn is_valid_mac(value: &str) -> bool {
  let parts: Vec<&str> = value.split(':').collect();
  parts.len() == 6
    && parts
      .iter()
      .all(|part| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

// ---------------------------------------------------------------------------
// Planning a fan-out
// ---------------------------------------------------------------------------

/// One instance a fan-out is about to start. Pure output of [`plan`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstancePlan {
  /// 0 for the primary; 1, 2, 3 … for the read-only siblings.
  pub index: u16,
  pub role: InstanceRole,
  /// Passed to the emulator as `-id` and used as the key of
  /// `EmulatorStore::processes`.
  pub instance_id: String,
  /// `None` for the primary: the flag's own help says it applies to read-only
  /// mode.
  pub wifi_mac: Option<String>,
  pub snapshot_support: SnapshotSupport,
}

/// Work out the instances a fan-out will start. Pure.
///
/// `primary_instance_id` is the device record's own instance id, reused when
/// the primary still has to be started so the record and the process agree.
/// `primary_running` says whether the device is already up, in which case every
/// instance this call starts is read-only.
///
/// The count is the number of instances the user asked to *end up with running
/// from this call*; a device that is already running contributes its primary,
/// so asking for 4 on a running device plans 4 read-only siblings, and asking
/// for 4 on a stopped device plans 1 primary and 3 siblings.
pub fn plan(
  avd_name: &str,
  primary_instance_id: &str,
  count: u16,
  primary_running: bool,
  next_index: u16,
) -> Result<Vec<InstancePlan>, FleetError> {
  if count == 0 {
    return Err(FleetError::rejected(
      "Ask for at least one instance. Zero would start nothing.",
    ));
  }
  if count > MAX_FAN_OUT {
    return Err(FleetError::rejected(format!(
      "{count} instances is more than the {MAX_FAN_OUT} this can start in one go. Start \
       {MAX_FAN_OUT} and repeat if you really need more."
    )));
  }

  let mut plans = Vec::with_capacity(usize::from(count));
  let mut index = next_index;
  // The emulator runs no read-only instance beside a writable one, so a
  // primary with siblings starts read-only too.
  let shared = count > 1;
  for slot in 0..count {
    let primary = slot == 0 && !primary_running;
    if primary {
      plans.push(InstancePlan {
        index: 0,
        role: InstanceRole::Primary,
        instance_id: primary_instance_id.to_string(),
        wifi_mac: None,
        snapshot_support: if shared {
          SnapshotSupport::DisabledByReadOnly
        } else {
          SnapshotSupport::Available
        },
      });
      continue;
    }
    // Index 0 belongs to the primary whether or not this call started it.
    index = index.max(1);
    plans.push(InstancePlan {
      index,
      role: InstanceRole::ReadOnly,
      instance_id: read_only_instance_id(avd_name, index),
      wifi_mac: Some(mac_for(avd_name, index)),
      snapshot_support: SnapshotSupport::DisabledByReadOnly,
    });
    index += 1;
  }
  Ok(plans)
}

impl InstancePlan {
  /// True when this instance starts with `-read-only`: every sibling, and the
  /// primary of a fan-out that has siblings.
  pub fn is_read_only(&self) -> bool {
    self.snapshot_support == SnapshotSupport::DisabledByReadOnly
  }
}

/// True when the device's own emulator runs read-only, so read-only
/// siblings can start beside it.
pub fn primary_is_shared(device: &crate::device::Device) -> bool {
  device.status.is_active() && device.read_only
}

/// The `-id` a read-only sibling is launched with. Pure.
///
/// Plain ASCII, and it names both the AVD and the slot, so `adb -s <serial> emu
/// avd id` identifies a tile in a grid without a lookup table.
pub fn read_only_instance_id(avd_name: &str, index: u16) -> String {
  format!("{avd_name}#{index}")
}

/// The emulator flags a plan adds **on top of** the ones
/// [`crate::emulator::EmulatorStore`] already passes. Pure.
///
/// It already passes `-avd`, `-ports <console>,<adb>`, `-id <instance_id>`,
/// `-no-boot-anim` and the host's `-gpu`/`-accel`, so this deliberately returns
/// only what is specific to a fan-out sibling. Duplicating `-id` here would put
/// the flag on the command line twice.
///
/// **`-read-only` is deliberately not here.** It forces a cold boot, so
/// [`crate::snapshot::LaunchPlan`] owns it: the plan is the one place that
/// knows the constraint and records the downgrade for the UI. A caller starting
/// a sibling passes `plan.role.is_read_only()` to `LaunchPlan::new` and the
/// flag comes out of `LaunchPlan::args`. Emitting it here too would put it on
/// the command line twice.
///
/// `-wifi-mac-address`'s own help reads: *"Override the mac address of the
/// wlan0 interface in AVD. This option only applies to situation where AVD is
/// loaded from snapshot using read-only mode."* The flag is verified to exist
/// and to be accepted; whether it takes effect for a sibling (which the boot
/// plan starts with `-no-snapshot-load`, because `-read-only` forces a cold
/// boot) is **unverified** — it is passed because a distinct MAC per instance
/// is correct when it does apply, and it is inert when it does not.
pub fn launch_args(plan: &InstancePlan) -> Vec<String> {
  let mut args = Vec::new();
  if let Some(mac) = &plan.wifi_mac
    && is_valid_mac(mac)
  {
    args.push("-wifi-mac-address".to_string());
    args.push(mac.clone());
  }
  args
}

// ---------------------------------------------------------------------------
// The running-instance registry
// ---------------------------------------------------------------------------

/// A live fan-out instance.
///
/// The **primary** instance is the [`crate::device::Device`] record itself and
/// is tracked there; this registry holds it too so a tile grid has one list to
/// read, but the record remains the authority for its status.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceRecord {
  pub instance_id: String,
  pub device_id: String,
  pub avd_name: String,
  pub display_name: String,
  pub index: u16,
  pub role: InstanceRole,
  pub console_port: u16,
  pub adb_port: u16,
  pub serial: String,
  pub wifi_mac: Option<String>,
  pub headless: bool,
  pub snapshot_support: SnapshotSupport,
  pub started_at: String,
}

/// An instance started or stopped, pushed as
/// [`super::EVENT_INSTANCE_CHANGED`].
///
/// The record alone would not say which happened, and a tile grid that cannot
/// tell a start from a stop is a grid that shows dead tiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceChanged {
  pub instance: InstanceRecord,
  /// True when the instance has just started, false when it has just gone.
  pub running: bool,
}

/// Tell the UI that an instance started or stopped.
pub fn announce(app: Option<&tauri::AppHandle>, record: &InstanceRecord, running: bool) {
  super::emit(
    app,
    super::EVENT_INSTANCE_CHANGED,
    &InstanceChanged {
      instance: record.clone(),
      running,
    },
  );
}

/// Process-wide registry of fan-out instances.
///
/// A module-level singleton rather than Tauri managed state, following the
/// precedent [`crate::sdk::installer`] sets and for the same reason: managed
/// state has to be registered in `lib.rs`, and this subsystem does not own that
/// file. The registry has no configuration, so a singleton is equivalent.
#[derive(Default)]
struct Registry {
  instances: Mutex<HashMap<String, InstanceRecord>>,
}

fn registry() -> &'static Registry {
  static REGISTRY: OnceLock<Registry> = OnceLock::new();
  REGISTRY.get_or_init(Registry::default)
}

fn with_instances<T>(action: impl FnOnce(&mut HashMap<String, InstanceRecord>) -> T) -> T {
  let mut guard = match registry().instances.lock() {
    Ok(guard) => guard,
    // A panic in another thread's critical section must not make the fleet
    // unusable for the rest of the session; the map is plain data.
    Err(poisoned) => poisoned.into_inner(),
  };
  action(&mut guard)
}

/// Record a started instance.
pub fn register(record: InstanceRecord) {
  with_instances(|map| map.insert(record.instance_id.clone(), record));
}

/// Forget a stopped instance. `true` when one was held.
pub fn forget(instance_id: &str) -> Option<InstanceRecord> {
  with_instances(|map| map.remove(instance_id))
}

/// One instance by id.
pub fn get(instance_id: &str) -> Option<InstanceRecord> {
  with_instances(|map| map.get(instance_id).cloned())
}

/// Every instance, ordered by device then index so a grid is stable between
/// reads.
pub fn list_all() -> Vec<InstanceRecord> {
  let mut all: Vec<InstanceRecord> = with_instances(|map| map.values().cloned().collect());
  all.sort_by(|a, b| {
    a.device_id
      .cmp(&b.device_id)
      .then(a.index.cmp(&b.index))
      .then(a.instance_id.cmp(&b.instance_id))
  });
  all
}

/// Every instance of one device, ordered by index.
pub fn list_for_device(device_id: &str) -> Vec<InstanceRecord> {
  list_all()
    .into_iter()
    .filter(|record| record.device_id == device_id)
    .collect()
}

/// The next free sibling index for a device. Pure over the given records.
pub fn next_index(existing: &[InstanceRecord]) -> u16 {
  existing
    .iter()
    .map(|record| record.index)
    .max()
    .map_or(1, |highest| highest.saturating_add(1).max(1))
}

/// True when this process believes an instance of that AVD is running.
pub fn any_running_for_avd(avd_name: &str) -> bool {
  with_instances(|map| map.values().any(|record| record.avd_name == avd_name))
}

// ---------------------------------------------------------------------------
// Lock files
// ---------------------------------------------------------------------------

/// Which lock a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LockKind {
  /// `hardware-qemu.ini.lock`. Carries the owning pid.
  HardwareQemu,
  /// `multiinstance.lock`. Zero bytes; its presence is the whole signal.
  MultiInstance,
}

impl LockKind {
  pub fn file_name(self) -> &'static str {
    match self {
      Self::HardwareQemu => "hardware-qemu.ini.lock",
      Self::MultiInstance => "multiinstance.lock",
    }
  }

  pub fn all() -> [Self; 2] {
    [Self::HardwareQemu, Self::MultiInstance]
  }
}

/// A lock found in an AVD directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FoundLock {
  pub kind: LockKind,
  pub path: PathBuf,
  /// The pid the file named, when it named one.
  pub pid: Option<u32>,
}

/// Read the owning pid out of a lock file's bytes. Pure.
///
/// Verified format, from a live AVD on this machine:
/// `xxd hardware-qemu.ini.lock` → `3333 3330 3200` — ASCII digits then a NUL.
/// Leading and trailing whitespace and any NUL padding are tolerated, and
/// anything that is not a plain positive integer is `None` rather than a guess,
/// because a wrong pid is worse than no pid: it can name a live unrelated
/// process and make a stale lock look held forever.
pub fn parse_lock_pid(bytes: &[u8]) -> Option<u32> {
  let text = String::from_utf8_lossy(bytes);
  let digits: String = text
    .chars()
    .take_while(|c| !matches!(c, '\0' | '\n' | '\r'))
    .filter(|c| !c.is_whitespace())
    .collect();
  if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
    return None;
  }
  match digits.parse::<u32>() {
    Ok(0) | Err(_) => None,
    Ok(pid) => Some(pid),
  }
}

/// Find the lock files in an AVD directory, reading each one's pid.
pub fn find_locks(avd_dir: &Path) -> Vec<FoundLock> {
  LockKind::all()
    .into_iter()
    .filter_map(|kind| {
      let path = avd_dir.join(kind.file_name());
      let bytes = std::fs::read(&path).ok()?;
      Some(FoundLock {
        kind,
        pid: parse_lock_pid(&bytes),
        path,
      })
    })
    .collect()
}

/// What a process probe found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockHolder {
  /// A process with that pid exists, and this is its command line.
  Live { pid: u32, command: String },
  /// Nothing is running under that pid.
  Gone { pid: u32 },
  /// The probe itself failed, so neither answer is proven.
  Unknown { pid: u32, reason: String },
}

/// True when a command line belongs to an Android emulator. Pure.
///
/// Matched against the real thing, captured on this machine:
/// `…/emulator/qemu/darwin-aarch64/qemu-system-aarch64-headless -avd Pixel_9a
/// -no-window -no-audio -no-boot-anim -ports 5554,5555`. On Windows the probe
/// only yields an image name (`qemu-system-x86_64.exe`), which the same test
/// catches.
pub fn looks_like_emulator(command: &str) -> bool {
  let lowered = command.to_ascii_lowercase();
  lowered.contains("qemu-system") || lowered.contains("emulator")
}

/// The AVD a command line names after `-avd`, if it names one. Pure.
pub fn named_avd(command: &str) -> Option<&str> {
  let mut words = command.split_whitespace();
  while let Some(word) = words.next() {
    if word == "-avd" {
      return words.next();
    }
  }
  None
}

/// True when a command line is that emulator running this specific AVD. Pure.
pub fn runs_avd(command: &str, avd_name: &str) -> bool {
  !avd_name.is_empty() && named_avd(command) == Some(avd_name)
}

/// True when a command line is an emulator running some **other** AVD. Pure.
///
/// `false` when the command line names no AVD at all, which is the ordinary
/// Windows case: `tasklist` yields only an image name
/// (`qemu-system-x86_64.exe`), and reading that as "not ours" would declare a
/// live emulator's lock stale and let a second emulator open the same disks.
pub fn runs_other_avd(command: &str, avd_name: &str) -> bool {
  match named_avd(command) {
    Some(found) => !avd_name.is_empty() && found != avd_name,
    None => false,
  }
}

/// What should be done about the locks in an AVD directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum LockVerdict {
  /// Nothing is locked.
  Clear,
  /// A live process holds it. Nothing may be removed.
  Held { pid: Option<u32>, detail: String },
  /// Proven stale: the lock names a pid, and no such emulator is running.
  Stale {
    pids: Vec<u32>,
    files: Vec<PathBuf>,
    detail: String,
  },
  /// Locks are present but neither answer could be proven. Recovery is offered
  /// only behind an explicit confirmation.
  Unproven { files: Vec<PathBuf>, reason: String },
}

impl LockVerdict {
  /// True when [`recover`] may remove the files without the user confirming.
  pub fn is_safe_to_clear(&self) -> bool {
    matches!(self, Self::Stale { .. })
  }

  /// The files the verdict is about.
  pub fn files(&self) -> &[PathBuf] {
    match self {
      Self::Clear | Self::Held { .. } => &[],
      Self::Stale { files, .. } | Self::Unproven { files, .. } => files,
    }
  }
}

/// Turn the evidence into a verdict. Pure, so the whole policy is testable
/// without an emulator, a process table or a filesystem.
///
/// `ours_running` is this app's own knowledge that it launched an instance of
/// this AVD, and it wins over everything: our own live emulator is the one case
/// where the lock is certainly held and no probe is needed. `avd_name` is only
/// used to tell a live emulator running *this* AVD from one running another,
/// through [`runs_other_avd`], which is deliberately conservative on a platform
/// whose process probe cannot see the arguments.
pub fn decide(
  locks: &[FoundLock],
  holder: Option<&LockHolder>,
  ours_running: bool,
  avd_name: &str,
) -> LockVerdict {
  if locks.is_empty() {
    return LockVerdict::Clear;
  }
  let files: Vec<PathBuf> = locks.iter().map(|lock| lock.path.clone()).collect();
  let pids: Vec<u32> = locks.iter().filter_map(|lock| lock.pid).collect();

  if ours_running {
    return LockVerdict::Held {
      pid: pids.first().copied(),
      detail: "EmuFleet is running an instance of this AVD. Stop it before recovering the lock."
        .to_string(),
    };
  }

  match holder {
    // A live emulator holding this AVD's lock is never stale, whatever AVD name
    // its command line reports.
    //
    // An earlier version downgraded "an emulator, but `-avd` names something
    // else" to `Stale`, and running it against this machine showed exactly why
    // that is unsafe: `~/.android/avd/Pixel_9a_2.avd` holds pid 99448, and pid
    // 99448 is `qemu-system-aarch64-headless -avd Pixel_9a` — *live*, and the
    // owner of that very directory, because a pointer `.ini`'s own name and the
    // directory it names are allowed to differ (`Pixel_9a.ini` points at
    // `Pixel_9a_2.avd`; verified on disk). The rule declared a running
    // emulator's lock stale, and clearing it would have let a second emulator
    // open the same disks.
    //
    // So a name mismatch downgrades only as far as `Unproven`, which the user
    // can clear deliberately — never to `Stale`, which clears itself.
    Some(LockHolder::Live { pid, command }) if looks_like_emulator(command) => {
      if runs_other_avd(command, avd_name) {
        LockVerdict::Unproven {
          files,
          reason: format!(
            "The lock names process {pid}, which is a live emulator reporting a different AVD \
             ({command}). That is either this AVD under another name, or an unrelated emulator \
             that was given the same process id after a crash, and the lock file cannot tell \
             them apart."
          ),
        }
      } else {
        // Only claim certainty when the command line actually names this AVD. A
        // Windows probe yields an image name and nothing else, and telling a
        // user "this AVD is open" on that evidence sends them looking for an
        // emulator that may be running something else entirely.
        let certainty = if runs_avd(command, avd_name) {
          "still has this AVD open"
        } else {
          "is an emulator that may still have this AVD open"
        };
        LockVerdict::Held {
          pid: Some(*pid),
          detail: format!(
            "Process {pid} {certainty}: {command}. Quit that emulator and try again."
          ),
        }
      }
    }
    // The pid exists but belongs to something that is not an emulator at all.
    // Process ids are reused, so this is the ordinary aftermath of a crash on a
    // busy machine, and a process that is not an emulator cannot be holding an
    // AVD open.
    Some(LockHolder::Live { pid, command }) => LockVerdict::Stale {
      pids: pids.clone(),
      files,
      detail: format!(
        "The lock names process {pid}, but that id now belongs to something that is not an \
         emulator ({command}). The lock is left over from a crash."
      ),
    },
    Some(LockHolder::Gone { pid }) => LockVerdict::Stale {
      pids: pids.clone(),
      files,
      detail: format!("The lock names process {pid}, which is no longer running."),
    },
    Some(LockHolder::Unknown { pid, reason }) => LockVerdict::Unproven {
      files,
      reason: format!(
        "The lock names process {pid}, but this machine could not be asked whether it is still \
         running ({reason})."
      ),
    },
    // Only the zero-byte `multiinstance.lock` was found, or the pid file held
    // something unreadable. There is no pid to check, so nothing is proven.
    None => LockVerdict::Unproven {
      files,
      reason: "The lock files carry no process id, so there is nothing to check them against. \
               Make sure no emulator is running this AVD outside EmuFleet before clearing them."
        .to_string(),
    },
  }
}

/// Remove the lock files a verdict cleared. Returns what was removed.
///
/// `force` is the user's explicit confirmation and is the only thing that lets
/// a [`LockVerdict::Unproven`] be cleared. A [`LockVerdict::Held`] is never
/// cleared, whatever `force` says: removing a live emulator's lock lets a
/// second one open the same disks, and both then corrupt them.
pub fn recover(verdict: &LockVerdict, force: bool) -> Result<Vec<PathBuf>, FleetError> {
  match verdict {
    LockVerdict::Clear => Ok(Vec::new()),
    LockVerdict::Held { detail, .. } => Err(FleetError::new(
      super::FleetErrorKind::LockHeld,
      detail.clone(),
    )),
    LockVerdict::Unproven { reason, .. } if !force => Err(FleetError::new(
      super::FleetErrorKind::LockHeld,
      format!("{reason} Confirm to clear them anyway."),
    )),
    LockVerdict::Stale { files, .. } | LockVerdict::Unproven { files, .. } => {
      let mut removed = Vec::new();
      for path in files {
        match std::fs::remove_file(path) {
          Ok(()) => removed.push(path.clone()),
          Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
          Err(error) => {
            return Err(FleetError::io(format!(
              "could not remove the stale lock {}: {error}",
              path.display()
            )));
          }
        }
      }
      Ok(removed)
    }
  }
}

// ---------------------------------------------------------------------------
// The process probe
// ---------------------------------------------------------------------------

/// Pull a command line out of `ps -p <pid> -o command=`. Pure.
///
/// Verified on this machine: a live pid prints the full command and exits 0; a
/// pid with nothing behind it prints nothing and exits 1 (`ps -p 12345 -o
/// command=` → `exit=1 out=[]`).
pub fn parse_ps_output(stdout: &str) -> Option<String> {
  let line = stdout
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty())?;
  Some(line.to_string())
}

/// Pull an image name out of `tasklist /FI "PID eq <pid>" /NH /FO CSV`. Pure.
///
/// A match is one CSV row whose second field is the pid, e.g.
/// `"qemu-system-x86_64.exe","4321","Console","1","2,097,152 K"`. A filter that
/// matched nothing prints `INFO: No tasks are running which match the specified
/// criteria.`, which has no comma-quoted first field and so parses to `None`.
pub fn parse_tasklist_output(stdout: &str, pid: u32) -> Option<String> {
  for line in stdout.lines() {
    let fields: Vec<String> = line
      .split("\",\"")
      .map(|field| field.trim().trim_matches('"').to_string())
      .collect();
    if fields.len() >= 2 && fields[1].trim().parse::<u32>() == Ok(pid) && !fields[0].is_empty() {
      return Some(fields[0].clone());
    }
  }
  None
}

/// Which tool produced a probe's output.
///
/// Chosen by platform at the call site rather than compiled conditionally, so
/// both readers exist and are exercised by the test suite wherever it runs. The
/// two formats must **not** be tried one after the other: `tasklist` answers a
/// pid nothing holds with `INFO: No tasks are running which match the specified
/// criteria.` and exits 0, and a reader that fell through to the `ps` parser
/// would return that sentence as a command line — making every dead pid on
/// Windows read as a live process, and every stale lock permanent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeFormat {
  /// `ps -p <pid> -o command=`: a bare command line, or nothing at all with a
  /// non-zero exit.
  Ps,
  /// `tasklist /FI "PID eq <pid>" /NH /FO CSV`: a quoted CSV row, or an `INFO:`
  /// line, always with exit 0.
  Tasklist,
}

/// What this platform's process probe produces.
pub fn probe_format() -> ProbeFormat {
  if cfg!(windows) {
    ProbeFormat::Tasklist
  } else {
    ProbeFormat::Ps
  }
}

/// Read a probe's output in the format it was written in. Pure.
pub fn parse_probe_output(format: ProbeFormat, stdout: &str, pid: u32) -> Option<String> {
  match format {
    ProbeFormat::Ps => parse_ps_output(stdout),
    ProbeFormat::Tasklist => parse_tasklist_output(stdout, pid),
  }
}

/// Ask the operating system whether a pid is alive, and what it is.
///
/// Every spawn goes through [`crate::runtime::proc::hidden_command`], so no
/// console window is allocated on Windows, and the wait is bounded.
/// Both command lines are built without a `cfg` attribute, so both compile on
/// every platform and a typo in the branch this machine never takes cannot ship.
pub async fn probe_pid(pid: u32) -> LockHolder {
  let format = probe_format();
  let pid_text = pid.to_string();
  let filter = format!("PID eq {pid}");
  let mut command = match format {
    ProbeFormat::Tasklist => {
      let mut command = proc::hidden_command("tasklist");
      command.args(["/FI", filter.as_str(), "/NH", "/FO", "CSV"]);
      command
    }
    ProbeFormat::Ps => {
      let mut command = proc::hidden_command("ps");
      command.args(["-p", pid_text.as_str(), "-o", "command="]);
      command
    }
  };
  command.stderr(std::process::Stdio::null());

  match proc::run_async(command, PID_PROBE_TIMEOUT).await {
    Ok(output) => {
      // `ps -p <pid>` exits 1 and prints nothing for a pid nothing holds
      // (verified on this machine: `ps -p 12345 -o command=` → `exit=1 out=[]`),
      // so a failed exit there is the answer. `tasklist` exits 0 either way and
      // says so in its output instead.
      let found = if format == ProbeFormat::Tasklist || output.success {
        parse_probe_output(format, &output.stdout, pid)
      } else {
        None
      };
      match found {
        Some(command) => LockHolder::Live { pid, command },
        None => LockHolder::Gone { pid },
      }
    }
    Err(error) => LockHolder::Unknown {
      pid,
      reason: error.to_string(),
    },
  }
}

/// The whole lock check for one AVD directory: read the files, probe the pid,
/// decide.
pub async fn inspect_locks(avd_dir: &Path, avd_name: &str) -> LockVerdict {
  let locks = find_locks(avd_dir);
  if locks.is_empty() {
    return LockVerdict::Clear;
  }
  let ours = any_running_for_avd(avd_name);
  let pid = locks.iter().find_map(|lock| lock.pid);
  if pid.is_none()
    && !ours
    && let Some(verdict) = os_lock_verdict(&locks)
  {
    return verdict;
  }
  let holder = match pid {
    Some(pid) if !ours => Some(probe_pid(pid).await),
    _ => None,
  };
  decide(&locks, holder.as_ref(), ours, avd_name)
}

/// The verdict for lock files that carry no pid, from the OS file lock.
///
/// The emulator holds `multiinstance.lock` with an OS file lock for as long
/// as it runs, and leaves the empty file behind after a clean exit. So
/// whether the lock can be taken now is the proof, not whether the file is
/// there. `None` when there is no such file or the OS cannot be asked.
fn os_lock_verdict(locks: &[FoundLock]) -> Option<LockVerdict> {
  let lock = locks
    .iter()
    .find(|lock| lock.kind == LockKind::MultiInstance)?;
  let files: Vec<PathBuf> = locks.iter().map(|lock| lock.path.clone()).collect();
  Some(match file_lock_is_free(&lock.path)? {
    true => LockVerdict::Stale {
      pids: Vec::new(),
      files,
      detail: "No process holds the lock. An emulator that has exited left it behind.".to_string(),
    },
    false => LockVerdict::Held {
      pid: None,
      detail: "An emulator has this AVD open. Quit that emulator and try again.".to_string(),
    },
  })
}

/// `Some(true)` when an exclusive lock on the file can be taken (and is given
/// back at once), `Some(false)` when another process holds it, `None` when
/// the file cannot be opened.
pub fn file_lock_is_free(path: &Path) -> Option<bool> {
  let file = std::fs::OpenOptions::new().read(true).open(path).ok()?;
  match file.try_lock() {
    Ok(()) => {
      let _ = file.unlock();
      Some(true)
    }
    Err(std::fs::TryLockError::WouldBlock) => Some(false),
    Err(std::fs::TryLockError::Error(_)) => None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::path::PathBuf;

  fn lock(kind: LockKind, pid: Option<u32>) -> FoundLock {
    FoundLock {
      kind,
      path: PathBuf::from("/devices/emufleet_a.avd").join(kind.file_name()),
      pid,
    }
  }

  fn record(device: &str, index: u16, role: InstanceRole) -> InstanceRecord {
    InstanceRecord {
      instance_id: format!("{device}#{index}"),
      device_id: device.to_string(),
      avd_name: format!("emufleet_{device}"),
      display_name: "My Pixel".to_string(),
      index,
      role,
      console_port: 5554 + index * 2,
      adb_port: 5555 + index * 2,
      serial: format!("emulator-{}", 5554 + index * 2),
      wifi_mac: None,
      headless: true,
      snapshot_support: role.snapshot_support(),
      started_at: "2026-08-29T00:00:00Z".to_string(),
    }
  }

  // -- the snapshot constraint ----------------------------------------------

  /// The hard one. `-read-only`'s own help says "cannot save snapshot", and the
  /// console refuses. The type is what stops a read-only tile ever being handed
  /// a snapshot control.
  #[test]
  fn a_read_only_instance_cannot_be_made_into_a_snapshot_target() {
    let target = SnapshotTarget::of(InstanceRole::Primary, "inst-1", 5554).expect("primary");
    assert_eq!(target.instance_id(), "inst-1");
    assert_eq!(target.console_port(), 5554);

    let error =
      SnapshotTarget::of(InstanceRole::ReadOnly, "emufleet_a#1", 5556).expect_err("refused");
    assert!(error.message.contains("read-only"), "{error}");
    assert!(
      error.message.contains("cannot save snapshot"),
      "the message quotes the emulator's own words: {error}"
    );
  }

  #[test]
  fn the_role_decides_snapshot_support() {
    assert_eq!(
      InstanceRole::Primary.snapshot_support(),
      SnapshotSupport::Available
    );
    assert_eq!(
      InstanceRole::ReadOnly.snapshot_support(),
      SnapshotSupport::DisabledByReadOnly
    );
    assert!(!InstanceRole::Primary.is_read_only());
    assert!(InstanceRole::ReadOnly.is_read_only());
  }

  // -- MAC addresses ---------------------------------------------------------

  #[test]
  fn a_mac_is_formatted_the_way_the_flags_own_example_is() {
    // `-wifi-mac-address 00:11:22:33:44:55`
    assert_eq!(
      format_mac([0x00, 0x11, 0x22, 0x33, 0x44, 0x55]),
      "00:11:22:33:44:55"
    );
    assert!(is_valid_mac("00:11:22:33:44:55"));
    assert!(is_valid_mac(&mac_for("emufleet_a", 1)));
    assert!(!is_valid_mac("00:11:22:33:44"));
    assert!(!is_valid_mac("00-11-22-33-44-55"));
    assert!(!is_valid_mac("0:11:22:33:44:55"));
    assert!(!is_valid_mac("zz:11:22:33:44:55"));
  }

  /// Two instances of one AVD sharing a MAC is exactly the collision the flag
  /// exists to avoid, so uniqueness must come from construction, not luck.
  #[test]
  fn every_instance_of_one_avd_gets_its_own_mac() {
    let macs: Vec<String> = (1..=MAX_FAN_OUT)
      .map(|i| mac_for("emufleet_a", i))
      .collect();
    let mut unique = macs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), macs.len(), "duplicate MAC in {macs:?}");
  }

  #[test]
  fn a_mac_is_locally_administered_and_unicast() {
    for index in [1u16, 7, 31] {
      let mac = mac_for("emufleet_a", index);
      let first = u8::from_str_radix(&mac[..2], 16).expect("hex");
      assert_eq!(first & 0b10, 0b10, "{mac} must be locally administered");
      assert_eq!(first & 0b01, 0, "{mac} must be unicast, never multicast");
    }
  }

  #[test]
  fn different_avds_do_not_share_the_same_mac_block() {
    assert_ne!(mac_for("emufleet_a", 1), mac_for("emufleet_b", 1));
    assert_eq!(
      mac_for("emufleet_a", 1),
      mac_for("emufleet_a", 1),
      "the same instance must get the same MAC across restarts"
    );
  }

  // -- planning --------------------------------------------------------------

  #[test]
  fn a_stopped_device_gets_a_writable_primary_and_read_only_siblings() {
    let plans = plan("emufleet_a", "inst-primary", 3, false, 1).expect("plan");
    assert_eq!(plans.len(), 3);
    assert_eq!(plans[0].role, InstanceRole::Primary);
    assert_eq!(plans[0].instance_id, "inst-primary");
    assert_eq!(plans[0].index, 0);
    assert_eq!(plans[0].wifi_mac, None, "the primary is not read-only");
    assert_eq!(plans[1].role, InstanceRole::ReadOnly);
    assert_eq!(plans[1].instance_id, "emufleet_a#1");
    assert_eq!(plans[2].instance_id, "emufleet_a#2");
    assert!(plans[1].wifi_mac.is_some());
    assert_ne!(plans[1].wifi_mac, plans[2].wifi_mac);
  }

  #[test]
  fn a_running_device_gets_read_only_siblings_only() {
    let plans = plan("emufleet_a", "inst-primary", 2, true, 1).expect("plan");
    assert!(
      plans.iter().all(|p| p.role == InstanceRole::ReadOnly),
      "the device already has its writable instance: {plans:?}"
    );
    assert_eq!(plans[0].index, 1);
    assert_eq!(plans[1].index, 2);
  }

  #[test]
  fn a_second_fan_out_continues_the_index_rather_than_reusing_it() {
    let plans = plan("emufleet_a", "inst-primary", 2, true, 4).expect("plan");
    assert_eq!(plans[0].instance_id, "emufleet_a#4");
    assert_eq!(plans[1].instance_id, "emufleet_a#5");
    assert_ne!(
      mac_for("emufleet_a", 4),
      mac_for("emufleet_a", 1),
      "a restarted slot must not collide with a live one"
    );
  }

  #[test]
  fn an_impossible_count_is_refused_with_a_reason() {
    let zero = plan("emufleet_a", "p", 0, false, 1).expect_err("zero");
    assert!(zero.message.contains("at least one"), "{zero}");
    let many = plan("emufleet_a", "p", MAX_FAN_OUT + 1, false, 1).expect_err("too many");
    assert!(many.message.contains(&MAX_FAN_OUT.to_string()), "{many}");
    assert!(plan("emufleet_a", "p", MAX_FAN_OUT, false, 1).is_ok());
  }

  // -- launch args -----------------------------------------------------------

  #[test]
  fn the_primary_adds_nothing_to_the_command_line() {
    let plans = plan("emufleet_a", "inst-primary", 1, false, 1).expect("plan");
    assert!(
      launch_args(&plans[0]).is_empty(),
      "a writable instance is the ordinary launch"
    );
  }

  #[test]
  fn a_sibling_adds_its_own_mac_and_nothing_else() {
    let plans = plan("emufleet_a", "inst-primary", 2, false, 1).expect("plan");
    let args = launch_args(&plans[1]);
    assert_eq!(args[0], "-wifi-mac-address");
    assert!(is_valid_mac(&args[1]), "{args:?}");
    assert_eq!(args.len(), 2);
    // `EmulatorStore::spawn_emulator` already passes these; a duplicate on the
    // command line is at best ignored and at worst a parse error.
    for already_passed in ["-id", "-ports", "-avd", "-no-boot-anim", "-gpu"] {
      assert!(
        !args.iter().any(|arg| arg == already_passed),
        "{already_passed} is EmulatorStore's to pass, not ours: {args:?}"
      );
    }
  }

  /// `-read-only` forces a cold boot, so [`crate::snapshot::LaunchPlan`] owns
  /// it and records the downgrade. Emitting it here as well would put it on the
  /// command line twice and split the knowledge in two.
  #[test]
  fn read_only_is_the_boot_plans_flag_not_this_modules() {
    let plans = plan("emufleet_a", "inst-primary", 2, false, 1).expect("plan");
    assert!(plans[1].role.is_read_only(), "the sibling is read-only");
    assert!(
      !launch_args(&plans[1]).iter().any(|arg| arg == "-read-only"),
      "-read-only belongs to LaunchPlan, not launch_args"
    );
    let boot = crate::snapshot::LaunchPlan::new(
      &crate::snapshot::BootPolicy::ColdBoot,
      plans[1].role.is_read_only(),
      false,
    );
    assert!(
      boot.args().iter().any(|arg| arg == "-read-only"),
      "the boot plan is what puts it on the command line: {:?}",
      boot.args()
    );
  }

  // -- the registry ----------------------------------------------------------

  #[test]
  fn the_next_index_never_collides_with_a_live_one() {
    assert_eq!(next_index(&[]), 1, "index 0 belongs to the primary");
    let existing = vec![
      record("a", 0, InstanceRole::Primary),
      record("a", 1, InstanceRole::ReadOnly),
      record("a", 3, InstanceRole::ReadOnly),
    ];
    assert_eq!(
      next_index(&existing),
      4,
      "a gap is not reused while 3 is up"
    );
  }

  #[test]
  fn instances_are_listed_in_a_stable_order() {
    let mut records = [
      record("b", 1, InstanceRole::ReadOnly),
      record("a", 2, InstanceRole::ReadOnly),
      record("a", 0, InstanceRole::Primary),
    ];
    records.sort_by(|a, b| a.device_id.cmp(&b.device_id).then(a.index.cmp(&b.index)));
    let order: Vec<(String, u16)> = records
      .iter()
      .map(|r| (r.device_id.clone(), r.index))
      .collect();
    assert_eq!(
      order,
      vec![
        ("a".to_string(), 0),
        ("a".to_string(), 2),
        ("b".to_string(), 1)
      ]
    );
  }

  /// The registry is process-wide, so this test uses ids nothing else touches.
  #[test]
  fn the_registry_round_trips_an_instance() {
    let mut held = record("registry-test-device", 9, InstanceRole::ReadOnly);
    held.instance_id = "registry-test-instance".to_string();
    held.avd_name = "emufleet_registry-test".to_string();
    register(held.clone());

    assert_eq!(get("registry-test-instance").as_ref(), Some(&held));
    assert!(any_running_for_avd("emufleet_registry-test"));
    assert_eq!(
      list_for_device("registry-test-device"),
      vec![held.clone()],
      "listing by device must find it"
    );

    assert_eq!(forget("registry-test-instance"), Some(held));
    assert!(get("registry-test-instance").is_none());
    assert!(!any_running_for_avd("emufleet_registry-test"));
    assert_eq!(forget("registry-test-instance"), None, "idempotent");
  }

  /// The shapes `src/types/fleet.ts` mirrors. A rename on either side has to
  /// fail here rather than in the browser.
  #[test]
  fn the_wire_shapes_are_the_ones_the_frontend_types_mirror() {
    let json = serde_json::to_value(record("a", 2, InstanceRole::ReadOnly)).expect("serialise");
    assert_eq!(json["instanceId"], "a#2");
    assert_eq!(json["deviceId"], "a");
    assert_eq!(json["avdName"], "emufleet_a");
    assert_eq!(json["displayName"], "My Pixel");
    assert_eq!(json["consolePort"], 5558);
    assert_eq!(json["adbPort"], 5559);
    assert_eq!(json["role"], "readOnly");
    assert_eq!(json["snapshotSupport"], "disabledByReadOnly");
    assert_eq!(json["startedAt"], "2026-08-29T00:00:00Z");

    let plans = plan("emufleet_a", "inst-primary", 2, false, 1).expect("plan");
    let json = serde_json::to_value(&plans[1]).expect("serialise");
    assert_eq!(json["role"], "readOnly");
    assert_eq!(json["instanceId"], "emufleet_a#1");
    assert_eq!(json["snapshotSupport"], "disabledByReadOnly");
    assert!(json["wifiMac"].is_string());
    assert_eq!(
      serde_json::to_value(&plans[0]).expect("serialise")["snapshotSupport"],
      "disabledByReadOnly",
      "a primary with siblings runs read-only"
    );
    let alone = plan("emufleet_a", "inst-primary", 1, false, 1).expect("plan");
    assert_eq!(
      serde_json::to_value(&alone[0]).expect("serialise")["snapshotSupport"],
      "available"
    );

    for (verdict, state) in [
      (LockVerdict::Clear, "clear"),
      (
        LockVerdict::Held {
          pid: Some(1),
          detail: "d".to_string(),
        },
        "held",
      ),
      (
        LockVerdict::Stale {
          pids: vec![1],
          files: vec![PathBuf::from("/d/x.lock")],
          detail: "d".to_string(),
        },
        "stale",
      ),
      (
        LockVerdict::Unproven {
          files: vec![PathBuf::from("/d/x.lock")],
          reason: "r".to_string(),
        },
        "unproven",
      ),
    ] {
      let json = serde_json::to_value(&verdict).expect("serialise");
      assert_eq!(json["state"], state, "{verdict:?}");
    }
  }

  // -- lock parsing ----------------------------------------------------------

  /// The exact bytes of a live `hardware-qemu.ini.lock` on this machine.
  #[test]
  fn the_pid_is_read_out_of_the_real_lock_format() {
    assert_eq!(parse_lock_pid(b"33302\0"), Some(33302));
    assert_eq!(parse_lock_pid(b"99448\0"), Some(99448));
    assert_eq!(parse_lock_pid(b"12345"), Some(12345), "no NUL is fine too");
    assert_eq!(parse_lock_pid(b"  4321 \n"), Some(4321));
  }

  /// A wrong pid is worse than no pid: it can name a live unrelated process and
  /// make a recoverable lock look permanently held.
  #[test]
  fn anything_that_is_not_a_pid_reads_as_no_pid() {
    assert_eq!(parse_lock_pid(b""), None);
    assert_eq!(parse_lock_pid(b"\0"), None);
    assert_eq!(parse_lock_pid(b"0\0"), None, "pid 0 is not a process");
    assert_eq!(parse_lock_pid(b"-1"), None);
    assert_eq!(parse_lock_pid(b"12a45"), None);
    assert_eq!(parse_lock_pid(b"99999999999999"), None, "out of range");
    assert_eq!(parse_lock_pid(b"host:1234"), None);
  }

  #[test]
  fn a_live_emulator_command_line_is_recognised() {
    let real = "/Users/user/Library/Android/sdk/emulator/qemu/darwin-aarch64/\
                qemu-system-aarch64-headless -avd Pixel_9a -no-window -no-audio -no-boot-anim \
                -ports 5554,5555";
    assert!(looks_like_emulator(real));
    assert_eq!(named_avd(real), Some("Pixel_9a"));
    assert!(runs_avd(real, "Pixel_9a"));
    assert!(!runs_avd(real, "Pixel_9a_2"));
    assert!(!runs_avd(real, ""));
    // Windows only yields an image name.
    assert!(looks_like_emulator("qemu-system-x86_64.exe"));
    assert!(looks_like_emulator("emulator.exe"));
    assert!(!looks_like_emulator("/usr/bin/node --watch server.js"));
    assert_eq!(named_avd("qemu-system-x86_64.exe"), None);
    assert_eq!(
      named_avd("emulator -avd"),
      None,
      "a trailing -avd names nothing"
    );
  }

  /// A live emulator's lock is NEVER cleared on its own, whatever AVD name its
  /// command line reports.
  ///
  /// This is the regression test for a bug a live run on this machine caught.
  /// `~/.android/avd/Pixel_9a_2.avd` holds pid 99448, and pid 99448 is
  /// `qemu-system-aarch64-headless -avd Pixel_9a` — live, and the real owner of
  /// that directory, because a pointer `.ini`'s own name and the directory it
  /// names are allowed to differ (`Pixel_9a.ini` → `Pixel_9a_2.avd`). An
  /// earlier rule read that mismatch as "the pid was reused" and declared the
  /// lock stale, which would have let a second emulator open a running one's
  /// disks.
  #[test]
  fn a_live_emulator_reporting_another_avd_is_never_declared_stale() {
    let ours = "…/qemu-system-aarch64-headless -avd emufleet_a -ports 5554,5555";
    let other = "/Users/user/Library/Android/sdk/emulator/qemu/darwin-aarch64/\
                 qemu-system-aarch64-headless -avd Pixel_9a -ports 5554,5555";
    assert!(!runs_other_avd(ours, "emufleet_a"));
    assert!(runs_other_avd(other, "emufleet_a"));
    assert!(
      !runs_other_avd("qemu-system-x86_64.exe", "emufleet_a"),
      "an image name with no arguments proves nothing, so it must not be read as another AVD"
    );
    assert!(!runs_other_avd(ours, ""), "an unnamed AVD proves nothing");

    let locks = vec![lock(LockKind::HardwareQemu, Some(99448))];

    // Windows: an image name and nothing else. Held, and honest about it.
    let held = decide(
      &locks,
      Some(&LockHolder::Live {
        pid: 99448,
        command: "qemu-system-x86_64.exe".to_string(),
      }),
      false,
      "emufleet_a",
    );
    let LockVerdict::Held { detail, .. } = &held else {
      panic!("expected held, got {held:?}");
    };
    assert!(detail.contains("may still have"), "{detail}");

    // The real case from this machine. Not stale, so nothing clears itself.
    let mismatch = decide(
      &locks,
      Some(&LockHolder::Live {
        pid: 99448,
        command: other.to_string(),
      }),
      false,
      "Pixel_9a_2",
    );
    assert!(
      !mismatch.is_safe_to_clear(),
      "a running emulator's lock must never clear itself: {mismatch:?}"
    );
    let LockVerdict::Unproven { reason, .. } = &mismatch else {
      panic!("expected unproven, got {mismatch:?}");
    };
    assert!(reason.contains("live emulator"), "{reason}");
    assert!(
      recover(&mismatch, false).is_err(),
      "and it needs a confirmation before it can be cleared"
    );
  }

  // -- the verdict -----------------------------------------------------------

  #[test]
  fn no_lock_files_means_nothing_to_do() {
    assert_eq!(decide(&[], None, false, "emufleet_a"), LockVerdict::Clear);
  }

  /// The trap the brief names: refusing on the lock alone makes fan-out
  /// unusable, because a stale lock with no live process is the normal
  /// aftermath of a crash.
  #[test]
  fn a_lock_whose_process_is_gone_is_proven_stale() {
    let locks = vec![
      lock(LockKind::HardwareQemu, Some(33302)),
      lock(LockKind::MultiInstance, None),
    ];
    let verdict = decide(
      &locks,
      Some(&LockHolder::Gone { pid: 33302 }),
      false,
      "emufleet_a",
    );
    let LockVerdict::Stale {
      pids,
      files,
      detail,
    } = &verdict
    else {
      panic!("expected stale, got {verdict:?}");
    };
    assert_eq!(pids.as_slice(), [33302]);
    assert_eq!(files.len(), 2, "both locks go");
    assert!(detail.contains("33302"), "{detail}");
    assert!(verdict.is_safe_to_clear());
  }

  #[test]
  fn a_lock_held_by_a_live_emulator_is_never_cleared() {
    let locks = vec![lock(LockKind::HardwareQemu, Some(99448))];
    let verdict = decide(
      &locks,
      Some(&LockHolder::Live {
        pid: 99448,
        command: "…/qemu-system-aarch64-headless -avd emufleet_a -ports 5554,5555".to_string(),
      }),
      false,
      "emufleet_a",
    );
    assert!(matches!(verdict, LockVerdict::Held { .. }));
    assert!(!verdict.is_safe_to_clear());
    let error = recover(&verdict, true).expect_err("force must not override a live holder");
    assert_eq!(error.kind, super::super::FleetErrorKind::LockHeld);
    assert!(error.message.contains("99448"), "{error}");
  }

  /// Process ids are reused. A pid that is alive but is not an emulator is the
  /// ordinary aftermath of a crash on a busy machine.
  #[test]
  fn a_reused_pid_that_is_not_an_emulator_is_still_stale() {
    let locks = vec![lock(LockKind::HardwareQemu, Some(4321))];
    let verdict = decide(
      &locks,
      Some(&LockHolder::Live {
        pid: 4321,
        command: "/usr/bin/node --watch server.js".to_string(),
      }),
      false,
      "emufleet_a",
    );
    assert!(verdict.is_safe_to_clear(), "{verdict:?}");
    let LockVerdict::Stale { detail, .. } = &verdict else {
      panic!("expected stale");
    };
    assert!(detail.contains("not an emulator"), "{detail}");
  }

  #[test]
  fn our_own_running_instance_holds_the_lock_without_any_probe() {
    let locks = vec![lock(LockKind::HardwareQemu, Some(1))];
    let verdict = decide(&locks, None, true, "emufleet_a");
    let LockVerdict::Held { detail, .. } = &verdict else {
      panic!("expected held, got {verdict:?}");
    };
    assert!(detail.contains("EmuFleet"), "{detail}");
  }

  #[test]
  fn a_lock_with_no_pid_is_unproven_and_needs_confirmation() {
    let locks = vec![lock(LockKind::MultiInstance, None)];
    let verdict = decide(&locks, None, false, "emufleet_a");
    let LockVerdict::Unproven { reason, .. } = &verdict else {
      panic!("expected unproven, got {verdict:?}");
    };
    assert!(reason.contains("no process id"), "{reason}");
    assert!(!verdict.is_safe_to_clear());

    let refused = recover(&verdict, false).expect_err("must ask first");
    assert!(refused.message.contains("Confirm"), "{refused}");
  }

  #[test]
  fn a_probe_that_could_not_run_leaves_the_answer_unproven() {
    let locks = vec![lock(LockKind::HardwareQemu, Some(7))];
    let verdict = decide(
      &locks,
      Some(&LockHolder::Unknown {
        pid: 7,
        reason: "process timed out after 5s".to_string(),
      }),
      false,
      "emufleet_a",
    );
    let LockVerdict::Unproven { reason, .. } = &verdict else {
      panic!("expected unproven, got {verdict:?}");
    };
    assert!(reason.contains("timed out"), "{reason}");
  }

  // -- recovery on disk ------------------------------------------------------

  #[test]
  fn recovery_removes_exactly_the_lock_files() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("hardware-qemu.ini.lock"), b"33302\0").expect("write");
    std::fs::write(dir.path().join("multiinstance.lock"), b"").expect("write");
    std::fs::write(dir.path().join("config.ini"), b"AvdId=x\n").expect("write");

    let found = find_locks(dir.path());
    assert_eq!(found.len(), 2);
    assert_eq!(found[0].pid, Some(33302));
    assert_eq!(found[1].pid, None, "multiinstance.lock is empty");

    let verdict = decide(
      &found,
      Some(&LockHolder::Gone { pid: 33302 }),
      false,
      "emufleet_a",
    );
    let removed = recover(&verdict, false).expect("stale locks clear without confirmation");
    assert_eq!(removed.len(), 2);
    assert!(!dir.path().join("hardware-qemu.ini.lock").exists());
    assert!(!dir.path().join("multiinstance.lock").exists());
    assert!(
      dir.path().join("config.ini").exists(),
      "nothing but the locks may be touched"
    );
    assert!(find_locks(dir.path()).is_empty());
  }

  #[test]
  fn an_unproven_verdict_clears_once_the_user_confirms() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("multiinstance.lock"), b"").expect("write");
    let verdict = decide(&find_locks(dir.path()), None, false, "emufleet_a");
    assert!(recover(&verdict, false).is_err());
    let removed = recover(&verdict, true).expect("confirmed");
    assert_eq!(removed.len(), 1);
    assert!(!dir.path().join("multiinstance.lock").exists());
  }

  #[test]
  fn recovering_a_clear_directory_removes_nothing() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    assert!(find_locks(dir.path()).is_empty());
    assert_eq!(
      recover(&LockVerdict::Clear, true).expect("ok"),
      Vec::<PathBuf>::new()
    );
  }

  // -- the process probe -----------------------------------------------------

  #[test]
  fn a_ps_line_is_read_back_as_the_command() {
    let real = "/Users/user/Library/Android/sdk/emulator/qemu/darwin-aarch64/\
                qemu-system-aarch64-headless -avd Pixel_9a -ports 5554,5555";
    assert_eq!(parse_ps_output(real).as_deref(), Some(real));
    assert_eq!(parse_ps_output("\n\n"), None);
    assert_eq!(parse_ps_output(""), None, "a dead pid prints nothing");
  }

  #[test]
  fn a_tasklist_row_is_read_back_as_the_image_name() {
    let csv = "\"qemu-system-x86_64.exe\",\"4321\",\"Console\",\"1\",\"2,097,152 K\"";
    assert_eq!(
      parse_tasklist_output(csv, 4321).as_deref(),
      Some("qemu-system-x86_64.exe")
    );
    assert_eq!(parse_tasklist_output(csv, 9999), None, "a different pid");
    assert_eq!(
      parse_tasklist_output(
        "INFO: No tasks are running which match the specified criteria.",
        4321
      ),
      None
    );
    assert_eq!(parse_tasklist_output("", 4321), None);
  }

  /// Both formats are read by the format they were written in, never by
  /// trying one and falling back to the other. `tasklist` answers a dead pid
  /// with a sentence and exit 0, so a fallback reader would return that
  /// sentence as a command line — and every stale lock on Windows would be
  /// permanent.
  #[test]
  fn each_platforms_output_is_read_only_by_its_own_reader() {
    let ps = "…/qemu-system-aarch64-headless -avd Pixel_9a -ports 5554,5555";
    let row = "\"qemu-system-x86_64.exe\",\"4321\",\"Console\"";
    let none = "INFO: No tasks are running which match the specified criteria.";

    assert_eq!(
      parse_probe_output(ProbeFormat::Ps, ps, 4321).as_deref(),
      Some(ps)
    );
    assert_eq!(
      parse_probe_output(ProbeFormat::Tasklist, row, 4321).as_deref(),
      Some("qemu-system-x86_64.exe")
    );
    assert_eq!(
      parse_probe_output(ProbeFormat::Tasklist, none, 4321),
      None,
      "a dead pid on Windows must not read as a live process called INFO:"
    );
    assert_eq!(parse_probe_output(ProbeFormat::Ps, "", 4321), None);
    assert_eq!(
      parse_probe_output(ProbeFormat::Tasklist, row, 9999),
      None,
      "a row for another pid is not an answer about this one"
    );
    assert_eq!(
      probe_format(),
      if cfg!(windows) {
        ProbeFormat::Tasklist
      } else {
        ProbeFormat::Ps
      }
    );
  }

  /// The probe against a pid that certainly exists (this test process) and one
  /// that certainly does not.
  #[tokio::test]
  async fn the_live_probe_tells_a_running_process_from_a_dead_one() {
    let mine = std::process::id();
    match probe_pid(mine).await {
      LockHolder::Live { pid, command } => {
        assert_eq!(pid, mine);
        assert!(!command.is_empty(), "a live process has a command line");
      }
      // A locked-down environment with no `ps`/`tasklist` is a legitimate
      // outcome, and it must read as Unknown rather than as Gone.
      LockHolder::Unknown { .. } => {}
      other => panic!("this process must not read as gone: {other:?}"),
    }

    // 4294967294 is above every platform's pid ceiling, so nothing can hold it.
    match probe_pid(4_294_967_294).await {
      LockHolder::Gone { .. } | LockHolder::Unknown { .. } => {}
      other => panic!("an impossible pid must not read as live: {other:?}"),
    }
  }

  /// L9: a clean exit leaves an empty `multiinstance.lock`. With nothing
  /// holding it, the file is no reason to ask the user anything.
  #[test]
  fn an_unheld_multiinstance_lock_is_stale_and_a_held_one_is_not() {
    let dir = tempfile::TempDir::new().expect("tempdir");
    let path = dir.path().join(LockKind::MultiInstance.file_name());
    std::fs::write(&path, b"").expect("write");
    let locks = find_locks(dir.path());
    assert!(matches!(
      os_lock_verdict(&locks),
      Some(LockVerdict::Stale { .. })
    ));

    let holder = std::fs::OpenOptions::new()
      .read(true)
      .open(&path)
      .expect("open");
    holder.lock().expect("lock");
    assert_eq!(file_lock_is_free(&path), Some(false));
    assert!(matches!(
      os_lock_verdict(&locks),
      Some(LockVerdict::Held { .. })
    ));
    holder.unlock().expect("unlock");
    assert_eq!(file_lock_is_free(&path), Some(true));
  }

  #[test]
  fn the_primary_of_a_fan_out_with_siblings_starts_read_only() {
    let alone = plan("emufleet_a", "primary", 1, false, 0).expect("plan");
    assert!(!alone[0].is_read_only(), "one instance keeps write access");
    let shared = plan("emufleet_a", "primary", 3, false, 0).expect("plan");
    assert_eq!(shared[0].role, InstanceRole::Primary);
    assert!(shared.iter().all(InstancePlan::is_read_only));
  }
}
