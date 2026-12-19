//! Network throttling: link speed and latency.
//!
//! # Verified against
//!
//! Android emulator **36.2.12.0**, live on `emulator-5554`. The sub-commands,
//! verbatim from `adb -s emulator-5554 emu help network`:
//!
//! ```text
//! network status           dump network status
//! network speed            change network speed
//! network delay            change network latency
//! network capture          dump network packets to file
//! ```
//!
//! # The profile tables are measured, not remembered
//!
//! `help network speed` lists the names but only prints a label
//! (`GSM/CD`, `no limit`) beside each, and on this build `help network delay`
//! prints its header and then **nothing at all**:
//!
//! ```text
//! 'network delay <latency>' allows you to dynamically change the latency of the emulated
//! network on the device, where <latency> is one of the following:
//!
//! OK
//! ```
//!
//! So the figures in [`LinkProfile`] came from setting each profile on a live
//! device and reading `network status` straight back, cross-checked against
//! `emulator -help-all`, which prints both tables in full. The two agree
//! exactly.
//!
//! # Three traps in this command
//!
//! 1. **`network speed <up>:<down>` is upload first; `network status` prints
//!    download first.** Measured: `network speed 100:900` reports
//!    `download speed: 900000 bits/s` and `upload speed: 100000 bits/s`. A
//!    round trip that keeps the reply's order swaps the two rates.
//! 2. **The command takes kilobits, the reply prints bits.** `network speed
//!    512` reports `512000 bits/s`. Feeding a reply straight back into the
//!    setter would slow the link by a factor of a thousand each time.
//! 3. **The two tables are not the same set.** `network delay none` is
//!    accepted and `network speed none` answers `KO: invalid <speed>
//!    argument`; `-netdelay` documents `none` and not `full`, while
//!    `-netspeed` documents `full` and not `none`. [`LinkProfile`] therefore
//!    carries a separate name for each direction and refuses to invent one.

use crate::console::Verb;
use crate::console::verb::{DelayProfile, NetworkDelay, NetworkProfile, NetworkSpeed};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::key_value;

/// A named link profile, with the figures the emulator actually applies.
///
/// Every row was produced by `network speed <name>` / `network delay <name>`
/// followed by `network status`, on a live emulator 36.2.12.0, and matches
/// `emulator -help-all` line for line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LinkProfile {
  Gsm,
  Hscsd,
  Gprs,
  Edge,
  Umts,
  Hsdpa,
  Lte,
  Evdo,
  #[serde(rename = "5g")]
  FiveG,
  /// No shaping at all. `network speed full` and `network delay none` are the
  /// same idea under two names, which is exactly why this enum keeps the two
  /// argument words apart.
  Unlimited,
}

/// One row of the emulator's own profile table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileFigures {
  pub profile: LinkProfile,
  /// The label the emulator prints beside the name in `help network speed`.
  pub label: &'static str,
  /// Bits per second, as `network status` reports them. `0` means unshaped.
  pub upload_bits_per_second: u64,
  pub download_bits_per_second: u64,
  pub min_latency_ms: u32,
  pub max_latency_ms: u32,
}

/// The whole table, in the order the emulator prints it.
///
/// Speeds are the `bits/s` figures read back from `network status`; latencies
/// are the `min`/`max` from the same reply and from `emulator -help-all`'s
/// `-netdelay` block.
pub const PROFILES: &[ProfileFigures] = &[
  ProfileFigures {
    profile: LinkProfile::Gsm,
    label: "GSM/CD",
    upload_bits_per_second: 14_400,
    download_bits_per_second: 14_400,
    min_latency_ms: 150,
    max_latency_ms: 550,
  },
  ProfileFigures {
    profile: LinkProfile::Hscsd,
    label: "HSCSD",
    upload_bits_per_second: 14_400,
    download_bits_per_second: 57_600,
    min_latency_ms: 80,
    max_latency_ms: 400,
  },
  ProfileFigures {
    profile: LinkProfile::Gprs,
    label: "GPRS",
    upload_bits_per_second: 28_800,
    download_bits_per_second: 57_600,
    min_latency_ms: 35,
    max_latency_ms: 200,
  },
  ProfileFigures {
    profile: LinkProfile::Edge,
    label: "EDGE/EGPRS",
    upload_bits_per_second: 473_600,
    download_bits_per_second: 473_600,
    min_latency_ms: 80,
    max_latency_ms: 400,
  },
  ProfileFigures {
    profile: LinkProfile::Umts,
    label: "UMTS/3G",
    upload_bits_per_second: 384_000,
    download_bits_per_second: 384_000,
    min_latency_ms: 35,
    max_latency_ms: 200,
  },
  ProfileFigures {
    profile: LinkProfile::Hsdpa,
    label: "HSDPA",
    upload_bits_per_second: 5_760_000,
    download_bits_per_second: 13_980_000,
    min_latency_ms: 0,
    max_latency_ms: 0,
  },
  ProfileFigures {
    profile: LinkProfile::Lte,
    label: "LTE",
    upload_bits_per_second: 58_000_000,
    download_bits_per_second: 173_000_000,
    min_latency_ms: 0,
    max_latency_ms: 0,
  },
  ProfileFigures {
    profile: LinkProfile::Evdo,
    label: "EVDO",
    upload_bits_per_second: 75_000_000,
    download_bits_per_second: 280_000_000,
    min_latency_ms: 0,
    max_latency_ms: 0,
  },
  ProfileFigures {
    profile: LinkProfile::FiveG,
    label: "no limit",
    upload_bits_per_second: 0,
    download_bits_per_second: 0,
    min_latency_ms: 0,
    max_latency_ms: 0,
  },
  ProfileFigures {
    profile: LinkProfile::Unlimited,
    label: "no limit",
    upload_bits_per_second: 0,
    download_bits_per_second: 0,
    min_latency_ms: 0,
    max_latency_ms: 0,
  },
];

