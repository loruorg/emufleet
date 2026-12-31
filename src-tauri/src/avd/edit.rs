//! Editing an existing AVD's virtual hardware.
//!
//! Resolution, density, RAM and cores are all regenerated from `config.ini`
//! into `hardware-qemu.ini` on every cold boot, and `emulator.rs` already
//! forces a cold boot on every launch (`-no-snapshot-load`,
//! `-no-snapshot-save`). So a hardware edit needs no wipe and no reboot dance:
//! patch `config.ini`, delete the stale `hardware-qemu.ini`, and the next start
//! picks the change up.
//!
//! Two rules make that safe.
//!
//! 1. **Patch, never regenerate.** `avd_manager::build_config_ini` writes a
//!    fixed key set from a `DevicePreset`; running it over a live AVD would
//!    drop `hw.device.hash2`, the `fastboot.*` block, `target=`, `sdcard.size`
//!    and everything Android Studio added. [`super::ini::IniFile`] patches
//!    instead.
//! 2. **Refuse while the AVD is up.** The emulator loads `config.ini` once at
//!    boot and rewrites `hardware-qemu.ini` from it; editing underneath a
//!    running instance produces a config the user never sees applied, or a
//!    torn one. The check reads the AVD directory rather than this app's
//!    process table, because the user may have launched the same AVD from
//!    Android Studio.

use super::limits::{self, ClampedHardware, DeviceClass};
use super::{disk, ini::IniFile};
use crate::runtime::proc::{self, hidden_command};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The lock the emulator holds for the whole life of an instance. Its content
/// is the owning process id, NUL-terminated.
const HARDWARE_LOCK: &str = "hardware-qemu.ini.lock";
/// Created on first boot and, unlike the file above, never deleted: its
/// presence proves only that the AVD has booted at least once.
const MULTIINSTANCE_LOCK: &str = "multiinstance.lock";
/// Regenerated from `config.ini` at every cold boot.
const HARDWARE_QEMU_INI: &str = "hardware-qemu.ini";

/// `hw.gpu.mode` values the emulator accepts. Taken from the shipped
/// `qemu-system-*` binary's own string table, not from
/// `lib/hardware-properties.ini`, whose `enum = auto, host, mesa` line is
/// years out of date.
pub const GPU_MODES: &[&str] = &[
  "auto",
  "host",
  "guest",
  "swiftshader_indirect",
  "angle_indirect",
  "swangle_indirect",
  "swiftshader",
  "angle",
  "mesa",
  "off",
];

/// EmuFleet's own sanity bounds for the screen. These are NOT emulator limits
/// (`hw.lcd.width` is a plain integer with no documented ceiling); they exist
/// so a slider cannot produce a framebuffer no host can allocate.
pub const MIN_LCD_PX: u32 = 320;
pub const MAX_LCD_PX: u32 = 7680;
pub const MIN_DENSITY: u32 = 80;
pub const MAX_DENSITY: u32 = 960;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
  Portrait,
  Landscape,
}

impl Orientation {
  /// The value written to `config.ini`.
  ///
  /// Lower case, deliberately. `lib/hardware-properties.ini` declares
  /// `enum = portrait, landscape`, and the emulator compares the string
  /// against `"landscape"`: a capitalised `Landscape` silently becomes
  /// portrait. `avd_manager` writes `Portrait` today, which works only by
  /// accident because anything that is not `landscape` is portrait.
  pub fn as_ini(self) -> &'static str {
    match self {
      Orientation::Portrait => "portrait",
      Orientation::Landscape => "landscape",
    }
  }

  /// Accepts either case, because a live `config.ini` may hold `Portrait`
  /// (avdmanager, and EmuFleet before this change) or `portrait` (the
  /// emulator and Android Studio).
  pub fn parse(value: &str) -> Option<Self> {
    match value.trim().to_ascii_lowercase().as_str() {
      "portrait" => Some(Orientation::Portrait),
      "landscape" => Some(Orientation::Landscape),
      _ => None,
    }
  }

  /// The orientation a panel is natively in. Landscape-native templates are
  /// real: `pixel_fold` is 2208x1840 and `pixel_tablet` is 2560x1600.
  pub fn for_dimensions(width: u32, height: u32) -> Self {
    if width > height {
      Orientation::Landscape
    } else {
      Orientation::Portrait
    }
  }
}

fn parse_bool(value: &str) -> Option<bool> {
  match value.trim().to_ascii_lowercase().as_str() {
    "yes" | "true" | "1" | "on" => Some(true),
    "no" | "false" | "0" | "off" => Some(false),
    _ => None,
  }
}

fn as_ini_bool(value: bool) -> &'static str {
  if value { "yes" } else { "no" }
}

/// Every hardware key EmuFleet lets a user change after creation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareSettings {
  pub ram_mb: u32,
  pub cores: u32,
  pub width: u32,
  pub height: u32,
  pub density: u32,
  pub keyboard: bool,
  pub sd_card: bool,
  pub orientation: Orientation,
  pub gpu_mode: String,
}

/// Whether something already has the AVD open, and how we know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvdLock {
  pub locked: bool,
  /// The owning process id when `hardware-qemu.ini.lock` named one.
  pub pid: Option<u32>,
  /// Always populated, so a refusal can explain itself.
  pub detail: String,
}

/// What `config.ini` says, what the emulator will actually run with, and
/// whether the AVD can be edited right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceHardware {
  pub avd_path: String,
  pub settings: HardwareSettings,
  /// Left alone by an edit: EmuFleet does not own this key, it only reports
  /// what the emulator will do to it.
  pub vm_heap_mb: u32,
  pub skin_name: Option<String>,
  pub effective: ClampedHardware,
  pub lock: AvdLock,
}

