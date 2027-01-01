//! Google's license for the Android files.
//!
//! BareAPK gets the files from Google's list of Android packages. The list
//! has the text, so a person can read it before the download.

use super::model::Licence;
use crate::download::http;
use quick_xml::Reader;
use quick_xml::events::Event;

const LIST: &str = "https://dl.google.com/android/repository/repository2-3.xml";
const ID: &str = "android-sdk-license";

pub async fn fetch() -> Result<Licence, String> {
  let list = http::text(LIST).await?;
  let text = find(&list)?.ok_or_else(|| format!("the list has no {ID}"))?;
  Ok(Licence {
    id: ID.to_string(),
    text,
  })
}

/// The text of `<license id="android-sdk-license">`. Pure.
fn find(list: &str) -> Result<Option<String>, String> {
  let mut reader = Reader::from_str(list);
  loop {
    let at = reader.buffer_position();
    let event = reader
      .read_event()
      .map_err(|error| format!("the list cannot be read at byte {at}: {error}"))?;
    match event {
      Event::Eof => return Ok(None),
      Event::Start(tag) if tag.local_name().as_ref() == "license" => {
        let is_ours = tag
          .attributes()
          .flatten()
          .any(|attribute| attribute.key.as_ref() == "id" && attribute.value == ID);
        if is_ours {
          let text = reader
            .read_text(tag.name())
            .map_err(|error| format!("the license cannot be read: {error}"))?;
          return quick_xml::escape::unescape(&text)
            .map(|text| Some(text.into_owned()))
            .map_err(|error| format!("the license cannot be read: {error}"));
        }
      }
      _ => {}
    }
  }
}

#[cfg(test)]
mod tests {
  use super::find;

  #[test]
  fn the_text_of_the_right_license_is_taken() {
    let list = r#"<?xml version="1.0"?>
      <sdk:sdk-repository xmlns:sdk="http://schemas.android.com/sdk/android/repo/repository2/03">
        <license id="android-googletv-license" type="text">Another</license>
        <license id="android-sdk-license" type="text">Terms &amp; Conditions
1. Introduction</license>
        <remotePackage path="emulator"><uses-license ref="android-sdk-license"/></remotePackage>
      </sdk:sdk-repository>"#;
    let text = find(list).expect("read").expect("there");
    assert_eq!(text, "Terms & Conditions\n1. Introduction");
    assert_eq!(find("<a></a>"), Ok(None));
    assert!(find("<a><license id=\"android-sdk-license\">").is_err());
  }
}
