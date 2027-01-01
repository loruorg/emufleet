//! The name that an app shows under its icon, read from its APK.
//!
//! It is `android:label` of `<application>` in the binary
//! `AndroidManifest.xml` ([`manifest`]), and usually a string resource that
//! `resources.arsc` holds ([`table`]).

mod chunk;
pub mod manifest;
pub mod table;

use manifest::Label;

/// The label from a manifest and, for a resource label, its table. A blank
/// label counts as none. Pure.
pub fn label_of(manifest: &[u8], table: Option<&[u8]>) -> Option<String> {
  let text = match manifest::application_label(manifest)? {
    Label::Text(text) => text,
    Label::Reference(id) => table::string(table?, id)?,
  };
  let text = text.trim();
  (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn a_resource_label_needs_the_table_and_a_literal_does_not() {
    let reference = include_bytes!("fixtures/reference.axml");
    let table = include_bytes!("fixtures/plain.arsc");
    assert_eq!(
      label_of(reference, Some(table)).as_deref(),
      Some("Label Probe")
    );
    assert_eq!(label_of(reference, None), None);
    assert_eq!(
      label_of(include_bytes!("fixtures/literal.axml"), None).as_deref(),
      Some("Plain Name")
    );
  }
}
