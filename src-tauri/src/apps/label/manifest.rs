//! `android:label` of `<application>` in a binary `AndroidManifest.xml`.
//!
//! The file is one XML chunk holding a string pool, a resource map (the
//! attribute id of each attribute name, by pool index) and one chunk for each
//! element start and end. The attribute is found by its id, `0x01010001`,
//! so a manifest whose attribute names were stripped still works.

use super::chunk::{self, Pool, children, chunk_at, u8_at, u16_at, u32_at};

const XML: u16 = 0x0003;
const RESOURCE_MAP: u16 = 0x0180;
const START_ELEMENT: u16 = 0x0102;

/// `android:label`.
const LABEL_ATTRIBUTE: u32 = 0x0101_0001;

const TYPE_REFERENCE: u8 = 0x01;
const TYPE_STRING: u8 = 0x03;

/// What `android:label` holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
  /// The text itself.
  Text(String),
  /// A resource id, to look up in `resources.arsc`.
  Reference(u32),
}

/// The application's label, or `None` when it has none or the file cannot be
/// read. Pure.
pub fn application_label(bytes: &[u8]) -> Option<Label> {
  let root = chunk_at(bytes, 0).filter(|root| root.kind == XML)?;
  let mut pool = None;
  let mut ids: &[u8] = &[];
  for child in children(bytes, root) {
    match child.kind {
      chunk::STRING_POOL => pool = Pool::read(bytes, child),
      RESOURCE_MAP => ids = bytes.get(child.at + child.header..child.at + child.size)?,
      START_ELEMENT => {
        let pool = pool?;
        let ext = child.at + child.header;
        if pool.get(u32_at(bytes, ext + 4)?).as_deref() != Some("application") {
          continue;
        }
        return label_attribute(bytes, ext, &pool, ids);
      }
      _ => {}
    }
  }
  None
}

/// The label attribute of the element whose attribute block starts at `ext`.
fn label_attribute(bytes: &[u8], ext: usize, pool: &Pool<'_>, ids: &[u8]) -> Option<Label> {
  let start = usize::from(u16_at(bytes, ext + 8)?);
  let size = usize::from(u16_at(bytes, ext + 10)?);
  let count = usize::from(u16_at(bytes, ext + 12)?);
  for index in 0..count {
    let at = ext + start + index * size;
    let name = u32_at(bytes, at + 4)?;
    let id = usize::try_from(name)
      .ok()
      .and_then(|name| u32_at(ids, name * 4));
    let is_label = match id {
      Some(id) => id == LABEL_ATTRIBUTE,
      None => pool.get(name).as_deref() == Some("label"),
    };
    if !is_label {
      continue;
    }
    let raw = u32_at(bytes, at + 8)?;
    let kind = u8_at(bytes, at + 15)?;
    let data = u32_at(bytes, at + 16)?;
    return match kind {
      TYPE_STRING => pool
        .get(if raw == u32::MAX { data } else { raw })
        .map(Label::Text),
      TYPE_REFERENCE => Some(Label::Reference(data)),
      _ => None,
    };
  }
  None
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
  fn a_cut_or_foreign_file_has_no_label() {
    let whole = include_bytes!("fixtures/reference.axml");
    assert_eq!(application_label(&whole[..whole.len() / 2]), None);
    assert_eq!(application_label(b"unzip: couldn't open x.apk"), None);
    assert_eq!(application_label(&[]), None);
  }
}
