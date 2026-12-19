//! The AI clients EmuFleet can add itself to: where each keeps its global MCP
//! config, how that file is written, and how to tell the client is installed.

use super::document::Format;
use super::env::{ClientEnv, Platform};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
  DesktopApp,
  Editor,
  EditorExtension,
  Cli,
}

/// How a client reaches EmuFleet. `Http` writes the local URL and the bearer
/// token. `Stdio` starts the bridge, which reads the port and the token itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
  Http,
  Stdio,
}

#[derive(Debug)]
pub struct ClientSpec {
  pub id: &'static str,
  pub name: &'static str,
  pub category: Category,
  pub format: Format,
  /// Where the server map sits in the file, one key per level.
  pub servers: &'static [&'static str],
  pub transport: Transport,
  /// The client refuses comments and trailing commas in its file.
  pub strict_json: bool,
  /// The client wants its file owner-only and its folder 0700.
  pub private: bool,
  /// The file holds only EmuFleet's entry, and goes when the entry goes.
  pub own_file: bool,
}

const fn json(
  id: &'static str,
  name: &'static str,
  category: Category,
  servers: &'static [&'static str],
) -> ClientSpec {
  ClientSpec {
    id,
    name,
    category,
    format: Format::Json,
    servers,
    transport: Transport::Http,
    strict_json: false,
    private: false,
    own_file: false,
  }
}

const MCP_SERVERS: &[&str] = &["mcpServers"];

/// Every supported client, in the order the screen lists them.
pub const CLIENTS: &[ClientSpec] = &[
  // Claude Desktop's file has no HTTP entry: it starts the stdio bridge.
  ClientSpec {
    transport: Transport::Stdio,
    ..json(
      "claude-desktop",
      "Claude Desktop",
      Category::DesktopApp,
      MCP_SERVERS,
    )
  },
  json("lm-studio", "LM Studio", Category::DesktopApp, MCP_SERVERS),
  json("warp", "Warp", Category::DesktopApp, MCP_SERVERS),
  json("cursor", "Cursor", Category::Editor, MCP_SERVERS),
  json("vscode", "VS Code", Category::Editor, &["servers"]),
  json("windsurf", "Windsurf", Category::Editor, MCP_SERVERS),
  json("zed", "Zed", Category::Editor, &["context_servers"]),
  json("antigravity", "Antigravity", Category::Editor, MCP_SERVERS),
  json("cline", "Cline", Category::EditorExtension, MCP_SERVERS),
  // Continue loads every file in its global `mcpServers` folder, so EmuFleet
  // keeps a file of its own there and leaves `config.yaml` alone.
  ClientSpec {
    own_file: true,
    ..json(
      "continue",
      "Continue",
      Category::EditorExtension,
      MCP_SERVERS,
    )
  },
  json("claude-code", "Claude Code", Category::Cli, MCP_SERVERS),
  ClientSpec {
    format: Format::Toml,
    ..json("codex", "Codex", Category::Cli, &["mcp_servers"])
  },
  json("gemini-cli", "Gemini CLI", Category::Cli, MCP_SERVERS),
  // Copilot CLI refuses comments and trailing commas.
  ClientSpec {
    strict_json: true,
    ..json(
      "github-copilot-cli",
      "GitHub Copilot CLI",
      Category::Cli,
      MCP_SERVERS,
    )
  },
  json("amp", "Amp", Category::Cli, &["amp.mcpServers"]),
  json("augment", "Auggie", Category::Cli, MCP_SERVERS),
  json("cline-cli", "Cline CLI", Category::Cli, MCP_SERVERS),
  // Crush reads strict JSON only.
  ClientSpec {
    strict_json: true,
    ..json("crush", "Crush", Category::Cli, &["mcp"])
  },
  json("factory", "Factory Droid", Category::Cli, MCP_SERVERS),
  // fx refuses a literal Authorization header, so it starts the bridge. Its
  // own installer keeps the file and the folder private.
  ClientSpec {
    transport: Transport::Stdio,
    private: true,
    ..json("fx", "fx", Category::Cli, MCP_SERVERS)
  },
  ClientSpec {
    format: Format::Yaml,
    ..json("goose", "Goose", Category::Cli, &["extensions"])
  },
  ClientSpec {
    format: Format::Toml,
    ..json("grok-build", "Grok Build", Category::Cli, &["mcp_servers"])
  },
  json("junie", "Junie", Category::Cli, MCP_SERVERS),
  json("kilo-code", "Kilo Code", Category::Cli, &["mcp"]),
  json("kimi-code", "Kimi Code", Category::Cli, MCP_SERVERS),
  // The IDE and the CLI share one file.
  json("kiro", "Kiro", Category::Cli, MCP_SERVERS),
  json("mastracode", "Mastra Code", Category::Cli, MCP_SERVERS),
  json("mcporter", "MCPorter", Category::Cli, MCP_SERVERS),
  json("opencode", "OpenCode", Category::Cli, &["mcp"]),
  // Pi reads MCP servers only with its MCP adapter extension installed.
  json("pi", "Pi", Category::Cli, MCP_SERVERS),
  json("qwen-code", "Qwen Code", Category::Cli, MCP_SERVERS),
];