impl LinkProfile {
  /// This profile's measured figures.
  ///
  /// `#[cfg(test)]` because no production path needs the reverse of
  /// [`NetworkState::match_profile`]: the UI is handed the whole table by
  /// `list_network_profiles`, and every console argument is now sent by name
  /// rather than as the figures it resolves to. It exists so the round trip
  /// (figures -> profile -> figures) is testable.
  #[cfg(test)]
  pub fn figures(self) -> &'static ProfileFigures {
    PROFILES
      .iter()
      .find(|row| row.profile == self)
      .expect("every LinkProfile has a row in PROFILES; the exhaustiveness test proves it")
  }

  /// The word `network speed` takes for this profile.
  fn speed_argument(self) -> NetworkProfile {
    match self {
      Self::Gsm => NetworkProfile::Gsm,
      Self::Hscsd => NetworkProfile::Hscsd,
      Self::Gprs => NetworkProfile::Gprs,
      Self::Edge => NetworkProfile::Edge,
      Self::Umts => NetworkProfile::Umts,
      Self::Hsdpa => NetworkProfile::Hsdpa,
      Self::Lte => NetworkProfile::Lte,
      Self::Evdo => NetworkProfile::Evdo,
      Self::FiveG => NetworkProfile::FiveG,
      // `network speed none` is refused; `full` is the unshaped word here.
      Self::Unlimited => NetworkProfile::Full,
    }
  }

  /// The `network delay` argument for this profile.
  ///
  /// Every one is sent by **name**, not as the `<min>:<max>` pair it resolves
  /// to, so a future emulator build that retunes `gprs` retunes with it rather
  /// than being pinned to figures measured today.
  ///
  /// This used to send six of the ten as a measured range, because
  /// [`DelayProfile`] only spelled four names. The console in fact accepts all
  /// of `network speed`'s names here **except `full`**, which is a hard error
  /// for `delay`; `Unlimited` therefore maps to `none`, which is the delay
  /// side's word for the same idea.
  fn delay_argument(self) -> NetworkDelay {
    let name = match self {
      Self::Gsm => DelayProfile::Gsm,
      Self::Hscsd => DelayProfile::Hscsd,
      Self::Gprs => DelayProfile::Gprs,
      Self::Edge => DelayProfile::Edge,
      Self::Umts => DelayProfile::Umts,
      Self::Hsdpa => DelayProfile::Hsdpa,
      Self::Lte => DelayProfile::Lte,
      Self::Evdo => DelayProfile::Evdo,
      Self::FiveG => DelayProfile::FiveG,
      // `network delay full` answers `KO: invalid <delay> argument`. `none` is
      // how the delay side spells "no shaping".
      Self::Unlimited => DelayProfile::None,
    };
    NetworkDelay::Profile { name }
  }

  /// The word `-netspeed` takes at launch.
  fn netspeed_flag_value(self) -> &'static str {
    match self {
      Self::Gsm => "gsm",
      Self::Hscsd => "hscsd",
      Self::Gprs => "gprs",
      Self::Edge => "edge",
      Self::Umts => "umts",
      Self::Hsdpa => "hsdpa",
      Self::Lte => "lte",
      Self::Evdo => "evdo",
      Self::FiveG => "5g",
      Self::Unlimited => "full",
    }
  }

  /// The word `-netdelay` takes at launch.
  ///
  /// `emulator -help-all` documents `none` here and does not document `full`,
  /// which is the mirror image of `-netspeed`.
  fn netdelay_flag_value(self) -> &'static str {
    match self {
      Self::Unlimited => "none",
      other => other.netspeed_flag_value(),
    }
  }
}

