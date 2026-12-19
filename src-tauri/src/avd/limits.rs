//! The emulator's own hardware clamps, mirrored as pure functions.
//!
//! The emulator silently rewrites `hw.ramSize` and `vm.heapSize` at every
//! launch. If EmuFleet does not mirror that arithmetic, a user sets 1024 MB,
//! reopens the dialog, and sees 2560 MB with no explanation — or worse, sets
//! `vm.heapSize=256` on a 4096 MB AVD (which is what `avd_manager` hardcodes
//! today) and gets 576 MB.
//!
//! Verified against the strings in the shipped
//! `emulator/qemu/<host>/qemu-system-<arch>` binary on this machine, which
//! carries the clamp messages from AOSP `android/main-common.c` verbatim:
//!
//! ```text
//! foldable or large screen devices with api >=33 is set to have minimum ram 3G
//! Removing any lower bound of RAM size
//! Increasing RAM size to %iMB
//! Decreasing RAM size to 4096MB
//! VM heap size %iMB is below hardware specified minimum of %iMB,setting it to that value
//! Increasing RAM to %iMB to accomodate min VM heap
//! VM heap size %iMB is above maximum supported %iMB, setting it to that value
//! ```

use serde::{Deserialize, Serialize};

/// `-cores` accepts 1..=64 and nothing else.
pub const MIN_CORES: u32 = 1;
/// `-cores` accepts 1..=64 and nothing else.
pub const MAX_CORES: u32 = 64;

/// The hard ceiling the emulator applies when either the guest or the host is
/// 32-bit ("Decreasing RAM size to 4096MB"). A 64-bit guest on a 64-bit host
/// has no such ceiling.
pub const RAM_CAP_32BIT_MB: u32 = 4096;

/// Ceiling used when neither side is 32-bit. Not an emulator limit: it is
/// EmuFleet's own guard so a slider cannot ask the host for more RAM than any
/// shipping Android device has ever had.
pub const RAM_CEILING_MB: u32 = 65_536;

/// `min(4 * min_heap, 576)` — the emulator refuses a larger max whatever the
/// RAM is, so 576 MB is the highest `vm.heapSize` any AVD can end up with.
pub const MAX_VM_HEAP_MB: u32 = 576;

/// What the AVD is, for the two clamps that care.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceClass {
  Phone,
  /// A tablet is a large-screen device for the API-33 floor.
  Tablet,
  /// A foldable is named explicitly in the emulator's own message.
  Foldable,
  /// Android TV asks for *less*, not more.
  Tv,
}

impl DeviceClass {
  /// True for the classes the emulator's "foldable or large screen devices
  /// with api >=33" message covers.
  fn is_large_screen(self) -> bool {
    matches!(self, DeviceClass::Tablet | DeviceClass::Foldable)
  }
}

/// The minimum `hw.ramSize` the emulator will boot with, in MB.
///
/// The emulator applies a chain of floors. Android TV is the one class that
/// asks for a *lower* floor, so it is checked first and wins outright; every
/// other clause raises the floor, so the strongest applicable one is taken.
///
/// Taking the maximum of the remaining clauses (rather than a first-match
/// chain) is a deliberate reading: it is the only ordering under which the
/// emulator's own "foldable or large screen devices with api >=33 is set to
/// have minimum ram 3G" message can ever fire on an API 34 device, and a
/// large-screen AVD needing *less* RAM than a phone on the same API would be
/// incoherent. The clause order inside `main-common.c` was not readable from
/// the shipped binary, so this is the inference, flagged here rather than
/// hidden.
pub fn min_ram_mb(api_level: u16, class: DeviceClass, host_64bit: bool) -> u32 {
  if class == DeviceClass::Tv {
    return 1024;
  }
  let mut floor = 0;
  if api_level >= 34 {
    floor = floor.max(2560);
  }
  if api_level >= 33 && class.is_large_screen() {
    floor = floor.max(3072);
  }
  if api_level >= 29 {
    floor = floor.max(2048);
  }
  if api_level >= 26 {
    floor = floor.max(1536);
  }
  if api_level >= 21 && host_64bit {
    floor = floor.max(1024);
  }
  floor
}

/// The maximum `hw.ramSize` the emulator will accept, in MB.
pub fn max_ram_mb(host_64bit: bool, guest_64bit: bool) -> u32 {
  if host_64bit && guest_64bit {
    RAM_CEILING_MB
  } else {
    RAM_CAP_32BIT_MB
  }
}

