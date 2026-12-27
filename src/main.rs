//! `ntwk-tickets`: tickets on ntwk. The runtime and what runs in it: src/runtime.rs.
//!
//!   ntwk-tickets keep              a node that stays up, for the commands to sync with
//!   ntwk-tickets <command> ...     do one thing, and exit once another node has it (oneshot.rs)
//!
//! Homes are in `$NTWK_TICKETS_HOME`, or `~/.local/share/ntwk-tickets`: the keeper's is `keep`, and
//! each command takes a free one in `spare`, as a home is one process's at a time (it's locked).
//! Each signs with your key (`$NTWK_KEYS`, or `~/.local/share/ntwk/keys`). The keepers on this
//! machine list themselves in `$NTWK_PEERS/tickets`, where the others find them.

mod merged;
mod oneshot;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use ntwk_tickets::{App, Options};
use tokio::signal::unix::{signal, SignalKind};

const USAGE: &str = "usage: ntwk-tickets keep                  a node that stays up, for the commands to sync with
       ntwk-tickets <command> [options]     one command, waiting until another node has it:
         me                                 your key, for someone to add you by
         projects
         project new <name> [member...]     members are keys
         project add|remove <project> <key>
         project add --all <key>            to every project
         project join <project id> <key>    a project someone added you to, through a member's key
         new [--as runner] [--parent <ticket>] <project> <title> [body...]
         ls [--project <project>] [--status <status>] [--assignee <key|me>] [--parent <ticket>]
         show <ticket>
         merged [--project <project>] [<ticket>...]
                                            make the tickets whose PRs are merged done (asks gh)
         status <ticket> <status>           open, in-progress, done or closed
         assign <ticket> <key|me>
         comment [--as runner] <ticket> <text...>
         link [--as runner] <ticket> <url-or-ref>
                                            a PR, a branch, an agent, another ticket. As runner:
                                            signed by this machine's runner, for its agent
                                            (a new ticket too, which you then own)
       each with [--as coordinator]: signed by the agent that coordinates the others for you, with
       a key of its own, made the first time (`me --as coordinator` prints it, to add it by). `me`
       as a member or assignee is you all the same
       each with [--json] and [--timeout <seconds>] (60). Options go before a body or a comment
       (`--` ends them). A ticket goes by t- and the start of its id; a project by its name or the
       start of its id; a member by the start of their key. Exits 0 when done, 1 if it failed, 2 if
       it was asked wrongly, 3 if no other node is up (nothing is written then), 124 if it timed out";

fn home() -> PathBuf {
    if let Some(h) = std::env::var_os("NTWK_TICKETS_HOME") {
        return PathBuf::from(h);
    }
    let base = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join(".local/share/ntwk-tickets")
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(|a| a.as_str()).collect();
    match args.as_slice() {
        ["keep"] => match keep().await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("ntwk-tickets: {e}");
                ExitCode::FAILURE
            }
        },
        ["help" | "--help" | "-h"] => {
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        [command, rest @ ..] if oneshot::COMMANDS.contains(command) => oneshot::main(command, rest).await,
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(oneshot::MISUSED)
        }
    }
}

/// A node and core, up until this is stopped
async fn keep() -> Result<(), String> {
    let home = home().join("keep");
    let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
    let app = App::run(Options::new(&home, ntwk_syncer::free_address()?)).await?;
    println!("ntwk-tickets keep: syncing on {} (you are {}; data in {})", app.listen(), &app.key()[..16], home.display());
    let gone = async {
        // the root starts its core again if that ends: it's over only if it can't
        let mut misses = 0;
        while misses < 5 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            misses = if app.core().await.is_ok() { 0 } else { misses + 1 };
        }
    };
    tokio::select! {
        r = tokio::signal::ctrl_c() => r.map_err(|e| e.to_string()),
        _ = term.recv() => Ok(()),
        _ = gone => Err("the app has stopped".to_string()),
    }
}
