//! Sync groups: one gesture, many devices.
//!
//! You drive one device and the rest copy it. How a gesture maps onto a
//! screen of another size is a choice of the group, not a fixed rule.
//!
//! # The resolution problem, and who decides
//!
//! A tap is a pixel. Broadcast a pixel to a device with a different screen and
//! it lands somewhere else — on a 1080x2424 leader the bottom-right corner is
//! `(1079, 2423)`, and on a 720x1600 follower that point is off the screen
//! entirely, where the emulator will happily scale it past the end of its
//! touchscreen's range rather than clamp it. One answer is to refuse: same
//! resolution or no sync. That is defensible and it is *not* the only
//! reasonable answer, so it is a per-group policy here:
//!
//! - [`MismatchPolicy::ScaleToEachDevice`] rescales through each device's own
//!   screen, so a 1080x2424 leader and a 720x1600 follower both get tapped in
//!   the same *place*. What you lose is exactness: a control 40 px wide on one
//!   device is 27 px on the other, and rounding can put a tap a pixel off a
//!   boundary.
//! - [`MismatchPolicy::RequireIdentical`] refuses the broadcast, naming every
//!   device that does not match and its actual size.
//!
//! # Coordinates only matter when there are coordinates
//!
//! A key press and a line of text have no pixels in them, so a resolution
//! mismatch is irrelevant to them. [`plan_broadcast`] enforces the policy only
//! when it is given points, which is why a `RequireIdentical` group of
//! differently-sized devices can still be sent HOME together.
//!
//! # Pause and detach
//!
//! Two different things, and both are needed:
//!
//! - **pause** keeps a device in the group but stops sending to it, so a user
//!   can take one device out of the fanout to fix something and put it back
//!   without rebuilding the group. Per device, or for the whole group at once.
//! - **detach** removes it, through `update_sync_group`.
//!
//! A paused device is reported in [`BroadcastPlan::skipped`] rather than
//! silently dropped, so a UI can show why nothing happened on that tile.

use super::input::{DevicePoint, denormalize, normalize};
use super::{Geometry, StreamError};
use crate::store::atomic_json;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

/// Most devices in one group. A fanout larger than this is almost certainly a
/// mistake, and each member costs a round trip per gesture.
pub const MAX_GROUP_MEMBERS: usize = 64;

/// Longest group name.
pub const MAX_GROUP_NAME_LEN: usize = 80;

/// What to do when the devices in a group do not share a screen size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MismatchPolicy {
  /// Rescale every point through each device's own screen. The default,
  /// because a fleet is usually a mix and refusing outright makes the feature
  /// unusable on it.
  #[default]
  ScaleToEachDevice,
  /// Refuse to broadcast anything with coordinates in it unless every device
  /// matches the leader exactly.
  RequireIdentical,
}

/// One sync group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncGroup {
  pub id: String,
  pub name: String,
  /// The device the user actually drives.
  pub leader_id: String,
  /// The devices that copy it. The leader is never in here.
  pub follower_ids: Vec<String>,
  /// False while the whole group is paused.
  pub enabled: bool,
  /// Individual members that are paused. May include the leader, in which case
  /// the gesture still runs on the leader — the user is touching it — but is
  /// not fanned out.
  #[serde(default)]
  pub paused_ids: Vec<String>,
  pub policy: MismatchPolicy,
  pub created_at: String,
}

impl SyncGroup {
  /// Every device in the group, leader first.
  pub fn members(&self) -> Vec<&str> {
    let mut members = vec![self.leader_id.as_str()];
    members.extend(self.follower_ids.iter().map(String::as_str));
    members
  }

  pub fn contains(&self, device_id: &str) -> bool {
    self.leader_id == device_id || self.follower_ids.iter().any(|id| id == device_id)
  }

  pub fn is_paused(&self, device_id: &str) -> bool {
    self.paused_ids.iter().any(|id| id == device_id)
  }
}

/// What a caller asks for when creating or editing a group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSpec {
  pub name: String,
  pub leader_id: String,
  pub follower_ids: Vec<String>,
  #[serde(default)]
  pub policy: MismatchPolicy,
}

