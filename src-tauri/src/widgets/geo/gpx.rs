//! Route document parsers: GPX 1.1 and KML 2.2, plus the file loader. The
//! loader also opens a KMZ archive and reads the KML in it (see [`super::kmz`]).
//!
//! Both formats live here rather than in a file each because they are one
//! feature — "read a route off disk" — and share the reader, the local-name
//! handling, the timestamp parsing and the limits. The KML half is documented
//! as loudly as the GPX half so nobody has to guess where it went.
//!
//! # Longitude order, again, and it differs between the two
//!
//! - **GPX** puts the coordinate in attributes that name themselves:
//!   `<trkpt lat="51.5072" lon="-0.1276">`. Order on the page is irrelevant.
//! - **KML** puts it in text, positionally, and it is
//!   **`longitude,latitude,altitude`**. The same reversal as `geo fix`. A KML
//!   file read latitude-first produces a route that is plausible, wrong, and
//!   silent about it, which is why [`parse_coordinate_tuple`] has its own test
//!   with a coordinate whose two halves cannot be confused.
//!
//! # What is read
//!
//! Cross-checked against the emulator's own importer, whose element names are
//! visible in the shipped `qemu-system-aarch64` binary: `rtept`, `trkseg`,
//! `trkpt`, `Placemark`, `Point`, `LineString`, `Polygon`, `Track`,
//! `coordinates`, `coord`. This reads the same set, less `Polygon` — a closed
//! area is not a path, and playing one back would invent a direction of travel
//! that the document does not state.
//!
//! GPX, in order of preference: `<trkpt>` inside `<trk>/<trkseg>`, then
//! `<rtept>` inside `<rte>`, then bare `<wpt>`. A file with a track *and*
//! waypoints is a recorded track annotated with points of interest, and the
//! track is the route; taking both would thread the marker through every
//! photo stop.
//!
//! KML: `<coordinates>` inside `<LineString>`, and `<gx:Track>`'s
//! `<gx:coord>` / `<when>` pairs, which is the only KML construct that carries
//! time. Several placemarks concatenate in document order. A `<Point>` is a
//! pin, not a part of the path: pins become the route only when the file has
//! no line and no track, and the route then says so in a warning.
//!
//! # Fatal against non-fatal
//!
//! A coordinate that cannot be read is fatal: dropping the point would change
//! the shape of the route and say nothing. A `<time>` or an `<ele>` that cannot
//! be read is a warning on [`Route::warnings`]: the route is still the route,
//! it just plays at the assumed speed or without that altitude, and the user is
//! told why. An empty optional element (`<ele/>`, `<time></time>`) is the same
//! as no element.

use super::route::{MAX_ROUTE_POINTS, Route, RouteFormat, RoutePoint};
use super::{GeoError, GeoErrorKind, kmz};
use chrono::{DateTime, NaiveDateTime, Utc};
use quick_xml::Reader;
use quick_xml::events::{BytesRef, BytesStart, Event};
use std::path::Path;

/// Largest route document this will open.
///
/// A GPX point is roughly 100 bytes, so 64 MiB is far more than
/// [`MAX_ROUTE_POINTS`] can hold anyway; the cap exists so a mistaken file
/// choice fails immediately instead of after reading a DVD image into memory.
pub const MAX_DOCUMENT_BYTES: u64 = 64 * 1024 * 1024;

/// How many warnings are kept before they stop being individually useful.
const MAX_WARNINGS: usize = 5;

/// How much of a document is sniffed for a root element.
const SNIFF_BYTES: usize = 4096;

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

/// Read and parse a route file.
///
/// The only IO in this module. Everything it calls is pure, so the parsers are
/// tested on strings and never need a file.
pub fn load(path: &Path) -> Result<Route, GeoError> {
  let display = path.display().to_string();
  let metadata = std::fs::metadata(path).map_err(|e| {
    GeoError::new(
      GeoErrorKind::UnreadableFile,
      format!("could not open {display}: {e}"),
    )
  })?;
  if !metadata.is_file() {
    return Err(GeoError::new(
      GeoErrorKind::UnreadableFile,
      format!("{display} is not a file"),
    ));
  }
  if metadata.len() > MAX_DOCUMENT_BYTES {
    return Err(GeoError::new(
      GeoErrorKind::UnreadableFile,
      format!(
        "{display} is {} MB; route files are limited to {} MB",
        metadata.len() / (1024 * 1024),
        MAX_DOCUMENT_BYTES / (1024 * 1024)
      ),
    ));
  }

  let bytes = std::fs::read(path).map_err(|e| {
    GeoError::new(
      GeoErrorKind::UnreadableFile,
      format!("could not read {display}: {e}"),
    )
  })?;

  // Content first, as for the two text formats: a KMZ is a zip archive
  // whatever its name.
  let (text, format) = if kmz::is_zip(&bytes) {
    (
      kmz::kml_text(std::io::Cursor::new(bytes), &display)?,
      RouteFormat::Kml,
    )
  } else {
    let text = String::from_utf8(bytes).map_err(|e| {
      GeoError::new(
        GeoErrorKind::UnreadableFile,
        // The common cause is a UTF-16 export from a Windows tool, which is
        // worth naming rather than leaving as a bare decode error.
        format!("could not read {display} as text: {e}. GPX and KML files must be UTF-8"),
      )
    })?;
    let format = detect_format(&text, path).ok_or_else(|| {
      GeoError::new(
        GeoErrorKind::UnsupportedFormat,
        format!(
          "{display} is not a GPX, KML or KMZ file; it has no <gpx> or <kml> element and is not a zip archive"
        ),
      )
    })?;
    (text, format)
  };

  let mut route = parse(&text, format)?;
  route.source = Some(display);
  if route.name.is_none() {
    route.name = path
      .file_stem()
      .map(|stem| stem.to_string_lossy().into_owned());
  }
  Ok(route)
}

/// Which format a document is, by its root element, falling back to the file
/// extension.
///
/// Content first, extension second: a `.txt` holding a GPX still plays, and a
/// `.gpx` that is really KML (which some exporters do produce) is read as what
/// it is rather than failing on the first unexpected element.
pub fn detect_format(text: &str, path: &Path) -> Option<RouteFormat> {
  let lower = sniff(text).to_ascii_lowercase();
  let gpx = lower.find("<gpx");
  let kml = lower.find("<kml");
  match (gpx, kml) {
    // Both can appear when one is namespaced inside the other; the outer one
    // wins, and the outer one is the earlier.
    (Some(g), Some(k)) => Some(if g <= k {
      RouteFormat::Gpx
    } else {
      RouteFormat::Kml
    }),
    (Some(_), None) => Some(RouteFormat::Gpx),
    (None, Some(_)) => Some(RouteFormat::Kml),
    (None, None) => match path
      .extension()
      .map(|e| e.to_string_lossy().to_ascii_lowercase())
      .as_deref()
    {
      Some("gpx") => Some(RouteFormat::Gpx),
      Some("kml") => Some(RouteFormat::Kml),
      _ => None,
    },
  }
}