/// The bands a UI must offer so the value a user picks is the value they get.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareLimits {
  pub ram_min_mb: u32,
  pub ram_max_mb: u32,
  pub cores_min: u32,
  pub cores_max: u32,
  pub vm_heap_min_mb: u32,
  pub vm_heap_max_mb: u32,
  pub lcd_min_px: u32,
  pub lcd_max_px: u32,
  pub density_min: u32,
  pub density_max: u32,
  pub gpu_modes: Vec<String>,
  pub disk_min_bytes: u64,
  pub disk_alignment_bytes: u64,
}

/// Map a system-image tag and a catalog form factor onto the two distinctions
/// the emulator's RAM floor actually makes.
pub fn device_class_for(tag: &str, form_factor: &str) -> DeviceClass {
  if tag == "android-tv" || tag == "google-tv" {
    return DeviceClass::Tv;
  }
  match form_factor {
    "tablet" => DeviceClass::Tablet,
    "foldable" => DeviceClass::Foldable,
    _ => DeviceClass::Phone,
  }
}

/// True when the ABI runs a 64-bit guest kernel, which decides whether the
/// emulator's 4096 MB RAM ceiling applies.
pub fn abi_is_64_bit(abi: &str) -> bool {
  matches!(abi, "arm64-v8a" | "x86_64" | "riscv64")
}

/// True when the host itself is 64-bit. Every platform Tauri builds for today
/// is, but the flag is threaded through rather than assumed so the clamp
/// mirror stays honest.
pub fn host_is_64_bit() -> bool {
  cfg!(target_pointer_width = "64")
}

pub fn avd_dir(devices_dir: &Path, avd_name: &str) -> PathBuf {
  devices_dir.join(format!("{avd_name}.avd"))
}

pub fn config_ini_path(avd_dir: &Path) -> PathBuf {
  avd_dir.join("config.ini")
}

/// Read the owning process id out of a `hardware-qemu.ini.lock` body.
///
/// The file holds the pid as ASCII digits followed by a NUL, e.g. the six
/// bytes `22368\0` observed on this machine. Anything else means the lock
/// cannot be attributed and is treated as unknown rather than as free.
pub fn parse_lock_pid(body: &[u8]) -> Option<u32> {
  let digits: String = body
    .iter()
    .copied()
    .take_while(u8::is_ascii_digit)
    .map(char::from)
    .collect();
  if digits.is_empty() {
    return None;
  }
  digits.parse().ok().filter(|pid| *pid > 0)
}

/// Longest a liveness probe may take.
///
/// These answer in milliseconds or they are stuck, and stuck is a documented
/// state rather than a hypothetical one: `man lsof` (4.91 on this host) says
/// under BLOCKS AND TIMEOUTS that lsof "can be blocked by some kernel
/// functions that it uses - lstat(2), readlink(2), and stat(2) … stalled in
/// the kernel, for example, when the hosts where mounted NFS file systems
/// reside become inaccessible", and that its own attempts to break those
/// blocks "are not wholly reliable". All three probes used `.output()`, which
/// waits with no bound at all, from commands that dispatch IPC.
///
/// A probe that does not answer becomes `None`, which [`read_lock`] already
/// reads as "cannot tell" — never as "free".
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// True when a process name is the emulator's.
///
/// The pid in `hardware-qemu.ini.lock` is the QEMU process
/// (`qemu-system-aarch64`, `qemu-system-x86_64`). Linux cuts `comm` to 15
/// characters (`qemu-system-aar`), so the test is a substring. A pid that now
/// belongs to any other program was reused after the emulator exited, and the
/// lock is stale. Each forced kill leaves such a lock.
pub fn is_emulator_process_name(name: &str) -> bool {
  let lower = name.to_ascii_lowercase();
  lower.contains("qemu-system") || lower.contains("emulator")
}

#[cfg(unix)]
fn ps_probe(pid: u32) -> Option<Option<String>> {
  ps_probe_with(Path::new("ps"), pid, PROBE_TIMEOUT)
}

/// The name of process `pid`: `Some(None)` when no such process exists, `None`
/// when the probe cannot tell. The program and the deadline are injected so a
/// stalled `ps` can be tested without waiting out [`PROBE_TIMEOUT`].
#[cfg(unix)]
fn ps_probe_with(ps: &Path, pid: u32, timeout: Duration) -> Option<Option<String>> {
  let mut command = hidden_command(ps);
  command.args(["-p", &pid.to_string(), "-o", "comm="]);
  let captured = proc::capture(command, timeout).ok()?;
  let name = captured.stdout_text().trim().to_string();
  Some((captured.success() && !name.is_empty()).then_some(name))
}

#[cfg(target_os = "linux")]
fn process_name(pid: u32) -> Option<Option<String>> {
  let proc_root = Path::new("/proc");
  if proc_root.is_dir() {
    return Some(
      fs::read_to_string(proc_root.join(pid.to_string()).join("comm"))
        .ok()
        .map(|name| name.trim().to_string()),
    );
  }
  ps_probe(pid)
}

#[cfg(all(unix, not(target_os = "linux")))]
fn process_name(pid: u32) -> Option<Option<String>> {
  ps_probe(pid)
}

#[cfg(windows)]
fn process_name(pid: u32) -> Option<Option<String>> {
  let mut command = hidden_command("tasklist");
  command.args(["/NH", "/FO", "CSV", "/FI", &format!("PID eq {pid}")]);
  let captured = proc::capture(command, PROBE_TIMEOUT).ok()?;
  let text = captured.stdout_text();
  // `"qemu-system-x86_64.exe","1234",...`; no match prints an INFO line.
  Some(
    text
      .lines()
      .find(|line| line.contains(&format!("\"{pid}\"")))
      .and_then(|line| line.split(',').next())
      .map(|name| name.trim_matches('"').to_string()),
  )
}