/// Check a group's shape before it can be stored.
///
/// Pure, so every refusal can be tested without a store. The duplicate and
/// self-follow checks are not pedantry: a leader listed as its own follower
/// would receive every gesture twice, which turns a tap into a double tap.
pub fn validate_spec(spec: &GroupSpec) -> Result<(Vec<String>, String), StreamError> {
  let name = spec.name.trim().to_string();
  if name.is_empty() {
    return Err(StreamError::sync("A sync group needs a name."));
  }
  if name.chars().count() > MAX_GROUP_NAME_LEN {
    return Err(StreamError::sync(format!(
      "A sync group name can be at most {MAX_GROUP_NAME_LEN} characters."
    )));
  }
  if spec.leader_id.trim().is_empty() {
    return Err(StreamError::sync(
      "A sync group needs a leader: the device you drive.",
    ));
  }

  let mut seen = BTreeSet::new();
  let mut followers = Vec::new();
  for id in &spec.follower_ids {
    let id = id.trim();
    if id.is_empty() {
      continue;
    }
    if id == spec.leader_id.trim() {
      return Err(StreamError::sync(format!(
        "{id} is the leader of this group, so it cannot also follow itself — every gesture would \
         arrive twice."
      )));
    }
    if !seen.insert(id.to_string()) {
      return Err(StreamError::sync(format!(
        "{id} is listed twice in this group; every gesture would arrive twice."
      )));
    }
    followers.push(id.to_string());
  }
  if followers.len() + 1 > MAX_GROUP_MEMBERS {
    return Err(StreamError::sync(format!(
      "A sync group can hold {MAX_GROUP_MEMBERS} devices; this one has {}.",
      followers.len() + 1
    )));
  }
  Ok((followers, name))
}

// ---------------------------------------------------------------------------
// Planning a broadcast
// ---------------------------------------------------------------------------

/// What is known about one device at the moment a gesture is broadcast.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
  pub device_id: String,
  /// The device's screen size, from its most recent frame. `None` when nothing
  /// has measured it — a device that is not being streamed and has never been
  /// tapped.
  pub geometry: Option<Geometry>,
}

/// One device the gesture will actually reach, with its own coordinates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedTarget {
  pub device_id: String,
  /// The points, already in this device's own pixels. Empty for a gesture with
  /// no coordinates, such as a key press.
  pub points: Vec<DevicePoint>,
  /// True when the points had to be rescaled because this device's screen
  /// differs from the leader's.
  pub scaled: bool,
}

/// A device the gesture will not reach, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Skipped {
  pub device_id: String,
  pub reason: String,
}

/// Who gets what.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastPlan {
  /// The leader, first, always present: the user is touching it, and it is
  /// driven even when the fanout is paused.
  pub leader: PlannedTarget,
  pub followers: Vec<PlannedTarget>,
  pub skipped: Vec<Skipped>,
}

/// Work out where a gesture lands on every device in a group.
///
/// Pure: it takes the group, the leader's points and what is known about each
/// member's screen, and answers with coordinates. No device is touched here, so
/// the whole policy — scaling, refusal, pausing, unknown geometry — is testable
/// without an emulator.
///
/// `points` is empty for a gesture that has no coordinates. The mismatch policy
/// is then not applied at all, because there is nothing to mismatch: a group of
/// differently-sized devices can still be sent HOME together.
pub fn plan_broadcast(
  group: &SyncGroup,
  points: &[DevicePoint],
  leader_geometry: Option<Geometry>,
  followers: &[Member],
) -> Result<BroadcastPlan, StreamError> {
  let leader = PlannedTarget {
    device_id: group.leader_id.clone(),
    points: points.to_vec(),
    scaled: false,
  };

  if !group.enabled {
    return Ok(BroadcastPlan {
      leader,
      followers: Vec::new(),
      skipped: followers
        .iter()
        .map(|member| Skipped {
          device_id: member.device_id.clone(),
          reason: format!("{} is paused.", group.name),
        })
        .collect(),
    });
  }

  let needs_coordinates = !points.is_empty();
  let leader_geometry = match (needs_coordinates, leader_geometry) {
    (false, geometry) => geometry,
    (true, Some(geometry)) if geometry.is_usable() => Some(geometry),
    (true, _) => {
      return Err(StreamError::UnknownGeometry {
        device_id: group.leader_id.clone(),
      });
    }
  };

  if needs_coordinates && group.policy == MismatchPolicy::RequireIdentical {
    refuse_if_any_mismatch(group, leader_geometry, followers)?;
  }

  let mut planned = Vec::new();
  let mut skipped = Vec::new();
  for member in followers {
    if group.is_paused(&member.device_id) {
      skipped.push(Skipped {
        device_id: member.device_id.clone(),
        reason: "This device is paused in the group.".to_string(),
      });
      continue;
    }
    if !needs_coordinates {
      planned.push(PlannedTarget {
        device_id: member.device_id.clone(),
        points: Vec::new(),
        scaled: false,
      });
      continue;
    }
    let leader_size = leader_geometry.unwrap_or(Geometry::new(0, 0));
    match member.geometry {
      Some(size) if size.is_usable() => {
        let scaled = size != leader_size;
        planned.push(PlannedTarget {
          device_id: member.device_id.clone(),
          points: points
            .iter()
            .map(|point| {
              if scaled {
                denormalize(normalize(*point, leader_size), size)
              } else {
                *point
              }
            })
            .collect(),
          scaled,
        });
      }
      _ => skipped.push(Skipped {
        device_id: member.device_id.clone(),
        reason: "Its screen size is not known yet, so a tap cannot be placed on it. Start its \
                 stream and try again."
          .to_string(),
      }),
    }
  }

  Ok(BroadcastPlan {
    leader,
    followers: planned,
    skipped,
  })
}

