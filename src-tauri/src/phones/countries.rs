//! The countries that a phone can be in: languages, time zones with the place
//! of their city, and operators.
//!
//! Places and zones are those of the public time zone database. Operator codes
//! are the public ones of each country. `numbers` are ranges that the office
//! of a country keeps free for films and examples, so a made phone number
//! never belongs to a person. A country without such a range gives none, as
//! many SIM cards do.

use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Country {
  /// ISO 3166-1, two big letters.
  pub code: String,
  /// For numbers of phones and SIM cards.
  pub calling: String,
  /// The first one is the usual one, as in the lists below.
  pub locales: Vec<String>,
  pub is_24_hour: bool,
  pub zones: Vec<Zone>,
  pub operators: Vec<Operator>,
  pub numbers: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Zone {
  pub name: String,
  pub latitude: f64,
  pub longitude: f64,
  /// Meters.
  pub altitude: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operator {
  pub name: String,
  /// Country and network code.
  pub code: String,
}

/// A country as a picker shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
  pub code: String,
  pub locales: Vec<String>,
  pub time_zones: Vec<String>,
  pub operators: Vec<Operator>,
}

/// Old names of zones that systems still give.
const RENAMED: [(&str, &str); 7] = [
  ("Asia/Calcutta", "Asia/Kolkata"),
  ("Asia/Katmandu", "Asia/Kathmandu"),
  ("Asia/Rangoon", "Asia/Yangon"),
  ("Asia/Saigon", "Asia/Ho_Chi_Minh"),
  ("Europe/Kiev", "Europe/Kyiv"),
  ("America/Buenos_Aires", "America/Argentina/Buenos_Aires"),
  ("America/Indianapolis", "America/Indiana/Indianapolis"),
];

static ALL: LazyLock<Vec<Country>> = LazyLock::new(|| {
  serde_json::from_str(include_str!("countries.json")).expect("the table of countries")
});

impl Country {
  pub fn find(code: &str) -> Option<&'static Self> {
    ALL.iter().find(|country| country.code == code)
  }

  /// The country of a time zone.
  pub fn of_zone(zone: &str) -> Option<&'static Self> {
    ALL.iter().find(|country| country.zone(zone).is_some())
  }

  pub fn zone(&self, name: &str) -> Option<&Zone> {
    let now = RENAMED.iter().find(|(old, _)| *old == name);
    let name = now.map_or(name, |(_, now)| now);
    self.zones.iter().find(|zone| zone.name == name)
  }

  /// The operator with this code, and its country.
  pub fn with_operator(code: &str) -> Option<(&'static Self, &'static Operator)> {
    ALL.iter().find_map(|country| {
      let operator = country.operators.iter().find(|known| known.code == code)?;
      Some((country, operator))
    })
  }

  pub fn choices() -> Vec<Choice> {
    let all = ALL.iter().map(|country| Choice {
      code: country.code.clone(),
      locales: country.locales.clone(),
      time_zones: country.zones.iter().map(|zone| zone.name.clone()).collect(),
      operators: country.operators.clone(),
    });
    all.collect()
  }
}

impl Operator {
  /// Country code and network code.
  pub fn parts(code: &str) -> (&str, &str) {
    code.split_at(code.len().min(3))
  }
}

/// The country of this computer, by its time zone. That is a setting here, so
/// nobody else is asked.
pub fn here() -> (&'static Country, &'static Zone) {
  let name = iana_time_zone::get_timezone().unwrap_or_default();
  let country = Country::of_zone(&name).unwrap_or(&ALL[0]);
  (country, country.zone(&name).unwrap_or(&country.zones[0]))
}

#[cfg(test)]
mod tests {
  use super::*;
  use std::collections::HashSet;

  #[test]
  fn each_country_is_complete_and_its_own() {
    assert!(ALL.len() >= 100);
    let codes: HashSet<&str> = ALL.iter().map(|country| country.code.as_str()).collect();
    assert_eq!(codes.len(), ALL.len());
    for country in ALL.iter() {
      let code = &country.code;
      assert!(!country.operators.is_empty() && !country.zones.is_empty());
      assert!(!country.calling.is_empty() && country.calling.parse::<u16>().is_ok());
      for locale in &country.locales {
        assert!(locale.ends_with(&format!("-{code}")), "{code}: {locale}");
      }
      let first = Operator::parts(&country.operators[0].code).0;
      for operator in &country.operators {
        assert!(matches!(operator.code.len(), 5 | 6), "{operator:?}");
        let known = Country::with_operator(&operator.code).expect("operator");
        assert_eq!(known.0.code, *code, "{operator:?}");
        // One country has one code, or codes next to each other.
        assert_eq!(first[..2], operator.code[..2], "{code}");
      }
      for number in &country.numbers {
        assert!(number.starts_with(&format!("+{}", country.calling)));
      }
    }
  }

  #[test]
  fn a_time_zone_belongs_to_one_country() {
    let of = |zone| Country::of_zone(zone).map(|country| country.code.as_str());
    assert_eq!(of("Europe/Berlin"), Some("DE"));
    assert_eq!(of("America/Chicago"), Some("US"));
    assert_eq!(of("Asia/Kolkata"), Some("IN"));
    assert_eq!(of("Asia/Calcutta"), Some("IN"));
    assert_eq!(of("Mars/Base"), None);
    let all: Vec<&Zone> = ALL.iter().flat_map(|country| &country.zones).collect();
    let names: HashSet<&str> = all.iter().map(|zone| zone.name.as_str()).collect();
    assert_eq!(names.len(), all.len());
  }

  #[test]
  fn this_computer_is_in_some_country() {
    let (country, zone) = here();
    assert_eq!(country.zone(&zone.name), Some(zone));
  }
}