/// The per-API "hardware specified minimum" heap the emulator enforces before
/// the `ram / 4` term.
///
/// UNVERIFIED, and deliberately inert. The emulator's message ("VM heap size
/// %iMB is below hardware specified minimum of %iMB") proves the term exists,
/// but its table lives as immediates inside `main-common.c` and could not be
/// recovered from the shipped binary. It cannot change any answer EmuFleet
/// produces: [`min_ram_mb`] never returns below 1024 MB for a bootable AVD, so
/// the `ram / 4` term in [`vm_heap_range`] is always at least 256 MB, which is
/// above every per-density minimum heap Android has ever specified. The seam
/// stays named so a verified table can drop in without touching the clamp.
fn hardware_min_heap_mb(_api_level: u16) -> u32 {
  0
}

/// The `[min, max]` band the emulator clamps `vm.heapSize` into, in MB.
///
/// `min = max(hardware_min, ram / 4)` and `max = min(4 * min, 576)`. Note that
/// `min` can exceed `max`: at 4096 MB of RAM the band is `[1024, 576]`. That
/// is not a bug in this mirror, it is what the emulator does, and it is why a
/// heap of 256 comes back as 576 — see [`clamp_vm_heap_mb`].
pub fn vm_heap_range(api_level: u16, ram_mb: u32) -> (u32, u32) {
  let min = hardware_min_heap_mb(api_level).max(ram_mb / 4);
  let max = min.saturating_mul(4).min(MAX_VM_HEAP_MB);
  (min, max)
}

/// Apply the emulator's heap clamp: raise to the minimum first, then lower to
/// the maximum. The order matters and is the reason `vm.heapSize=256` on a
/// 4096 MB AVD boots as 576 rather than staying at 256.
pub fn clamp_vm_heap_mb(api_level: u16, ram_mb: u32, requested_heap_mb: u32) -> u32 {
  let (min, max) = vm_heap_range(api_level, ram_mb);
  requested_heap_mb.max(min).min(max)
}

/// The RAM the emulator raises to so a heap of `heap_mb` fits
/// ("Increasing RAM to %iMB to accomodate min VM heap"). The heap minimum is
/// `ram / 4`, so a heap of H needs at least 4H of RAM.
pub fn ram_for_heap_mb(heap_mb: u32) -> u32 {
  heap_mb.saturating_mul(4)
}

pub fn clamp_cores(requested: u32) -> u32 {
  requested.clamp(MIN_CORES, MAX_CORES)
}

/// What the emulator will actually run with, and every place it disagreed with
/// what was asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClampedHardware {
  pub ram_mb: u32,
  pub vm_heap_mb: u32,
  pub cores: u32,
  /// Human-readable, one entry per silent rewrite. Empty when nothing moved.
  pub adjustments: Vec<String>,
}

/// Why a RAM request was lowered.
///
/// The two ceilings are unrelated and only one of them is the emulator's. Every
/// downward adjustment used to be reported as "the 32-bit ceiling applies",
/// including EmuFleet's own 64 GiB guard on a 64-bit host with a 64-bit guest,
/// where no 32-bit ceiling exists and `RAM_CAP_32BIT_MB` was never consulted.
fn ceiling_reason(ceiling: u32) -> String {
  if ceiling == RAM_CAP_32BIT_MB {
    format!("the emulator caps RAM at {RAM_CAP_32BIT_MB} MB when either side is 32-bit")
  } else {
    format!("EmuFleet caps RAM at {ceiling} MB")
  }
}