/// The refusal: name every device that does not match, and its actual size,
/// so the user can see what to fix.
fn refuse_if_any_mismatch(
  group: &SyncGroup,
  leader_geometry: Option<Geometry>,
  followers: &[Member],
) -> Result<(), StreamError> {
  let leader_size = leader_geometry.ok_or_else(|| StreamError::UnknownGeometry {
    device_id: group.leader_id.clone(),
  })?;
  let mismatched: Vec<String> = followers
    .iter()
    .filter(|member| !group.is_paused(&member.device_id))
    .filter_map(|member| match member.geometry {
      Some(size) if size == leader_size => None,
      Some(size) => Some(format!("{} is {size}", member.device_id)),
      None => Some(format!("{} has no known size", member.device_id)),
    })
    .collect();
  if mismatched.is_empty() {
    return Ok(());
  }
  Err(StreamError::sync(format!(
    "{} is set to require matching screens, and {} of them do not match. The leader {} is {}, but \
     {}. Either switch the group to scale coordinates for each device, or remove the ones that do \
     not match.",
    group.name,
    mismatched.len(),
    group.leader_id,
    leader_size,
    mismatched.join(", ")
  )))
}

// ---------------------------------------------------------------------------
// The store
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Inner {
  groups: BTreeMap<String, SyncGroup>,
  path: Option<PathBuf>,
}

/// Every sync group, persisted beside the device catalog.
///
/// Persisted rather than kept for the session, because a twenty-device group is
/// real work to build and losing it on every restart would make the feature not
/// worth using. The file is a few kilobytes and is written through
/// [`crate::store::atomic_json`], so a crash mid-write cannot leave half a
/// group behind.
#[derive(Default)]
pub struct SyncGroups {
  inner: Mutex<Inner>,
}

impl SyncGroups {
  /// Point the store at its file and load what is there.
  ///
  /// Called once, by the command layer, with the devices directory. Calling it
  /// again with the same path is a no-op; with a different path it reloads,
  /// which is what a test wants.
  pub fn attach(&self, path: PathBuf) -> Option<String> {
    let mut inner = self.lock();
    if inner.path.as_ref() == Some(&path) {
      return None;
    }
    let load: atomic_json::Load<BTreeMap<String, SyncGroup>> =
      atomic_json::load_json(&path, &atomic_json::now_stamp());
    let (loaded, warning) = load.into_parts();
    inner.groups = loaded.unwrap_or_default();
    inner.path = Some(path);
    warning.map(|w| format!("sync-groups.json {w}"))
  }

  pub fn list(&self) -> Vec<SyncGroup> {
    self.lock().groups.values().cloned().collect()
  }

  pub fn get(&self, id: &str) -> Option<SyncGroup> {
    self.lock().groups.get(id).cloned()
  }

  pub fn create(&self, spec: &GroupSpec, now: String) -> Result<SyncGroup, StreamError> {
    let (follower_ids, name) = validate_spec(spec)?;
    let group = SyncGroup {
      id: uuid::Uuid::new_v4().to_string(),
      name,
      leader_id: spec.leader_id.trim().to_string(),
      follower_ids,
      enabled: true,
      paused_ids: Vec::new(),
      policy: spec.policy,
      created_at: now,
    };
    let mut inner = self.lock();
    inner.groups.insert(group.id.clone(), group.clone());
    persist(&inner)?;
    Ok(group)
  }

  /// Replace a group's membership and policy, keeping its id and its pauses
  /// for members that are still in it.
  pub fn update(&self, id: &str, spec: &GroupSpec) -> Result<SyncGroup, StreamError> {
    let (follower_ids, name) = validate_spec(spec)?;
    let mut inner = self.lock();
    let existing = inner
      .groups
      .get(id)
      .cloned()
      .ok_or_else(|| unknown_group(id))?;
    let leader_id = spec.leader_id.trim().to_string();
    let updated = SyncGroup {
      id: existing.id,
      name,
      // A device that has been detached must not stay paused in the record: it
      // is no longer in the group, and its stale pause would silently suppress
      // it if it were ever added back.
      paused_ids: existing
        .paused_ids
        .into_iter()
        .filter(|paused| *paused == leader_id || follower_ids.contains(paused))
        .collect(),
      leader_id,
      follower_ids,
      enabled: existing.enabled,
      policy: spec.policy,
      created_at: existing.created_at,
    };
    inner.groups.insert(id.to_string(), updated.clone());
    persist(&inner)?;
    Ok(updated)
  }

  pub fn delete(&self, id: &str) -> Result<(), StreamError> {
    let mut inner = self.lock();
    if inner.groups.remove(id).is_none() {
      return Err(unknown_group(id));
    }
    persist(&inner)
  }

