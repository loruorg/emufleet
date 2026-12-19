//! The state a device is put in at each start: battery, link shaping and a
//! location pin.
//!
//! The link shaping goes on the command line (`-netspeed`, `-netdelay`), so it
//! is in force from the first packet. The battery and the pin go through the
//! console when the boot is complete: the console sets the emulator's battery
//! and GPS devices, and the guest reads them from there.

use crate::console::{ConsoleTarget, Verb, pool};
use crate::device::Device;
use crate::sdk;
use crate::widgets::geo::{self, Fix, FixSource, LastFix};
use crate::widgets::network::{
  DelaySetting, LinkProfile, NetworkShaping, NetworkState, SpeedSetting,
};
use crate::widgets::power::{BatteryPatch, BatteryState};
use serde::{Deserialize, Serialize};

/// What a device is set to at each start. All `None` sets nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BootState {
  pub battery: Option<BatteryPatch>,
  pub link: Option<NetworkShaping>,
  pub pin: Option<Fix>,
}

impl BootState {
  /// The state of a running device, from its readings. Pure.
  ///
  /// The whole battery is kept, so a start does not depend on what the image
  /// boots with. An unshaped link sets nothing. The pin keeps only the
  /// position: speed and satellites belong to one moment.
  pub fn of(battery: BatteryState, network: NetworkState, last: Option<&LastFix>) -> Self {
    Self {
      battery: Some(BatteryPatch {
        ac_online: Some(battery.ac_online),
        status: Some(battery.status),
        health: Some(battery.health),
        present: Some(battery.present),
        capacity: Some(battery.capacity),
      }),
      link: link_of(&network),
      pin: last.map(|last| Fix {
        latitude: last.fix.latitude,
        longitude: last.fix.longitude,
        altitude: last.fix.altitude,
        satellites: None,
        speed_knots: None,
      }),
    }
  }

  /// The launch flags for the link shaping. Pure.
  pub fn launch_flags(&self) -> Vec<String> {
    self
      .link
      .map(NetworkShaping::launch_flags)
      .unwrap_or_default()
  }

  /// The console commands for the battery and the pin, in order. Pure.
  pub fn verbs(&self) -> Vec<Verb> {
    let mut verbs = self.battery.map(BatteryPatch::to_verbs).unwrap_or_default();
    if let Some(pin) = &self.pin {
      verbs.push(geo::fix_verb(pin));
    }
    verbs
  }
}

/// The shaping that gives a link these readings, or `None` for no shaping.
fn link_of(network: &NetworkState) -> Option<NetworkShaping> {
  match network.profile {
    Some(LinkProfile::Unlimited) => None,
    Some(profile) => Some(NetworkShaping::from_profile(profile)),
    None => Some(NetworkShaping {
      speed: Some(SpeedSetting::Custom {
        up_kbits: kbits(network.upload_bits_per_second),
        down_kbits: kbits(network.download_bits_per_second),
      }),
      delay: Some(DelaySetting::Custom {
        min_ms: network.min_latency_ms,
        max_ms: network.max_latency_ms,
      }),
    }),
  }
}

fn kbits(bits_per_second: u64) -> u32 {
  u32::try_from(bits_per_second / 1000).unwrap_or(u32::MAX)
}

/// Put a device whose boot just completed in its start state. Runs in the
/// background; a refusal is logged, because nobody waits for it.
pub fn device_ready(device: Device, state: BootState) {
  let verbs = state.verbs();
  if verbs.is_empty() || device.port == 0 {
    return;
  }
  let target = ConsoleTarget {
    instance_id: device.instance_id.clone(),
    port: device.port,
    adb_path: sdk::detect_sdk().map(|sdk| sdk::get_adb_path(&sdk)),
  };
  tauri::async_runtime::spawn(async move {
    for verb in &verbs {
      if let Err(error) = pool().execute(&target, verb).await {
        // The verb's word only: its arguments can hold a Wi-Fi password or
        // the start position.
        log::warn!(
          "{} did not take its start state ({}): {error}",
          device.display_name,
          verb.top_level()
        );
        return;
      }
    }
    if let Some(pin) = state.pin {
      geo::state().remember(
        &device.id,
        LastFix {
          fix: pin,
          bearing_degrees: None,
          source: FixSource::Manual,
          sent_at: chrono::Utc::now(),
        },
      );
    }
  });
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::console::verb::{BatteryHealth, BatteryStatus};

  fn battery() -> BatteryState {
    BatteryState {
      ac_online: false,
      status: BatteryStatus::Discharging,
      health: BatteryHealth::Good,
      present: true,
      capacity: 42,
    }
  }

  fn network(profile: Option<LinkProfile>, down: u64) -> NetworkState {
    NetworkState {
      download_bits_per_second: down,
      upload_bits_per_second: down / 2,
      min_latency_ms: 10,
      max_latency_ms: 20,
      profile,
    }
  }

  fn last_fix() -> LastFix {
    LastFix {
      fix: Fix {
        latitude: 48.85,
        longitude: 2.35,
        altitude: Some(35.0),
        satellites: Some(7),
        speed_knots: Some(3.0),
      },
      bearing_degrees: None,
      source: FixSource::Manual,
      sent_at: chrono::Utc::now(),
    }
  }

  #[test]
  fn the_whole_battery_and_the_position_are_kept() {
    let state = BootState::of(battery(), network(None, 0), Some(&last_fix()));
    let patch = state.battery.expect("battery");
    assert_eq!(patch.capacity, Some(42));
    assert_eq!(patch.ac_online, Some(false));
    let pin = state.pin.expect("pin");
    assert_eq!((pin.latitude, pin.longitude), (48.85, 2.35));
    assert_eq!(pin.altitude, Some(35.0));
    assert_eq!(pin.satellites, None);
    assert_eq!(pin.speed_knots, None);
  }

  #[test]
  fn a_named_link_is_a_profile_and_no_shaping_is_nothing() {
    let named = BootState::of(battery(), network(Some(LinkProfile::Lte), 1), None);
    assert_eq!(
      named.launch_flags(),
      vec!["-netspeed", "lte", "-netdelay", "lte"]
    );
    let unshaped = BootState::of(battery(), network(Some(LinkProfile::Unlimited), 0), None);
    assert!(unshaped.link.is_none());
    assert!(unshaped.launch_flags().is_empty());
  }

  #[test]
  fn custom_figures_become_custom_shaping() {
    let state = BootState::of(battery(), network(None, 2_000_000), None);
    assert_eq!(
      state.link,
      Some(NetworkShaping {
        speed: Some(SpeedSetting::Custom {
          up_kbits: 1000,
          down_kbits: 2000
        }),
        delay: Some(DelaySetting::Custom {
          min_ms: 10,
          max_ms: 20
        }),
      })
    );
  }

  #[test]
  fn the_battery_goes_before_the_pin_and_nothing_sends_nothing() {
    assert!(BootState::default().verbs().is_empty());
    assert!(BootState::default().launch_flags().is_empty());
    let state = BootState::of(battery(), network(None, 0), Some(&last_fix()));
    let verbs = state.verbs();
    assert!(matches!(verbs.last(), Some(Verb::GeoFix { .. })));
    assert!(verbs.len() > 1);
  }
}