pub fn spec(id: &str) -> Option<&'static ClientSpec> {
  CLIENTS.iter().find(|spec| spec.id == id)
}

/// The first candidate that exists, else `default`. A client that reads both
/// `.json` and `.jsonc` must not end up with two competing files.
fn first_existing(candidates: &[PathBuf], default: PathBuf) -> PathBuf {
  candidates
    .iter()
    .find(|path| path.exists())
    .cloned()
    .unwrap_or(default)
}

fn claude_config_dir(env: &ClientEnv) -> Option<PathBuf> {
  let dir = env.var_or("CLAUDE_CONFIG_DIR", PathBuf::new);
  (!dir.as_os_str().is_empty()).then_some(dir)
}

fn codex_home(env: &ClientEnv) -> PathBuf {
  env.var_or("CODEX_HOME", || env.dot(".codex"))
}

fn copilot_home(env: &ClientEnv) -> PathBuf {
  // Copilot CLI ignores XDG_CONFIG_HOME.
  env.var_or("COPILOT_HOME", || env.dot(".copilot"))
}

fn pi_agent_dir(env: &ClientEnv) -> PathBuf {
  env.var_or("PI_CODING_AGENT_DIR", || env.dot(".pi").join("agent"))
}

fn grok_home(env: &ClientEnv) -> PathBuf {
  env.var_or("GROK_HOME", || env.dot(".grok"))
}

fn kimi_code_home(env: &ClientEnv) -> PathBuf {
  env.var_or("KIMI_CODE_HOME", || env.dot(".kimi-code"))
}

fn cline_dir(env: &ClientEnv) -> PathBuf {
  env.var_or("CLINE_DIR", || env.dot(".cline"))
}

fn kiro_home(env: &ClientEnv) -> PathBuf {
  env.var_or("KIRO_HOME", || env.dot(".kiro"))
}

fn qwen_home(env: &ClientEnv) -> PathBuf {
  env.var_or("QWEN_HOME", || env.dot(".qwen"))
}

fn continue_dir(env: &ClientEnv) -> PathBuf {
  env.var_or("CONTINUE_GLOBAL_DIR", || env.dot(".continue"))
}

/// `CRUSH_GLOBAL_CONFIG` names the folder, else the XDG config folder, on
/// every platform.
fn crush_dir(env: &ClientEnv) -> PathBuf {
  env.var_or("CRUSH_GLOBAL_CONFIG", || env.config_home().join("crush"))
}

fn amp_dir(env: &ClientEnv) -> PathBuf {
  // ~/.config on every platform, with no XDG override.
  env.dot(".config").join("amp")
}

fn zed_dir(env: &ClientEnv) -> PathBuf {
  match env.platform {
    // Zed's Linux folder is lower case; the other two use the app name.
    Platform::Linux => env.config_home().join("zed"),
    _ => env.app_support().join("Zed"),
  }
}

fn goose_config(env: &ClientEnv) -> PathBuf {
  match env.platform {
    Platform::Windows => env
      .app_support()
      .join("Block")
      .join("goose")
      .join("config")
      .join("config.yaml"),
    // Goose on macOS reads ~/.config even when XDG_CONFIG_HOME is set.
    Platform::MacOs => env.dot(".config").join("goose").join("config.yaml"),
    Platform::Linux => env.config_home().join("goose").join("config.yaml"),
  }
}

fn opencode_dir(env: &ClientEnv) -> PathBuf {
  // ~/.config on every platform, with no XDG override.
  env.dot(".config").join("opencode")
}

fn vscode_storage(env: &ClientEnv, extension: &str) -> PathBuf {
  env
    .vscode_user()
    .join("globalStorage")
    .join(extension)
    .join("settings")
}

