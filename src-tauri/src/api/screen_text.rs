//! Where a text is on the screen, for `tap` with `text`.
//!
//! `uiautomator dump` writes the window in front as XML: each element with its
//! text and its bounds, in pixels of the screen as it is turned. It gives
//! nothing while the screen moves, and Android stops it while a new device
//! still starts its apps, so an empty dump is tried again.

use super::app::adb_error;
use super::backend::ApiError;
use crate::adb::Adb;
use crate::adb::serial::Serial;
use crate::adb::shell::{self, Quoting};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::time::Duration;

const FILE: &str = "/data/local/tmp/emufleet-screen.xml";
const TRIES: usize = 5;
const PAUSE: Duration = Duration::from_secs(1);
const TIMEOUT: Duration = Duration::from_secs(20);
/// How many texts an error names.
const NAMED: usize = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Element {
  text: String,
  left: i32,
  top: i32,
  right: i32,
  bottom: i32,
}

impl Element {
  fn area(&self) -> i64 {
    i64::from(self.right - self.left) * i64::from(self.bottom - self.top)
  }

  fn center(&self) -> (f64, f64) {
    (
      f64::from(self.left + self.right) / 2.0,
      f64::from(self.top + self.bottom) / 2.0,
    )
  }

  fn holds(&self, (x, y): (f64, f64)) -> bool {
    (f64::from(self.left)..=f64::from(self.right)).contains(&x)
      && (f64::from(self.top)..=f64::from(self.bottom)).contains(&y)
  }
}

fn attribute(node: &BytesStart, key: &str) -> Option<String> {
  let raw = node
    .attributes()
    .with_checks(false)
    .flatten()
    .find(|a| a.key.as_ref() == key)?
    .value
    .into_owned();
  Some(quick_xml::escape::unescape(&raw).map_or_else(|_| raw.clone(), |text| text.into_owned()))
}

/// `[left,top][right,bottom]`.
fn bounds(text: &str) -> Option<[i32; 4]> {
  let numbers: Vec<i32> = text
    .split(|c: char| !c.is_ascii_digit() && c != '-')
    .filter(|part| !part.is_empty())
    .map(str::parse)
    .collect::<Result<_, _>>()
    .ok()?;
  numbers.try_into().ok()
}

/// The elements of a dump that show a text, or that a screen reader names, and
/// that have a size. `None` when there is no dump.
fn elements(xml: &str) -> Option<Vec<Element>> {
  let mut reader = Reader::from_str(xml);
  let mut found = Vec::new();
  let mut any = false;
  loop {
    match reader.read_event() {
      Ok(Event::Start(node) | Event::Empty(node)) if node.name().as_ref() == "node" => {
        any = true;
        let label = ["text", "content-desc"]
          .iter()
          .filter_map(|key| attribute(&node, key))
          .map(|text| text.trim().to_string())
          .find(|text| !text.is_empty());
        let place = attribute(&node, "bounds").and_then(|text| bounds(&text));
        if let (Some(text), Some([left, top, right, bottom])) = (label, place)
          && right > left
          && bottom > top
        {
          found.push(Element {
            text,
            left,
            top,
            right,
            bottom,
          });
        }
      }
      Ok(Event::Eof) | Err(_) => break,
      Ok(_) => {}
    }
  }
  any.then_some(found)
}