/// The first [`SNIFF_BYTES`] of a document, cut back to a character boundary.
///
/// `&text[..n]` **panics** when `n` lands inside a multi-byte character, and a
/// route file is exactly the kind of document that carries one: a `<name>` in
/// Japanese, a French place name, an em dash in a `<desc>`. A 4096-byte cut
/// through one of those would take the whole app down on a file the user is
/// merely trying to open.
fn sniff(text: &str) -> &str {
  let mut limit = text.len().min(SNIFF_BYTES);
  while limit > 0 && !text.is_char_boundary(limit) {
    limit -= 1;
  }
  &text[..limit]
}

/// Parse a document of a known format.
pub fn parse(text: &str, format: RouteFormat) -> Result<Route, GeoError> {
  match format {
    RouteFormat::Gpx => parse_gpx(text),
    RouteFormat::Kml => parse_kml(text),
  }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// An element name with any namespace prefix removed: `gx:coord` is `coord`.
fn local_name(name: &str) -> &str {
  name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn attr(tag: &BytesStart<'_>, key: &str) -> Option<String> {
  for attribute in tag.attributes().with_checks(false).flatten() {
    if attribute.key.as_ref() == key {
      return Some(attribute.value.into_owned());
    }
  }
  None
}

fn xml_error(format: RouteFormat, error: &quick_xml::Error, position: u64) -> GeoError {
  GeoError::new(
    GeoErrorKind::UnsupportedFormat,
    format!(
      "that {} document is not well-formed XML: {error} at byte {position}",
      format.as_str()
    ),
  )
}

/// The number in an optional element, or `None` when it is empty or is not a
/// finite number.
fn optional_number(raw: &str) -> Option<f64> {
  raw
    .trim()
    .parse::<f64>()
    .ok()
    .filter(|value| value.is_finite())
}

/// Parse a number out of a document, naming the field and the offending text.
fn number(field: &str, raw: &str, ordinal: usize) -> Result<f64, GeoError> {
  let trimmed = raw.trim();
  trimmed
    .parse::<f64>()
    .ok()
    .filter(|value| value.is_finite())
    .ok_or_else(|| {
      GeoError::new(
        GeoErrorKind::UnsupportedFormat,
        format!("point {ordinal} has {field} '{trimmed}', which is not a number"),
      )
    })
}

/// The text an `&entity;` stands for.
///
/// quick-xml does not unescape text for you: it reports each reference as its
/// own [`Event::GeneralRef`] carrying the name between the `&` and the `;`.
/// Ignoring those events does not leave `&amp;` in the string — it deletes the
/// character entirely, which is how `Bed &amp; breakfast` became
/// `Bed  breakfast` before this existed.
///
/// `None` for an entity this does not know (a DTD-declared one), which leaves
/// it out rather than inventing a character.
fn entity_text(entity: &BytesRef<'_>) -> Option<String> {
  if let Ok(Some(character)) = entity.resolve_char_ref() {
    return Some(character.to_string());
  }
  quick_xml::escape::resolve_predefined_entity(entity).map(str::to_string)
}

/// A timestamp from a `<time>` or `<when>` element.
///
/// RFC 3339 first, because that is what GPX 1.1 and KML both specify. The two
/// naive fallbacks exist because exporters routinely drop the zone designator,
/// and the emulator's own importer reads exactly that shape
/// (`"%u-%u-%uT%u:%u:%u"`, with the message "Times must be in ISO format"). A
/// zone-less time is read as UTC, which only affects the absolute instant, and
/// playback uses differences between timestamps, never the instant itself.
fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
  let trimmed = raw.trim();
  if trimmed.is_empty() {
    return None;
  }
  if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
    return Some(parsed.with_timezone(&Utc));
  }
  for pattern in ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%d %H:%M:%S%.f"] {
    if let Ok(naive) = NaiveDateTime::parse_from_str(trimmed, pattern) {
      return Some(naive.and_utc());
    }
  }
  None
}

/// Collects the non-fatal problems, capped so a file with ten thousand bad
/// timestamps produces a readable list and a count rather than ten thousand
/// lines.
#[derive(Default)]
struct Warnings {
  messages: Vec<String>,
  suppressed: usize,
}

impl Warnings {
  fn push(&mut self, message: String) {
    if self.messages.len() < MAX_WARNINGS {
      self.messages.push(message);
    } else {
      self.suppressed += 1;
    }
  }

  fn finish(mut self) -> Vec<String> {
    if self.suppressed > 0 {
      self
        .messages
        .push(format!("and {} more like these", self.suppressed));
    }
    self.messages
  }
}

fn too_many_points(format: RouteFormat) -> GeoError {
  GeoError::new(
    GeoErrorKind::RouteTooLong,
    format!(
      "that {} document holds more than {MAX_ROUTE_POINTS} points, which is more than this can play",
      format.as_str()
    ),
  )
}

// ---------------------------------------------------------------------------
// GPX
// ---------------------------------------------------------------------------

/// Which GPX collection a point belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GpxKind {
  Track,
  RoutePoint,
  Waypoint,
}

/// Which element's text is currently being collected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GpxField {
  Elevation,
  Time,
  Name,
}