/// The client's global MCP config file.
pub fn config_path(env: &ClientEnv, spec: &ClientSpec) -> PathBuf {
  let dot = |name: &str| env.dot(name);
  match spec.id {
    "claude-desktop" => env
      .app_support()
      .join("Claude")
      .join("claude_desktop_config.json"),
    "lm-studio" => dot(".lmstudio").join("mcp.json"),
    "warp" => dot(".warp").join(".mcp.json"),
    "continue" => continue_dir(env).join("mcpServers").join("emufleet.json"),
    "amp" => {
      let dir = amp_dir(env);
      first_existing(
        &[dir.join("settings.jsonc"), dir.join("settings.json")],
        dir.join("settings.json"),
      )
    }
    "augment" => dot(".augment").join("settings.json"),
    "crush" => crush_dir(env).join("crush.json"),
    "factory" => dot(".factory").join("mcp.json"),
    "junie" => dot(".junie").join("mcp").join("mcp.json"),
    "qwen-code" => qwen_home(env).join("settings.json"),
    "antigravity" => dot(".gemini").join("config").join("mcp_config.json"),
    "cursor" => dot(".cursor").join("mcp.json"),
    "vscode" => env.vscode_user().join("mcp.json"),
    "windsurf" => dot(".codeium").join("windsurf").join("mcp_config.json"),
    "zed" => zed_dir(env).join("settings.json"),
    "cline" => vscode_storage(env, "saoudrizwan.claude-dev").join("cline_mcp_settings.json"),
    "claude-code" => claude_config_dir(env)
      .unwrap_or_else(|| env.home.clone())
      .join(".claude.json"),
    "cline-cli" => cline_dir(env)
      .join("data")
      .join("settings")
      .join("cline_mcp_settings.json"),
    "codex" => codex_home(env).join("config.toml"),
    "fx" => dot(".fx").join("mcp.json"),
    "gemini-cli" => dot(".gemini").join("settings.json"),
    "github-copilot-cli" => copilot_home(env).join("mcp-config.json"),
    "goose" => goose_config(env),
    "grok-build" => grok_home(env).join("config.toml"),
    "kilo-code" => {
      let dir = env.config_home().join("kilo");
      first_existing(
        &[dir.join("kilo.jsonc"), dir.join("kilo.json")],
        dir.join("kilo.json"),
      )
    }
    "kimi-code" => kimi_code_home(env).join("mcp.json"),
    "kiro" => kiro_home(env).join("settings").join("mcp.json"),
    "opencode" => {
      // OpenCode's docs prefer the .jsonc spelling for a new file.
      let dir = opencode_dir(env);
      first_existing(
        &[dir.join("opencode.jsonc"), dir.join("opencode.json")],
        dir.join("opencode.jsonc"),
      )
    }
    "mcporter" => {
      let dir = dot(".mcporter");
      first_existing(
        &[dir.join("mcporter.json"), dir.join("mcporter.jsonc")],
        dir.join("mcporter.json"),
      )
    }
    "pi" => pi_agent_dir(env).join("mcp.json"),
    "mastracode" => dot(".mastracode").join("mcp.json"),
    other => unreachable!("no config path for {other}"),
  }
}

/// Whether the client looks installed: its config folder exists. A missing
/// file is created only for a client that passes this test.
pub fn detected(env: &ClientEnv, spec: &ClientSpec) -> bool {
  let dot = |name: &str| env.dot(name);
  let parent = || {
    config_path(env, spec)
      .parent()
      .is_some_and(|dir| dir.exists())
  };
  match spec.id {
    "claude-desktop" => env.app_support().join("Claude").exists(),
    // ~/.gemini alone is Gemini CLI; Antigravity adds the config folder.
    "antigravity" => dot(".gemini").join("config").exists(),
    "cursor" => dot(".cursor").exists(),
    "vscode" => env.vscode_user().exists(),
    "windsurf" => dot(".codeium").join("windsurf").exists(),
    "zed" => zed_dir(env).exists(),
    "cline" | "cline-cli" => parent(),
    "lm-studio" => dot(".lmstudio").exists(),
    "warp" => dot(".warp").exists(),
    "continue" => continue_dir(env).exists(),
    "amp" => amp_dir(env).exists(),
    "augment" => dot(".augment").exists(),
    "crush" => crush_dir(env).exists(),
    "factory" => dot(".factory").exists(),
    "junie" => dot(".junie").exists(),
    "kiro" => kiro_home(env).exists(),
    "qwen-code" => qwen_home(env).exists(),
    "claude-code" => claude_config_dir(env)
      .unwrap_or_else(|| dot(".claude"))
      .exists(),
    // Detection looks at the default folder too: CODEX_HOME may be set only
    // in the shell the client runs in.
    "codex" => codex_home(env).exists() || dot(".codex").exists(),
    "fx" => dot(".fx").exists(),
    "gemini-cli" => dot(".gemini").exists(),
    "github-copilot-cli" => copilot_home(env).exists(),
    "goose" => parent(),
    "grok-build" => grok_home(env).exists(),
    "kilo-code" => {
      env.config_home().join("kilo").exists()
        || env
          .vscode_user()
          .join("globalStorage")
          .join("kilocode.kilo-code")
          .exists()
    }
    "kimi-code" => kimi_code_home(env).exists(),
    "opencode" => opencode_dir(env).exists(),
    "mcporter" => dot(".mcporter").exists(),
    "pi" => pi_agent_dir(env).exists(),
    "mastracode" => dot(".mastracode").exists(),
    other => unreachable!("no detection rule for {other}"),
  }
}
