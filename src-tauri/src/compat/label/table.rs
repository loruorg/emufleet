//! A string resource from `resources.arsc`.
//!
//! The table is one chunk holding the global string pool and one chunk for
//! each package. A package holds a type chunk for each configuration of each
//! type; a type chunk has an offset for each entry, and an entry holds a
//! value. A string value is an index into the global pool.
//!
//! Three entry layouts exist, all read here: plain offsets, 16-bit offsets
//! (`FLAG_OFFSET16`) and sparse entries (`FLAG_SPARSE`). An entry can be full
//! or compact (`FLAG_COMPACT`).
//!
//! The configuration with no qualifiers wins, then English, then any other.

use super::chunk::{self, Chunk, Pool, children, chunk_at, u8_at, u16_at, u32_at};

const TABLE: u16 = 0x0002;
const PACKAGE: u16 = 0x0200;
const TYPE: u16 = 0x0201;

const FLAG_SPARSE: u8 = 0x01;
const FLAG_OFFSET16: u8 = 0x02;
const NO_ENTRY: u32 = u32::MAX;

const ENTRY_COMPLEX: u16 = 0x0001;
const ENTRY_COMPACT: u16 = 0x0008;

const TYPE_REFERENCE: u8 = 0x01;
const TYPE_STRING: u8 = 0x03;

/// How many references a value may pass through.
const MAX_HOPS: usize = 4;

/// The string resource `id`, following references inside this table. `None`
/// when it is not a string, is in another package (the framework), or the
/// table cannot be read. Pure.
pub fn string(bytes: &[u8], id: u32) -> Option<String> {
  let root = chunk_at(bytes, 0).filter(|root| root.kind == TABLE)?;
  let mut pool = None;
  let mut packages = Vec::new();
  for child in children(bytes, root) {
    match child.kind {
      chunk::STRING_POOL => pool = Pool::read(bytes, child),
      PACKAGE => packages.push(child),
      _ => {}
    }
  }
  let pool = pool?;
  let mut id = id;
  for _ in 0..MAX_HOPS {
    let (kind, data) = value(bytes, &packages, id)?;
    match kind {
      TYPE_STRING => return pool.get(data),
      TYPE_REFERENCE => id = data,
      _ => return None,
    }
  }
  None
}

/// The value of resource `id` in the best configuration: its type and data.
fn value(bytes: &[u8], packages: &[Chunk], id: u32) -> Option<(u8, u32)> {
  let package_id = id >> 24;
  let type_id = (id >> 16) & 0xff;
  let entry = id & 0xffff;
  let package = packages
    .iter()
    .find(|package| u32_at(bytes, package.at + 8) == Some(package_id))?;
  children(bytes, *package)
    .filter(|chunk| {
      chunk.kind == TYPE && u8_at(bytes, chunk.at + 8).map(u32::from) == Some(type_id)
    })
    .filter_map(|chunk| {
      let rank = rank(bytes, chunk)?;
      Some((rank, entry_value(bytes, chunk, entry)?))
    })
    .min_by_key(|(rank, _)| *rank)
    .map(|(_, value)| value)
}

/// How well a type chunk's configuration fits: 0 for no qualifiers, 1 for no
/// language with other qualifiers, 2 for English, 3 for the rest.
fn rank(bytes: &[u8], chunk: Chunk) -> Option<u8> {
  let config = chunk.at + 20;
  let size = usize::try_from(u32_at(bytes, config)?).ok()?;
  let fields = bytes.get(config + 4..config + size.max(4))?;
  let language = fields.get(4..6)?;
  Some(match language {
    [0, 0] if fields.iter().all(|byte| *byte == 0) => 0,
    [0, 0] => 1,
    b"en" => 2,
    _ => 3,
  })
}

