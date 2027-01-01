//! The parts shared by binary XML and the resource table: little-endian
//! fields, chunk headers and string pools.
//!
//! Every read is checked, so a cut or damaged file gives `None`, never a
//! panic.

/// A chunk header: type, header size, total size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chunk {
  pub kind: u16,
  pub header: usize,
  pub size: usize,
  /// Where the chunk starts in the buffer.
  pub at: usize,
}

pub const STRING_POOL: u16 = 0x0001;

pub fn u8_at(bytes: &[u8], at: usize) -> Option<u8> {
  bytes.get(at).copied()
}

pub fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
  let raw = bytes.get(at..at.checked_add(2)?)?;
  Some(u16::from_le_bytes([raw[0], raw[1]]))
}

pub fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
  let raw = bytes.get(at..at.checked_add(4)?)?;
  Some(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

/// The chunk that starts at `at`. `None` when it does not fit in the buffer.
pub fn chunk_at(bytes: &[u8], at: usize) -> Option<Chunk> {
  let kind = u16_at(bytes, at)?;
  let header = usize::from(u16_at(bytes, at + 2)?);
  let size = usize::try_from(u32_at(bytes, at + 4)?).ok()?;
  if header < 8 || size < header || at.checked_add(size)? > bytes.len() {
    return None;
  }
  Some(Chunk {
    kind,
    header,
    size,
    at,
  })
}

/// The chunks inside `parent`, after its header.
pub fn children(bytes: &[u8], parent: Chunk) -> impl Iterator<Item = Chunk> + '_ {
  let end = parent.at + parent.size;
  let mut next = parent.at + parent.header;
  std::iter::from_fn(move || {
    if next >= end {
      return None;
    }
    let child = chunk_at(bytes, next).filter(|child| child.at + child.size <= end)?;
    next += child.size;
    Some(child)
  })
}

/// A string pool, read on demand.
#[derive(Debug, Clone, Copy)]
pub struct Pool<'a> {
  bytes: &'a [u8],
  chunk: Chunk,
  count: usize,
  utf8: bool,
  strings: usize,
}

const UTF8_FLAG: u32 = 1 << 8;

impl<'a> Pool<'a> {
  pub fn read(bytes: &'a [u8], chunk: Chunk) -> Option<Self> {
    if chunk.kind != STRING_POOL {
      return None;
    }
    let count = usize::try_from(u32_at(bytes, chunk.at + 8)?).ok()?;
    let flags = u32_at(bytes, chunk.at + 16)?;
    let strings = usize::try_from(u32_at(bytes, chunk.at + 20)?).ok()?;
    Some(Self {
      bytes,
      chunk,
      count,
      utf8: flags & UTF8_FLAG != 0,
      strings,
    })
  }

  /// String `index`, or `None` when it is out of range or damaged.
  pub fn get(&self, index: u32) -> Option<String> {
    let index = usize::try_from(index).ok()?;
    if index >= self.count {
      return None;
    }
    let offset = usize::try_from(u32_at(
      self.bytes,
      self.chunk.at + self.chunk.header + index * 4,
    )?)
    .ok()?;
    let at = self.chunk.at + self.strings + offset;
    let end = self.chunk.at + self.chunk.size;
    if self.utf8 {
      let (_, at) = utf8_length(self.bytes, at)?;
      let (length, at) = utf8_length(self.bytes, at)?;
      let raw = self.bytes.get(at..at.checked_add(length)?.min(end))?;
      Some(String::from_utf8_lossy(raw).into_owned())
    } else {
      let (length, at) = utf16_length(self.bytes, at)?;
      let units: Vec<u16> = (0..length)
        .map(|unit| u16_at(self.bytes, at + unit * 2).filter(|_| at + unit * 2 + 2 <= end))
        .collect::<Option<_>>()?;
      Some(String::from_utf16_lossy(&units))
    }
  }
}

/// A UTF-8 pool length: one byte, or two with the high bit set.
fn utf8_length(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
  let first = usize::from(u8_at(bytes, at)?);
  if first & 0x80 == 0 {
    return Some((first, at + 1));
  }
  let second = usize::from(u8_at(bytes, at + 1)?);
  Some((((first & 0x7f) << 8) | second, at + 2))
}

/// A UTF-16 pool length: one unit, or two with the high bit set.
fn utf16_length(bytes: &[u8], at: usize) -> Option<(usize, usize)> {
  let first = usize::from(u16_at(bytes, at)?);
  if first & 0x8000 == 0 {
    return Some((first, at + 2));
  }
  let second = usize::from(u16_at(bytes, at + 2)?);
  Some((((first & 0x7fff) << 16) | second, at + 4))
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn fields_past_the_end_are_none() {
    let bytes = [1, 0, 2, 0];
    assert_eq!(u16_at(&bytes, 2), Some(2));
    assert_eq!(u16_at(&bytes, 3), None);
    assert_eq!(u32_at(&bytes, 1), None);
    assert_eq!(u32_at(&bytes, usize::MAX), None);
  }

  #[test]
  fn a_chunk_larger_than_the_buffer_is_refused() {
    let mut bytes = vec![3, 0, 8, 0];
    bytes.extend_from_slice(&64u32.to_le_bytes());
    assert_eq!(chunk_at(&bytes, 0), None);
    bytes[4] = 8;
    assert_eq!(chunk_at(&bytes, 0).map(|chunk| chunk.size), Some(8));
  }

  #[test]
  fn long_lengths_take_two_units() {
    assert_eq!(utf8_length(&[0x05], 0), Some((5, 1)));
    assert_eq!(utf8_length(&[0x81, 0x02], 0), Some((0x102, 2)));
    assert_eq!(utf16_length(&[0x05, 0x00], 0), Some((5, 2)));
    assert_eq!(
      utf16_length(&[0x01, 0x80, 0x02, 0x00], 0),
      Some((0x10002, 4))
    );
  }
}
