//! The lines a write would change in a client's file, shown before it is
//! made. The token never shows.

use super::clients::ClientSpec;
use serde::{Deserialize, Serialize};

/// What the user is about to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
  Add,
  Update,
  Remove,
  AddAll,
  RemoveAll,
}

/// The changed lines of one client's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
  pub id: String,
  pub name: String,
  pub display_path: String,
  /// Line number, in the file now, of the first changed line.
  pub first_line: usize,
  /// The lines that go, in order.
  pub removed: Vec<String>,
  /// The lines that come, in order.
  pub added: Vec<String>,
  /// The file does not exist yet.
  pub creates_file: bool,
  /// The file goes, because it held only EmuFleet.
  pub deletes_file: bool,
  /// Why the write cannot be made.
  pub error: Option<String>,
}

/// Shown in place of the token.
const HIDDEN: &str = "••••••";

impl Preview {
  pub fn failed(spec: &ClientSpec, display_path: &str, error: String) -> Self {
    Self {
      id: spec.id.to_string(),
      name: spec.name.to_string(),
      display_path: display_path.to_string(),
      first_line: 0,
      removed: Vec::new(),
      added: Vec::new(),
      creates_file: false,
      deletes_file: false,
      error: Some(error),
    }
  }
}

/// The lines between the common start and the common end of `before` and
/// `after`. One entry changes at a time, so this is the change.
pub fn of(
  spec: &ClientSpec,
  display_path: &str,
  before: Option<&str>,
  after: Option<&str>,
  token: Option<&str>,
) -> Preview {
  let hide = |line: &str| match token {
    Some(token) if !token.is_empty() => line.replace(token, HIDDEN),
    _ => line.to_string(),
  };
  let old: Vec<&str> = before.unwrap_or_default().lines().collect();
  let new: Vec<&str> = after.unwrap_or_default().lines().collect();
  let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
  let tail = old[start..]
    .iter()
    .rev()
    .zip(new[start..].iter().rev())
    .take_while(|(a, b)| a == b)
    .count();
  Preview {
    id: spec.id.to_string(),
    name: spec.name.to_string(),
    display_path: display_path.to_string(),
    first_line: start + 1,
    removed: old[start..old.len() - tail]
      .iter()
      .map(|line| hide(line))
      .collect(),
    added: new[start..new.len() - tail]
      .iter()
      .map(|line| hide(line))
      .collect(),
    creates_file: before.is_none() && after.is_some(),
    deletes_file: before.is_some() && after.is_none(),
    error: None,
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn only_the_changed_lines_show_and_the_token_is_hidden() {
    let spec = super::super::clients::spec("cursor").expect("cursor");
    let before = "{\n  \"mcpServers\": {\n    \"a\": {}\n  }\n}\n";
    let after = "{\n  \"mcpServers\": {\n    \"a\": {},\n    \"emufleet\": { \"headers\": \"Bearer t0k3n\" }\n  }\n}\n";
    let preview = of(
      spec,
      "~/.cursor/mcp.json",
      Some(before),
      Some(after),
      Some("t0k3n"),
    );
    assert_eq!(preview.first_line, 3);
    assert_eq!(preview.removed, vec!["    \"a\": {}"]);
    assert_eq!(
      preview.added,
      vec![
        "    \"a\": {},".to_string(),
        format!("    \"emufleet\": {{ \"headers\": \"Bearer {HIDDEN}\" }}"),
      ]
    );
    assert!(!preview.creates_file && !preview.deletes_file);
    let created = of(spec, "x", None, Some("{}\n"), None);
    assert!(created.creates_file);
    assert_eq!(created.added, vec!["{}"]);
    assert!(of(spec, "x", Some("{}\n"), None, None).deletes_file);
  }
}
