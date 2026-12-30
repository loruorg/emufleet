//! The command line: setup, the local API and every tool, for shells, CI and
//! coding agents.
//!
//! `emufleet <command>` and `emufleet-mcp <command>` are the same. Windows
//! needs the second one: the app itself has no console there. No command asks
//! a question. Results go to stdout and progress and errors to stderr. The
//! exit code is 0 for success, 1 for a failure and 2 for a wrong command
//! line.
//!
//! A command that needs the app starts it: the app does the work, and this
//! process only talks to its local API ([`app`]).

mod app;
mod check;
mod connect;
mod setup;
mod tools;

use serde_json::Value;
use std::io::Write;
use std::process::ExitCode;

/// The guide that `instructions` prints: `docs/agents.md`.
const INSTRUCTIONS: &str = include_str!("../../../docs/agents.md");
/// The skill that `skill` prints.
const SKILL: &str = include_str!("../../../skills/emufleet/SKILL.md");

const HELP: &str = "\
EmuFleet runs Android emulators on this computer.

Usage: emufleet [command]
With no command, the app opens.

Commands:
  check                    What setup still needs, each with the command that does it
  setup                    Install the emulator and a system image, and make a first device
      --accept-licenses    Accept Google's Android SDK license (ask the user first)
      --image <package>    A system image other than the newest stable one
  api on [--port <n>]      Turn on the local API and MCP server, and open the app
  api off                  Turn them off
  api status               The address, the token file and whether the API answers
  connect [client|--all]   Add EmuFleet to an AI client. With no client, list them
      --remove             Take EmuFleet out of the client
  tools [name]             List the tools, or show the arguments of one
  call <tool> [json]       Run a tool. - reads the JSON from stdin
  instructions             Print the guide for coding agents
  skill                    Print a SKILL.md that sends an agent to this guide

Options:
  --json                   Print JSON (check, setup, api, connect, tools)
  --open <device>          Open the app with a device in its own window
  --fleet                  Open the app with the fleet wall
  --mcp-stdio              Run the MCP stdio bridge
  -h, --help               Print this help
  -V, --version            Print the version

For agents: run `emufleet instructions` first. No command asks a question.
Docs: https://emufleet.com/docs/agents.md
";

/// Why a command failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
  /// The command line is wrong: exit code 2.
  Usage(String),
  /// The command did not do its work: exit code 1.
  Failed(String),
  /// Like [`Failure::Failed`], with the reason already printed.
  Reported,
}

impl From<String> for Failure {
  fn from(message: String) -> Self {
    Self::Failed(message)
  }
}

fn usage(message: impl Into<String>) -> Failure {
  Failure::Usage(message.into())
}

/// The options of one command, taken from its arguments.
struct Args {
  rest: Vec<String>,
}

impl Args {
  /// Whether `name` was there. Takes it out.
  fn flag(&mut self, name: &str) -> bool {
    let before = self.rest.len();
    self.rest.retain(|arg| arg != name);
    self.rest.len() != before
  }

  /// The value of `--name value` or `--name=value`. Takes it out.
  fn value(&mut self, name: &str) -> Result<Option<String>, Failure> {
    let prefix = format!("{name}=");
    if let Some(at) = self.rest.iter().position(|arg| arg.starts_with(&prefix)) {
      return Ok(Some(self.rest.remove(at)[prefix.len()..].to_string()));
    }
    let Some(at) = self.rest.iter().position(|arg| arg == name) else {
      return Ok(None);
    };
    if at + 1 >= self.rest.len() {
      return Err(usage(format!("{name} needs a value.")));
    }
    self.rest.remove(at);
    Ok(Some(self.rest.remove(at)))
  }

  /// The next argument that is no option.
  fn next(&mut self) -> Option<String> {
    let at = self
      .rest
      .iter()
      .position(|arg| arg == "-" || !arg.starts_with('-'))?;
    Some(self.rest.remove(at))
  }

  /// Refuse what no one took: a misspelled option must not be ignored.
  fn done(self) -> Result<(), Failure> {
    match self.rest.first() {
      Some(arg) => Err(usage(format!("Unknown argument: {arg}."))),
      None => Ok(()),
    }
  }
}

/// Whether `argv` is for the command line and not for the app: a word, or one
/// of the two options that only print. Other options open the app, because
/// the OS adds some of its own.
pub fn wants(argv: &[String]) -> bool {
  argv.get(1).is_some_and(|first| {
    !first.starts_with('-') || matches!(first.as_str(), "-h" | "--help" | "-V" | "--version")
  })
}

/// What the console binary does with a command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Console {
  /// The MCP stdio bridge, for an AI client.
  Bridge,
  Command,
  /// Open the app with these arguments.
  App,
}

/// `terminal`: a person typed it. Pure.
pub fn console(argv: &[String], terminal: bool) -> Console {
  let called_emufleet = argv
    .first()
    .and_then(|program| std::path::Path::new(program).file_stem())
    .is_some_and(|name| name.eq_ignore_ascii_case("emufleet"));
  match argv.get(1).map(String::as_str) {
    None if !terminal => Console::Bridge,
    None if called_emufleet => Console::App,
    Some("--mcp-stdio" | "--convoy") => Console::Bridge,
    Some(first) if first == "--fleet" || first == "--open" || first.starts_with("--open=") => {
      Console::App
    }
    _ => Console::Command,
  }
}