  /// Pause or resume a whole group, or one device inside it.
  pub fn set_enabled(
    &self,
    id: &str,
    enabled: bool,
    device_id: Option<&str>,
  ) -> Result<SyncGroup, StreamError> {
    let mut inner = self.lock();
    let group = inner.groups.get_mut(id).ok_or_else(|| unknown_group(id))?;
    match device_id {
      None => group.enabled = enabled,
      Some(device_id) => {
        if !group.contains(device_id) {
          return Err(StreamError::sync(format!(
            "{device_id} is not in {}, so it cannot be paused there.",
            group.name
          )));
        }
        group.paused_ids.retain(|paused| paused != device_id);
        if !enabled {
          group.paused_ids.push(device_id.to_string());
        }
      }
    }
    let updated = group.clone();
    persist(&inner)?;
    Ok(updated)
  }

  /// Drop every reference to a device this fleet no longer has.
  ///
  /// Deleting a device is not something this module can hook, and a group left
  /// pointing at a deleted one is worse than useless: a group whose **leader**
  /// is gone can never be driven again, and a stale follower id would be
  /// broadcast to forever and reported as a failure on every gesture. So the
  /// group list heals itself against the live catalog whenever it is read.
  ///
  /// Returns how many groups changed, so the caller can log a real number
  /// rather than guess.
  pub fn retain_devices(&self, known: &BTreeSet<String>) -> Result<usize, StreamError> {
    let mut inner = self.lock();
    let before = inner.groups.len();
    inner
      .groups
      .retain(|_, group| known.contains(&group.leader_id));
    let mut touched = before - inner.groups.len();
    for group in inner.groups.values_mut() {
      let had = group.members().len() + group.paused_ids.len();
      group.follower_ids.retain(|id| known.contains(id));
      group.paused_ids.retain(|id| known.contains(id));
      if group.members().len() + group.paused_ids.len() != had {
        touched += 1;
      }
    }
    if touched > 0 {
      persist(&inner)?;
    }
    Ok(touched)
  }

  fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
    self.inner.lock().unwrap_or_else(|e| e.into_inner())
  }
}

fn persist(inner: &Inner) -> Result<(), StreamError> {
  let Some(path) = inner.path.as_ref() else {
    // No file yet: the store is being used before `attach`, which is what a
    // pure test does. Keeping the groups in memory is the right answer.
    return Ok(());
  };
  atomic_json::write_json(path, &inner.groups)
    .map_err(|e| StreamError::sync(format!("The sync groups could not be saved: {e}")))
}

fn unknown_group(id: &str) -> StreamError {
  StreamError::sync(format!(
    "There is no sync group called {id:?}; it may have been deleted."
  ))
}

/// The process-wide sync group store.
pub fn groups() -> &'static SyncGroups {
  static GROUPS: OnceLock<SyncGroups> = OnceLock::new();
  GROUPS.get_or_init(SyncGroups::default)
}

#[cfg(test)]
mod tests {
  use super::*;
  use tempfile::TempDir;

  const BIG: Geometry = Geometry {
    width: 1080,
    height: 2424,
  };
  const SMALL: Geometry = Geometry {
    width: 720,
    height: 1600,
  };

  fn group(policy: MismatchPolicy, followers: &[&str]) -> SyncGroup {
    SyncGroup {
      id: "g1".to_string(),
      name: "Wave 1".to_string(),
      leader_id: "lead".to_string(),
      follower_ids: followers.iter().map(|id| (*id).to_string()).collect(),
      enabled: true,
      paused_ids: Vec::new(),
      policy,
      created_at: "2026-01-01T00:00:00Z".to_string(),
    }
  }

  fn member(id: &str, geometry: Option<Geometry>) -> Member {
    Member {
      device_id: id.to_string(),
      geometry,
    }
  }

  fn spec(name: &str, leader: &str, followers: &[&str]) -> GroupSpec {
    GroupSpec {
      name: name.to_string(),
      leader_id: leader.to_string(),
      follower_ids: followers.iter().map(|id| (*id).to_string()).collect(),
      policy: MismatchPolicy::ScaleToEachDevice,
    }
  }

  // -- validation ---------------------------------------------------------

  #[test]
  fn a_well_formed_group_validates() {
    let (followers, name) = validate_spec(&spec("  Wave 1  ", "lead", &["a", "b"])).expect("valid");
    assert_eq!(name, "Wave 1", "the name is trimmed");
    assert_eq!(followers, vec!["a".to_string(), "b".to_string()]);
  }

  /// A leader listed as its own follower would receive every gesture twice,
  /// which turns a tap into a double tap.
  #[test]
  fn a_leader_cannot_follow_itself() {
    let error = validate_spec(&spec("Wave", "lead", &["a", "lead"])).expect_err("self follow");
    let message = error.to_string();
    assert!(message.contains("lead"), "{message}");
    assert!(message.contains("twice"), "{message}");
  }

  #[test]
  fn a_duplicated_follower_is_refused_for_the_same_reason() {
    let error = validate_spec(&spec("Wave", "lead", &["a", "a"])).expect_err("duplicate");
    assert!(error.to_string().contains("twice"), "{error}");
  }