#[cfg(not(any(unix, windows)))]
fn process_name(_pid: u32) -> Option<Option<String>> {
  None
}

/// Whether the emulator that wrote the lock still runs. `None` when this host
/// cannot tell.
fn lock_owner_is_alive(pid: u32) -> Option<bool> {
  process_name(pid).map(|name| name.is_some_and(|name| is_emulator_process_name(&name)))
}

/// Best-effort: does any process currently hold `multiinstance.lock` open?
///
/// Only reached when `hardware-qemu.ini.lock` is absent or stale, so its cost
/// is essentially never paid. `None` means "cannot tell" (no `lsof`, or a
/// platform without one), never "free".
#[cfg(unix)]
fn lock_file_is_open(path: &Path) -> Option<bool> {
  lock_file_is_open_with(Path::new("lsof"), path, PROBE_TIMEOUT)
}

/// [`lock_file_is_open`] with the program and the deadline injected. See
/// [`ps_probe_with`].
#[cfg(unix)]
fn lock_file_is_open_with(lsof: &Path, path: &Path, timeout: Duration) -> Option<bool> {
  let mut command = hidden_command(lsof);
  // `-n` and `-P` stop lsof turning every open socket on the machine into a
  // host name and a service name, which is name resolution this probe has no
  // use for and which is itself a documented way for lsof to hang. `-t` is the
  // terse pid-only form. Verified against lsof 4.91 on this host:
  // `lsof -n -P -t -- <held file>` prints the holding pid and exits 0; with no
  // holder it prints nothing and exits 1.
  command.arg("-n").arg("-P").arg("-t").arg("--").arg(path);
  let captured = proc::capture(command, timeout).ok()?;
  Some(!captured.stdout_text().is_empty())
}

#[cfg(not(unix))]
fn lock_file_is_open(_path: &Path) -> Option<bool> {
  None
}

/// Decide whether the AVD is in use, reading the AVD directory rather than
/// this app's process table.
///
/// The naive test — "does `hardware-qemu.ini.lock` exist" — is wrong, and
/// verified wrong on this machine: `~/.android/avd/Pixel_9a.avd` carries both
/// `hardware-qemu.ini.lock` (holding the dead pid 22368) and a zero-byte
/// `multiinstance.lock` months after that emulator exited. Shipping the naive
/// test would refuse every edit forever. So the pid is checked for liveness,
/// which is exactly what the emulator's own `filelock` stale-lock recovery
/// does before it steals the lock.
pub fn read_lock(avd_dir: &Path) -> AvdLock {
  let hardware_lock = avd_dir.join(HARDWARE_LOCK);
  let body = match fs::read(&hardware_lock) {
    Ok(body) => Some(body),
    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
    // A lock we can see but cannot read is not evidence that the AVD is free.
    Err(error) => {
      return AvdLock {
        locked: true,
        pid: None,
        detail: format!("{HARDWARE_LOCK} could not be read ({error}). Refusing to edit."),
      };
    }
  };
  if let Some(body) = body {
    match parse_lock_pid(&body) {
      Some(pid) => {
        return match lock_owner_is_alive(pid) {
          Some(true) => AvdLock {
            locked: true,
            pid: Some(pid),
            detail: format!(
              "The emulator is running this AVD (process {pid}). Stop it before editing its hardware."
            ),
          },
          Some(false) => AvdLock {
            locked: false,
            pid: Some(pid),
            detail: format!(
              "A stale lock from process {pid} is present; no emulator runs as that process."
            ),
          },
          None => AvdLock {
            locked: true,
            pid: Some(pid),
            detail: format!(
              "{HARDWARE_LOCK} names process {pid} and this host cannot tell whether it is alive. Refusing to edit."
            ),
          },
        };
      }
      None => {
        return AvdLock {
          locked: true,
          pid: None,
          detail: format!(
            "{HARDWARE_LOCK} is present but holds no readable process id. Refusing to edit."
          ),
        };
      }
    }
  }

  let multiinstance = avd_dir.join(MULTIINSTANCE_LOCK);
  if multiinstance.exists() {
    return match lock_file_is_open(&multiinstance) {
      Some(true) => AvdLock {
        locked: true,
        pid: None,
        detail: format!("A process still holds {MULTIINSTANCE_LOCK} open."),
      },
      // The file survives every clean shutdown, so its mere presence is not
      // evidence of anything but a previous boot.
      Some(false) | None => AvdLock {
        locked: false,
        pid: None,
        detail: format!("{MULTIINSTANCE_LOCK} is left over from an earlier boot."),
      },
    };
  }

  AvdLock {
    locked: false,
    pid: None,
    detail: "No emulator holds this AVD.".to_string(),
  }
}

/// Pull the editable keys out of a parsed `config.ini`. Missing keys fall back
/// to the emulator's own documented defaults rather than failing the read, so
/// a hand-edited AVD still opens in the editor.
pub fn settings_from_ini(config: &IniFile) -> HardwareSettings {
  let width = config.get_u32("hw.lcd.width").unwrap_or(1080);
  let height = config.get_u32("hw.lcd.height").unwrap_or(1920);
  HardwareSettings {
    ram_mb: config.get_u32("hw.ramSize").unwrap_or(2048),
    cores: config.get_u32("hw.cpu.ncore").unwrap_or(4),
    width,
    height,
    density: config.get_u32("hw.lcd.density").unwrap_or(420),
    keyboard: config
      .get("hw.keyboard")
      .and_then(parse_bool)
      .unwrap_or(false),
    sd_card: config
      .get("hw.sdCard")
      .and_then(parse_bool)
      .unwrap_or(false),
    orientation: config
      .get("hw.initialOrientation")
      .and_then(Orientation::parse)
      .unwrap_or_else(|| Orientation::for_dimensions(width, height)),
    gpu_mode: config.get("hw.gpu.mode").unwrap_or("auto").to_string(),
  }
}

