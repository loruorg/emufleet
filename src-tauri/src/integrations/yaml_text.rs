//! One entry of a YAML file changed line by line, so the rest of the file
//! keeps its comments, blank lines and quoting. A YAML library reads the file
//! into values and writes it back without the comments.
//!
//! The entry sits in a mapping under one top-level key, such as Goose's
//! `extensions:`. A layout this does not read line by line, such as a flow
//! mapping (`extensions: {}`), gives `None`, and the caller writes the whole
//! file.

use yaml_rust2::yaml::Hash as YamlMap;
use yaml_rust2::{Yaml, YamlEmitter};

/// Indent of a new mapping's entries.
const NEW_INDENT: usize = 2;

fn indent(line: &str) -> usize {
  line.len() - line.trim_start_matches(' ').len()
}

fn blank(line: &str) -> bool {
  line.trim().is_empty()
}

fn comment(line: &str) -> bool {
  line.trim_start().starts_with('#')
}

/// The key a `key: ...` line names, without quotes.
fn key_of(line: &str) -> Option<&str> {
  let body = line.trim_start();
  let (key, rest) = if let Some(quoted) = body.strip_prefix('"') {
    let end = quoted.find('"')?;
    (&quoted[..end], &quoted[end + 1..])
  } else if let Some(quoted) = body.strip_prefix('\'') {
    let end = quoted.find('\'')?;
    (&quoted[..end], &quoted[end + 1..])
  } else {
    let end = body.find(':')?;
    (body[..end].trim_end(), &body[end..])
  };
  rest.trim_start().starts_with(':').then_some(key)
}

/// True when the value after `key:` on its line is empty or a comment, so
/// the mapping follows on the next lines.
fn opens_block(line: &str) -> bool {
  let Some(colon) = line.find(':') else {
    return false;
  };
  let rest = line[colon + 1..].trim();
  rest.is_empty() || rest.starts_with('#')
}

/// `name: entry` as YAML lines, each indented by `by` spaces.
fn emit(name: &str, entry: &Yaml, by: usize) -> Option<String> {
  let mut map = YamlMap::new();
  map.insert(Yaml::String(name.to_string()), entry.clone());
  let mut text = String::new();
  YamlEmitter::new(&mut text).dump(&Yaml::Hash(map)).ok()?;
  let body = text.strip_prefix("---\n").unwrap_or(&text);
  let pad = " ".repeat(by);
  Some(body.lines().map(|line| format!("{pad}{line}\n")).collect())
}

/// `text` with the entry `name` of the mapping under the top-level `key`
/// replaced by `entry`, added, or removed when `entry` is `None`.
pub fn splice(text: &str, key: &str, name: &str, entry: Option<&Yaml>) -> Option<String> {
  let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
  let Some(head) = lines
    .iter()
    .position(|line| indent(line) == 0 && !comment(line) && key_of(line) == Some(key))
  else {
    let Some(entry) = entry else {
      return Some(text.to_string());
    };
    let mut out = text.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
      out.push('\n');
    }
    out.push_str(&format!("{key}:\n"));
    out.push_str(&emit(name, entry, NEW_INDENT)?);
    return Some(out);
  };
  if !opens_block(&lines[head]) {
    return None;
  }
  // The mapping runs to the next line at column 0 that is neither blank nor
  // a comment.
  let end = lines[head + 1..]
    .iter()
    .position(|line| indent(line) == 0 && !blank(line) && !comment(line))
    .map_or(lines.len(), |at| head + 1 + at);
  let content: Vec<usize> = (head + 1..end)
    .filter(|&at| !blank(&lines[at]) && !comment(&lines[at]))
    .collect();
  let child = content.first().map_or(NEW_INDENT, |&at| indent(&lines[at]));
  if content
    .iter()
    .any(|&at| indent(&lines[at]) == child && lines[at].trim_start().starts_with('-'))
  {
    return None;
  }
  let found = content
    .iter()
    .copied()
    .find(|&at| indent(&lines[at]) == child && key_of(&lines[at]) == Some(name));
  match (found, entry) {
    (Some(start), entry) => {
      let mut stop = (start + 1..end)
        .find(|&at| !blank(&lines[at]) && indent(&lines[at]) <= child)
        .unwrap_or(end);
      while stop > start + 1 && blank(&lines[stop - 1]) {
        stop -= 1;
      }
      let replacement = match entry {
        Some(entry) => emit(name, entry, child)?,
        None => String::new(),
      };
      lines.splice(start..stop, std::iter::once(replacement));
    }
    (None, Some(entry)) => {
      let after = content.last().map_or(head, |&last| {
        // The last line that belongs to the last entry.
        (last..end)
          .rev()
          .find(|&at| !blank(&lines[at]) && indent(&lines[at]) > 0)
          .unwrap_or(last)
      });
      if !lines[after].ends_with('\n') {
        lines[after].push('\n');
      }
      lines.insert(after + 1, emit(name, entry, child)?);
    }
    (None, None) => {}
  }
  Some(lines.concat())
}