  #[test]
  fn a_group_needs_a_name_and_a_leader() {
    assert!(
      validate_spec(&spec("   ", "lead", &["a"]))
        .expect_err("no name")
        .to_string()
        .contains("needs a name")
    );
    assert!(
      validate_spec(&spec("Wave", "  ", &["a"]))
        .expect_err("no leader")
        .to_string()
        .contains("needs a leader")
    );
  }

  #[test]
  fn a_group_of_one_is_allowed_because_followers_can_be_added_later() {
    let (followers, _) = validate_spec(&spec("Solo", "lead", &[])).expect("valid");
    assert!(followers.is_empty());
  }

  #[test]
  fn empty_follower_ids_are_dropped_rather_than_stored() {
    let (followers, _) =
      validate_spec(&spec("Wave", "lead", &["a", "", "  ", "b"])).expect("valid");
    assert_eq!(followers, vec!["a".to_string(), "b".to_string()]);
  }

  #[test]
  fn an_absurd_group_is_refused_with_both_numbers() {
    let ids: Vec<String> = (0..MAX_GROUP_MEMBERS + 5)
      .map(|i| format!("d{i}"))
      .collect();
    let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
    let error = validate_spec(&spec("Wave", "lead", &refs)).expect_err("too many");
    assert!(error.to_string().contains(&MAX_GROUP_MEMBERS.to_string()));
    let long = "n".repeat(MAX_GROUP_NAME_LEN + 1);
    assert!(validate_spec(&spec(&long, "lead", &[])).is_err());
  }

  // -- planning -----------------------------------------------------------