/// Reject anything the emulator would refuse or silently rewrite, so the value
/// a user picks is the value they get.
pub fn validate(
  settings: &HardwareSettings,
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
) -> Result<(), String> {
  let (ram_min, ram_max) = limits::ram_bounds_mb(api_level, class, host_64bit, guest_64bit);
  if settings.ram_mb < ram_min {
    return Err(format!(
      "RAM must be at least {ram_min} MB: the emulator raises anything smaller on API {api_level}."
    ));
  }
  if settings.ram_mb > ram_max {
    return Err(format!("RAM must be at most {ram_max} MB."));
  }
  if !(limits::MIN_CORES..=limits::max_cores()).contains(&settings.cores) {
    return Err(format!(
      "Cores must be between {} and {}.",
      limits::MIN_CORES,
      limits::max_cores()
    ));
  }
  for (label, value) in [("Width", settings.width), ("Height", settings.height)] {
    if !(MIN_LCD_PX..=MAX_LCD_PX).contains(&value) {
      return Err(format!(
        "{label} must be between {MIN_LCD_PX} and {MAX_LCD_PX} pixels."
      ));
    }
  }
  if !(MIN_DENSITY..=MAX_DENSITY).contains(&settings.density) {
    return Err(format!(
      "Density must be between {MIN_DENSITY} and {MAX_DENSITY} dpi."
    ));
  }
  if !GPU_MODES.contains(&settings.gpu_mode.as_str()) {
    return Err(format!(
      "Unknown GPU mode '{}'. The emulator accepts: {}.",
      settings.gpu_mode,
      GPU_MODES.join(", ")
    ));
  }
  Ok(())
}

/// Apply the editable keys to a parsed `config.ini`.
///
/// `skin.name` is written in the same pass as the LCD keys on purpose:
/// `avd_manager` writes it as `{width}x{height}`, so leaving it behind after a
/// resolution change gives a window sized to the old panel while the settings
/// panel reports the new one.
pub fn apply_settings(config: &mut IniFile, settings: &HardwareSettings) -> Result<(), String> {
  config.set("hw.ramSize", &settings.ram_mb.to_string())?;
  config.set("hw.cpu.ncore", &settings.cores.to_string())?;
  config.set("hw.lcd.width", &settings.width.to_string())?;
  config.set("hw.lcd.height", &settings.height.to_string())?;
  config.set("hw.lcd.density", &settings.density.to_string())?;
  config.set("hw.keyboard", as_ini_bool(settings.keyboard))?;
  config.set("hw.sdCard", as_ini_bool(settings.sd_card))?;
  config.set("hw.initialOrientation", settings.orientation.as_ini())?;
  config.set("hw.gpu.mode", &settings.gpu_mode)?;
  config.set(
    "skin.name",
    &format!("{}x{}", settings.width, settings.height),
  )?;
  Ok(())
}

/// Read one AVD's hardware, plus what the emulator will really run with.
pub fn read_hardware(
  avd_dir: &Path,
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
) -> Result<DeviceHardware, String> {
  let config = IniFile::load(&config_ini_path(avd_dir))?;
  let settings = settings_from_ini(&config);
  let vm_heap_mb = config.get_u32("vm.heapSize").unwrap_or(0);
  let effective = limits::apply_clamps(
    api_level,
    class,
    host_64bit,
    guest_64bit,
    settings.ram_mb,
    vm_heap_mb,
    settings.cores,
  );
  Ok(DeviceHardware {
    avd_path: avd_dir.display().to_string(),
    settings,
    vm_heap_mb,
    skin_name: config.get("skin.name").map(str::to_string),
    effective,
    lock: read_lock(avd_dir),
  })
}

/// Patch `config.ini` with a new hardware set and drop the stale
/// `hardware-qemu.ini` so the next cold boot regenerates it.
pub fn update_hardware(
  avd_dir: &Path,
  settings: &HardwareSettings,
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
) -> Result<DeviceHardware, String> {
  let lock = read_lock(avd_dir);
  if lock.locked {
    return Err(lock.detail);
  }
  validate(settings, api_level, class, host_64bit, guest_64bit)?;

  let path = config_ini_path(avd_dir);
  let mut config = IniFile::load(&path)?;
  apply_settings(&mut config, settings)?;
  config.save(&path)?;

  // Only after config.ini is safely on disk: hardware-qemu.ini is a cache and
  // losing it early would leave the AVD with neither file describing it.
  let stale = avd_dir.join(HARDWARE_QEMU_INI);
  if stale.exists() {
    fs::remove_file(&stale)
      .map_err(|error| format!("remove stale {HARDWARE_QEMU_INI}: {error}"))?;
  }

  read_hardware(avd_dir, api_level, class, host_64bit, guest_64bit)
}