#[cfg(test)]
mod tests {
  use super::*;
  use yaml_rust2::YamlLoader;

  fn entry(text: &str) -> Yaml {
    YamlLoader::load_from_str(text).expect("yaml").remove(0)
  }

  const GOOSE: &str = "# Goose config\nGOOSE_PROVIDER: anthropic # the provider\nextensions:\n  # my tools\n  developer:\n    enabled: true # keep\n    type: builtin\n\n  emufleet:\n    type: streamable_http\n    uri: http://127.0.0.1:1/mcp\n\n  memory:\n    enabled: false\nGOOSE_MODEL: x\n";

  #[test]
  fn a_replaced_entry_leaves_every_other_line_alone() {
    let new = entry("type: streamable_http\nuri: http://127.0.0.1:2/mcp\n");
    let text = splice(GOOSE, "extensions", "emufleet", Some(&new)).expect("splice");
    assert!(text.contains("# Goose config\n"));
    assert!(text.contains("GOOSE_PROVIDER: anthropic # the provider\n"));
    assert!(text.contains("  # my tools\n"));
    assert!(text.contains("    enabled: true # keep\n"));
    assert!(
      text
        .contains("  emufleet:\n    type: streamable_http\n    uri: \"http://127.0.0.1:2/mcp\"\n")
        || text.contains("    uri: http://127.0.0.1:2/mcp\n"),
      "{text}"
    );
    assert!(!text.contains("127.0.0.1:1"));
    assert!(
      text.contains("\n\n  memory:\n    enabled: false\nGOOSE_MODEL: x\n"),
      "{text}"
    );
    let parsed = YamlLoader::load_from_str(&text).expect("still yaml");
    assert_eq!(
      parsed[0]["extensions"]["memory"]["enabled"],
      Yaml::Boolean(false)
    );
  }

  #[test]
  fn an_entry_is_added_after_the_last_and_removed_with_its_lines() {
    let new = entry("enabled: true\n");
    let without = splice(GOOSE, "extensions", "emufleet", None).expect("remove");
    assert!(!without.contains("emufleet"));
    assert!(without.contains("  memory:\n"));
    let added = splice(&without, "extensions", "emufleet", Some(&new)).expect("add");
    let parsed = YamlLoader::load_from_str(&added).expect("yaml");
    assert_eq!(
      parsed[0]["extensions"]["emufleet"]["enabled"],
      Yaml::Boolean(true)
    );
    assert_eq!(parsed[0]["GOOSE_MODEL"], Yaml::String("x".into()));
    assert!(added.contains("# my tools"));
  }

  #[test]
  fn a_missing_mapping_is_appended_and_a_flow_mapping_is_refused() {
    let new = entry("enabled: true\n");
    let added = splice(
      "GOOSE_MODEL: x # pick",
      "extensions",
      "emufleet",
      Some(&new),
    )
    .expect("add");
    assert_eq!(
      added,
      "GOOSE_MODEL: x # pick\nextensions:\n  emufleet:\n    enabled: true\n"
    );
    assert_eq!(
      splice("extensions: {}\n", "extensions", "emufleet", Some(&new)),
      None
    );
    assert_eq!(
      splice("a: 1\n", "extensions", "emufleet", None).as_deref(),
      Some("a: 1\n")
    );
  }
}