/// What to set the link speed to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SpeedSetting {
  /// A named profile.
  Profile { profile: LinkProfile },
  /// Explicit rates in **kilobits per second**, upload first, matching the
  /// command's own `<up>:<down>` order. `0` in either direction means
  /// unshaped, which is what `network speed 0` does.
  Custom { up_kbits: u32, down_kbits: u32 },
}

/// What to set the link latency to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DelaySetting {
  Profile {
    profile: LinkProfile,
  },
  /// Explicit latencies in milliseconds. The emulator picks a value in
  /// `[min, max]` per packet, so `min == max` is a fixed delay.
  Custom {
    min_ms: u32,
    max_ms: u32,
  },
}

/// One requested shaping change. Either half may be left out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkShaping {
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub speed: Option<SpeedSetting>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub delay: Option<DelaySetting>,
}

impl NetworkShaping {
  /// Both halves set to one named profile — the common case, and what the
  /// launch flags `-netspeed`/`-netdelay` do together.
  pub fn from_profile(profile: LinkProfile) -> Self {
    Self {
      speed: Some(SpeedSetting::Profile { profile }),
      delay: Some(DelaySetting::Profile { profile }),
    }
  }

  pub fn is_empty(&self) -> bool {
    self.speed.is_none() && self.delay.is_none()
  }

  /// The one named profile this change applies, when both halves name it.
  pub fn named(&self) -> Option<LinkProfile> {
    match (self.speed, self.delay) {
      (Some(SpeedSetting::Profile { profile }), Some(DelaySetting::Profile { profile: delay }))
        if profile == delay =>
      {
        Some(profile)
      }
      _ => None,
    }
  }

  /// Reject anything the emulator would refuse, or that would silently do the
  /// opposite of what was asked.
  pub fn validate(&self) -> Result<(), String> {
    if let Some(DelaySetting::Custom { min_ms, max_ms }) = self.delay
      && min_ms > max_ms
    {
      return Err(format!(
        "the smallest latency ({min_ms} ms) must not be larger than the largest ({max_ms} ms)"
      ));
    }
    Ok(())
  }

  /// The console commands for this change.
  ///
  /// Speed first, then delay: they are independent settings on the emulator's
  /// side, and a fixed order keeps the command log readable and this function
  /// worth asserting on.
  ///
  /// Takes `self` by value because the type is `Copy`; there is nothing to
  /// borrow and clippy's `wrong_self_convention` says so.
  ///
  /// Pure: it builds commands and sends nothing.
  pub fn to_verbs(self) -> Vec<Verb> {
    let mut verbs = Vec::new();
    if let Some(speed) = self.speed {
      verbs.push(Verb::NetworkSpeed {
        speed: match speed {
          SpeedSetting::Profile { profile } => NetworkSpeed::Profile {
            name: profile.speed_argument(),
          },
          SpeedSetting::Custom {
            up_kbits,
            down_kbits,
          } => NetworkSpeed::Asymmetric {
            up: up_kbits,
            down: down_kbits,
          },
        },
      });
    }
    if let Some(delay) = self.delay {
      verbs.push(Verb::NetworkDelay {
        delay: match delay {
          DelaySetting::Profile { profile } => profile.delay_argument(),
          DelaySetting::Custom { min_ms, max_ms } => NetworkDelay::Range {
            min: min_ms,
            max: max_ms,
          },
        },
      });
    }
    verbs
  }

