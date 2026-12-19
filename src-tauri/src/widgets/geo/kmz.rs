//! KMZ: a zip archive with a KML document in it.
//!
//! Map tools save the document as `doc.kml` at the root of the archive, often
//! with images beside it. This reads that document, or the `.kml` entry
//! nearest the root when there is no `doc.kml`, and nothing else. The KML
//! parser in [`super::gpx`] then reads it like any KML file.
//!
//! The limits are the ones for a plain route file: the archive and the
//! document in it are each at most [`MAX_DOCUMENT_BYTES`]. The document size
//! is checked against the bytes actually read, not only against the size the
//! archive claims, so a small archive that expands to gigabytes stops at the
//! limit.

use super::gpx::MAX_DOCUMENT_BYTES;
use super::{GeoError, GeoErrorKind};
use std::io::{Read, Seek};

/// The four bytes at the start of a zip archive.
const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// Most entries an archive may list. A KMZ holds a document and some images.
const MAX_ENTRIES: usize = 10_000;

/// The name map tools give the document in a KMZ.
const MAIN_DOCUMENT: &str = "doc.kml";

/// Whether a file's first bytes are those of a zip archive.
pub fn is_zip(bytes: &[u8]) -> bool {
  bytes.starts_with(ZIP_MAGIC)
}

/// The text of the KML document in a KMZ archive. `display` names the file in
/// an error.
pub fn kml_text<R: Read + Seek>(archive: R, display: &str) -> Result<String, GeoError> {
  document_text(archive, display, MAX_DOCUMENT_BYTES)
}

/// [`kml_text`] with the size limit as an argument, so a test can use a small
/// one.
fn document_text<R: Read + Seek>(
  archive: R,
  display: &str,
  limit: u64,
) -> Result<String, GeoError> {
  let mut zip = zip::ZipArchive::new(archive).map_err(|e| {
    unreadable(format!(
      "{display} is not a readable KMZ (zip) archive: {e}"
    ))
  })?;
  if zip.len() > MAX_ENTRIES {
    return Err(unreadable(format!(
      "{display} lists {} files; a KMZ archive may list at most {MAX_ENTRIES}",
      zip.len()
    )));
  }
  let names: Vec<String> = zip
    .file_names()
    .map(|name| name.map(|name| name.into_owned()).unwrap_or_default())
    .collect();
  let index = document_index(&names).ok_or_else(|| {
    GeoError::new(
      GeoErrorKind::EmptyRoute,
      format!("{display} is a KMZ archive with no .kml document in it"),
    )
  })?;

  let mut entry = zip
    .by_index(index)
    .map_err(|e| unreadable(format!("could not read {} in {display}: {e}", names[index])))?;
  if entry.size() > limit {
    return Err(too_large(display, limit));
  }
  let mut bytes = Vec::new();
  entry
    .by_ref()
    .take(limit + 1)
    .read_to_end(&mut bytes)
    .map_err(|e| unreadable(format!("could not read {} in {display}: {e}", names[index])))?;
  let read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
  if read > limit {
    return Err(too_large(display, limit));
  }
  String::from_utf8(bytes).map_err(|_| {
    unreadable(format!(
      "the KML document in {display} is not UTF-8 text; KML files must be UTF-8"
    ))
  })
}

/// Which entry holds the document: `doc.kml` at the root, else the `.kml`
/// entry with the fewest folders above it, else none. Folders and names that
/// only end in `.kml` by case are found too.
fn document_index(names: &[String]) -> Option<usize> {
  let lower: Vec<String> = names.iter().map(|name| name.to_ascii_lowercase()).collect();
  if let Some(index) = lower.iter().position(|name| name == MAIN_DOCUMENT) {
    return Some(index);
  }
  lower
    .iter()
    .enumerate()
    .filter(|(_, name)| name.ends_with(".kml") && !name.ends_with('/'))
    .min_by_key(|(index, name)| (name.matches('/').count(), *index))
    .map(|(index, _)| index)
}

fn unreadable(message: String) -> GeoError {
  GeoError::new(GeoErrorKind::UnreadableFile, message)
}

fn too_large(display: &str, limit: u64) -> GeoError {
  unreadable(format!(
    "the KML document in {display} is larger than {} kB, the limit for a route file",
    limit / 1024
  ))
}

#[cfg(test)]
pub(super) mod tests {
  use super::*;
  use std::io::{Cursor, Write};
  use zip::write::SimpleFileOptions;

  /// An in-memory archive with these entries.
  pub fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buffer = Cursor::new(Vec::new());
    {
      let mut writer = zip::ZipWriter::new(&mut buffer);
      let options =
        SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
      for (name, body) in entries {
        writer.start_file(*name, options).expect("start entry");
        writer.write_all(body).expect("write entry");
      }
      writer.finish().expect("finish archive");
    }
    buffer.into_inner()
  }

  const KML: &str =
    "<kml><Placemark><LineString><coordinates>1,2 3,4</coordinates></LineString></Placemark></kml>";

  #[test]
  fn the_document_is_read_out_of_the_archive() {
    let bytes = archive(&[("images/pin.png", b"\x89PNG"), ("doc.kml", KML.as_bytes())]);
    assert!(is_zip(&bytes));
    assert_eq!(kml_text(Cursor::new(bytes), "a.kmz").expect("read"), KML);
  }

  #[test]
  fn doc_kml_wins_over_other_documents() {
    assert_eq!(
      document_index(&[
        "a.kml".to_string(),
        "DOC.KML".to_string(),
        "files/b.kml".to_string()
      ]),
      Some(1)
    );
  }

  #[test]
  fn without_doc_kml_the_document_nearest_the_root_is_read() {
    assert_eq!(
      document_index(&[
        "files/deep/a.kml".to_string(),
        "files/b.kml".to_string(),
        "readme.txt".to_string()
      ]),
      Some(1)
    );
  }

  #[test]
  fn an_archive_with_no_document_says_so() {
    let bytes = archive(&[("images/pin.png", b"\x89PNG")]);
    let error = kml_text(Cursor::new(bytes), "photos.kmz").expect_err("no kml");
    assert_eq!(error.kind, GeoErrorKind::EmptyRoute);
    assert!(error.message.contains("photos.kmz"), "{}", error.message);
  }

  #[test]
  fn a_file_that_only_looks_like_an_archive_is_refused() {
    let error =
      kml_text(Cursor::new(b"PK\x03\x04 not really".to_vec()), "bad.kmz").expect_err("broken");
    assert_eq!(error.kind, GeoErrorKind::UnreadableFile);
    assert!(error.message.contains("bad.kmz"), "{}", error.message);
  }

  #[test]
  fn a_document_that_is_not_utf8_is_refused() {
    let bytes = archive(&[("doc.kml", &[0xff, 0xfe, 0x3c, 0x00])]);
    let error = kml_text(Cursor::new(bytes), "a.kmz").expect_err("utf-16");
    assert!(error.message.contains("UTF-8"), "{}", error.message);
  }

  /// A document that expands past the limit is refused, however small the
  /// archive is.
  #[test]
  fn a_document_past_the_size_limit_is_refused() {
    let big = vec![b' '; 64 * 1024];
    let bytes = archive(&[("doc.kml", &big)]);
    assert!(bytes.len() < 4096, "spaces compress to almost nothing");
    let error = document_text(Cursor::new(bytes), "a.kmz", 16 * 1024).expect_err("too large");
    assert_eq!(error.kind, GeoErrorKind::UnreadableFile);
    assert!(error.message.contains("16 kB"), "{}", error.message);
  }
}