/// The middle of the element that shows `wanted`: the whole text first, then a
/// part of it, both without upper and lower case. Pure.
fn place_of(elements: &[Element], wanted: &str) -> Result<(f64, f64), ApiError> {
  let wanted = wanted.trim().to_lowercase();
  let with = |test: &dyn Fn(&str) -> bool| -> Vec<&Element> {
    elements
      .iter()
      .filter(|element| test(&element.text.to_lowercase()))
      .collect()
  };
  let mut matches = with(&|text| text == wanted);
  if matches.is_empty() {
    matches = with(&|text| text.contains(&wanted));
  }
  let Some(best) = matches.iter().min_by_key(|element| element.area()) else {
    let mut texts: Vec<String> = Vec::new();
    for element in elements {
      let text = format!("\"{}\"", element.text);
      if !texts.contains(&text) && texts.len() < NAMED {
        texts.push(text);
      }
    }
    return Err(ApiError::not_found(if texts.is_empty() {
      "The window in front shows no text. Take a screenshot and tap with x and y.".to_string()
    } else {
      format!(
        "No element shows this text. The window in front shows: {}.",
        texts.join(", ")
      )
    }));
  };
  let center = best.center();
  // A button and the text in it are two elements at one place.
  if matches.iter().all(|element| element.holds(center)) {
    Ok(center)
  } else {
    Err(ApiError::conflict(format!(
      "{} elements show this text. Give more of the text, or take a screenshot and tap with x and y.",
      matches.len()
    )))
  }
}

/// The middle of the element that shows `wanted`, in pixels.
pub async fn find(adb: &Adb, serial: &Serial, wanted: &str) -> Result<(f64, f64), ApiError> {
  let command = format!("rm -f {FILE}; uiautomator dump {FILE} >&2; cat {FILE}; rm -f {FILE}");
  let mut said = String::new();
  for attempt in 0..TRIES {
    if attempt > 0 {
      tokio::time::sleep(PAUSE).await;
    }
    let captured = shell::run(
      adb,
      serial,
      std::slice::from_ref(&command),
      Quoting::Raw,
      TIMEOUT,
    )
    .await
    .map_err(adb_error)?;
    if let Some(elements) = elements(&captured.stdout_text()) {
      return place_of(&elements, wanted);
    }
    said = captured
      .stderr_text()
      .lines()
      .next()
      .unwrap_or_default()
      .trim()
      .to_string();
  }
  Err(ApiError::unavailable(format!(
    "Android did not give the texts on the screen ({said}). Call tap again when the screen stands still, or tap with x and y."
  )))
}

#[cfg(test)]
mod tests {
  use super::*;

  const SETTINGS: &str = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0"><node index="0" text="" content-desc="" bounds="[0,0][1080,2424]">
<node text="" content-desc="Network &amp; internet" bounds="[0,640][1080,800]"><node text="Network &amp; internet" content-desc="" bounds="[180,680][600,740]" /></node>
<node text="Apps" content-desc="" bounds="[180,860][280,920]" />
<node text="Default apps" content-desc="" bounds="[180,930][480,980]" />
<node text="Gone" content-desc="" bounds="[0,0][0,0]" />
</node></hierarchy>"#;

  fn settings() -> Vec<Element> {
    elements(SETTINGS).expect("a dump")
  }

  #[test]
  fn the_smallest_element_with_the_text_is_tapped() {
    assert_eq!(
      place_of(&settings(), "network & internet"),
      Ok((390.0, 710.0))
    );
    assert_eq!(place_of(&settings(), "Network"), Ok((390.0, 710.0)));
  }

  #[test]
  fn the_whole_text_wins_over_a_part_of_another() {
    assert_eq!(place_of(&settings(), "Apps"), Ok((230.0, 890.0)));
  }

  #[test]
  fn a_text_at_two_places_is_refused() {
    let error = place_of(&settings(), "app").expect_err("two rows");
    assert_eq!(error.status, 409);
    assert!(error.message.starts_with("2 elements"), "{}", error.message);
  }

  #[test]
  fn a_missing_text_names_the_texts_that_are_there() {
    let error = place_of(&settings(), "Wait").expect_err("no such text");
    assert_eq!(error.status, 404);
    assert!(
      error
        .message
        .contains("\"Network & internet\", \"Apps\", \"Default apps\"."),
      "{}",
      error.message
    );
  }

  #[test]
  fn an_empty_answer_is_no_dump() {
    assert_eq!(elements(""), None);
    assert_eq!(
      elements("ERROR: null root node returned by UiTestAutomationBridge."),
      None
    );
  }
}