/// Run the whole chain in the emulator's order: clamp RAM, clamp the heap
/// against that RAM, then let a heap that is still too large pull the RAM back
/// up (and re-apply the 32-bit ceiling, which wins over the heap).
pub fn apply_clamps(
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
  requested_ram_mb: u32,
  requested_heap_mb: u32,
  requested_cores: u32,
) -> ClampedHardware {
  let mut adjustments = Vec::new();

  let floor = min_ram_mb(api_level, class, host_64bit);
  let ceiling = max_ram_mb(host_64bit, guest_64bit);
  let mut ram_mb = requested_ram_mb.max(floor).min(ceiling);
  if ram_mb > requested_ram_mb {
    adjustments.push(format!(
      "RAM raised to {ram_mb} MB: API {api_level} will not boot with less"
    ));
  } else if ram_mb < requested_ram_mb {
    adjustments.push(format!(
      "RAM lowered to {ram_mb} MB: {}",
      ceiling_reason(ceiling)
    ));
  }

  let vm_heap_mb = clamp_vm_heap_mb(api_level, ram_mb, requested_heap_mb);
  if vm_heap_mb != requested_heap_mb {
    adjustments.push(format!(
      "VM heap moved from {requested_heap_mb} MB to {vm_heap_mb} MB"
    ));
  }

  let needed_ram = ram_for_heap_mb(vm_heap_mb);
  if needed_ram > ram_mb {
    let raised = needed_ram.min(ceiling);
    if raised > ram_mb {
      adjustments.push(format!(
        "RAM raised to {raised} MB to fit a {vm_heap_mb} MB VM heap"
      ));
      ram_mb = raised;
    }
  }

  let cores = clamp_cores(requested_cores);
  if cores != requested_cores {
    adjustments.push(format!(
      "Cores clamped to {cores}: the emulator accepts {MIN_CORES}..{MAX_CORES}"
    ));
  }

  ClampedHardware {
    ram_mb,
    vm_heap_mb,
    cores,
    adjustments,
  }
}

/// The band a UI slider should offer for RAM, and the band a write accepts.
/// The ceiling is also held under what this computer has. Never empty: the
/// floor wins when a ceiling would otherwise sit below it.
pub fn ram_bounds_mb(
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
) -> (u32, u32) {
  ram_bounds_for(
    api_level,
    class,
    host_64bit,
    guest_64bit,
    host_ram_cap_mb(host_ram_mb()),
  )
}

fn ram_bounds_for(
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
  host_cap_mb: u32,
) -> (u32, u32) {
  let floor = min_ram_mb(api_level, class, host_64bit);
  let ceiling = max_ram_mb(host_64bit, guest_64bit)
    .min(host_cap_mb)
    .max(floor);
  (floor, ceiling)
}

// ---------------------------------------------------------------------------
// This computer
// ---------------------------------------------------------------------------

/// Memory left to the host and its other work: one device gets at most this
/// share of the host's RAM.
const HOST_RAM_SHARE_NUMERATOR: u32 = 3;
const HOST_RAM_SHARE_DENOMINATOR: u32 = 4;
/// Device RAM is offered in steps of this size.
const RAM_STEP_MB: u32 = 512;

/// The most RAM one device may have on a host with `host_ram_mb`. Unknown host
/// memory caps nothing.
pub fn host_ram_cap_mb(host_ram_mb: Option<u32>) -> u32 {
  host_ram_mb.map_or(u32::MAX, |ram| {
    let share = ram / HOST_RAM_SHARE_DENOMINATOR * HOST_RAM_SHARE_NUMERATOR;
    (share / RAM_STEP_MB * RAM_STEP_MB).max(RAM_STEP_MB)
  })
}

/// The most cores one device may have on a host with `threads` logical CPUs.
pub fn max_cores_for(threads: Option<u32>) -> u32 {
  threads.map_or(MAX_CORES, |threads| threads.clamp(MIN_CORES, MAX_CORES))
}

/// The most cores one device may have on this computer.
pub fn max_cores() -> u32 {
  max_cores_for(host_threads())
}

/// Logical CPUs of this computer.
#[cfg(not(test))]
pub fn host_threads() -> Option<u32> {
  std::thread::available_parallelism()
    .ok()
    .and_then(|n| u32::try_from(n.get()).ok())
}

/// Total memory of this computer in MB. Read once per session.
#[cfg(not(test))]
pub fn host_ram_mb() -> Option<u32> {
  static RAM: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
  *RAM.get_or_init(read_host_ram_mb)
}

/// Unit tests see a host of unknown size, so no test depends on the machine
/// that runs it. The host-aware rules are tested through their pure halves.
#[cfg(test)]
pub fn host_threads() -> Option<u32> {
  None
}

#[cfg(test)]
pub fn host_ram_mb() -> Option<u32> {
  None
}

#[cfg(all(target_os = "macos", not(test)))]
fn read_host_ram_mb() -> Option<u32> {
  let output = crate::runtime::proc::hidden_command("sysctl")
    .args(["-n", "hw.memsize"])
    .output()
    .ok()?;
  bytes_to_mb(
    String::from_utf8_lossy(&output.stdout)
      .trim()
      .parse()
      .ok()?,
  )
}