/// Parse a GPX 1.1 document.
///
/// `<trkpt>` wins over `<rtept>` wins over `<wpt>`; see the module
/// documentation for why. `lat` and `lon` are required on every point, which is
/// the schema's own rule and the emulator's ("Point missing a latitude").
pub fn parse_gpx(text: &str) -> Result<Route, GeoError> {
  let mut reader = Reader::from_str(text);
  // Text is read UNTRIMMED. quick-xml splits a run of text around every
  // entity reference, so `Bed &amp; breakfast` arrives as Text("Bed "),
  // GeneralRef("amp"), Text(" breakfast"). Trimming each fragment would eat
  // the spaces on either side of the entity and hand back "Bed&breakfast".
  // Values are trimmed once, whole, where they are used instead.
  reader.config_mut().trim_text(false);

  let mut track: Vec<RoutePoint> = Vec::new();
  let mut route_points: Vec<RoutePoint> = Vec::new();
  let mut waypoints: Vec<RoutePoint> = Vec::new();
  let mut warnings = Warnings::default();

  let mut current: Option<(RoutePoint, GpxKind)> = None;
  let mut field: Option<GpxField> = None;
  let mut buffer = String::new();
  let mut name: Option<String> = None;
  let mut ordinal = 0usize;

  loop {
    match reader.read_event() {
      Err(error) => {
        return Err(xml_error(
          RouteFormat::Gpx,
          &error,
          reader.buffer_position(),
        ));
      }
      Ok(Event::Eof) => break,

      Ok(Event::Start(tag)) => {
        let element = local_name(tag.name().as_ref()).to_string();
        // Any text collected so far belonged to whatever element just closed or
        // was abandoned; a new element starts a new value.
        field = None;
        buffer.clear();
        match element.as_str() {
          "trkpt" | "rtept" | "wpt" => {
            ordinal += 1;
            current = Some((gpx_point(&tag, &element, ordinal)?, gpx_kind(&element)));
          }
          "ele" if current.is_some() => field = Some(GpxField::Elevation),
          "time" if current.is_some() => field = Some(GpxField::Time),
          "name" if current.is_none() && name.is_none() => field = Some(GpxField::Name),
          _ => {}
        }
      }

      // A self-closing point (`<trkpt lat=".." lon=".."/>`) never produces an
      // End event, so it is completed here or it is lost. Nothing else
      // self-closing carries anything this reads.
      Ok(Event::Empty(tag)) => {
        let element = local_name(tag.name().as_ref()).to_string();
        if matches!(element.as_str(), "trkpt" | "rtept" | "wpt") {
          ordinal += 1;
          let point = gpx_point(&tag, &element, ordinal)?;
          push_gpx_point(
            point,
            gpx_kind(&element),
            &mut track,
            &mut route_points,
            &mut waypoints,
          )?;
        }
      }

      // CDATA counts: a `<name><![CDATA[Route]]></name>` is common in exports,
      // and ignoring it would silently drop the route's name.
      Ok(Event::Text(chunk)) => {
        if field.is_some() {
          buffer.push_str(&chunk);
        }
      }
      Ok(Event::CData(chunk)) => {
        if field.is_some() {
          buffer.push_str(&chunk);
        }
      }
      Ok(Event::GeneralRef(entity)) => {
        if field.is_some()
          && let Some(resolved) = entity_text(&entity)
        {
          buffer.push_str(&resolved);
        }
      }

      Ok(Event::End(tag)) => {
        let element = local_name(tag.name().as_ref()).to_string();
        match element.as_str() {
          "ele" | "time" | "name" => {
            let value = std::mem::take(&mut buffer);
            match field.take() {
              Some(GpxField::Elevation) => {
                if let Some((point, _)) = current.as_mut() {
                  let raw = value.trim();
                  point.altitude = optional_number(raw);
                  if point.altitude.is_none() && !raw.is_empty() {
                    warnings.push(format!(
                      "point {ordinal} has an elevation of '{raw}', which is not a number; that point has no altitude"
                    ));
                  }
                }
              }
              Some(GpxField::Time) => {
                if let Some((point, _)) = current.as_mut() {
                  let raw = value.trim();
                  point.timestamp = parse_time(raw);
                  if point.timestamp.is_none() && !raw.is_empty() {
                    warnings.push(format!(
                      "point {ordinal} has a time of '{raw}', which is not an ISO 8601 instant; the route will play at the assumed speed instead of its recorded pace"
                    ));
                  }
                }
              }
              Some(GpxField::Name) => {
                let trimmed = value.trim().to_string();
                if !trimmed.is_empty() {
                  name = Some(trimmed);
                }
              }
              None => {}
            }
          }
          "trkpt" | "rtept" | "wpt" => {
            if let Some((point, kind)) = current.take() {
              push_gpx_point(point, kind, &mut track, &mut route_points, &mut waypoints)?;
            }
          }
          _ => {}
        }
      }

      Ok(_) => {}
    }
  }

  let points = if !track.is_empty() {
    track
  } else if !route_points.is_empty() {
    route_points
  } else {
    waypoints
  };

  Ok(Route {
    name,
    source: None,
    format: RouteFormat::Gpx,
    points,
    warnings: warnings.finish(),
  })
}

fn gpx_kind(element: &str) -> GpxKind {
  match element {
    "trkpt" => GpxKind::Track,
    "rtept" => GpxKind::RoutePoint,
    _ => GpxKind::Waypoint,
  }
}

fn push_gpx_point(
  point: RoutePoint,
  kind: GpxKind,
  track: &mut Vec<RoutePoint>,
  route_points: &mut Vec<RoutePoint>,
  waypoints: &mut Vec<RoutePoint>,
) -> Result<(), GeoError> {
  let target = match kind {
    GpxKind::Track => track,
    GpxKind::RoutePoint => route_points,
    GpxKind::Waypoint => waypoints,
  };
  if target.len() >= MAX_ROUTE_POINTS {
    return Err(too_many_points(RouteFormat::Gpx));
  }
  target.push(point);
  Ok(())
}

fn gpx_point(tag: &BytesStart<'_>, element: &str, ordinal: usize) -> Result<RoutePoint, GeoError> {
  let latitude = attr(tag, "lat").ok_or_else(|| missing(element, "lat", ordinal))?;
  let longitude = attr(tag, "lon").ok_or_else(|| missing(element, "lon", ordinal))?;
  Ok(RoutePoint {
    latitude: number("latitude", &latitude, ordinal)?,
    longitude: number("longitude", &longitude, ordinal)?,
    altitude: None,
    timestamp: None,
  })
}

fn missing(element: &str, attribute: &str, ordinal: usize) -> GeoError {
  GeoError::new(
    GeoErrorKind::UnsupportedFormat,
    format!("point {ordinal} is a <{element}> with no {attribute} attribute"),
  )
}

// ---------------------------------------------------------------------------
// KML
// ---------------------------------------------------------------------------