/// The value of entry `index` in one type chunk.
fn entry_value(bytes: &[u8], chunk: Chunk, index: u32) -> Option<(u8, u32)> {
  let flags = u8_at(bytes, chunk.at + 9)?;
  let count = u32_at(bytes, chunk.at + 12)?;
  let entries = chunk.at + usize::try_from(u32_at(bytes, chunk.at + 16)?).ok()?;
  let offsets = chunk.at + chunk.header;
  let offset = if flags & FLAG_SPARSE != 0 {
    sparse_offset(bytes, offsets, count, index)?
  } else {
    if index >= count {
      return None;
    }
    let slot = usize::try_from(index).ok()?;
    if flags & FLAG_OFFSET16 != 0 {
      match u16_at(bytes, offsets + slot * 2)? {
        u16::MAX => return None,
        quarter => u32::from(quarter) * 4,
      }
    } else {
      match u32_at(bytes, offsets + slot * 4)? {
        NO_ENTRY => return None,
        offset => offset,
      }
    }
  };
  let at = entries + usize::try_from(offset).ok()?;
  if at >= chunk.at + chunk.size {
    return None;
  }
  let entry_flags = u16_at(bytes, at + 2)?;
  if entry_flags & ENTRY_COMPACT != 0 {
    let kind = u8::try_from(entry_flags >> 8).ok()?;
    return Some((kind, u32_at(bytes, at + 4)?));
  }
  if entry_flags & ENTRY_COMPLEX != 0 {
    return None;
  }
  let value = at + usize::from(u16_at(bytes, at)?);
  Some((u8_at(bytes, value + 3)?, u32_at(bytes, value + 4)?))
}

/// The offset of entry `index` in a sparse type chunk: pairs of entry index
/// and offset in 4-byte units, sorted by index.
fn sparse_offset(bytes: &[u8], offsets: usize, count: u32, index: u32) -> Option<u32> {
  let (mut low, mut high) = (0usize, usize::try_from(count).ok()?);
  while low < high {
    let middle = (low + high) / 2;
    let at = offsets + middle * 4;
    let found = u32::from(u16_at(bytes, at)?);
    match found.cmp(&index) {
      std::cmp::Ordering::Equal => return Some(u32::from(u16_at(bytes, at + 2)?) * 4),
      std::cmp::Ordering::Less => low = middle + 1,
      std::cmp::Ordering::Greater => high = middle,
    }
  }
  None
}

#[cfg(test)]
mod tests {
  use super::super::manifest::{Label, application_label};
  use super::*;

  fn reference(manifest: &[u8]) -> u32 {
    match application_label(manifest) {
      Some(Label::Reference(id)) => id,
      other => panic!("not a reference: {other:?}"),
    }
  }

  #[test]
  fn the_default_configuration_wins_over_a_translation() {
    let id = reference(include_bytes!("fixtures/reference.axml"));
    assert_eq!(
      string(include_bytes!("fixtures/plain.arsc"), id).as_deref(),
      Some("Label Probe")
    );
  }

  #[test]
  fn a_string_that_names_another_string_is_followed() {
    let id = reference(include_bytes!("fixtures/alias.axml"));
    assert_eq!(
      string(include_bytes!("fixtures/plain.arsc"), id).as_deref(),
      Some("Label Probe")
    );
  }

  #[test]
  fn sparse_entries_are_found() {
    let id = reference(include_bytes!("fixtures/reference.axml"));
    assert_eq!(
      string(include_bytes!("fixtures/sparse.arsc"), id).as_deref(),
      Some("Label Probe")
    );
  }

  #[test]
  fn an_id_in_another_package_or_past_the_end_is_none() {
    let table = include_bytes!("fixtures/plain.arsc");
    let id = reference(include_bytes!("fixtures/reference.axml"));
    assert_eq!(string(table, 0x0104_0000), None);
    assert_eq!(string(table, (id & 0xffff_0000) | 0xfff0), None);
    assert_eq!(string(&table[..table.len() - 10], id), None);
  }
}