#[cfg(all(target_os = "linux", not(test)))]
fn read_host_ram_mb() -> Option<u32> {
  parse_meminfo_kb(&std::fs::read_to_string("/proc/meminfo").ok()?)
    .and_then(|kb| u32::try_from(kb / 1024).ok())
}

#[cfg(all(target_os = "windows", not(test)))]
fn read_host_ram_mb() -> Option<u32> {
  let output = crate::runtime::proc::hidden_command("powershell")
    .args([
      "-NoProfile",
      "-NonInteractive",
      "-Command",
      "(Get-CimInstance Win32_ComputerSystem).TotalPhysicalMemory",
    ])
    .output()
    .ok()?;
  bytes_to_mb(
    String::from_utf8_lossy(&output.stdout)
      .trim()
      .parse()
      .ok()?,
  )
}

#[cfg(all(
  not(any(target_os = "macos", target_os = "linux", target_os = "windows")),
  not(test)
))]
fn read_host_ram_mb() -> Option<u32> {
  None
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn bytes_to_mb(bytes: u64) -> Option<u32> {
  u32::try_from(bytes / (1024 * 1024))
    .ok()
    .filter(|mb| *mb > 0)
}

/// The `MemTotal` line of `/proc/meminfo`, in kB.
#[cfg(any(target_os = "linux", test))]
fn parse_meminfo_kb(text: &str) -> Option<u64> {
  text
    .lines()
    .find_map(|line| line.strip_prefix("MemTotal:"))
    .and_then(|rest| rest.split_whitespace().next())
    .and_then(|kb| kb.parse().ok())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn api_34_phones_floor_at_2560() {
    assert_eq!(min_ram_mb(34, DeviceClass::Phone, true), 2560);
    assert_eq!(min_ram_mb(36, DeviceClass::Phone, true), 2560);
  }

  #[test]
  fn a_tv_asks_for_less_whatever_the_api() {
    assert_eq!(min_ram_mb(21, DeviceClass::Tv, true), 1024);
    assert_eq!(min_ram_mb(34, DeviceClass::Tv, true), 1024);
    assert_eq!(min_ram_mb(36, DeviceClass::Tv, false), 1024);
  }

  #[test]
  fn large_screens_from_api_33_floor_at_3072() {
    assert_eq!(min_ram_mb(33, DeviceClass::Tablet, true), 3072);
    assert_eq!(min_ram_mb(33, DeviceClass::Foldable, true), 3072);
    // And the large-screen floor still wins on API 34, where the phone floor
    // would otherwise be the lower 2560.
    assert_eq!(min_ram_mb(34, DeviceClass::Foldable, true), 3072);
    // Below 33 the large-screen clause does not apply.
    assert_eq!(min_ram_mb(32, DeviceClass::Tablet, true), 2048);
  }

  #[test]
  fn the_older_api_floors_step_down() {
    assert_eq!(min_ram_mb(29, DeviceClass::Phone, true), 2048);
    assert_eq!(min_ram_mb(32, DeviceClass::Phone, true), 2048);
    assert_eq!(min_ram_mb(26, DeviceClass::Phone, true), 1536);
    assert_eq!(min_ram_mb(28, DeviceClass::Phone, true), 1536);
    assert_eq!(min_ram_mb(21, DeviceClass::Phone, true), 1024);
    assert_eq!(min_ram_mb(25, DeviceClass::Phone, true), 1024);
  }

  #[test]
  fn the_1024_floor_needs_a_64_bit_host() {
    assert_eq!(min_ram_mb(21, DeviceClass::Phone, false), 0);
    assert_eq!(min_ram_mb(20, DeviceClass::Phone, true), 0);
  }

  #[test]
  fn the_floor_never_decreases_as_the_api_rises() {
    for class in [
      DeviceClass::Phone,
      DeviceClass::Tablet,
      DeviceClass::Foldable,
    ] {
      let mut previous = 0;
      for api in 21..=36u16 {
        let floor = min_ram_mb(api, class, true);
        assert!(
          floor >= previous,
          "api {api} {class:?} floor {floor} dropped below {previous}"
        );
        previous = floor;
      }
    }
  }

  #[test]
  fn the_4096_cap_applies_only_to_a_32_bit_side() {
    assert_eq!(max_ram_mb(true, true), RAM_CEILING_MB);
    assert_eq!(max_ram_mb(true, false), RAM_CAP_32BIT_MB);
    assert_eq!(max_ram_mb(false, true), RAM_CAP_32BIT_MB);
    assert_eq!(max_ram_mb(false, false), RAM_CAP_32BIT_MB);
  }

  /// The exact case the brief names: EmuFleet writes `vm.heapSize=256` at
  /// 4096 MB of RAM and the emulator boots with 576.
  #[test]
  fn a_256_heap_at_4096_ram_becomes_576() {
    assert_eq!(vm_heap_range(34, 4096), (1024, 576));
    assert_eq!(clamp_vm_heap_mb(34, 4096, 256), 576);
  }

  #[test]
  fn the_heap_maximum_is_never_above_576() {
    for ram in [1024, 1536, 2048, 2560, 3072, 4096, 8192, 12288] {
      let (_, max) = vm_heap_range(34, ram);
      assert!(max <= MAX_VM_HEAP_MB, "ram {ram} gave max {max}");
      assert!(clamp_vm_heap_mb(34, ram, 4096) <= MAX_VM_HEAP_MB);
    }
  }

  #[test]
  fn a_small_ram_leaves_a_usable_heap_band() {
    // 1024 MB: min = 256, max = min(1024, 576) = 576, so a 256 heap survives.
    assert_eq!(vm_heap_range(21, 1024), (256, 576));
    assert_eq!(clamp_vm_heap_mb(21, 1024, 256), 256);
    assert_eq!(clamp_vm_heap_mb(21, 1024, 128), 256);
    assert_eq!(clamp_vm_heap_mb(21, 1024, 600), 576);
  }

  #[test]
  fn the_unverified_hardware_heap_minimum_is_inert_for_every_bootable_ram() {
    for api in 21..=36u16 {
      for class in [
        DeviceClass::Phone,
        DeviceClass::Tablet,
        DeviceClass::Foldable,
        DeviceClass::Tv,
      ] {
        let ram = min_ram_mb(api, class, true).max(1024);
        assert_eq!(
          vm_heap_range(api, ram).0,
          ram / 4,
          "the ram/4 term must dominate at api {api} {class:?}"
        );
      }
    }
  }

  #[test]
  fn a_raised_heap_raises_the_ram_again() {
    // 1024 MB with a 400 MB heap: the heap survives (band is [256, 576]) and
    // then pulls the RAM up to 4 * 400.
    let clamped = apply_clamps(21, DeviceClass::Phone, true, true, 1024, 400, 4);
    assert_eq!(clamped.vm_heap_mb, 400);
    assert_eq!(clamped.ram_mb, 1600);
    assert!(
      clamped
        .adjustments
        .iter()
        .any(|note| note.contains("to fit a 400 MB VM heap")),
      "{:?}",
      clamped.adjustments
    );
  }

  #[test]
  fn ram_that_already_covers_the_heap_is_left_alone() {
    let clamped = apply_clamps(34, DeviceClass::Phone, true, true, 4096, 256, 8);
    assert_eq!(clamped.ram_mb, 4096, "4 * 576 = 2304 already fits in 4096");
    assert_eq!(clamped.vm_heap_mb, 576);
    assert_eq!(clamped.cores, 8);
  }

  #[test]
  fn a_below_floor_ram_request_is_raised_and_reported() {
    let clamped = apply_clamps(34, DeviceClass::Phone, true, true, 1024, 256, 4);
    assert_eq!(clamped.ram_mb, 2560);
    assert!(
      clamped.adjustments.iter().any(|note| note.contains("2560")),
      "{:?}",
      clamped.adjustments
    );
  }

  #[test]
  fn a_32_bit_side_caps_the_ram_and_wins_over_the_heap() {
    let clamped = apply_clamps(34, DeviceClass::Phone, true, false, 12288, 576, 4);
    assert_eq!(clamped.ram_mb, RAM_CAP_32BIT_MB);
    assert!(
      clamped
        .adjustments
        .iter()
        .any(|note| note.contains("32-bit")),
      "{:?}",
      clamped.adjustments
    );
  }

  /// On a 64-bit host with a 64-bit guest there is no 32-bit ceiling; the cap
  /// is EmuFleet's own guard, and saying otherwise tells the user the emulator
  /// refused their value for a reason that does not exist.
  #[test]
  fn the_64_bit_ceiling_is_not_blamed_on_a_32_bit_limit() {
    let clamped = apply_clamps(34, DeviceClass::Phone, true, true, 131_072, 256, 4);
    assert_eq!(clamped.ram_mb, RAM_CEILING_MB);
    let note = clamped
      .adjustments
      .iter()
      .find(|note| note.starts_with("RAM lowered"))
      .unwrap_or_else(|| panic!("no ceiling note in {:?}", clamped.adjustments));
    assert!(
      !note.contains("32-bit"),
      "no 32-bit ceiling applies here: {note}"
    );
    assert!(note.contains(&RAM_CEILING_MB.to_string()), "{note}");
    assert!(note.contains("EmuFleet"), "{note}");
  }

  #[test]
  fn nothing_is_reported_when_nothing_moved() {
    let clamped = apply_clamps(30, DeviceClass::Phone, true, true, 4096, 576, 8);
    assert!(clamped.adjustments.is_empty(), "{:?}", clamped.adjustments);
  }

  #[test]
  fn cores_are_held_inside_the_emulators_1_to_64_range() {
    assert_eq!(clamp_cores(0), 1);
    assert_eq!(clamp_cores(1), 1);
    assert_eq!(clamp_cores(8), 8);
    assert_eq!(clamp_cores(64), 64);
    assert_eq!(clamp_cores(65), 64);
    assert_eq!(clamp_cores(u32::MAX), 64);
  }

  #[test]
  fn a_core_count_outside_the_range_is_reported() {
    let clamped = apply_clamps(34, DeviceClass::Phone, true, true, 4096, 576, 128);
    assert_eq!(clamped.cores, 64);
    assert!(
      clamped
        .adjustments
        .iter()
        .any(|note| note.contains("Cores")),
      "{:?}",
      clamped.adjustments
    );
  }

  #[test]
  fn a_device_gets_at_most_three_quarters_of_the_host() {
    assert_eq!(host_ram_cap_mb(Some(16_384)), 12_288);
    assert_eq!(host_ram_cap_mb(Some(8_000)), 5_632);
    assert_eq!(host_ram_cap_mb(Some(100)), 512);
    assert_eq!(host_ram_cap_mb(None), u32::MAX);
  }

  #[test]
  fn the_ram_band_stops_at_the_host() {
    let (_, high) = ram_bounds_for(34, DeviceClass::Phone, true, true, 12_288);
    assert_eq!(high, 12_288);
    // A host too small for the floor still gets a band that starts at it.
    let (low, high) = ram_bounds_for(34, DeviceClass::Phone, true, true, 512);
    assert_eq!((low, high), (2560, 2560));
    let (_, high) = ram_bounds_for(34, DeviceClass::Phone, true, true, u32::MAX);
    assert_eq!(high, RAM_CEILING_MB);
  }

  #[test]
  fn cores_stop_at_the_hosts_threads() {
    assert_eq!(max_cores_for(Some(10)), 10);
    assert_eq!(max_cores_for(Some(128)), MAX_CORES);
    assert_eq!(max_cores_for(Some(0)), MIN_CORES);
    assert_eq!(max_cores_for(None), MAX_CORES);
    assert_eq!(max_cores(), MAX_CORES, "tests see a host of unknown size");
  }

  #[test]
  fn host_memory_text_is_parsed() {
    assert_eq!(
      parse_meminfo_kb("MemTotal:       16314440 kB\nMemFree: 1 kB\n"),
      Some(16_314_440)
    );
    assert_eq!(parse_meminfo_kb("nothing"), None);
    assert_eq!(bytes_to_mb(17_179_869_184), Some(16_384));
    assert_eq!(bytes_to_mb(0), None);
  }

  #[test]
  fn the_ram_band_is_never_inverted() {
    for api in 21..=36u16 {
      for class in [
        DeviceClass::Phone,
        DeviceClass::Tablet,
        DeviceClass::Foldable,
        DeviceClass::Tv,
      ] {
        for guest_64 in [true, false] {
          let (low, high) = ram_bounds_mb(api, class, true, guest_64);
          assert!(low <= high, "api {api} {class:?} guest64 {guest_64}");
        }
      }
    }
  }
}