/// Parse a KML 2.2 document.
///
/// Reads `<coordinates>` from inside a `<LineString>`, and `<gx:Track>`'s
/// `<when>` / `<gx:coord>` pairs. Coordinates in a `<Polygon>`'s boundary are
/// skipped: an area is not a path. A `<Point>` is a pin: pins are the route
/// only when the document has no line and no track, with a warning that says
/// so.
///
/// Several geometries concatenate in document order, which is what a multi-leg
/// exported route looks like.
pub fn parse_kml(text: &str) -> Result<Route, GeoError> {
  let mut reader = Reader::from_str(text);
  // Text is read UNTRIMMED. quick-xml splits a run of text around every
  // entity reference, so `Bed &amp; breakfast` arrives as Text("Bed "),
  // GeneralRef("amp"), Text(" breakfast"). Trimming each fragment would eat
  // the spaces on either side of the entity and hand back "Bed&breakfast".
  // Values are trimmed once, whole, where they are used instead.
  reader.config_mut().trim_text(false);

  let mut points: Vec<RoutePoint> = Vec::new();
  let mut pins: Vec<RoutePoint> = Vec::new();
  let mut warnings = Warnings::default();
  let mut name: Option<String> = None;

  // The element stack, local names only, so a `<coordinates>` can be attributed
  // to the geometry it belongs to without guessing.
  let mut stack: Vec<String> = Vec::new();
  let mut buffer = String::new();
  let mut collecting = false;

  // `gx:Track` lists all its `<when>`s and all its `<gx:coord>`s, and different
  // exporters interleave them differently. Both halves are collected and zipped
  // at the end of the track, which handles either layout.
  let mut track_times: Vec<Option<DateTime<Utc>>> = Vec::new();
  let mut track_coords: Vec<RoutePoint> = Vec::new();

  loop {
    match reader.read_event() {
      Err(error) => {
        return Err(xml_error(
          RouteFormat::Kml,
          &error,
          reader.buffer_position(),
        ));
      }
      Ok(Event::Eof) => break,

      Ok(Event::Start(tag)) => {
        let element = local_name(tag.name().as_ref()).to_string();
        collecting = matches!(element.as_str(), "coordinates" | "coord" | "when" | "name");
        buffer.clear();
        stack.push(element);
      }

      Ok(Event::Text(chunk)) => {
        if collecting {
          buffer.push_str(&chunk);
        }
      }
      // Google Earth wraps almost every `<name>` and `<description>` in CDATA.
      Ok(Event::CData(chunk)) => {
        if collecting {
          buffer.push_str(&chunk);
        }
      }
      Ok(Event::GeneralRef(entity)) => {
        if collecting && let Some(resolved) = entity_text(&entity) {
          buffer.push_str(&resolved);
        }
      }

      Ok(Event::End(_)) => {
        let Some(element) = stack.pop() else {
          continue;
        };
        let value = std::mem::take(&mut buffer);
        collecting = false;
        match element.as_str() {
          "coordinates" => {
            let target = match geometry(&stack) {
              Some(Geometry::Line) => &mut points,
              Some(Geometry::Pin) => &mut pins,
              None => continue,
            };
            for point in parse_coordinates(&value, target.len())? {
              if target.len() >= MAX_ROUTE_POINTS {
                return Err(too_many_points(RouteFormat::Kml));
              }
              target.push(point);
            }
          }
          "coord" if stack.iter().any(|element| element == "Track") => {
            let ordinal = track_coords.len() + 1;
            if let Some(point) = parse_gx_coord(&value, ordinal)? {
              if track_coords.len() >= MAX_ROUTE_POINTS {
                return Err(too_many_points(RouteFormat::Kml));
              }
              track_coords.push(point);
            }
          }
          "when" if stack.iter().any(|element| element == "Track") => {
            let parsed = parse_time(&value);
            if parsed.is_none() && !value.trim().is_empty() {
              warnings.push(format!(
                "a <when> of '{}' is not an ISO 8601 instant; the track will play at the assumed speed",
                value.trim()
              ));
            }
            track_times.push(parsed);
          }
          "Track" => {
            // Pair the two halves. A track with no `<when>`s is legal and just
            // has no timing; a mismatched count keeps whichever pairs up and
            // says so, rather than shifting every timestamp by one.
            if !track_times.is_empty() && track_times.len() != track_coords.len() {
              warnings.push(format!(
                "the track has {} <when> elements and {} <gx:coord> elements; the extra ones were ignored",
                track_times.len(),
                track_coords.len()
              ));
            }
            for (index, mut point) in track_coords.drain(..).enumerate() {
              point.timestamp = track_times.get(index).copied().flatten();
              if points.len() >= MAX_ROUTE_POINTS {
                return Err(too_many_points(RouteFormat::Kml));
              }
              points.push(point);
            }
            track_times.clear();
          }
          "name" if name.is_none() => {
            let trimmed = value.trim().to_string();
            if !trimmed.is_empty() {
              name = Some(trimmed);
            }
          }
          _ => {}
        }
      }

      // A self-closing element has no text, so nothing here can be a
      // coordinate; the stack must not be touched for it either.
      Ok(_) => {}
    }
  }

  // A file of pins beside a line is a route with points of interest; only a
  // file of pins alone makes its pins the route.
  if points.is_empty() && !pins.is_empty() {
    warnings.push(match pins.len() {
      1 => "the file has no line or track, so the route is its one pin".to_string(),
      count => {
        format!("the file has no line or track, so the route joins its {count} pins in file order")
      }
    });
    points = pins;
  }

  Ok(Route {
    name,
    source: None,
    format: RouteFormat::Kml,
    points,
    warnings: warnings.finish(),
  })
}

/// What a `<coordinates>` element belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Geometry {
  /// A `<LineString>`: part of the path.
  Line,
  /// A `<Point>`: a pin.
  Pin,
}

/// The geometry of a `<coordinates>` at this point in the tree: the nearest
/// geometry element above it. An area (`<Polygon>`, `<LinearRing>`) has none.
fn geometry(stack: &[String]) -> Option<Geometry> {
  stack
    .iter()
    .rev()
    .find_map(|element| match element.as_str() {
      "LineString" => Some(Some(Geometry::Line)),
      "Point" => Some(Some(Geometry::Pin)),
      "Polygon" | "LinearRing" => Some(None),
      _ => None,
    })
    .flatten()
}

/// Split a KML `<coordinates>` body into points.
///
/// The body is whitespace-separated tuples of comma-separated numbers. The
/// standard forbids whitespace *inside* a tuple and real files are full of it,
/// so the text is normalised first — the emulator's own importer is equally
/// tolerant, scanning with `"%lf , %lf , %lf"`.
pub fn parse_coordinates(text: &str, already: usize) -> Result<Vec<RoutePoint>, GeoError> {
  let normalised = normalise_coordinate_text(text);
  let mut points = Vec::new();
  for (index, tuple) in normalised.split_whitespace().enumerate() {
    let ordinal = already + index + 1;
    points.push(parse_coordinate_tuple(tuple, ordinal)?);
  }
  Ok(points)
}

/// Remove whitespace that sits next to a comma, so `1.0, 2.0, 3.0 4.0, 5.0`
/// splits into two tuples rather than five.
///
/// Pure and small on purpose: getting this wrong turns one point into three
/// nonsense ones, and it is the sort of thing that only shows up on somebody
/// else's export.
pub fn normalise_coordinate_text(text: &str) -> String {
  let mut out = String::with_capacity(text.len());
  let mut pending_space = false;
  for character in text.chars() {
    if character.is_whitespace() {
      // Hold the space back: it only survives if what follows is not a comma.
      pending_space = !out.is_empty() && !out.ends_with(',');
      continue;
    }
    if pending_space && character != ',' {
      out.push(' ');
    }
    pending_space = false;
    out.push(character);
  }
  out
}

/// One `longitude,latitude[,altitude]` tuple.
///
/// **Longitude first.** This is the KML standard's order and it is the opposite
/// of the way the tuple reads to anyone used to `lat, lng`.
pub fn parse_coordinate_tuple(tuple: &str, ordinal: usize) -> Result<RoutePoint, GeoError> {
  let mut fields = tuple.split(',');
  let longitude = fields.next().unwrap_or_default();
  let latitude = fields.next().ok_or_else(|| {
    GeoError::new(
      GeoErrorKind::UnsupportedFormat,
      format!(
        "coordinate {ordinal} is '{tuple}', which has no latitude; KML coordinates are \
         longitude,latitude[,altitude]"
      ),
    )
  })?;
  let altitude = fields.next();
  if fields.next().is_some() {
    return Err(GeoError::new(
      GeoErrorKind::UnsupportedFormat,
      format!(
        "coordinate {ordinal} is '{tuple}', which has more than the three \
         longitude,latitude,altitude fields"
      ),
    ));
  }
  Ok(RoutePoint {
    longitude: number("longitude", longitude, ordinal)?,
    latitude: number("latitude", latitude, ordinal)?,
    altitude: match altitude {
      Some(raw) if !raw.trim().is_empty() => Some(number("altitude", raw, ordinal)?),
      _ => None,
    },
    timestamp: None,
  })
}

