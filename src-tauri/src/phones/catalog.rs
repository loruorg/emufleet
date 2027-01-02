//! The models that a phone can be: one JSON file for each, in `catalog/`.
//!
//! A file holds facts that the maker published, most of them from the files of
//! one build of Android 14. `sources` names where they come from. `device` is
//! the part of the phone that is the same for each one of this model.

use super::values::{Object, set};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Bytes of a GB as makers of storage count them, and of memory.
const GB: u64 = 1_000_000_000;
const GIB: u64 = 1 << 30;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
  /// Such as `google-pixel-8`. It never changes.
  pub id: String,
  /// For people.
  pub maker: String,
  pub name: String,
  pub year: u16,
  pub kind: Kind,
  pub diagonal: f64,
  pub processor: String,
  pub variants: Vec<Variant>,
  pub front: Front,
  /// Places for a SIM card. 0 for a tablet without a modem.
  pub slots: u32,
  /// The newest Wi-Fi standard that it has.
  pub wifi: String,
  pub serial: SerialForm,
  /// Which entry of `makers.json` has its address prefixes.
  pub prefixes: String,
  /// Type codes of IMEIs, 8 digits.
  pub imei_types: Vec<String>,
  /// Bytes of memory that the system keeps to itself.
  pub reserved_ram: u64,
  pub sources: Vec<String>,
  pub device: Object,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
  Phone,
  Tablet,
  Foldable,
}

/// In GB, as the maker sells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Variant {
  pub ram: u64,
  pub storage: u64,
}

/// How a maker writes its serial numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SerialForm {
  Google,
  Samsung,
  /// 8 hex digits, as phones with a Qualcomm processor have.
  Hex,
  /// 16 letters and digits, as phones with a MediaTek processor have.
  #[serde(rename = "letters_16")]
  Letters16,
  Motorola,
  Sony,
}

/// The front in millimeters, for a drawing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Front {
  pub width: f64,
  pub height: f64,
  pub corner: f64,
  pub screen: Area,
  pub camera: Option<Hole>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Area {
  pub x: f64,
  pub y: f64,
  pub width: f64,
  pub height: f64,
  pub corner: f64,
}

/// The front camera, by its middle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hole {
  pub shape: Shape,
  pub x: f64,
  pub y: f64,
  pub width: f64,
  pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
  Hole,
  Pill,
  Drop,
}

/// A model as a picker shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Card {
  pub id: &'static str,
  pub maker: &'static str,
  pub name: &'static str,
  pub year: u16,
  pub kind: Kind,
  pub front: &'static Front,
  pub diagonal: f64,
  pub processor: &'static str,
  pub variants: &'static [Variant],
  pub build: &'static str,
  pub sources: &'static [String],
}

/// Address prefixes of each maker, from the public register of the IEEE.
static PREFIXES: LazyLock<BTreeMap<String, Vec<String>>> =
  LazyLock::new(|| serde_json::from_str(include_str!("makers.json")).expect("the table of makers"));

static ALL: LazyLock<Vec<Model>> = LazyLock::new(|| {
  let read = |(name, text): &(&str, &str)| {
    serde_json::from_str(text).unwrap_or_else(|error| panic!("catalog/{name}.json: {error}"))
  };
  FILES.iter().map(read).collect()
});

include!("catalog/index.rs");

impl Model {
  #[cfg(test)]
  pub fn all() -> &'static [Self] {
    &ALL
  }

  pub fn find(id: &str) -> Option<&'static Self> {
    ALL.iter().find(|model| model.id == id)
  }

  /// The model of the phone that is there from the start.
  pub fn first() -> &'static Self {
    Self::find(FIRST).unwrap_or(&ALL[0])
  }

  /// A model that also runs apps with machine code for 32 bits only.
  pub fn for_old_apps() -> &'static Self {
    Self::find(FOR_OLD_APPS).unwrap_or(&ALL[0])
  }

  pub fn prefixes(&self) -> &'static [String] {
    PREFIXES.get(&self.prefixes).map_or(&[], Vec::as_slice)
  }

  pub fn full_name(&self) -> String {
    format!("{} {}", self.maker, self.name)
  }

  pub fn cards() -> Vec<Card> {
    let card = |model: &'static Self| Card {
      id: &model.id,
      maker: &model.maker,
      name: &model.name,
      year: model.year,
      kind: model.kind,
      front: &model.front,
      diagonal: model.diagonal,
      processor: &model.processor,
      variants: &model.variants,
      build: model.device["build"]["id"].as_str().unwrap_or_default(),
      sources: &model.sources,
    };
    ALL.iter().map(card).collect()
  }

  /// The values of each phone of this model with this memory.
  pub fn device(&self, variant: Variant) -> Object {
    let mut device = self.device.clone();
    set(
      &mut device,
      "memory.total_bytes",
      json!(self.ram_bytes(variant)),
    );
    set(
      &mut device,
      "memory.storage_total_bytes",
      json!(Self::storage_bytes(variant)),
    );
    device
  }

  /// What Android shows of the memory.
  pub fn ram_bytes(&self, variant: Variant) -> u64 {
    (variant.ram * GIB).saturating_sub(self.reserved_ram)
  }

  /// The part of the storage that is for apps and files.
  pub fn storage_bytes(variant: Variant) -> u64 {
    // The system and its copy for updates take about 12 GB.
    (variant.storage * GB).saturating_sub(12 * GB) / 4096 * 4096
  }
}

/// The model of a phone that nobody chose: the newest Pixel with Android 14.
const FIRST: &str = "google-pixel-9";
/// The processors of the newest Pixels have no 32 bits. This one has.
const FOR_OLD_APPS: &str = "google-pixel-6";
