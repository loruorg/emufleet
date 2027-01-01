//! `android:label` of `<application>`, and what `<manifest>` says about the
//! package, in a binary `AndroidManifest.xml`.
//!
//! The file is one XML chunk holding a string pool, a resource map (the
//! attribute id of each attribute name, by pool index) and one chunk for each
//! element start and end. The attribute is found by its id, `0x01010001`,
//! so a manifest whose attribute names were stripped still works.

use super::chunk::{self, Pool, children, chunk_at, u8_at, u16_at, u32_at};

const XML: u16 = 0x0003;
const RESOURCE_MAP: u16 = 0x0180;
const START_ELEMENT: u16 = 0x0102;

/// An attribute: its resource id and its name. Attributes without a
/// namespace have the id 0, and are known by the name alone.
type Attribute = (u32, &'static str);

const LABEL: Attribute = (0x0101_0001, "label");
const VERSION_CODE: Attribute = (0x0101_021b, "versionCode");
const VERSION_NAME: Attribute = (0x0101_021c, "versionName");
const VERSION_CODE_MAJOR: Attribute = (0x0101_0576, "versionCodeMajor");
const PACKAGE: Attribute = (0, "package");
const SPLIT: Attribute = (0, "split");

const TYPE_REFERENCE: u8 = 0x01;
const TYPE_STRING: u8 = 0x03;
/// Decimal and hexadecimal whole numbers.
const TYPE_NUMBERS: std::ops::RangeInclusive<u8> = 0x10..=0x11;

/// What a text attribute holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
  /// The text itself.
  Text(String),
  /// A resource id, to look up in `resources.arsc`.
  Reference(u32),
}

/// What `<manifest>` says about the APK.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
  pub package: String,
  /// The name of a split APK. `None` for a base.
  pub split: Option<String>,
  /// The long version code: the major part is above the lower 32 bits.
  pub version_code: i64,
  pub version_name: Option<Label>,
}

/// The package that a manifest names, or `None` when it cannot be read. Pure.
pub fn identity(bytes: &[u8]) -> Option<Identity> {
  let element = Element::find(bytes, "manifest")?;
  let number = |attribute| element.number(attribute).unwrap_or(0);
  Some(Identity {
    package: element.text(PACKAGE)?,
    split: element.text(SPLIT).filter(|split| !split.is_empty()),
    version_code: (i64::from(number(VERSION_CODE_MAJOR)) << 32) | i64::from(number(VERSION_CODE)),
    version_name: element.label(VERSION_NAME),
  })
}

/// The application's label, or `None` when it has none or the file cannot be
/// read. Pure.
pub fn application_label(bytes: &[u8]) -> Option<Label> {
  Element::find(bytes, "application")?.label(LABEL)
}

/// The start of one element.
struct Element<'a> {
  bytes: &'a [u8],
  /// Where its attribute block starts.
  at: usize,
  pool: Pool<'a>,
  /// The resource map.
  ids: &'a [u8],
}

impl<'a> Element<'a> {
  /// The first element with this name.
  fn find(bytes: &'a [u8], wanted: &str) -> Option<Self> {
    let root = chunk_at(bytes, 0).filter(|root| root.kind == XML)?;
    let mut pool = None;
    let mut ids: &[u8] = &[];
    for child in children(bytes, root) {
      match child.kind {
        chunk::STRING_POOL => pool = Pool::read(bytes, child),
        RESOURCE_MAP => ids = bytes.get(child.at + child.header..child.at + child.size)?,
        START_ELEMENT => {
          let pool = pool?;
          let at = child.at + child.header;
          if pool.get(u32_at(bytes, at + 4)?).as_deref() == Some(wanted) {
            return Some(Self {
              bytes,
              at,
              pool,
              ids,
            });
          }
        }
        _ => {}
      }
    }
    None
  }

  /// The text index, the type and the data of an attribute.
  fn value(&self, (wanted, name): Attribute) -> Option<(u32, u8, u32)> {
    let start = usize::from(u16_at(self.bytes, self.at + 8)?);
    let size = usize::from(u16_at(self.bytes, self.at + 10)?);
    let count = usize::from(u16_at(self.bytes, self.at + 12)?);
    (0..count).find_map(|index| {
      let at = self.at + start + index * size;
      let named = u32_at(self.bytes, at + 4)?;
      let id = usize::try_from(named)
        .ok()
        .and_then(|named| u32_at(self.ids, named * 4))
        .filter(|id| *id != 0);
      let is_wanted = match id {
        Some(id) => id == wanted,
        None => self.pool.get(named).as_deref() == Some(name),
      };
      is_wanted.then_some(())?;
      Some((
        u32_at(self.bytes, at + 8)?,
        u8_at(self.bytes, at + 15)?,
        u32_at(self.bytes, at + 16)?,
      ))
    })
  }

  fn label(&self, attribute: Attribute) -> Option<Label> {
    let (raw, kind, data) = self.value(attribute)?;
    match kind {
      TYPE_STRING => self
        .pool
        .get(if raw == u32::MAX { data } else { raw })
        .map(Label::Text),
      TYPE_REFERENCE => Some(Label::Reference(data)),
      _ => None,
    }
  }

  fn text(&self, attribute: Attribute) -> Option<String> {
    match self.label(attribute)? {
      Label::Text(text) => Some(text),
      Label::Reference(_) => None,
    }
  }

  fn number(&self, attribute: Attribute) -> Option<u32> {
    let (_, kind, data) = self.value(attribute)?;
    TYPE_NUMBERS.contains(&kind).then_some(data)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_label_that_names_a_string_resource_is_a_reference() {
    let label = application_label(include_bytes!("fixtures/reference.axml"));
    assert!(
      matches!(label, Some(Label::Reference(id)) if id >> 24 == 0x7f),
      "{label:?}"
    );
  }

  #[test]
  fn a_literal_label_is_the_text_and_not_the_activity_label() {
    assert_eq!(
      application_label(include_bytes!("fixtures/literal.axml")),
      Some(Label::Text("Plain Name".to_string()))
    );
  }

  #[test]
  fn the_manifest_names_its_package() {
    assert_eq!(
      identity(include_bytes!("fixtures/reference.axml")),
      Some(Identity {
        package: "com.emufleet.labelprobe".to_string(),
        split: None,
        version_code: 0,
        version_name: None,
      })
    );
    assert_eq!(identity(b"PK"), None);
  }

  #[test]
  fn a_cut_or_foreign_file_has_no_label() {
    let whole = include_bytes!("fixtures/reference.axml");
    assert_eq!(application_label(&whole[..whole.len() / 2]), None);
    assert_eq!(application_label(b"unzip: couldn't open x.apk"), None);
    assert_eq!(application_label(&[]), None);
  }
}