/// One `<gx:coord>longitude latitude altitude</gx:coord>`.
///
/// Space separated, unlike `<coordinates>`, and longitude first again. An empty
/// element is `None`: exporters emit one to mark a gap in a track.
pub fn parse_gx_coord(text: &str, ordinal: usize) -> Result<Option<RoutePoint>, GeoError> {
  let fields: Vec<&str> = text.split_whitespace().collect();
  if fields.is_empty() {
    return Ok(None);
  }
  if fields.len() < 2 {
    return Err(GeoError::new(
      GeoErrorKind::UnsupportedFormat,
      format!(
        "track point {ordinal} is '{}', which is not a longitude and a latitude",
        text.trim()
      ),
    ));
  }
  Ok(Some(RoutePoint {
    longitude: number("longitude", fields[0], ordinal)?,
    latitude: number("latitude", fields[1], ordinal)?,
    altitude: match fields.get(2) {
      Some(raw) => Some(number("altitude", raw, ordinal)?),
      None => None,
    },
    timestamp: None,
  }))
}

#[cfg(test)]
mod tests {
  use super::*;

  // -- sample documents -----------------------------------------------------

  /// A GPX 1.1 track, shaped the way Garmin, Strava and `gpx.py` write one.
  const GPX_TRACK: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<gpx version="1.1" creator="EmuFleet test" xmlns="http://www.topografix.com/GPX/1/1">
  <metadata>
    <name>Embankment to Tower Hill</name>
  </metadata>
  <trk>
    <name>Leg 1</name>
    <trkseg>
      <trkpt lat="51.5072" lon="-0.1276">
        <ele>12.4</ele>
        <time>2026-03-01T09:00:00Z</time>
      </trkpt>
      <trkpt lat="51.5081" lon="-0.1180">
        <ele>13.1</ele>
        <time>2026-03-01T09:00:30Z</time>
      </trkpt>
    </trkseg>
    <trkseg>
      <trkpt lat="51.5090" lon="-0.1000">
        <ele>9.8</ele>
        <time>2026-03-01T09:01:15Z</time>
      </trkpt>
    </trkseg>
  </trk>
</gpx>"#;

  /// A KML 2.2 `LineString`, with the `lon,lat,alt` triples the format uses.
  const KML_LINE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
  <Document>
    <name>Tokyo run</name>
    <Placemark>
      <name>Leg</name>
      <LineString>
        <tessellate>1</tessellate>
        <coordinates>
          139.7671,35.6812,20
          139.7700,35.6830,21.5
          139.7750,35.6850
        </coordinates>
      </LineString>
    </Placemark>
  </Document>
</kml>"#;

  fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
      (actual - expected).abs() <= tolerance,
      "expected {expected} +/- {tolerance}, got {actual}"
    );
  }

  // -- GPX ------------------------------------------------------------------

  #[test]
  fn a_gpx_track_reads_every_segment_in_order() {
    let route = parse_gpx(GPX_TRACK).expect("parse");
    assert_eq!(route.format, RouteFormat::Gpx);
    assert_eq!(route.points.len(), 3, "both segments belong to the track");
    close(route.points[0].latitude, 51.5072, 1e-9);
    close(route.points[0].longitude, -0.1276, 1e-9);
    close(route.points[2].latitude, 51.5090, 1e-9);
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);
  }

  #[test]
  fn gpx_attributes_carry_their_own_names_so_order_cannot_be_confused() {
    // London is 51.5 N, 0.13 W. If lat and lon were ever swapped this would be
    // in the Southern Ocean.
    let route = parse_gpx(GPX_TRACK).expect("parse");
    assert!(route.points[0].latitude > 51.0, "{:?}", route.points[0]);
    assert!(route.points[0].longitude < 0.0, "{:?}", route.points[0]);
  }

  #[test]
  fn gpx_elevation_and_time_are_read() {
    let route = parse_gpx(GPX_TRACK).expect("parse");
    close(route.points[0].altitude.expect("ele"), 12.4, 1e-9);
    let first = route.points[0].timestamp.expect("time");
    let second = route.points[1].timestamp.expect("time");
    assert_eq!((second - first).num_seconds(), 30);
  }

  #[test]
  fn a_gpx_name_comes_from_the_document_and_not_from_a_waypoint() {
    let route = parse_gpx(GPX_TRACK).expect("parse");
    assert_eq!(route.name.as_deref(), Some("Embankment to Tower Hill"));
  }

  #[test]
  fn a_gpx_route_is_used_when_there_is_no_track() {
    let xml = r#"<gpx version="1.1"><rte><name>Planned</name>
      <rtept lat="1.0" lon="2.0"/>
      <rtept lat="3.0" lon="4.0"><ele>5</ele></rtept>
    </rte></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    close(route.points[1].altitude.expect("ele"), 5.0, 1e-9);
    assert_eq!(route.name.as_deref(), Some("Planned"));
  }

  #[test]
  fn bare_waypoints_are_used_when_there_is_neither_a_track_nor_a_route() {
    let xml = r#"<gpx version="1.1">
      <wpt lat="1.0" lon="2.0"><name>Start</name></wpt>
      <wpt lat="3.0" lon="4.0"><name>End</name></wpt>
    </gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    // A waypoint's own <name> must not become the route's name.
    assert_eq!(route.name, None);
  }

  /// A recorded track annotated with points of interest is one route and some
  /// pins. Threading the marker through the pins would be wrong.
  #[test]
  fn waypoints_beside_a_track_are_ignored() {
    let xml = r#"<gpx version="1.1">
      <wpt lat="10.0" lon="20.0"/>
      <trk><trkseg>
        <trkpt lat="1.0" lon="2.0"/>
        <trkpt lat="3.0" lon="4.0"/>
      </trkseg></trk>
    </gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    close(route.points[0].latitude, 1.0, 1e-9);
  }

  #[test]
  fn a_namespaced_gpx_is_read_by_local_name() {
    let xml = r#"<gpx:gpx xmlns:gpx="http://www.topografix.com/GPX/1/1">
      <gpx:trk><gpx:trkseg>
        <gpx:trkpt lat="1.0" lon="2.0"><gpx:ele>3</gpx:ele></gpx:trkpt>
      </gpx:trkseg></gpx:trk>
    </gpx:gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 1);
    close(route.points[0].altitude.expect("ele"), 3.0, 1e-9);
  }

  #[test]
  fn a_self_closing_track_point_is_still_a_point() {
    let xml = r#"<gpx><trk><trkseg><trkpt lat="1.5" lon="2.5"/></trkseg></trk></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 1);
    close(route.points[0].latitude, 1.5, 1e-9);
  }

  #[test]
  fn a_point_with_no_latitude_is_fatal_and_says_which_point() {
    let xml = r#"<gpx><trk><trkseg>
      <trkpt lat="1.0" lon="2.0"/>
      <trkpt lon="4.0"/>
    </trkseg></trk></gpx>"#;
    let error = parse_gpx(xml).expect_err("missing lat");
    assert_eq!(error.kind, GeoErrorKind::UnsupportedFormat);
    assert!(error.message.contains("point 2"), "{}", error.message);
    assert!(error.message.contains("lat"), "{}", error.message);
  }

  #[test]
  fn a_latitude_that_is_not_a_number_is_fatal_and_quotes_it() {
    let xml = r#"<gpx><trk><trkseg><trkpt lat="north" lon="2.0"/></trkseg></trk></gpx>"#;
    let error = parse_gpx(xml).expect_err("bad lat");
    assert!(error.message.contains("'north'"), "{}", error.message);
  }

  /// A time that cannot be read must not lose the point, and must not be
  /// silent: the route still plays, at the assumed speed, and says why.
  #[test]
  fn an_unreadable_time_is_a_warning_rather_than_a_lost_point() {
    let xml = r#"<gpx><trk><trkseg>
      <trkpt lat="1.0" lon="2.0"><time>yesterday</time></trkpt>
      <trkpt lat="3.0" lon="4.0"><time>2026-03-01T09:00:00Z</time></trkpt>
    </trkseg></trk></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    assert_eq!(route.points[0].timestamp, None);
    assert_eq!(route.warnings.len(), 1);
    assert!(
      route.warnings[0].contains("yesterday"),
      "{:?}",
      route.warnings
    );
    assert!(!route.is_timed(), "one bad time disqualifies the pace");
  }

  /// C17: an empty optional element is no element. It must not reject the
  /// file, and there is nothing to warn about.
  #[test]
  fn empty_optional_elements_do_not_reject_the_file() {
    let xml = r#"<gpx><trk><trkseg>
      <trkpt lat="1.0" lon="2.0"><ele></ele><time></time></trkpt>
      <trkpt lat="3.0" lon="4.0"><ele/><time/></trkpt>
      <trkpt lat="5.0" lon="6.0"><ele> </ele><time>
      </time></trkpt>
    </trkseg></trk></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points.len(), 3);
    assert!(route.points.iter().all(|point| point.altitude.is_none()));
    assert!(route.points.iter().all(|point| point.timestamp.is_none()));
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);
  }

  #[test]
  fn an_elevation_that_is_not_a_number_is_a_warning_and_not_a_lost_file() {
    let xml = r#"<gpx><trk><trkseg>
      <trkpt lat="1.0" lon="2.0"><ele>high</ele></trkpt>
      <trkpt lat="3.0" lon="4.0"><ele>12.5</ele></trkpt>
    </trkseg></trk></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert_eq!(route.points[0].altitude, None);
    close(route.points[1].altitude.expect("ele"), 12.5, 1e-9);
    assert_eq!(route.warnings.len(), 1);
    assert!(route.warnings[0].contains("'high'"), "{:?}", route.warnings);
  }

  #[test]
  fn a_time_with_no_zone_is_read_as_utc() {
    let xml = r#"<gpx><trk><trkseg>
      <trkpt lat="1.0" lon="2.0"><time>2026-03-01T09:00:00</time></trkpt>
      <trkpt lat="3.0" lon="4.0"><time>2026-03-01T09:00:45</time></trkpt>
    </trkseg></trk></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    let gap = route.points[1].timestamp.expect("t") - route.points[0].timestamp.expect("t");
    assert_eq!(gap.num_seconds(), 45);
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);
  }

  #[test]
  fn a_fractional_second_time_is_read() {
    let xml = r#"<gpx><trk><trkseg>
      <trkpt lat="1.0" lon="2.0"><time>2026-03-01T09:00:00.250Z</time></trkpt>
    </trkseg></trk></gpx>"#;
    let route = parse_gpx(xml).expect("parse");
    assert!(route.points[0].timestamp.is_some());
  }

  #[test]
  fn broken_xml_is_reported_as_broken_xml_with_a_position() {
    let error = parse_gpx("<gpx><trk><trkseg></trk></gpx>").expect_err("mismatched");
    assert_eq!(error.kind, GeoErrorKind::UnsupportedFormat);
    assert!(error.message.contains("well-formed"), "{}", error.message);
    assert!(error.message.contains("byte"), "{}", error.message);
  }

  #[test]
  fn a_gpx_with_no_points_parses_to_an_empty_route_that_playback_then_refuses() {
    let route = parse_gpx(r#"<gpx version="1.1"><metadata/></gpx>"#).expect("parse");
    assert!(route.points.is_empty());
    let error = route.validate().expect_err("empty");
    assert_eq!(error.kind, GeoErrorKind::EmptyRoute);
  }

  #[test]
  fn warnings_are_capped_and_counted() {
    let mut xml = String::from("<gpx><trk><trkseg>");
    for index in 0..12 {
      xml.push_str(&format!(
        r#"<trkpt lat="1.{index}" lon="2.0"><time>nope</time></trkpt>"#
      ));
    }
    xml.push_str("</trkseg></trk></gpx>");
    let route = parse_gpx(&xml).expect("parse");
    assert_eq!(route.points.len(), 12);
    assert_eq!(route.warnings.len(), MAX_WARNINGS + 1);
    assert!(
      route.warnings.last().expect("last").contains("7 more"),
      "{:?}",
      route.warnings
    );
  }

  // -- KML ------------------------------------------------------------------

  /// The test that stops the whole KML half being silently mirrored. Tokyo is
  /// 35.68 N, 139.77 E: the two halves of the tuple cannot be mistaken for each
  /// other, because 139.77 is not a legal latitude.
  #[test]
  fn kml_coordinates_are_longitude_first() {
    let route = parse_kml(KML_LINE).expect("parse");
    assert_eq!(route.points.len(), 3);
    close(route.points[0].longitude, 139.7671, 1e-9);
    close(route.points[0].latitude, 35.6812, 1e-9);
    assert!(
      route.points[0].latitude.abs() <= 90.0,
      "a latitude past 90 degrees means the tuple was read backwards"
    );
  }

  #[test]
  fn kml_altitude_is_optional_within_one_document() {
    let route = parse_kml(KML_LINE).expect("parse");
    close(route.points[0].altitude.expect("alt"), 20.0, 1e-9);
    close(route.points[1].altitude.expect("alt"), 21.5, 1e-9);
    assert_eq!(route.points[2].altitude, None);
  }

  #[test]
  fn a_kml_name_is_taken_from_the_document() {
    let route = parse_kml(KML_LINE).expect("parse");
    assert_eq!(route.name.as_deref(), Some("Tokyo run"));
  }

  #[test]
  fn several_kml_geometries_concatenate_in_document_order() {
    let xml = r#"<kml><Document>
      <Placemark><LineString><coordinates>1,2 3,4</coordinates></LineString></Placemark>
      <Placemark><LineString><coordinates>5,6</coordinates></LineString></Placemark>
    </Document></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 3);
    close(route.points[2].longitude, 5.0, 1e-9);
  }

  #[test]
  fn a_kml_point_is_a_one_point_route() {
    let xml = r#"<kml><Placemark><Point><coordinates>139.7671,35.6812</coordinates></Point></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 1);
    close(route.points[0].latitude, 35.6812, 1e-9);
    assert_eq!(route.warnings.len(), 1);
    assert!(
      route.warnings[0].contains("one pin"),
      "{:?}",
      route.warnings
    );
  }

  /// C17: a pin beside a line is a point of interest, not a stop the marker
  /// has to visit.
  #[test]
  fn kml_pins_beside_a_line_are_not_route_points() {
    let xml = r#"<kml><Document>
      <Placemark><name>Start</name><Point><coordinates>50,50</coordinates></Point></Placemark>
      <Placemark><LineString><coordinates>1,2 3,4</coordinates></LineString></Placemark>
      <Placemark><name>Cafe</name><Point><coordinates>60,60</coordinates></Point></Placemark>
    </Document></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    close(route.points[0].longitude, 1.0, 1e-9);
    close(route.points[1].longitude, 3.0, 1e-9);
    assert!(route.warnings.is_empty(), "{:?}", route.warnings);
  }

  #[test]
  fn kml_pins_beside_a_track_are_not_route_points() {
    let xml = r#"<kml><Placemark><Point><coordinates>50,50</coordinates></Point></Placemark>
      <Placemark><gx:Track><gx:coord>1 2</gx:coord><gx:coord>3 4</gx:coord></gx:Track></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    close(route.points[0].longitude, 1.0, 1e-9);
  }

  #[test]
  fn kml_pins_alone_become_the_route_and_the_route_says_so() {
    let xml = r#"<kml><Document>
      <Placemark><Point><coordinates>1,2</coordinates></Point></Placemark>
      <Placemark><Point><coordinates>3,4</coordinates></Point></Placemark>
      <Placemark><Point><coordinates>5,6</coordinates></Point></Placemark>
    </Document></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 3);
    close(route.points[2].longitude, 5.0, 1e-9);
    assert_eq!(route.warnings.len(), 1);
    assert!(route.warnings[0].contains("3 pins"), "{:?}", route.warnings);
  }

  /// An area has no direction of travel, so its boundary is not a route.
  #[test]
  fn a_polygon_boundary_is_not_treated_as_a_path() {
    let xml = r#"<kml><Placemark><Polygon><outerBoundaryIs><LinearRing>
      <coordinates>0,0 1,0 1,1 0,0</coordinates>
    </LinearRing></outerBoundaryIs></Polygon></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert!(route.points.is_empty(), "{:?}", route.points);
  }

  #[test]
  fn a_gx_track_pairs_its_whens_with_its_coords() {
    let xml = r#"<kml xmlns:gx="http://www.google.com/kml/ext/2.2"><Placemark><gx:Track>
      <when>2026-03-01T09:00:00Z</when>
      <when>2026-03-01T09:00:20Z</when>
      <gx:coord>-0.1276 51.5072 12</gx:coord>
      <gx:coord>-0.1180 51.5081 13</gx:coord>
    </gx:Track></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    close(route.points[0].longitude, -0.1276, 1e-9);
    close(route.points[0].latitude, 51.5072, 1e-9);
    close(route.points[0].altitude.expect("alt"), 12.0, 1e-9);
    let gap = route.points[1].timestamp.expect("t") - route.points[0].timestamp.expect("t");
    assert_eq!(gap.num_seconds(), 20);
    assert!(route.is_timed());
  }

  #[test]
  fn a_gx_track_with_interleaved_whens_and_coords_still_pairs_up() {
    let xml = r#"<kml><Placemark><gx:Track>
      <when>2026-03-01T09:00:00Z</when>
      <gx:coord>1 2 3</gx:coord>
      <when>2026-03-01T09:00:10Z</when>
      <gx:coord>4 5 6</gx:coord>
    </gx:Track></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    assert_eq!(
      (route.points[1].timestamp.expect("t") - route.points[0].timestamp.expect("t")).num_seconds(),
      10
    );
  }

  #[test]
  fn a_track_with_more_whens_than_coords_warns_instead_of_shifting_them() {
    let xml = r#"<kml><Placemark><gx:Track>
      <when>2026-03-01T09:00:00Z</when>
      <when>2026-03-01T09:00:10Z</when>
      <when>2026-03-01T09:00:20Z</when>
      <gx:coord>1 2</gx:coord>
      <gx:coord>3 4</gx:coord>
    </gx:Track></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
    assert_eq!(route.warnings.len(), 1);
    assert!(route.warnings[0].contains('3'), "{:?}", route.warnings);
  }

  #[test]
  fn an_empty_gx_coord_marks_a_gap_and_is_skipped() {
    let xml = r#"<kml><Placemark><gx:Track>
      <gx:coord>1 2</gx:coord>
      <gx:coord></gx:coord>
      <gx:coord>3 4</gx:coord>
    </gx:Track></Placemark></kml>"#;
    let route = parse_kml(xml).expect("parse");
    assert_eq!(route.points.len(), 2);
  }

  // -- coordinate text ------------------------------------------------------

  #[test]
  fn coordinate_text_normalisation_keeps_tuples_whole() {
    assert_eq!(normalise_coordinate_text("1,2 3,4"), "1,2 3,4");
    assert_eq!(normalise_coordinate_text("1, 2 3, 4"), "1,2 3,4");
    assert_eq!(normalise_coordinate_text("1 , 2  3 , 4"), "1,2 3,4");
    assert_eq!(
      normalise_coordinate_text("\n  139.7671,35.6812,20\n  139.77,35.68\n"),
      "139.7671,35.6812,20 139.77,35.68"
    );
    assert_eq!(normalise_coordinate_text("   "), "");
  }

  #[test]
  fn spaced_out_coordinates_still_parse_as_two_points() {
    let points = parse_coordinates("139.7671, 35.6812, 20  139.7700 , 35.6830", 0).expect("parse");
    assert_eq!(points.len(), 2);
    close(points[1].latitude, 35.6830, 1e-9);
  }

  #[test]
  fn a_coordinate_tuple_with_only_one_field_is_refused_by_position() {
    let error = parse_coordinate_tuple("139.7671", 7).expect_err("one field");
    assert!(error.message.contains("coordinate 7"), "{}", error.message);
    assert!(
      error.message.contains("longitude,latitude"),
      "{}",
      error.message
    );
  }

  #[test]
  fn a_coordinate_tuple_with_four_fields_is_refused() {
    assert!(parse_coordinate_tuple("1,2,3,4", 1).is_err());
  }

  #[test]
  fn a_coordinate_tuple_with_a_word_in_it_quotes_the_word() {
    let error = parse_coordinate_tuple("1,north", 3).expect_err("bad");
    assert!(error.message.contains("'north'"), "{}", error.message);
  }

  #[test]
  fn a_gx_coord_with_one_field_is_refused() {
    assert!(parse_gx_coord("1", 1).is_err());
    assert_eq!(parse_gx_coord("   ", 1).expect("empty"), None);
  }

  // -- format detection -----------------------------------------------------

  #[test]
  fn the_format_is_taken_from_the_root_element_before_the_extension() {
    let path = Path::new("route.txt");
    assert_eq!(detect_format(GPX_TRACK, path), Some(RouteFormat::Gpx));
    assert_eq!(detect_format(KML_LINE, path), Some(RouteFormat::Kml));
    // A KML mislabelled .gpx is read as the KML it is.
    assert_eq!(
      detect_format(KML_LINE, Path::new("route.gpx")),
      Some(RouteFormat::Kml)
    );
  }

  #[test]
  fn the_extension_decides_when_the_content_says_nothing() {
    assert_eq!(
      detect_format("<something/>", Path::new("a.GPX")),
      Some(RouteFormat::Gpx)
    );
    assert_eq!(
      detect_format("<something/>", Path::new("a.kml")),
      Some(RouteFormat::Kml)
    );
    assert_eq!(detect_format("<something/>", Path::new("a.json")), None);
    assert_eq!(detect_format("", Path::new("a")), None);
  }

  #[test]
  fn sniffing_a_document_that_is_shorter_than_the_sniff_window_does_not_panic() {
    assert_eq!(
      detect_format("<gpx/>", Path::new("a")),
      Some(RouteFormat::Gpx)
    );
  }

  /// `&text[..4096]` panics when byte 4096 lands inside a multi-byte character,
  /// and a route file full of Japanese place names is exactly where that
  /// happens. Opening a file must never take the app down.
  #[test]
  fn sniffing_never_cuts_a_multi_byte_character_in_half() {
    // Pad with a 3-byte character so the 4096-byte mark lands mid-character.
    let padding = "\u{6771}".repeat(4096);
    let document = format!("<!-- {padding} --><gpx/>");
    assert!(!document.is_char_boundary(SNIFF_BYTES));
    // The root element is past the window, so detection falls to the extension.
    assert_eq!(
      detect_format(&document, Path::new("a.gpx")),
      Some(RouteFormat::Gpx)
    );
    assert!(sniff(&document).len() <= SNIFF_BYTES);
    // And a short document with a multi-byte tail is returned whole.
    assert_eq!(sniff("<gpx/>\u{6771}"), "<gpx/>\u{6771}");
  }

  #[test]
  fn a_name_wrapped_in_cdata_is_read() {
    let gpx = parse_gpx(
      r#"<gpx><metadata><name><![CDATA[Embankment & Tower]]></name></metadata>
        <trk><trkseg><trkpt lat="1" lon="2"/></trkseg></trk></gpx>"#,
    )
    .expect("parse");
    assert_eq!(gpx.name.as_deref(), Some("Embankment & Tower"));

    // Google Earth wraps almost every name in CDATA.
    let kml = parse_kml(
      r#"<kml><Document><name><![CDATA[Tokyo run]]></name>
        <Placemark><LineString><coordinates>1,2</coordinates></LineString></Placemark>
        </Document></kml>"#,
    )
    .expect("parse");
    assert_eq!(kml.name.as_deref(), Some("Tokyo run"));
  }

  #[test]
  fn a_numeric_character_reference_in_a_name_is_resolved() {
    let route = parse_gpx(
      r#"<gpx><metadata><name>North&#38;South &#x2014; ridge</name></metadata>
        <trk><trkseg><trkpt lat="1" lon="2"/></trkseg></trk></gpx>"#,
    )
    .expect("parse");
    assert_eq!(route.name.as_deref(), Some("North&South \u{2014} ridge"));
  }

  /// An entity this does not know is dropped rather than guessed at, and it
  /// must not take the surrounding text with it.
  #[test]
  fn an_unknown_entity_leaves_the_rest_of_the_name_intact() {
    let route = parse_gpx(
      r#"<gpx><metadata><name>North &nbsp; ridge</name></metadata>
        <trk><trkseg><trkpt lat="1" lon="2"/></trkseg></trk></gpx>"#,
    )
    .expect("parse");
    assert_eq!(route.name.as_deref(), Some("North  ridge"));
  }

  #[test]
  fn an_escaped_ampersand_in_a_name_is_resolved() {
    let route = parse_gpx(
      r#"<gpx><metadata><name>Bed &amp; breakfast</name></metadata>
        <trk><trkseg><trkpt lat="1" lon="2"/></trkseg></trk></gpx>"#,
    )
    .expect("parse");
    assert_eq!(route.name.as_deref(), Some("Bed & breakfast"));
  }

  // -- loading --------------------------------------------------------------

  #[test]
  fn loading_a_file_sets_its_source_and_keeps_the_documents_own_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("commute.gpx");
    std::fs::write(&path, GPX_TRACK).expect("write");
    let route = load(&path).expect("load");
    assert_eq!(route.points.len(), 3);
    assert_eq!(route.name.as_deref(), Some("Embankment to Tower Hill"));
    assert_eq!(
      route.source.as_deref(),
      Some(path.display().to_string().as_str())
    );
  }

  #[test]
  fn a_document_with_no_name_of_its_own_is_named_after_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("morning-drive.kml");
    std::fs::write(
      &path,
      r#"<kml><Placemark><LineString><coordinates>1,2 3,4</coordinates></LineString></Placemark></kml>"#,
    )
    .expect("write");
    let route = load(&path).expect("load");
    assert_eq!(route.name.as_deref(), Some("morning-drive"));
  }

  #[test]
  fn a_kmz_file_is_read_as_the_kml_inside_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    // Content first: the archive is read as one whatever its name says.
    for name in ["commute.kmz", "commute.gpx"] {
      let path = dir.path().join(name);
      std::fs::write(
        &path,
        super::super::kmz::tests::archive(&[("doc.kml", KML_LINE.as_bytes())]),
      )
      .expect("write");
      let route = load(&path).expect("load");
      assert_eq!(route.format, RouteFormat::Kml);
      assert_eq!(route.points.len(), 3);
      assert_eq!(route.name.as_deref(), Some("Tokyo run"));
    }
  }

  #[test]
  fn a_missing_file_names_the_path_it_tried() {
    let error = load(Path::new("/definitely/not/here.gpx")).expect_err("missing");
    assert_eq!(error.kind, GeoErrorKind::UnreadableFile);
    assert!(
      error.message.contains("/definitely/not/here.gpx"),
      "{}",
      error.message
    );
  }

  #[test]
  fn a_directory_is_refused_rather_than_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let error = load(dir.path()).expect_err("directory");
    assert_eq!(error.kind, GeoErrorKind::UnreadableFile);
    assert!(error.message.contains("not a file"), "{}", error.message);
  }

  #[test]
  fn a_file_that_is_neither_format_says_what_it_looked_for() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("notes.json");
    std::fs::write(&path, "{\"hello\": 1}").expect("write");
    let error = load(&path).expect_err("wrong format");
    assert_eq!(error.kind, GeoErrorKind::UnsupportedFormat);
    assert!(error.message.contains("<gpx>"), "{}", error.message);
  }

  #[test]
  fn a_file_that_is_not_utf8_says_so_rather_than_showing_an_os_error_alone() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("utf16.gpx");
    std::fs::write(&path, [0xff, 0xfe, 0x3c, 0x00]).expect("write");
    let error = load(&path).expect_err("not utf8");
    assert!(error.message.contains("UTF-8"), "{}", error.message);
  }

  #[test]
  fn a_loaded_route_can_be_planned_straight_away() {
    let route = parse(GPX_TRACK, RouteFormat::Gpx).expect("parse");
    let plan = super::super::route::plan(&route, &super::super::route::PlaybackOptions::default())
      .expect("plan");
    assert!(plan.timed, "the document's own timestamps should drive it");
    // 09:00:00 to 09:01:15.
    close(plan.total_seconds, 75.0, 1e-9);
  }
}