  /// The `emulator` launch flags that give a device this shaping from its very
  /// first packet.
  ///
  /// Verbatim from `emulator -help-all`:
  ///
  /// ```text
  /// -netspeed <num>        select both upload and download speed
  /// -netspeed <up>:<down>  select individual up and down speed
  /// -netdelay <num>        select exact latency
  /// -netdelay <min>:<max>   select min and max latencies
  /// ```
  ///
  /// Nothing here can reach the console: a device shaped only after boot has
  /// already fetched whatever it fetches on the way up at full speed, which is
  /// the difference between testing a slow link and testing a slow link that
  /// was fast for the first ten seconds.
  ///
  /// Pure: it returns argv fragments and spawns nothing. Takes `self` by value
  /// for the same `Copy` reason as [`NetworkShaping::to_verbs`].
  pub fn launch_flags(self) -> Vec<String> {
    let mut flags = Vec::new();
    if let Some(speed) = self.speed {
      flags.push("-netspeed".to_string());
      flags.push(match speed {
        SpeedSetting::Profile { profile } => profile.netspeed_flag_value().to_string(),
        SpeedSetting::Custom {
          up_kbits,
          down_kbits,
        } => format!("{up_kbits}:{down_kbits}"),
      });
    }
    if let Some(delay) = self.delay {
      flags.push("-netdelay".to_string());
      flags.push(match delay {
        DelaySetting::Profile { profile } => profile.netdelay_flag_value().to_string(),
        DelaySetting::Custom { min_ms, max_ms } => format!("{min_ms}:{max_ms}"),
      });
    }
    flags
  }
}

/// What the device says its link is doing right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkState {
  /// Bits per second, as the emulator reports them. `0` means unshaped.
  pub download_bits_per_second: u64,
  pub upload_bits_per_second: u64,
  pub min_latency_ms: u32,
  pub max_latency_ms: u32,
  /// The named profile whose figures match this reading exactly, when there is
  /// one. `None` means custom rates, or a combination no profile produces —
  /// which is normal, because speed and delay can be set independently.
  ///
  /// This is derived from the numbers, not remembered: the console has no
  /// "which profile am I on" query, so the only honest answer is the one the
  /// figures support.
  pub profile: Option<LinkProfile>,
}

impl NetworkState {
  fn fits(&self, row: &ProfileFigures) -> bool {
    row.download_bits_per_second == self.download_bits_per_second
      && row.upload_bits_per_second == self.upload_bits_per_second
      && row.min_latency_ms == self.min_latency_ms
      && row.max_latency_ms == self.max_latency_ms
  }

  /// The profile whose whole row matches these figures, if any.
  ///
  /// Requires all four numbers to agree. Matching on speed alone would report
  /// "LTE" for a device on LTE speeds with 500 ms of latency bolted on, which
  /// is precisely the configuration a tester set up on purpose.
  ///
  /// `asked` is the profile last applied to this device. When the figures fit
  /// it, it is the answer. Else a reading with no shaping is `Unlimited`: the
  /// emulator's `5g` row has the same figures, so the figures alone cannot
  /// name `5g`.
  pub fn profile_for(&self, asked: Option<LinkProfile>) -> Option<LinkProfile> {
    if let Some(asked) = asked
      && PROFILES
        .iter()
        .any(|row| row.profile == asked && self.fits(row))
    {
      return Some(asked);
    }
    PROFILES
      .iter()
      .filter(|row| row.profile != LinkProfile::FiveG)
      .find(|row| self.fits(row))
      .map(|row| row.profile)
  }

  /// This reading, named with what was last applied to `instance_id`.
  pub fn named_for(mut self, instance_id: &str) -> Self {
    self.profile = self.profile_for(asked(instance_id));
    self
  }
}

/// The named profile last applied to each instance. The console has no "which
/// profile" query, and two profiles share figures, so this is the only record
/// of which one the user chose.
fn applied() -> &'static Mutex<HashMap<String, LinkProfile>> {
  static APPLIED: OnceLock<Mutex<HashMap<String, LinkProfile>>> = OnceLock::new();
  APPLIED.get_or_init(Mutex::default)
}

fn asked(instance_id: &str) -> Option<LinkProfile> {
  applied().lock().ok()?.get(instance_id).copied()
}

/// Record what a shaping change applied: its profile when both halves name the
/// same one, else nothing.
pub fn remember(instance_id: &str, shaping: &NetworkShaping) {
  if let Ok(mut map) = applied().lock() {
    match shaping.named() {
      Some(profile) => map.insert(instance_id.to_string(), profile),
      None => map.remove(instance_id),
    };
  }
}

/// Drop a device's record, when it stops: it starts again unshaped or with
/// its launch flags.
pub fn forget(instance_id: &str) {
  if let Ok(mut map) = applied().lock() {
    map.remove(instance_id);
  }
}