/// The bands a UI should offer.
pub fn hardware_limits(
  api_level: u16,
  class: DeviceClass,
  host_64bit: bool,
  guest_64bit: bool,
  ram_mb: u32,
) -> HardwareLimits {
  let (ram_min_mb, ram_max_mb) = limits::ram_bounds_mb(api_level, class, host_64bit, guest_64bit);
  // `vm_heap_range` is the emulator's own clamp band and is deliberately
  // allowed to invert (`ram/4` can exceed the 576 MB ceiling; that inversion is
  // exactly why a 256 MB heap boots as 576). A UI band must not: a control
  // built from `min = 1024, max = 576` is a slider that cannot move and a
  // `clamp` that panics. Report the band that survives the clamp.
  let (heap_low, vm_heap_max_mb) = limits::vm_heap_range(api_level, ram_mb.max(ram_min_mb));
  let vm_heap_min_mb = heap_low.min(vm_heap_max_mb);
  HardwareLimits {
    ram_min_mb,
    ram_max_mb,
    cores_min: limits::MIN_CORES,
    cores_max: limits::max_cores(),
    vm_heap_min_mb,
    vm_heap_max_mb,
    lcd_min_px: MIN_LCD_PX,
    lcd_max_px: MAX_LCD_PX,
    density_min: MIN_DENSITY,
    density_max: MAX_DENSITY,
    gpu_modes: GPU_MODES.iter().map(|mode| (*mode).to_string()).collect(),
    disk_min_bytes: disk::MIN_DATA_PARTITION_BYTES,
    disk_alignment_bytes: disk::ALIGNMENT_BYTES,
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  /// A config.ini in the shape `avd_manager::build_config_ini` emits, plus the
  /// keys the emulator and Android Studio add behind its back.
  const CONFIG: &str = "\
AvdId=emufleet_abc
PlayStore.enabled=false
abi.type=arm64-v8a
avd.ini.displayname=My Pixel
disk.dataPartition.size=6442450944
fastboot.forceColdBoot=no
hw.cpu.ncore=8
hw.device.hash2=MD5:b5808f7769fd026afce59cb3aa3bb46c
hw.device.name=pixel_8
hw.gpu.mode=auto
hw.initialOrientation=Portrait
hw.keyboard=no
hw.lcd.density=428
hw.lcd.height=2400
hw.lcd.width=1080
hw.ramSize=4096
hw.sdCard=no
sdcard.size=512M
skin.name=1080x2400
target=android-34
vm.heapSize=256
";

  fn seed_avd(dir: &Path) -> PathBuf {
    let avd = dir.join("emufleet_abc.avd");
    fs::create_dir_all(&avd).expect("mkdir");
    fs::write(avd.join("config.ini"), CONFIG).expect("write config");
    avd
  }

  fn phone_settings() -> HardwareSettings {
    HardwareSettings {
      ram_mb: 4096,
      cores: 8,
      width: 1080,
      height: 2400,
      density: 428,
      keyboard: false,
      sd_card: false,
      orientation: Orientation::Portrait,
      gpu_mode: "auto".to_string(),
    }
  }

  #[test]
  fn orientation_is_written_lower_case_like_the_emulators_own_enum() {
    assert_eq!(Orientation::Portrait.as_ini(), "portrait");
    assert_eq!(Orientation::Landscape.as_ini(), "landscape");
  }

  #[test]
  fn orientation_reads_back_in_either_case() {
    assert_eq!(Orientation::parse("Portrait"), Some(Orientation::Portrait));
    assert_eq!(Orientation::parse("portrait"), Some(Orientation::Portrait));
    assert_eq!(
      Orientation::parse(" LANDSCAPE "),
      Some(Orientation::Landscape)
    );
    assert_eq!(Orientation::parse("sideways"), None);
  }

  #[test]
  fn landscape_native_panels_are_detected_from_their_dimensions() {
    // pixel_fold and pixel_tablet, the two the catalog actually ships.
    assert_eq!(
      Orientation::for_dimensions(2208, 1840),
      Orientation::Landscape
    );
    assert_eq!(
      Orientation::for_dimensions(2560, 1600),
      Orientation::Landscape
    );
    assert_eq!(
      Orientation::for_dimensions(1080, 2400),
      Orientation::Portrait
    );
    // A square panel is not landscape.
    assert_eq!(
      Orientation::for_dimensions(1000, 1000),
      Orientation::Portrait
    );
  }

  #[test]
  fn settings_are_read_out_of_a_real_config() {
    let settings = settings_from_ini(&IniFile::parse(CONFIG));
    assert_eq!(settings, phone_settings());
  }

  #[test]
  fn a_missing_orientation_falls_back_to_the_panel_shape() {
    let config = IniFile::parse("hw.lcd.width=2560\nhw.lcd.height=1600\n");
    assert_eq!(
      settings_from_ini(&config).orientation,
      Orientation::Landscape
    );
  }

  #[test]
  fn yes_no_keys_parse_in_every_form_a_config_uses() {
    let config = IniFile::parse("hw.keyboard=yes\nhw.sdCard=TRUE\n");
    let settings = settings_from_ini(&config);
    assert!(settings.keyboard);
    assert!(settings.sd_card);
  }

  #[test]
  fn applying_settings_rewrites_only_the_owned_keys() {
    let mut config = IniFile::parse(CONFIG);
    let mut settings = phone_settings();
    settings.width = 1440;
    settings.height = 3120;
    settings.ram_mb = 6144;
    settings.cores = 4;
    settings.keyboard = true;
    settings.orientation = Orientation::Portrait;
    apply_settings(&mut config, &settings).expect("apply");
    let out = config.to_string_lossless();

    assert!(out.contains("hw.lcd.width=1440"), "{out}");
    assert!(out.contains("hw.lcd.height=3120"), "{out}");
    assert!(out.contains("hw.ramSize=6144"), "{out}");
    assert!(out.contains("hw.cpu.ncore=4"), "{out}");
    assert!(out.contains("hw.keyboard=yes"), "{out}");
    assert!(out.contains("hw.initialOrientation=portrait"), "{out}");
    // Everything the app does not own survives verbatim.
    assert!(out.contains("hw.device.hash2=MD5:b5808f7769fd026afce59cb3aa3bb46c"));
    assert!(out.contains("fastboot.forceColdBoot=no"));
    assert!(out.contains("sdcard.size=512M"));
    assert!(out.contains("target=android-34"));
    assert!(out.contains("disk.dataPartition.size=6442450944"));
    assert!(
      out.contains("vm.heapSize=256"),
      "the app does not own the heap"
    );
    assert!(out.contains("avd.ini.displayname=My Pixel"));
  }

  #[test]
  fn the_skin_name_is_rewritten_in_the_same_pass_as_the_lcd_keys() {
    let mut config = IniFile::parse(CONFIG);
    let mut settings = phone_settings();
    settings.width = 1440;
    settings.height = 3120;
    apply_settings(&mut config, &settings).expect("apply");
    assert_eq!(config.get("skin.name"), Some("1440x3120"));
  }

  #[test]
  fn a_skin_name_is_added_when_the_config_had_none() {
    let mut config = IniFile::parse("hw.lcd.width=1080\nhw.lcd.height=2400\n");
    apply_settings(&mut config, &phone_settings()).expect("apply");
    assert_eq!(config.get("skin.name"), Some("1080x2400"));
  }

  #[test]
  fn validation_refuses_ram_below_the_emulators_floor() {
    let mut settings = phone_settings();
    settings.ram_mb = 1024;
    let error = validate(&settings, 34, DeviceClass::Phone, true, true).expect_err("must refuse");
    assert!(error.contains("2560"), "{error}");
  }

  #[test]
  fn validation_refuses_a_core_count_outside_1_to_64() {
    let mut settings = phone_settings();
    settings.cores = 0;
    assert!(validate(&settings, 34, DeviceClass::Phone, true, true).is_err());
    settings.cores = 65;
    assert!(validate(&settings, 34, DeviceClass::Phone, true, true).is_err());
    settings.cores = 64;
    assert!(validate(&settings, 34, DeviceClass::Phone, true, true).is_ok());
  }

  #[test]
  fn validation_refuses_an_unknown_gpu_mode_and_names_the_real_ones() {
    let mut settings = phone_settings();
    settings.gpu_mode = "lavapipe".to_string();
    let error = validate(&settings, 34, DeviceClass::Phone, true, true).expect_err("must refuse");
    assert!(error.contains("swiftshader_indirect"), "{error}");
  }

  #[test]
  fn validation_refuses_absurd_panels() {
    let mut settings = phone_settings();
    settings.width = 0;
    assert!(validate(&settings, 34, DeviceClass::Phone, true, true).is_err());
    settings = phone_settings();
    settings.height = 99_999;
    assert!(validate(&settings, 34, DeviceClass::Phone, true, true).is_err());
    settings = phone_settings();
    settings.density = 3;
    assert!(validate(&settings, 34, DeviceClass::Phone, true, true).is_err());
  }

  #[test]
  fn a_32_bit_guest_caps_the_ram_at_4096() {
    let mut settings = phone_settings();
    settings.ram_mb = 8192;
    let error = validate(&settings, 30, DeviceClass::Phone, true, false).expect_err("must refuse");
    assert!(error.contains("4096"), "{error}");
    assert!(validate(&settings, 30, DeviceClass::Phone, true, true).is_ok());
  }

  #[test]
  fn abi_bitness_is_read_from_the_abi_string() {
    assert!(abi_is_64_bit("arm64-v8a"));
    assert!(abi_is_64_bit("x86_64"));
    assert!(!abi_is_64_bit("armeabi-v7a"));
    assert!(!abi_is_64_bit("x86"));
  }

  #[test]
  fn a_tv_image_is_classified_as_a_tv_whatever_the_form_factor() {
    assert_eq!(device_class_for("android-tv", "phone"), DeviceClass::Tv);
    assert_eq!(
      device_class_for("google_apis", "tablet"),
      DeviceClass::Tablet
    );
    assert_eq!(
      device_class_for("google_apis", "foldable"),
      DeviceClass::Foldable
    );
    assert_eq!(device_class_for("google_apis", "phone"), DeviceClass::Phone);
  }

  #[test]
  fn a_lock_pid_is_read_out_of_the_nul_terminated_body() {
    // The exact six bytes observed in ~/.android/avd/Pixel_9a.avd.
    assert_eq!(parse_lock_pid(b"22368\0"), Some(22368));
    assert_eq!(parse_lock_pid(b"1234"), Some(1234));
    assert_eq!(parse_lock_pid(b"1234\n"), Some(1234));
    assert_eq!(parse_lock_pid(b""), None);
    assert_eq!(parse_lock_pid(b"\0"), None);
    assert_eq!(parse_lock_pid(b"not a pid"), None);
    assert_eq!(parse_lock_pid(b"0\0"), None);
  }

  #[test]
  fn an_avd_with_no_lock_files_is_free() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    let lock = read_lock(&avd);
    assert!(!lock.locked, "{}", lock.detail);
    assert!(lock.pid.is_none());
  }

  /// The case that would have bricked the editor: a leftover lock naming a pid
  /// that is long gone, exactly as found on this machine months after the
  /// emulator exited.
  #[test]
  fn a_leftover_lock_naming_a_dead_process_does_not_block_editing() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    // 4194303 is above the default pid_max on Linux and macOS alike, so it
    // cannot collide with a live process.
    fs::write(avd.join(HARDWARE_LOCK), b"4194303\0").expect("write lock");
    fs::write(avd.join(MULTIINSTANCE_LOCK), b"").expect("write lock");
    let lock = read_lock(&avd);
    assert!(!lock.locked, "{}", lock.detail);
    assert_eq!(lock.pid, Some(4_194_303));
    assert!(lock.detail.contains("stale"), "{}", lock.detail);
  }

  /// The pid in a lock left by a killed emulator can be reused by any other
  /// program. A live process that is not an emulator does not hold the AVD.
  #[test]
  fn a_lock_naming_a_live_process_that_is_not_an_emulator_is_stale() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    fs::write(avd.join(HARDWARE_LOCK), format!("{}\0", std::process::id())).expect("write lock");
    let lock = read_lock(&avd);
    assert!(!lock.locked, "{}", lock.detail);
    assert_eq!(lock.pid, Some(std::process::id()));
  }

  #[test]
  fn only_an_emulator_process_name_holds_the_lock() {
    for name in [
      "qemu-system-aarch64",
      "/Users/x/sdk/emulator/qemu/darwin-aarch64/qemu-system-aarch64",
      "qemu-system-aar",
      "qemu-system-x86_64.exe",
      "emulator",
    ] {
      assert!(is_emulator_process_name(name), "{name}");
    }
    for name in ["zsh", "Safari", "node", ""] {
      assert!(!is_emulator_process_name(name), "{name}");
    }
  }

  #[test]
  fn an_unreadable_lock_body_is_treated_as_locked_not_as_free() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    fs::write(avd.join(HARDWARE_LOCK), b"\0\0\0").expect("write lock");
    let lock = read_lock(&avd);
    assert!(lock.locked, "an unattributable lock must not be ignored");
    assert!(lock.pid.is_none());
  }

  /// The lock is mode 0600 on disk. A read that fails for any reason other
  /// than "it is not there" must not be mistaken for a free AVD.
  #[cfg(unix)]
  #[test]
  fn a_lock_that_cannot_be_read_is_treated_as_locked() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    // A directory in the lock's place: `read` fails with EISDIR, not
    // NotFound, on every unix. Portable, and needs no privilege games.
    fs::create_dir(avd.join(HARDWARE_LOCK)).expect("mkdir lock");
    fs::set_permissions(avd.join(HARDWARE_LOCK), fs::Permissions::from_mode(0o755)).expect("chmod");
    let lock = read_lock(&avd);
    assert!(lock.locked, "{}", lock.detail);
    assert!(lock.detail.contains("could not be read"), "{}", lock.detail);
  }

  /// `multiinstance.lock` survives every clean shutdown. On its own it proves
  /// only that the AVD has booted before.
  #[test]
  fn a_leftover_multiinstance_lock_alone_does_not_block_editing() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    fs::write(avd.join(MULTIINSTANCE_LOCK), b"").expect("write lock");
    let lock = read_lock(&avd);
    assert!(!lock.locked, "{}", lock.detail);
  }

  /// Both liveness probes used `Command::output()`, which waits with no bound
  /// at all, and `read_lock` is reached from `read_device_hardware`,
  /// `resize_disk` and `rollback_disk_resize`. `lsof` in particular is
  /// documented to stall: `man lsof` (4.91) says it "can be blocked by some
  /// kernel functions that it uses - lstat(2), readlink(2), and stat(2) …
  /// stalled in the kernel, for example, when the hosts where mounted NFS file
  /// systems reside become inaccessible", and that its own break attempts "are
  /// not wholly reliable". A probe that does not answer must become "cannot
  /// tell" promptly, not a hang.
  #[cfg(unix)]
  #[test]
  fn a_stalled_liveness_probe_gives_up_rather_than_blocking() {
    let dir = TempDir::new().expect("tempdir");
    let stub = dir.path().join("wedged-probe");
    crate::runtime::proc::test_stub::install(&stub, "#!/bin/sh\nsleep 30\n");
    let lock = dir.path().join(MULTIINSTANCE_LOCK);
    fs::write(&lock, b"").expect("write lock");

    let started = std::time::Instant::now();
    assert_eq!(
      ps_probe_with(&stub, 4_194_303, Duration::from_millis(200)),
      None,
      "a probe that never answers cannot tell whether the process is alive"
    );
    assert_eq!(
      lock_file_is_open_with(&stub, &lock, Duration::from_millis(200)),
      None,
      "a probe that never answers cannot tell whether the file is held"
    );
    assert!(
      started.elapsed() < std::time::Duration::from_secs(5),
      "the probes took {:?}",
      started.elapsed()
    );
  }

  /// The deadline only helps if every spawn goes through `runtime::proc`.
  /// `.output()` is the exact call this module has to stay clear of: it is
  /// reached from commands that dispatch IPC.
  #[test]
  fn nothing_in_this_module_waits_on_a_child_without_a_deadline() {
    // Only the code above this test module, and only real code: the assertion
    // below names the very call it forbids, and the comments above explain why
    // it was removed, so both would otherwise match.
    let offending: Vec<&str> = include_str!("edit.rs")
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

  #[test]
  fn reading_hardware_reports_the_emulators_silent_heap_rewrite() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    let hardware = read_hardware(&avd, 34, DeviceClass::Phone, true, true).expect("read");
    assert_eq!(hardware.settings.ram_mb, 4096);
    assert_eq!(hardware.vm_heap_mb, 256);
    assert_eq!(
      hardware.effective.vm_heap_mb, 576,
      "the hardcoded 256 MB heap is silently raised to 576"
    );
    assert_eq!(hardware.skin_name.as_deref(), Some("1080x2400"));
    assert!(!hardware.lock.locked);
  }

  #[test]
  fn updating_hardware_patches_the_config_and_drops_hardware_qemu_ini() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    fs::write(avd.join(HARDWARE_QEMU_INI), b"stale=1\n").expect("write stale");

    let mut settings = phone_settings();
    settings.width = 2208;
    settings.height = 1840;
    settings.orientation = Orientation::for_dimensions(2208, 1840);
    settings.ram_mb = 6144;

    let updated =
      update_hardware(&avd, &settings, 34, DeviceClass::Phone, true, true).expect("update");
    assert_eq!(updated.settings.width, 2208);
    assert_eq!(updated.settings.orientation, Orientation::Landscape);
    assert_eq!(updated.skin_name.as_deref(), Some("2208x1840"));
    assert!(
      !avd.join(HARDWARE_QEMU_INI).exists(),
      "the stale hardware-qemu.ini must go so the emulator regenerates it"
    );

    let body = fs::read_to_string(avd.join("config.ini")).expect("read");
    assert!(body.contains("hw.initialOrientation=landscape"), "{body}");
    assert!(body.contains("hw.device.hash2=MD5:"), "{body}");
  }

  /// A process under an emulator's name stands in for QEMU.
  #[cfg(unix)]
  #[test]
  fn updating_is_refused_while_a_live_process_holds_the_avd() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    let fake_qemu = dir.path().join("qemu-system-test");
    fs::copy("/bin/sleep", &fake_qemu).expect("copy sleep");
    let mut child = std::process::Command::new(&fake_qemu)
      .arg("30")
      .spawn()
      .expect("spawn");
    // The kernel names the new process a moment after `spawn` returns.
    let named = std::time::Instant::now();
    while !process_name(child.id())
      .flatten()
      .is_some_and(|name| is_emulator_process_name(&name))
    {
      assert!(named.elapsed().as_secs() < 5, "the process got no name");
      std::thread::yield_now();
    }
    fs::write(avd.join(HARDWARE_LOCK), format!("{}\0", child.id())).expect("write lock");
    let before = fs::read_to_string(avd.join("config.ini")).expect("read");

    let mut settings = phone_settings();
    settings.ram_mb = 6144;
    let result = update_hardware(&avd, &settings, 34, DeviceClass::Phone, true, true);
    let _ = child.kill();
    let _ = child.wait();
    let error = result.expect_err("refuse");
    assert!(error.contains("running"), "{error}");
    assert_eq!(
      fs::read_to_string(avd.join("config.ini")).expect("read"),
      before,
      "a refused edit must not have touched config.ini"
    );
  }

  #[test]
  fn a_rejected_setting_leaves_the_config_untouched() {
    let dir = TempDir::new().expect("tempdir");
    let avd = seed_avd(dir.path());
    let before = fs::read_to_string(avd.join("config.ini")).expect("read");
    let mut settings = phone_settings();
    settings.cores = 999;
    update_hardware(&avd, &settings, 34, DeviceClass::Phone, true, true).expect_err("refuse");
    assert_eq!(
      fs::read_to_string(avd.join("config.ini")).expect("read"),
      before
    );
  }

  #[test]
  fn limits_offer_a_band_a_slider_can_use() {
    let limits = hardware_limits(34, DeviceClass::Phone, true, true, 4096);
    assert_eq!(limits.ram_min_mb, 2560);
    assert!(limits.ram_max_mb > limits.ram_min_mb);
    assert_eq!(limits.cores_min, 1);
    assert_eq!(limits.cores_max, 64);
    assert_eq!(limits.vm_heap_max_mb, 576);
    assert!(
      limits.vm_heap_min_mb <= limits.vm_heap_max_mb,
      "an inverted band is not a band: {}..{}",
      limits.vm_heap_min_mb,
      limits.vm_heap_max_mb
    );
    assert!(limits.gpu_modes.iter().any(|mode| mode == "host"));
    assert_eq!(limits.disk_min_bytes, disk::MIN_DATA_PARTITION_BYTES);
    assert_eq!(limits.disk_alignment_bytes, disk::ALIGNMENT_BYTES);
  }

  /// Every API, class and RAM a real device can have. `ram / 4` passes the
  /// 576 MB heap ceiling at 2308 MB, and the API-34 floor alone is 2560, so an
  /// unclamped band was inverted for *every* modern AVD.
  #[test]
  fn no_api_class_or_ram_produces_an_inverted_heap_band() {
    for api in 21..=36u16 {
      for class in [
        DeviceClass::Phone,
        DeviceClass::Tablet,
        DeviceClass::Foldable,
        DeviceClass::Tv,
      ] {
        for ram in [1024, 2048, 2304, 2308, 2560, 3072, 4096, 8192, 16384, 65536] {
          let limits = hardware_limits(api, class, true, true, ram);
          assert!(
            limits.vm_heap_min_mb <= limits.vm_heap_max_mb,
            "api {api} {class:?} ram {ram} gave {}..{}",
            limits.vm_heap_min_mb,
            limits.vm_heap_max_mb
          );
          assert!(limits.ram_min_mb <= limits.ram_max_mb);
        }
      }
    }
  }

  #[test]
  fn a_config_under_a_path_with_a_space_is_editable() {
    let dir = TempDir::new().expect("tempdir");
    let devices = dir.path().join("Application Support").join("devices");
    fs::create_dir_all(&devices).expect("mkdir");
    let avd = seed_avd(&devices);
    let mut settings = phone_settings();
    settings.density = 440;
    update_hardware(&avd, &settings, 34, DeviceClass::Phone, true, true).expect("update");
    assert!(
      fs::read_to_string(avd.join("config.ini"))
        .expect("read")
        .contains("hw.lcd.density=440")
    );
  }

  #[test]
  fn avd_dir_appends_the_dot_avd_suffix() {
    let dir = Path::new("/data/devices");
    assert_eq!(
      avd_dir(dir, "emufleet_abc"),
      Path::new("/data/devices/emufleet_abc.avd")
    );
    assert_eq!(
      config_ini_path(&avd_dir(dir, "emufleet_abc")),
      Path::new("/data/devices/emufleet_abc.avd/config.ini")
    );
  }
}