  #[test]
  fn identical_screens_need_no_scaling_at_all() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::ScaleToEachDevice, &["a", "b"]),
      &[DevicePoint::new(789, 667)],
      Some(BIG),
      &[member("a", Some(BIG)), member("b", Some(BIG))],
    )
    .expect("planned");
    assert_eq!(plan.followers.len(), 2);
    for target in &plan.followers {
      assert!(!target.scaled);
      assert_eq!(target.points, vec![DevicePoint::new(789, 667)]);
    }
    assert!(plan.skipped.is_empty());
    assert_eq!(plan.leader.points, vec![DevicePoint::new(789, 667)]);
  }

  #[test]
  fn a_smaller_follower_gets_the_same_place_not_the_same_pixel() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::ScaleToEachDevice, &["small"]),
      &[DevicePoint::new(540, 1212)],
      Some(BIG),
      &[member("small", Some(SMALL))],
    )
    .expect("planned");
    let target = &plan.followers[0];
    assert!(target.scaled);
    // Dead centre stays dead centre.
    assert_eq!(target.points, vec![DevicePoint::new(360, 800)]);
  }

  /// The corner is where a naive copy breaks: `(1079, 2423)` is off the screen
  /// of a 720x1600 device, and the emulator does not clamp for us.
  #[test]
  fn the_far_corner_scales_onto_the_followers_own_last_pixel() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::ScaleToEachDevice, &["small"]),
      &[DevicePoint::new(1079, 2423), DevicePoint::new(0, 0)],
      Some(BIG),
      &[member("small", Some(SMALL))],
    )
    .expect("planned");
    let points = &plan.followers[0].points;
    assert_eq!(points[0], DevicePoint::new(719, 1599));
    assert_eq!(points[1], DevicePoint::new(0, 0));
  }

  /// A swipe is two points and both must be rescaled the same way.
  #[test]
  fn every_point_of_a_gesture_is_scaled() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::ScaleToEachDevice, &["small"]),
      &[DevicePoint::new(540, 1818), DevicePoint::new(540, 606)],
      Some(BIG),
      &[member("small", Some(SMALL))],
    )
    .expect("planned");
    let points = &plan.followers[0].points;
    assert_eq!(points.len(), 2);
    assert_eq!(points[0].x, 360);
    assert_eq!(points[1].x, 360);
    assert!(points[0].y > points[1].y, "the direction must survive");
  }

  /// The refusal names every device that does not match and what it actually
  /// is.
  #[test]
  fn require_identical_refuses_and_names_every_mismatch() {
    let error = plan_broadcast(
      &group(
        MismatchPolicy::RequireIdentical,
        &["ok", "small", "unknown"],
      ),
      &[DevicePoint::new(10, 10)],
      Some(BIG),
      &[
        member("ok", Some(BIG)),
        member("small", Some(SMALL)),
        member("unknown", None),
      ],
    )
    .expect_err("mismatched");
    let message = error.to_string();
    assert!(message.contains("small is 720x1600"), "{message}");
    assert!(message.contains("unknown has no known size"), "{message}");
    assert!(message.contains("lead"), "{message}");
    assert!(message.contains("1080x2424"), "{message}");
    assert!(message.contains("scale coordinates"), "{message}");
    assert!(
      !message.contains("ok is"),
      "a matching device must not be listed: {message}"
    );
  }

  #[test]
  fn require_identical_allows_a_group_that_really_does_match() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::RequireIdentical, &["a", "b"]),
      &[DevicePoint::new(10, 10)],
      Some(BIG),
      &[member("a", Some(BIG)), member("b", Some(BIG))],
    )
    .expect("planned");
    assert_eq!(plan.followers.len(), 2);
    assert!(plan.followers.iter().all(|t| !t.scaled));
  }

  /// The insight worth keeping: a key press has no pixels, so a resolution
  /// mismatch cannot affect it and must not block it.
  #[test]
  fn a_gesture_with_no_coordinates_ignores_the_mismatch_policy() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::RequireIdentical, &["small", "unknown"]),
      &[],
      None,
      &[member("small", Some(SMALL)), member("unknown", None)],
    )
    .expect("a key press needs no geometry at all");
    assert_eq!(plan.followers.len(), 2);
    assert!(plan.followers.iter().all(|t| t.points.is_empty()));
    assert!(plan.skipped.is_empty());
  }

  #[test]
  fn a_follower_with_no_known_screen_is_skipped_with_a_reason_not_dropped() {
    let plan = plan_broadcast(
      &group(MismatchPolicy::ScaleToEachDevice, &["known", "unknown"]),
      &[DevicePoint::new(10, 10)],
      Some(BIG),
      &[member("known", Some(BIG)), member("unknown", None)],
    )
    .expect("planned");
    assert_eq!(plan.followers.len(), 1);
    assert_eq!(plan.skipped.len(), 1);
    assert_eq!(plan.skipped[0].device_id, "unknown");
    assert!(plan.skipped[0].reason.contains("Start its stream"));
  }

  #[test]
  fn a_leader_with_no_known_screen_cannot_place_a_tap_anywhere() {
    let error = plan_broadcast(
      &group(MismatchPolicy::ScaleToEachDevice, &["a"]),
      &[DevicePoint::new(10, 10)],
      None,
      &[member("a", Some(BIG))],
    )
    .expect_err("no leader geometry");
    assert!(
      matches!(error, StreamError::UnknownGeometry { .. }),
      "{error:?}"
    );
    assert!(error.to_string().contains("lead"));
  }

  /// A paused group still drives the device the user is touching. Anything
  /// else would make the tile stop responding, which reads as broken.
  #[test]
  fn a_paused_group_still_drives_its_leader() {
    let mut paused = group(MismatchPolicy::ScaleToEachDevice, &["a", "b"]);
    paused.enabled = false;
    let plan = plan_broadcast(
      &paused,
      &[DevicePoint::new(10, 10)],
      Some(BIG),
      &[member("a", Some(BIG)), member("b", Some(BIG))],
    )
    .expect("planned");
    assert_eq!(plan.leader.points, vec![DevicePoint::new(10, 10)]);
    assert!(plan.followers.is_empty());
    assert_eq!(plan.skipped.len(), 2);
    assert!(plan.skipped[0].reason.contains("Wave 1"));
  }

  #[test]
  fn one_paused_member_is_skipped_while_the_rest_carry_on() {
    let mut partly = group(MismatchPolicy::ScaleToEachDevice, &["a", "b"]);
    partly.paused_ids = vec!["b".to_string()];
    let plan = plan_broadcast(
      &partly,
      &[DevicePoint::new(10, 10)],
      Some(BIG),
      &[member("a", Some(BIG)), member("b", Some(BIG))],
    )
    .expect("planned");
    assert_eq!(plan.followers.len(), 1);
    assert_eq!(plan.followers[0].device_id, "a");
    assert_eq!(plan.skipped[0].device_id, "b");
    assert!(plan.skipped[0].reason.contains("paused"));
  }

  /// A paused device is out of the group for policy purposes too: it should
  /// not be able to block everyone else by having the wrong screen.
  #[test]
  fn a_paused_mismatched_device_does_not_block_the_rest() {
    let mut partly = group(MismatchPolicy::RequireIdentical, &["a", "odd"]);
    partly.paused_ids = vec!["odd".to_string()];
    let plan = plan_broadcast(
      &partly,
      &[DevicePoint::new(10, 10)],
      Some(BIG),
      &[member("a", Some(BIG)), member("odd", Some(SMALL))],
    )
    .expect("the paused odd one out must not veto the group");
    assert_eq!(plan.followers.len(), 1);
    assert_eq!(plan.skipped.len(), 1);
  }

  #[test]
  fn group_membership_answers_what_the_ui_asks() {
    let g = group(MismatchPolicy::ScaleToEachDevice, &["a", "b"]);
    assert_eq!(g.members(), vec!["lead", "a", "b"]);
    assert!(g.contains("lead"));
    assert!(g.contains("b"));
    assert!(!g.contains("nobody"));
    assert!(!g.is_paused("a"));
  }

  // -- the store ----------------------------------------------------------

  fn store_in(dir: &TempDir) -> SyncGroups {
    let store = SyncGroups::default();
    assert_eq!(store.attach(dir.path().join("sync-groups.json")), None);
    store
  }

  #[test]
  fn a_group_survives_a_restart() {
    let dir = TempDir::new().expect("tempdir");
    let created = {
      let store = store_in(&dir);
      store
        .create(&spec("Wave 1", "lead", &["a"]), "now".to_string())
        .expect("created")
    };
    // A second store over the same file is what the next launch sees.
    let reopened = store_in(&dir);
    let loaded = reopened.get(&created.id).expect("still there");
    assert_eq!(loaded, created);
    assert_eq!(reopened.list().len(), 1);
  }

  #[test]
  fn updating_keeps_the_id_and_the_creation_time() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    let created = store
      .create(&spec("Wave 1", "lead", &["a"]), "then".to_string())
      .expect("created");
    let updated = store
      .update(
        &created.id,
        &GroupSpec {
          name: "Wave 2".to_string(),
          leader_id: "lead".to_string(),
          follower_ids: vec!["a".to_string(), "b".to_string()],
          policy: MismatchPolicy::RequireIdentical,
        },
      )
      .expect("updated");
    assert_eq!(updated.id, created.id);
    assert_eq!(updated.created_at, "then");
    assert_eq!(updated.name, "Wave 2");
    assert_eq!(updated.policy, MismatchPolicy::RequireIdentical);
    assert_eq!(updated.follower_ids, vec!["a".to_string(), "b".to_string()]);
  }

  /// Detaching a device must clear its pause too, or adding it back later
  /// would silently do nothing.
  #[test]
  fn detaching_a_device_clears_its_pause() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    let created = store
      .create(&spec("Wave", "lead", &["a", "b"]), "now".to_string())
      .expect("created");
    store
      .set_enabled(&created.id, false, Some("b"))
      .expect("paused b");
    assert_eq!(
      store.get(&created.id).expect("group").paused_ids,
      vec!["b".to_string()]
    );

    let detached = store
      .update(&created.id, &spec("Wave", "lead", &["a"]))
      .expect("detached b");
    assert!(detached.paused_ids.is_empty());
    assert_eq!(detached.follower_ids, vec!["a".to_string()]);
  }

  #[test]
  fn pausing_a_whole_group_and_one_device_are_different_things() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    let created = store
      .create(&spec("Wave", "lead", &["a", "b"]), "now".to_string())
      .expect("created");

    let paused = store.set_enabled(&created.id, false, None).expect("paused");
    assert!(!paused.enabled);
    assert!(paused.paused_ids.is_empty());

    let resumed = store.set_enabled(&created.id, true, None).expect("resumed");
    assert!(resumed.enabled);

    let one = store
      .set_enabled(&created.id, false, Some("a"))
      .expect("paused a");
    assert!(one.enabled, "the group is still on");
    assert_eq!(one.paused_ids, vec!["a".to_string()]);

    // Pausing the same device twice must not list it twice.
    let again = store
      .set_enabled(&created.id, false, Some("a"))
      .expect("paused a again");
    assert_eq!(again.paused_ids, vec!["a".to_string()]);
  }

  #[test]
  fn pausing_a_device_that_is_not_in_the_group_is_refused() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    let created = store
      .create(&spec("Wave", "lead", &["a"]), "now".to_string())
      .expect("created");
    let error = store
      .set_enabled(&created.id, false, Some("stranger"))
      .expect_err("not a member");
    assert!(error.to_string().contains("stranger"), "{error}");
    assert!(error.to_string().contains("Wave"), "{error}");
  }

  #[test]
  fn an_unknown_group_is_refused_the_same_way_everywhere() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    for error in [
      store.delete("nope").expect_err("delete"),
      store
        .update("nope", &spec("Wave", "lead", &[]))
        .expect_err("update"),
      store.set_enabled("nope", true, None).expect_err("enable"),
    ] {
      assert!(error.to_string().contains("no sync group"), "{error}");
    }
    assert_eq!(store.get("nope"), None);
  }

  #[test]
  fn deleting_removes_it_from_disk_too() {
    let dir = TempDir::new().expect("tempdir");
    let created = {
      let store = store_in(&dir);
      let created = store
        .create(&spec("Wave", "lead", &["a"]), "now".to_string())
        .expect("created");
      store.delete(&created.id).expect("deleted");
      assert!(store.list().is_empty());
      created
    };
    let reopened = store_in(&dir);
    assert_eq!(reopened.get(&created.id), None);
  }

  /// Deleting a device must not leave a group pointing at it forever.
  #[test]
  fn pruning_drops_deleted_devices_and_deletes_the_groups_they_led() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    let led = store
      .create(&spec("Led by doomed", "doomed", &["a"]), "now".to_string())
      .expect("created");
    let follows = store
      .create(
        &spec("Follows doomed", "lead", &["doomed", "a"]),
        "now".to_string(),
      )
      .expect("created");
    store
      .set_enabled(&follows.id, false, Some("doomed"))
      .expect("paused");

    let alive: BTreeSet<String> = ["lead", "a"].iter().map(|id| (*id).to_string()).collect();
    assert_eq!(store.retain_devices(&alive).expect("pruned"), 2);

    assert_eq!(
      store.get(&led.id),
      None,
      "a group with no leader is useless"
    );
    let survivor = store.get(&follows.id).expect("still there");
    assert_eq!(survivor.follower_ids, vec!["a".to_string()]);
    assert!(
      survivor.paused_ids.is_empty(),
      "a pause on a deleted device must go with it"
    );
    // Idempotent: nothing left to prune is not a change.
    assert_eq!(store.retain_devices(&alive).expect("again"), 0);
  }

  /// Pruning must not touch a group whose devices all still exist.
  #[test]
  fn pruning_leaves_a_healthy_group_exactly_as_it_was() {
    let dir = TempDir::new().expect("tempdir");
    let store = store_in(&dir);
    let created = store
      .create(&spec("Wave", "lead", &["a", "b"]), "now".to_string())
      .expect("created");
    let alive: BTreeSet<String> = ["lead", "a", "b"]
      .iter()
      .map(|id| (*id).to_string())
      .collect();
    assert_eq!(store.retain_devices(&alive).expect("pruned"), 0);
    assert_eq!(store.get(&created.id), Some(created));
  }

  #[test]
  fn a_store_with_no_file_still_works_for_a_test_or_a_first_run() {
    let store = SyncGroups::default();
    let created = store
      .create(&spec("Wave", "lead", &["a"]), "now".to_string())
      .expect("created in memory");
    assert_eq!(store.get(&created.id), Some(created));
    assert_eq!(store.list().len(), 1);
  }

  #[test]
  fn attaching_twice_to_the_same_path_does_not_reload() {
    let dir = TempDir::new().expect("tempdir");
    let store = SyncGroups::default();
    let path = dir.path().join("sync-groups.json");
    store.attach(path.clone());
    store
      .create(&spec("Wave", "lead", &[]), "now".to_string())
      .expect("created");
    assert_eq!(store.attach(path), None);
    assert_eq!(
      store.list().len(),
      1,
      "re-attaching must not drop the live state"
    );
  }

  // -- the shapes the frontend sees ---------------------------------------

  #[test]
  fn a_group_round_trips_through_json_as_camel_case() {
    let g = group(MismatchPolicy::RequireIdentical, &["a"]);
    let json = serde_json::to_value(&g).expect("encode");
    assert_eq!(json["leaderId"], "lead");
    assert_eq!(json["followerIds"][0], "a");
    assert_eq!(json["policy"], "requireIdentical");
    assert_eq!(json["pausedIds"].as_array().expect("array").len(), 0);
    let back: SyncGroup = serde_json::from_value(json).expect("decode");
    assert_eq!(back, g);
  }

  /// Records written before `paused_ids` existed must still load.
  #[test]
  fn a_group_without_paused_ids_still_loads() {
    let json = r#"{
      "id": "g1", "name": "Wave", "leaderId": "lead", "followerIds": ["a"],
      "enabled": true, "policy": "scaleToEachDevice", "createdAt": "now"
    }"#;
    let group: SyncGroup = serde_json::from_str(json).expect("decode");
    assert!(group.paused_ids.is_empty());
  }

  #[test]
  fn the_policy_spellings_the_frontend_sends_are_accepted() {
    assert_eq!(
      serde_json::from_str::<MismatchPolicy>("\"scaleToEachDevice\"").expect("decode"),
      MismatchPolicy::ScaleToEachDevice
    );
    assert_eq!(
      serde_json::from_str::<MismatchPolicy>("\"requireIdentical\"").expect("decode"),
      MismatchPolicy::RequireIdentical
    );
    assert_eq!(MismatchPolicy::default(), MismatchPolicy::ScaleToEachDevice);
  }

  #[test]
  fn a_plan_serialises_with_everything_the_ui_has_to_show() {
    let plan = plan_broadcast(
      &{
        let mut g = group(MismatchPolicy::ScaleToEachDevice, &["a", "paused"]);
        g.paused_ids = vec!["paused".to_string()];
        g
      },
      &[DevicePoint::new(10, 20)],
      Some(BIG),
      &[member("a", Some(SMALL)), member("paused", Some(BIG))],
    )
    .expect("planned");
    let json = serde_json::to_value(&plan).expect("encode");
    assert_eq!(json["leader"]["deviceId"], "lead");
    assert_eq!(json["followers"][0]["scaled"], true);
    // (10 + 0.5) / 1080 * 720 = 7.0 exactly, and the floor of that is 7.
    assert_eq!(json["followers"][0]["points"][0]["x"], 7);
    assert_eq!(json["skipped"][0]["deviceId"], "paused");
  }
}