/// Parse a `network status` reply.
///
/// The reply, captured verbatim from a live emulator (the run of spaces is the
/// emulator's own column padding and varies with the figure's width):
///
/// ```text
/// Current network status:
///   download speed:          0 bits/s (0.0 KB/s)
///   upload speed:            0 bits/s (0.0 KB/s)
///   minimum latency:  0 ms
///   maximum latency:  0 ms
/// ```
///
/// Note the order: **download is printed first**, the opposite of the
/// `<up>:<down>` the setter takes.
pub fn parse_network_status(lines: &[String]) -> Result<NetworkState, String> {
  let mut download = None;
  let mut upload = None;
  let mut min_latency = None;
  let mut max_latency = None;

  for line in lines {
    let Some((key, value)) = key_value(line) else {
      continue;
    };
    // `Current network status:` has an empty value and no keyword we want, so
    // it falls through the match.
    match key.trim().to_ascii_lowercase().as_str() {
      "download speed" => download = Some(leading_number(value, "download speed")?),
      "upload speed" => upload = Some(leading_number(value, "upload speed")?),
      "minimum latency" => min_latency = Some(leading_number(value, "minimum latency")?),
      "maximum latency" => max_latency = Some(leading_number(value, "maximum latency")?),
      _ => {}
    }
  }

  // Reported in the reply's own order, so "had no upload speed" points at the
  // line the emulator actually skipped rather than at whichever field this
  // function happened to unwrap first.
  let download = download.ok_or("the emulator's network report had no download speed")?;
  let upload = upload.ok_or("the emulator's network report had no upload speed")?;
  let min_latency = min_latency.ok_or("the emulator's network report had no minimum latency")?;
  let max_latency = max_latency.ok_or("the emulator's network report had no maximum latency")?;
  let mut state = NetworkState {
    download_bits_per_second: download,
    upload_bits_per_second: upload,
    min_latency_ms: u32::try_from(min_latency)
      .map_err(|_| format!("the emulator reported an impossible latency of {min_latency} ms"))?,
    max_latency_ms: u32::try_from(max_latency)
      .map_err(|_| format!("the emulator reported an impossible latency of {max_latency} ms"))?,
    profile: None,
  };
  state.profile = state.profile_for(None);
  Ok(state)
}

/// The leading integer of a value like `0 bits/s (0.0 KB/s)` or `35 ms`.
fn leading_number(value: &str, field: &str) -> Result<u64, String> {
  let digits: String = value
    .trim_start()
    .chars()
    .take_while(char::is_ascii_digit)
    .collect();
  if digits.is_empty() {
    return Err(format!(
      "the emulator reported a {field} that is not a number: '{value}'"
    ));
  }
  digits
    .parse()
    .map_err(|_| format!("the emulator reported a {field} too large to read: '{value}'"))
}

#[cfg(test)]
mod tests {
  use super::{
    DelaySetting, LinkProfile, NetworkShaping, NetworkState, PROFILES, SpeedSetting,
    parse_network_status,
  };
  use crate::console::Verb;

  fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
  }

  /// Captured verbatim from `adb -s emulator-5554 emu network status` on a live
  /// Android emulator 36.2.12.0, spacing included.
  const LIVE_STATUS: &str = "Current network status:\n  download speed:          0 bits/s (0.0 KB/s)\n  upload speed:            0 bits/s (0.0 KB/s)\n  minimum latency:  0 ms\n  maximum latency:  0 ms\nOK";

  #[test]
  fn the_live_network_status_reply_parses() {
    let state = parse_network_status(&lines(LIVE_STATUS)).expect("parse");
    assert_eq!(state.download_bits_per_second, 0);
    assert_eq!(state.upload_bits_per_second, 0);
    assert_eq!(state.min_latency_ms, 0);
    assert_eq!(state.max_latency_ms, 0);
    // 5g and Unlimited share a row of all zeroes. Unasked, no shaping reads
    // as Unlimited (C14).
    assert_eq!(state.profile, Some(LinkProfile::Unlimited));
    assert_eq!(
      state.profile_for(Some(LinkProfile::FiveG)),
      Some(LinkProfile::FiveG)
    );
    // A remembered profile whose figures no longer fit is not reported.
    assert_eq!(
      state.profile_for(Some(LinkProfile::Lte)),
      Some(LinkProfile::Unlimited)
    );
  }

  /// C14: the profile the user chose names the reading while the figures fit
  /// it, and a stop forgets it.
  #[test]
  fn a_profile_applied_by_name_names_the_reading_until_forgotten() {
    let unshaped = NetworkState {
      download_bits_per_second: 0,
      upload_bits_per_second: 0,
      min_latency_ms: 0,
      max_latency_ms: 0,
      profile: None,
    };
    let instance = "network-test-instance";
    super::remember(instance, &NetworkShaping::from_profile(LinkProfile::FiveG));
    assert_eq!(
      unshaped.named_for(instance).profile,
      Some(LinkProfile::FiveG)
    );
    super::remember(
      instance,
      &NetworkShaping {
        speed: Some(SpeedSetting::Custom {
          up_kbits: 0,
          down_kbits: 0,
        }),
        delay: None,
      },
    );
    assert_eq!(
      unshaped.named_for(instance).profile,
      Some(LinkProfile::Unlimited)
    );
    super::remember(instance, &NetworkShaping::from_profile(LinkProfile::FiveG));
    super::forget(instance);
    assert_eq!(
      unshaped.named_for(instance).profile,
      Some(LinkProfile::Unlimited)
    );
  }

  /// The exact reply captured after `network speed 100:900`. It is the proof of
  /// the direction trap: the command's first figure is the *upload*, and the
  /// reply's first figure is the *download*.
  #[test]
  fn the_reply_prints_download_first_while_the_command_takes_upload_first() {
    let state = parse_network_status(&lines(
      "Current network status:\n  download speed:     900000 bits/s (109.9 KB/s)\n  upload speed:       100000 bits/s (12.2 KB/s)\n  minimum latency:  0 ms\n  maximum latency:  0 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(state.download_bits_per_second, 900_000);
    assert_eq!(state.upload_bits_per_second, 100_000);

    // And the command that produced it renders with the upload first.
    let rendered = NetworkShaping {
      speed: Some(SpeedSetting::Custom {
        up_kbits: 100,
        down_kbits: 900,
      }),
      delay: None,
    }
    .to_verbs()
    .iter()
    .map(Verb::render)
    .collect::<Vec<_>>();
    assert_eq!(rendered, vec!["network speed 100:900"]);
  }

  /// Captured after `network delay 150:400`.
  #[test]
  fn a_custom_latency_range_parses() {
    let state = parse_network_status(&lines(
      "Current network status:\n  download speed:          0 bits/s (0.0 KB/s)\n  upload speed:            0 bits/s (0.0 KB/s)\n  minimum latency:  150 ms\n  maximum latency:  400 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(state.min_latency_ms, 150);
    assert_eq!(state.max_latency_ms, 400);
    assert_eq!(
      state.profile, None,
      "no profile has 0 bit/s with 150-400 ms"
    );
  }

  /// Captured after `network speed lte` and `network delay gprs` — the exact
  /// mixed configuration that must NOT be labelled "LTE".
  #[test]
  fn a_mixed_configuration_matches_no_profile() {
    let state = parse_network_status(&lines(
      "Current network status:\n  download speed:   173000000 bits/s (21118.2 KB/s)\n  upload speed:     58000000 bits/s (7080.1 KB/s)\n  minimum latency:  35 ms\n  maximum latency:  200 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(
      state.profile, None,
      "LTE speeds with GPRS latency is not the LTE profile"
    );
  }

  /// The measured `network speed lte` figures, with LTE's own zero latency.
  #[test]
  fn a_whole_lte_row_is_recognised_as_lte() {
    let state = parse_network_status(&lines(
      "Current network status:\n  download speed:   173000000 bits/s (21118.2 KB/s)\n  upload speed:     58000000 bits/s (7080.1 KB/s)\n  minimum latency:  0 ms\n  maximum latency:  0 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(state.profile, Some(LinkProfile::Lte));
  }

  /// The measured `network speed gsm` + `network delay gsm` row.
  #[test]
  fn the_gsm_row_is_recognised() {
    let state = parse_network_status(&lines(
      "Current network status:\n  download speed:      14400 bits/s (1.8 KB/s)\n  upload speed:        14400 bits/s (1.8 KB/s)\n  minimum latency:  150 ms\n  maximum latency:  550 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(state.profile, Some(LinkProfile::Gsm));
  }

  /// GPRS is the row where upload and download differ AND latency is non-zero,
  /// so it catches a transposed pair that the symmetric rows would hide.
  #[test]
  fn the_gprs_row_is_recognised_and_is_not_symmetric() {
    let state = parse_network_status(&lines(
      "Current network status:\n  download speed:      57600 bits/s (7.0 KB/s)\n  upload speed:        28800 bits/s (3.5 KB/s)\n  minimum latency:  35 ms\n  maximum latency:  200 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(state.profile, Some(LinkProfile::Gprs));
    // Transposed, it must not match.
    let swapped = parse_network_status(&lines(
      "Current network status:\n  download speed:      28800 bits/s (3.5 KB/s)\n  upload speed:        57600 bits/s (7.0 KB/s)\n  minimum latency:  35 ms\n  maximum latency:  200 ms\nOK",
    ))
    .expect("parse");
    assert_eq!(swapped.profile, None);
  }

  #[test]
  fn a_missing_line_is_an_error_rather_than_a_zero() {
    let error = parse_network_status(&lines(
      "Current network status:\n  download speed:          0 bits/s (0.0 KB/s)\nOK",
    ))
    .expect_err("partial");
    assert!(error.contains("upload"), "{error}");
  }

  #[test]
  fn a_non_numeric_figure_names_itself_in_the_error() {
    let error = parse_network_status(&lines(
      "Current network status:\n  download speed:  unlimited bits/s\n  upload speed: 0 bits/s\n  minimum latency: 0 ms\n  maximum latency: 0 ms",
    ))
    .expect_err("bad number");
    assert!(error.contains("unlimited"), "{error}");
  }

  /// Every profile has exactly one row, and `figures()` cannot panic.
  #[test]
  fn every_profile_has_exactly_one_row() {
    for profile in [
      LinkProfile::Gsm,
      LinkProfile::Hscsd,
      LinkProfile::Gprs,
      LinkProfile::Edge,
      LinkProfile::Umts,
      LinkProfile::Hsdpa,
      LinkProfile::Lte,
      LinkProfile::Evdo,
      LinkProfile::FiveG,
      LinkProfile::Unlimited,
    ] {
      let matches = PROFILES.iter().filter(|row| row.profile == profile).count();
      assert_eq!(matches, 1, "{profile:?} has {matches} rows");
    }
    assert_eq!(PROFILES.len(), 10);
  }

  /// The rendered console argument for every profile, both halves.
  ///
  /// Both columns are sent by **name**, so a future emulator build that retunes
  /// a profile retunes with it. The delay column used to carry a measured
  /// `<min>:<max>` for six of the ten, because `DelayProfile` only spelled four
  /// names; it now spells every name the console accepts. Checked against the
  /// device: `network delay 150:550` and `network delay gsm` produce the
  /// identical `network status` reading.
  ///
  /// The one asymmetry is real and is the trap this table pins:
  /// `network speed full` is accepted and `network delay full` answers
  /// `KO: invalid <delay> argument`, so the unshaped profile is `full`/`none`.
  #[test]
  fn every_profile_renders_the_commands_it_was_measured_from() {
    let expected: &[(LinkProfile, &str, &str)] = &[
      (LinkProfile::Gsm, "network speed gsm", "network delay gsm"),
      (
        LinkProfile::Hscsd,
        "network speed hscsd",
        "network delay hscsd",
      ),
      (
        LinkProfile::Gprs,
        "network speed gprs",
        "network delay gprs",
      ),
      (
        LinkProfile::Edge,
        "network speed edge",
        "network delay edge",
      ),
      (
        LinkProfile::Umts,
        "network speed umts",
        "network delay umts",
      ),
      (
        LinkProfile::Hsdpa,
        "network speed hsdpa",
        "network delay hsdpa",
      ),
      (LinkProfile::Lte, "network speed lte", "network delay lte"),
      (
        LinkProfile::Evdo,
        "network speed evdo",
        "network delay evdo",
      ),
      (LinkProfile::FiveG, "network speed 5g", "network delay 5g"),
      (
        LinkProfile::Unlimited,
        "network speed full",
        "network delay none",
      ),
    ];
    for (profile, speed_line, delay_line) in expected {
      let rendered: Vec<String> = NetworkShaping::from_profile(*profile)
        .to_verbs()
        .iter()
        .map(Verb::render)
        .collect();
      assert_eq!(rendered, vec![*speed_line, *delay_line], "{profile:?}");
    }
  }

  /// `network speed none` is refused by the emulator and `network delay full`
  /// is not in its documented table, so the unshaped profile must render as
  /// `full` for speed and `none` for delay. Getting this backwards is a `KO`
  /// on a user's machine.
  #[test]
  fn the_unshaped_profile_uses_full_for_speed_and_none_for_delay() {
    let rendered: Vec<String> = NetworkShaping::from_profile(LinkProfile::Unlimited)
      .to_verbs()
      .iter()
      .map(Verb::render)
      .collect();
    assert_eq!(rendered[0], "network speed full");
    assert_eq!(rendered[1], "network delay none");
    let flags = NetworkShaping::from_profile(LinkProfile::Unlimited).launch_flags();
    assert_eq!(flags, vec!["-netspeed", "full", "-netdelay", "none"]);
  }

  #[test]
  fn each_half_can_be_set_on_its_own() {
    let speed_only = NetworkShaping {
      speed: Some(SpeedSetting::Profile {
        profile: LinkProfile::Edge,
      }),
      delay: None,
    };
    let rendered: Vec<String> = speed_only.to_verbs().iter().map(Verb::render).collect();
    assert_eq!(rendered, vec!["network speed edge"]);

    let delay_only = NetworkShaping {
      speed: None,
      delay: Some(DelaySetting::Custom {
        min_ms: 20,
        max_ms: 90,
      }),
    };
    let rendered: Vec<String> = delay_only.to_verbs().iter().map(Verb::render).collect();
    assert_eq!(rendered, vec!["network delay 20:90"]);
  }

  #[test]
  fn an_empty_shaping_sends_nothing() {
    assert!(NetworkShaping::default().is_empty());
    assert!(NetworkShaping::default().to_verbs().is_empty());
    assert!(NetworkShaping::default().launch_flags().is_empty());
  }

  #[test]
  fn an_inverted_latency_range_is_refused_with_both_numbers() {
    let error = NetworkShaping {
      speed: None,
      delay: Some(DelaySetting::Custom {
        min_ms: 500,
        max_ms: 100,
      }),
    }
    .validate()
    .expect_err("inverted");
    assert!(error.contains("500") && error.contains("100"), "{error}");
  }

  #[test]
  fn an_equal_latency_range_is_a_fixed_delay_and_is_allowed() {
    let shaping = NetworkShaping {
      speed: None,
      delay: Some(DelaySetting::Custom {
        min_ms: 250,
        max_ms: 250,
      }),
    };
    assert!(shaping.validate().is_ok());
    let rendered: Vec<String> = shaping.to_verbs().iter().map(Verb::render).collect();
    assert_eq!(rendered, vec!["network delay 250:250"]);
  }

  #[test]
  fn custom_launch_flags_use_the_documented_pair_syntax() {
    let flags = NetworkShaping {
      speed: Some(SpeedSetting::Custom {
        up_kbits: 256,
        down_kbits: 2048,
      }),
      delay: Some(DelaySetting::Custom {
        min_ms: 40,
        max_ms: 120,
      }),
    }
    .launch_flags();
    assert_eq!(flags, vec!["-netspeed", "256:2048", "-netdelay", "40:120"]);
  }

  #[test]
  fn launch_flags_and_console_verbs_agree_on_every_profile() {
    for row in PROFILES {
      let shaping = NetworkShaping::from_profile(row.profile);
      let flags = shaping.launch_flags();
      // -netspeed's value is the same word the console's `network speed` takes.
      let speed_verb = Verb::render(&shaping.to_verbs()[0]);
      assert!(
        speed_verb.ends_with(&flags[1]),
        "{speed_verb} vs -netspeed {}",
        flags[1]
      );
    }
  }

  /// Every verb this module can produce must survive the console's own
  /// validation.
  #[test]
  fn every_generated_verb_passes_console_validation() {
    for row in PROFILES {
      for verb in NetworkShaping::from_profile(row.profile).to_verbs() {
        assert_eq!(verb.validate(), Ok(()), "{}", verb.render());
      }
    }
    for verb in (NetworkShaping {
      speed: Some(SpeedSetting::Custom {
        up_kbits: 0,
        down_kbits: u32::MAX,
      }),
      delay: Some(DelaySetting::Custom {
        min_ms: 0,
        max_ms: u32::MAX,
      }),
    })
    .to_verbs()
    {
      assert_eq!(verb.validate(), Ok(()), "{}", verb.render());
    }
  }

  /// A shaping applied and then read back lands on the profile it names. This
  /// is the round trip the UI depends on, played out against the measured
  /// figures rather than against the device.
  #[test]
  fn applying_a_profile_reads_back_as_that_profile() {
    for row in PROFILES {
      let state = NetworkState {
        download_bits_per_second: row.download_bits_per_second,
        upload_bits_per_second: row.upload_bits_per_second,
        min_latency_ms: row.min_latency_ms,
        max_latency_ms: row.max_latency_ms,
        profile: None,
      };
      let matched = state.profile_for(None).expect("a row matches itself");
      // 5g and Unlimited are genuinely identical figures, so either answer is
      // right; the assertion is that the FIGURES match, not the name.
      assert_eq!(
        matched.figures().download_bits_per_second,
        row.download_bits_per_second
      );
      assert_eq!(matched.figures().min_latency_ms, row.min_latency_ms);
    }
  }
}
