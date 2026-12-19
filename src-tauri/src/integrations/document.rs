//! A client's config file, parsed so that one server entry can change and the
//! rest of the file stays as the user wrote it.
//!
//! JSON and JSONC go through a concrete syntax tree: comments, key order,
//! indentation and trailing commas survive an edit. TOML goes through
//! `toml_edit`, which keeps comments and table order. YAML is read into an
//! insertion-ordered mapping for the values, and the changed entries are
//! written back line by line ([`super::yaml_text`]), so the other lines keep
//! their comments.
//!
//! A server map sits at a key path: `["mcpServers"]`, or `["mcp", "servers"]`
//! for a nested map. One key may itself hold a dot (`"amp.mcpServers"`).

use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstInputValue, CstObject, CstRootNode};
use serde_json::Value;
use toml_edit::{DocumentMut, Item, Table};
use yaml_rust2::yaml::Hash as YamlMap;
use yaml_rust2::{Yaml, YamlEmitter, YamlLoader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
  Json,
  Toml,
  Yaml,
}

impl Format {
  pub fn name(self) -> &'static str {
    match self {
      Self::Json => "JSON",
      Self::Toml => "TOML",
      Self::Yaml => "YAML",
    }
  }
}

/// A server entry with its keys in the order the client's docs show them.
/// `serde_json::Map` sorts keys, so the entry stays a list until written.
pub type Entry = Vec<(&'static str, Value)>;

pub enum Document {
  Json(CstRootNode),
  Toml(DocumentMut),
  Yaml(YamlFile),
}

/// A YAML file: its values, its text, and the entries changed since it was
/// read, by map path and name.
pub struct YamlFile {
  root: Yaml,
  text: String,
  touched: Vec<(Vec<String>, String)>,
}

impl YamlFile {
  fn touch(&mut self, path: &[&str], name: &str) {
    let key = (
      path.iter().map(|k| (*k).to_string()).collect(),
      name.to_string(),
    );
    if !self.touched.contains(&key) {
      self.touched.push(key);
    }
  }

  /// The entry `name` of the map at `path`, as it is now.
  fn entry(&self, path: &[String], name: &str) -> Option<&Yaml> {
    let mut node = &self.root;
    for key in path {
      node = match node {
        Yaml::Hash(map) => map.get(&Yaml::String(key.clone()))?,
        _ => return None,
      };
    }
    match node {
      Yaml::Hash(map) => map.get(&Yaml::String(name.to_string())),
      _ => None,
    }
  }

  /// The text with each changed entry spliced in, or `None` when a change is
  /// not one [`super::yaml_text::splice`] can make.
  fn spliced(&self) -> Option<String> {
    let mut text = self.text.clone();
    for (path, name) in &self.touched {
      let [key] = path.as_slice() else {
        return None;
      };
      text = super::yaml_text::splice(&text, key, name, self.entry(path, name))?;
    }
    Some(text)
  }

  fn emitted(&self) -> Result<String, String> {
    let mut text = String::new();
    YamlEmitter::new(&mut text)
      .dump(&self.root)
      .map_err(|e| format!("Could not write YAML: {e}"))?;
    // The emitter opens with a document marker the file never had.
    let body = text.strip_prefix("---\n").unwrap_or(&text);
    Ok(format!("{body}\n"))
  }
}

impl Document {
  /// Parse `text`. Empty text is an empty document.
  pub fn parse(text: &str, format: Format) -> Result<Self, String> {
    Ok(match format {
      Format::Json => {
        Self::Json(CstRootNode::parse(text, &ParseOptions::default()).map_err(|e| e.to_string())?)
      }
      Format::Toml => Self::Toml(text.parse::<DocumentMut>().map_err(|e| e.to_string())?),
      Format::Yaml => {
        let mut documents = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
        if documents.len() > 1 {
          return Err("The file holds more than one YAML document.".to_string());
        }
        Self::Yaml(YamlFile {
          root: documents.pop().unwrap_or(Yaml::Null),
          text: text.to_string(),
          touched: Vec::new(),
        })
      }
    })
  }

  fn json_map(root: &CstRootNode, path: &[&str]) -> Option<CstObject> {
    let mut object = root.object_value()?;
    for key in path {
      object = object.object_value(key)?;
    }
    Some(object)
  }

  /// The value at `path` as plain JSON, if there is one.
  pub fn value_at(&self, path: &[&str]) -> Option<Value> {
    match self {
      Self::Json(root) => match path.split_last() {
        None => root.to_serde_value(),
        Some((last, parents)) => Self::json_map(root, parents)?.get(last)?.to_serde_value(),
      },
      Self::Toml(doc) => {
        let mut item = doc.as_item();
        for key in path {
          item = item.as_table_like()?.get(key)?;
        }
        Some(toml_item_to_json(item))
      }
      Self::Yaml(file) => {
        let mut node = &file.root;
        for key in path {
          node = match node {
            Yaml::Hash(map) => map.get(&Yaml::String((*key).to_string()))?,
            _ => return None,
          };
        }
        Some(yaml_to_json(node))
      }
    }
  }

  /// Every entry of the server map at `path`, as plain JSON.
  pub fn entries(&self, path: &[&str]) -> Vec<(String, Value)> {
    match self.value_at(path) {
      Some(Value::Object(map)) => map.into_iter().collect(),
      _ => Vec::new(),
    }
  }

  /// Write `entry` under `name` in the map at `path`, replacing an entry of
  /// that name wholesale. Missing maps are created. A root or map that exists
  /// but is not a map is an error, never something to overwrite.
  pub fn set_entry(&mut self, path: &[&str], name: &str, entry: &Entry) -> Result<(), String> {
    let joined = path.join(".");
    match self {
      Self::Json(root) => {
        let mut map = root
          .object_value_or_create()
          .ok_or("The top level of the file is not a JSON object.")?;
        for key in path {
          map = map
            .object_value_or_create(key)
            .ok_or_else(|| format!("\"{joined}\" is not a JSON object."))?;
        }
        match map.get(name) {
          Some(prop) => prop.set_value(entry_to_cst(entry)),
          None => {
            map.append(name, entry_to_cst(entry));
          }
        }
      }
      Self::Toml(doc) => {
        let mut table: &mut dyn toml_edit::TableLike = doc.as_table_mut();
        for key in path {
          let item = table.entry(key).or_insert_with(|| {
            // Implicit: the entry renders as `[mcp_servers.emufleet]` with no
            // bare `[mcp_servers]` header above it.
            let mut table = Table::new();
            table.set_implicit(true);
            Item::Table(table)
          });
          table = item
            .as_table_like_mut()
            .ok_or_else(|| format!("\"{joined}\" is not a TOML table."))?;
        }
        table.insert(name, Item::Table(entry_to_toml(entry)?));
      }
      Self::Yaml(file) => {
        file.touch(path, name);
        if file.root.is_null() {
          file.root = Yaml::Hash(YamlMap::new());
        }
        let mut node = &mut file.root;
        for key in path {
          let Yaml::Hash(map) = node else {
            return Err(format!("\"{joined}\" is not a YAML mapping."));
          };
          node = map
            .entry(Yaml::String((*key).to_string()))
            .or_insert(Yaml::Null);
          if node.is_null() {
            *node = Yaml::Hash(YamlMap::new());
          }
        }
        let Yaml::Hash(map) = node else {
          return Err(format!("\"{joined}\" is not a YAML mapping."));
        };
        map.insert(Yaml::String(name.to_string()), entry_to_yaml(entry));
      }
    }
    Ok(())
  }

  /// Change single keys of the existing entry `name` in the map at `path`,
  /// and keep the rest of it, its comments included. `None` removes a key.
  pub fn patch_entry(
    &mut self,
    path: &[&str],
    name: &str,
    changes: &[(String, Option<Value>)],
  ) -> Result<(), String> {
    let not_a_map = || format!("The entry \"{name}\" is not a map.");
    match self {
      Self::Json(root) => {
        let entry = Self::json_map(root, path)
          .and_then(|map| map.object_value(name))
          .ok_or_else(not_a_map)?;
        for (key, value) in changes {
          match (entry.get(key), value) {
            (Some(prop), Some(value)) => prop.set_value(json_to_cst(value)),
            (None, Some(value)) => {
              entry.append(key, json_to_cst(value));
            }
            (Some(prop), None) => prop.remove(),
            (None, None) => {}
          }
        }
      }
      Self::Toml(doc) => {
        let mut table: Option<&mut dyn toml_edit::TableLike> = Some(doc.as_table_mut());
        for key in path {
          table = table
            .and_then(|t| t.get_mut(key))
            .and_then(Item::as_table_like_mut);
        }
        let entry = table
          .and_then(|t| t.get_mut(name))
          .and_then(Item::as_table_like_mut)
          .ok_or_else(not_a_map)?;
        for (key, value) in changes {
          match value {
            Some(value) => {
              entry.insert(key, Item::Value(json_to_toml(value)?));
            }
            None => {
              entry.remove(key);
            }
          }
        }
      }
      Self::Yaml(file) => {
        file.touch(path, name);
        let mut node = Some(&mut file.root);
        for key in path {
          node = match node {
            Some(Yaml::Hash(map)) => map.get_mut(&Yaml::String((*key).to_string())),
            _ => None,
          };
        }
        let Some(Yaml::Hash(map)) = node else {
          return Err(not_a_map());
        };
        let Some(Yaml::Hash(entry)) = map.get_mut(&Yaml::String(name.to_string())) else {
          return Err(not_a_map());
        };
        for (key, value) in changes {
          match value {
            Some(value) => {
              entry.insert(Yaml::String(key.clone()), json_to_yaml(value));
            }
            None => {
              entry.remove(&Yaml::String(key.clone()));
            }
          }
        }
      }
    }
    Ok(())
  }

  /// Remove the named entries from the map at `path`.
  pub fn remove_entries(&mut self, path: &[&str], names: &[String]) {
    match self {
      Self::Json(root) => {
        if let Some(map) = Self::json_map(root, path) {
          for name in names {
            if let Some(prop) = map.get(name) {
              prop.remove();
            }
          }
        }
      }
      Self::Toml(doc) => {
        let mut table: Option<&mut dyn toml_edit::TableLike> = Some(doc.as_table_mut());
        for key in path {
          table = table
            .and_then(|t| t.get_mut(key))
            .and_then(Item::as_table_like_mut);
        }
        if let Some(table) = table {
          for name in names {
            table.remove(name);
          }
        }
      }
      Self::Yaml(file) => {
        for name in names {
          file.touch(path, name);
        }
        let mut node = Some(&mut file.root);
        for key in path {
          node = match node {
            Some(Yaml::Hash(map)) => map.get_mut(&Yaml::String((*key).to_string())),
            _ => None,
          };
        }
        if let Some(Yaml::Hash(map)) = node {
          for name in names {
            map.remove(&Yaml::String(name.clone()));
          }
        }
      }
    }
  }

  pub fn to_text(&self) -> Result<String, String> {
    match self {
      Self::Json(root) => Ok(root.to_string()),
      Self::Toml(doc) => Ok(doc.to_string()),
      Self::Yaml(file) => file.spliced().map_or_else(|| file.emitted(), Ok),
    }
  }
}

/// `text` as plain JSON with no comments or trailing commas, for a client
/// that refuses them. Text that is plain JSON already is returned unchanged.
pub fn strict_json(text: &str) -> Result<String, String> {
  if serde_json::from_str::<Value>(text).is_ok() {
    return Ok(text.to_string());
  }
  let value = CstRootNode::parse(text, &ParseOptions::default())
    .map_err(|e| e.to_string())?
    .to_serde_value()
    .unwrap_or_else(|| serde_json::json!({}));
  serde_json::to_string_pretty(&value)
    .map(|text| text + "\n")
    .map_err(|e| e.to_string())
}

fn json_to_cst(value: &Value) -> CstInputValue {
  match value {
    Value::Null => CstInputValue::Null,
    Value::Bool(b) => CstInputValue::Bool(*b),
    Value::Number(n) => CstInputValue::Number(n.to_string()),
    Value::String(s) => CstInputValue::String(s.clone()),
    Value::Array(items) => CstInputValue::Array(items.iter().map(json_to_cst).collect()),
    Value::Object(map) => CstInputValue::Object(
      map
        .iter()
        .map(|(key, value)| (key.clone(), json_to_cst(value)))
        .collect(),
    ),
  }
}

fn entry_to_cst(entry: &Entry) -> CstInputValue {
  CstInputValue::Object(
    entry
      .iter()
      .map(|(key, value)| ((*key).to_string(), json_to_cst(value)))
      .collect(),
  )
}

fn json_to_toml(value: &Value) -> Result<toml_edit::Value, String> {
  Ok(match value {
    Value::Null => return Err("TOML has no null value.".to_string()),
    Value::Bool(b) => toml_edit::Value::from(*b),
    Value::Number(n) => match (n.as_i64(), n.as_f64()) {
      (Some(i), _) => toml_edit::Value::from(i),
      (None, Some(f)) => toml_edit::Value::from(f),
      (None, None) => return Err(format!("{n} does not fit a TOML number.")),
    },
    Value::String(s) => toml_edit::Value::from(s.as_str()),
    Value::Array(items) => toml_edit::Value::Array(
      items
        .iter()
        .map(json_to_toml)
        .collect::<Result<toml_edit::Array, String>>()?,
    ),
    Value::Object(map) => toml_edit::Value::InlineTable(
      map
        .iter()
        .map(|(key, value)| json_to_toml(value).map(|v| (key.clone(), v)))
        .collect::<Result<toml_edit::InlineTable, String>>()?,
    ),
  })
}

fn entry_to_toml(entry: &Entry) -> Result<Table, String> {
  let mut table = Table::new();
  for (key, value) in entry {
    table.insert(key, Item::Value(json_to_toml(value)?));
  }
  Ok(table)
}

fn toml_value_to_json(value: &toml_edit::Value) -> Value {
  match value {
    toml_edit::Value::String(s) => Value::from(s.value().as_str()),
    toml_edit::Value::Integer(i) => Value::from(*i.value()),
    toml_edit::Value::Float(f) => Value::from(*f.value()),
    toml_edit::Value::Boolean(b) => Value::from(*b.value()),
    toml_edit::Value::Datetime(d) => Value::from(d.value().to_string()),
    toml_edit::Value::Array(items) => Value::Array(items.iter().map(toml_value_to_json).collect()),
    toml_edit::Value::InlineTable(table) => Value::Object(
      table
        .iter()
        .map(|(key, value)| (key.to_string(), toml_value_to_json(value)))
        .collect(),
    ),
  }
}

fn toml_item_to_json(item: &Item) -> Value {
  match item {
    Item::None => Value::Null,
    Item::Value(value) => toml_value_to_json(value),
    Item::Table(table) => Value::Object(
      table
        .iter()
        .map(|(key, item)| (key.to_string(), toml_item_to_json(item)))
        .collect(),
    ),
    Item::ArrayOfTables(tables) => Value::Array(
      tables
        .iter()
        .map(|table| {
          Value::Object(
            table
              .iter()
              .map(|(key, item)| (key.to_string(), toml_item_to_json(item)))
              .collect(),
          )
        })
        .collect(),
    ),
  }
}

fn json_to_yaml(value: &Value) -> Yaml {
  match value {
    Value::Null => Yaml::Null,
    Value::Bool(b) => Yaml::Boolean(*b),
    Value::Number(n) => match n.as_i64() {
      Some(i) => Yaml::Integer(i),
      None => Yaml::Real(n.to_string()),
    },
    Value::String(s) => Yaml::String(s.clone()),
    Value::Array(items) => Yaml::Array(items.iter().map(json_to_yaml).collect()),
    Value::Object(map) => Yaml::Hash(
      map
        .iter()
        .map(|(k, v)| (Yaml::String(k.clone()), json_to_yaml(v)))
        .collect(),
    ),
  }
}

/// A YAML value as plain JSON, for inspection. Keys that are not strings and
/// values JSON cannot hold read as null.
fn yaml_to_json(value: &Yaml) -> Value {
  match value {
    Yaml::Boolean(b) => Value::Bool(*b),
    Yaml::Integer(i) => Value::from(*i),
    Yaml::Real(text) => text
      .parse::<f64>()
      .ok()
      .and_then(serde_json::Number::from_f64)
      .map_or(Value::Null, Value::Number),
    Yaml::String(s) => Value::String(s.clone()),
    Yaml::Array(items) => Value::Array(items.iter().map(yaml_to_json).collect()),
    Yaml::Hash(map) => Value::Object(
      map
        .iter()
        .filter_map(|(k, v)| Some((k.as_str()?.to_string(), yaml_to_json(v))))
        .collect(),
    ),
    _ => Value::Null,
  }
}

fn entry_to_yaml(entry: &Entry) -> Yaml {
  Yaml::Hash(
    entry
      .iter()
      .map(|(key, value)| (Yaml::String((*key).to_string()), json_to_yaml(value)))
      .collect(),
  )
}