/// Open the app from the console binary.
pub fn open_app(argv: &[String]) -> ExitCode {
  match crate::api::standby::launch(&argv[1..]) {
    Ok(()) => ExitCode::SUCCESS,
    Err(error) => {
      eprintln!("emufleet: {error}");
      ExitCode::FAILURE
    }
  }
}

fn print(text: &str) {
  // A closed pipe (`| head`) is no error of ours.
  let _ = std::io::stdout().write_all(text.as_bytes());
}

fn print_json(value: &Value) {
  print(&format!("{value:#}\n"));
}

async fn dispatch(argv: &[String]) -> Result<(), Failure> {
  let command = argv.get(1).map_or("help", String::as_str);
  let mut args = Args {
    rest: argv.iter().skip(2).cloned().collect(),
  };
  if args.flag("--help") || args.flag("-h") {
    print(HELP);
    return Ok(());
  }
  match command {
    "instructions" => args.done().map(|()| print(INSTRUCTIONS)),
    "skill" => args.done().map(|()| print(SKILL)),
    "-V" | "--version" => args
      .done()
      .map(|()| print(&format!("emufleet {}\n", env!("CARGO_PKG_VERSION")))),
    "check" => check::run(args).await,
    "setup" => setup::run(args).await,
    "api" => app::run(args).await,
    "connect" => connect::run(args).await,
    "tools" => tools::list(args),
    "call" => tools::call(args).await,
    "help" | "-h" | "--help" => {
      print(HELP);
      Ok(())
    }
    other => Err(usage(format!("Unknown command: {other}."))),
  }
}

/// Run the command in `argv` and give the exit code.
pub fn run(argv: &[String]) -> ExitCode {
  let runtime = match tokio::runtime::Builder::new_multi_thread()
    .worker_threads(2)
    .enable_all()
    .build()
  {
    Ok(runtime) => runtime,
    Err(e) => {
      eprintln!("emufleet: could not start: {e}");
      return ExitCode::FAILURE;
    }
  };
  match runtime.block_on(dispatch(argv)) {
    Ok(()) => ExitCode::SUCCESS,
    Err(Failure::Reported) => ExitCode::FAILURE,
    Err(Failure::Failed(message)) => {
      eprintln!("emufleet: {message}");
      ExitCode::FAILURE
    }
    Err(Failure::Usage(message)) => {
      // A message with a command in it says already what to run.
      let help = if message.contains("`emufleet ") {
        ""
      } else {
        " Run `emufleet --help`."
      };
      eprintln!("emufleet: {message}{help}");
      ExitCode::from(2)
    }
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn argv(list: &[&str]) -> Vec<String> {
    list.iter().map(ToString::to_string).collect()
  }

  fn args(list: &[&str]) -> Args {
    Args { rest: argv(list) }
  }

  #[test]
  fn the_console_binary_is_the_bridge_only_for_a_client() {
    let run = |list: &[&str], terminal| console(&argv(list), terminal);
    assert_eq!(run(&["emufleet-mcp"], false), Console::Bridge);
    assert_eq!(run(&["/opt/homebrew/bin/emufleet"], false), Console::Bridge);
    assert_eq!(run(&["emufleet-mcp", "--mcp-stdio"], true), Console::Bridge);
    assert_eq!(run(&["emufleet-mcp"], true), Console::Command);
    assert_eq!(run(&["/opt/homebrew/bin/emufleet"], true), Console::App);
    assert_eq!(
      run(&["emufleet", "--open", "Pixel 10"], false),
      Console::App
    );
    assert_eq!(
      run(&["emufleet", "no-such-command"], false),
      Console::Command
    );
    assert_eq!(run(&["emufleet", "--jsno"], false), Console::Command);
  }

  #[test]
  fn a_word_is_for_the_command_line_and_an_option_for_the_app() {
    assert!(wants(&argv(&["emufleet", "check"])));
    assert!(wants(&argv(&["emufleet", "no-such-command"])));
    assert!(wants(&argv(&["emufleet", "--help"])));
    for app in [
      &["emufleet"][..],
      &["emufleet", "--open", "Pixel 9"],
      &["emufleet", "--fleet"],
      &["emufleet", "-psn_0_12345"],
      &["emufleet", "--mcp-stdio"],
      &["emufleet", "--api-on"],
    ] {
      assert!(!wants(&argv(app)), "{app:?}");
    }
  }

  #[test]
  fn options_are_taken_in_any_order_and_the_rest_is_refused() {
    let mut a = args(&["--json", "tap", "--port=50000", "--image", "x"]);
    assert!(a.flag("--json"));
    assert_eq!(a.value("--port").expect("port").as_deref(), Some("50000"));
    assert_eq!(a.value("--image").expect("image").as_deref(), Some("x"));
    assert_eq!(a.next().as_deref(), Some("tap"));
    assert_eq!(a.next(), None);
    assert!(a.done().is_ok());

    assert!(args(&["--port"]).value("--port").is_err());
    assert!(matches!(
      args(&["--accept-licences"]).done(),
      Err(Failure::Usage(_))
    ));
    assert_eq!(args(&["-"]).next().as_deref(), Some("-"));
  }

  #[test]
  fn the_help_names_each_command() {
    for command in [
      "check",
      "setup",
      "api on",
      "connect",
      "tools",
      "call",
      "instructions",
      "skill",
    ] {
      assert!(HELP.contains(&format!("\n  {command}")), "{command}");
    }
  }
}
