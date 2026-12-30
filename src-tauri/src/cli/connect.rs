//! `emufleet connect`: the "Add to AI clients" screen for a shell.

use super::{Args, Failure, app, print, print_json, usage};
use crate::integrations::{ClientStatus, offline};
use serde_json::json;

fn state(client: &ClientStatus) -> &'static str {
  match (client.detected, client.connected, client.current) {
    (_, true, true) => "added",
    (_, true, false) => "needs an update",
    (true, false, _) => "ready to add",
    (false, false, _) => "not installed",
  }
}

fn list(clients: &[ClientStatus]) -> String {
  let width = clients.iter().map(|c| c.id.len()).max().unwrap_or(0);
  clients
    .iter()
    .map(|client| format!("{:width$}  {}\n", client.id, state(client)))
    .collect()
}

pub async fn run(mut args: Args) -> Result<(), Failure> {
  let as_json = args.flag("--json");
  let all = args.flag("--all");
  let remove = args.flag("--remove");
  let id = args.next();
  args.done()?;

  let clients = offline::list()?;
  let ids: Vec<String> = match (id, all) {
    (Some(_), true) => return Err(usage("Name a client or give --all, not both.")),
    (Some(id), false) => {
      if !clients.iter().any(|client| client.id == id) {
        return Err(usage(format!(
          "No client is named {id}. `emufleet connect` lists them."
        )));
      }
      vec![id]
    }
    (None, true) => clients
      .iter()
      .filter(|client| {
        if remove {
          client.connected
        } else {
          client.detected && !(client.connected && client.current)
        }
      })
      .map(|client| client.id.clone())
      .collect(),
    (None, false) if remove => return Err(usage("Name the client to remove, or give --all.")),
    (None, false) => {
      if as_json {
        print_json(&json!(clients));
      } else {
        print(&list(&clients));
      }
      return Ok(());
    }
  };

  if !remove && app::running().await?.is_none() {
    // The entry needs the token, and the client needs a server that answers.
    app::turn_on(None).await?;
  }
  let mut done = Vec::new();
  let mut failed = false;
  for id in ids {
    let result = if remove {
      offline::remove(&id)
    } else {
      offline::add(&id)
    };
    match result {
      Ok(client) => {
        if !as_json {
          let what = if remove { "Removed from" } else { "Added to" };
          print(&format!(
            "{what} {} ({}). Restart it.\n",
            client.name, client.display_path
          ));
        }
        done.push(client);
      }
      Err(error) => {
        failed = true;
        eprintln!("emufleet: {error}");
      }
    }
  }
  if as_json {
    print_json(&json!(done));
  } else if done.is_empty() && !failed {
    print("Nothing to change.\n");
  }
  if failed {
    Err(Failure::Reported)
  } else {
    Ok(())
  }
}
