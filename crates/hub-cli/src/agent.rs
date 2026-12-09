//! `alweice-hub agent ...`: everything goes through the core's API (`hub_client`); this file
//! never opens the database. Errors go to stderr, with a non-zero exit code.

use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::process::ExitCode;

use clap::Subcommand;
use hub_client::{Agent, Client, ClientError, ScanResult, Session, Timeouts, name_key};
use unicode_width::UnicodeWidthStr;

use crate::paths;

#[derive(Subcommand)]
pub enum AgentCommand {
    /// List the agents with their status, checked now
    List {
        /// Print the API's answer as JSON
        #[arg(long)]
        json: bool,
    },
    /// Show the agent CLIs on this machine and folders that could be registered
    Scan {
        /// Print the API's answer as JSON
        #[arg(long)]
        json: bool,
    },
    /// Register an agent
    Add {
        /// Agent type
        kind: String,
        /// Its config folder [default: the type's default folder]
        #[arg(long)]
        dir: Option<String>,
        /// A name of 1 to 40 characters
        #[arg(long)]
        name: String,
    },
    /// Give an agent a new name
    Rename { name: String, new_name: String },
    /// Remove an agent from Alweice Hub; its folder is not touched
    Remove {
        name: String,
        /// Do not ask first
        #[arg(long)]
        yes: bool,
    },
}

/// What the web app shows for each status, too.
fn status_label(status: &str) -> &str {
    match status {
        "ok" => "Ready",
        "not_signed_in" => "Not signed in",
        "cli_not_found" => "CLI not found",
        "dir_missing" => "Folder missing",
        other => other,
    }
}

fn folder_text(agent: &Agent) -> String {
    if agent.is_default_dir {
        format!("{} (default)", agent.dir_path)
    } else {
        agent.dir_path.clone()
    }
}

/// Rows padded into columns separated by two spaces; the last column is not padded. Widths are
/// what the text takes on a terminal (a CJK character takes two columns).
fn table(rows: &[Vec<String>]) -> Vec<String> {
    let width = |s: &str| UnicodeWidthStr::width(s);
    let columns = rows.first().map_or(0, Vec::len);
    let widths: Vec<usize> = (0..columns)
        .map(|i| rows.iter().map(|r| width(&r[i])).max().unwrap_or(0))
        .collect();
    rows.iter()
        .map(|row| {
            let mut line = String::new();
            for (i, cell) in row.iter().enumerate() {
                line.push_str(cell);
                if i + 1 < row.len() {
                    let pad = widths[i] - width(cell) + 2;
                    line.push_str(&" ".repeat(pad));
                }
            }
            line
        })
        .collect()
}

pub fn list_text(agents: &[Agent]) -> String {
    if agents.is_empty() {
        return "No agents yet.\n".to_string();
    }
    let mut rows = vec![vec![
        "NAME".to_string(),
        "TYPE".to_string(),
        "FOLDER".to_string(),
        "STATUS".to_string(),
    ]];
    rows.extend(agents.iter().map(|a| {
        vec![
            a.name.clone(),
            a.kind.clone(),
            folder_text(a),
            status_label(&a.status).to_string(),
        ]
    }));
    let lines = table(&rows);
    let mut out = format!("{}\n", lines[0]);
    for (agent, line) in agents.iter().zip(&lines[1..]) {
        out.push_str(line);
        out.push('\n');
        if let Some(hint) = agent.hint.as_deref().filter(|_| agent.status != "ok") {
            out.push_str(&format!("  → {hint}\n"));
        }
    }
    out
}

pub fn scan_text(scan: &ScanResult) -> String {
    let mut out = String::new();
    if scan.clis.is_empty() {
        out.push_str("No supported CLI found.\n");
    } else {
        out.push_str("Detected CLIs:\n");
        let rows: Vec<Vec<String>> = scan
            .clis
            .iter()
            .map(|c| {
                vec![
                    c.kind_name.clone(),
                    c.path.clone(),
                    c.version
                        .clone()
                        .unwrap_or_else(|| "unknown version".into()),
                ]
            })
            .collect();
        for line in table(&rows) {
            out.push_str(&format!("  {line}\n"));
        }
    }
    out.push_str("Folders:\n");
    for c in &scan.candidates {
        out.push_str(&format!("  {}\n", c.label));
    }
    out
}

/// What `--dir` sends: nothing for `""`, `~...` as typed (the core expands it; PowerShell and
/// cmd do not), absolute paths as typed, other paths joined to this command's working folder.
pub fn dir_argument(dir: Option<&str>, cwd: &Path) -> Option<String> {
    let dir = dir.filter(|d| !d.is_empty())?;
    if dir.starts_with('~') || Path::new(dir).is_absolute() {
        return Some(dir.to_string());
    }
    Some(cwd.join(dir).display().to_string())
}

fn connect() -> Result<Client, String> {
    let platform = hub_platform::native();
    let data_dir = paths::data_dir(&*platform).map_err(|e| e.to_string())?;
    Client::connect(&data_dir, Timeouts::default()).map_err(|e| e.to_string())
}

fn find(client: &Client, name: &str) -> Result<Agent, String> {
    let (_, agents) = client.list_agents().map_err(|e| e.to_string())?;
    let key = name_key(name);
    agents
        .into_iter()
        .find(|a| name_key(&a.name) == key)
        .ok_or_else(|| format!("No agent named \"{name}\"."))
}

/// Asks on the terminal; only `y` and `yes` (any case) mean yes.
fn confirm(question: &str) -> bool {
    eprint!("{question} [y/N] ");
    let _ = io::stderr().flush();
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line).is_err() {
        return false;
    }
    matches!(line.trim().to_lowercase().as_str(), "y" | "yes")
}

/// How many of `sessions` belong to `agent_id`, and how many of those are running (not
/// `ended`); None when they could not be listed.
fn session_count(
    sessions: Result<Vec<Session>, ClientError>,
    agent_id: &str,
) -> Option<(usize, usize)> {
    sessions.ok().map(|all| {
        let mine: Vec<&Session> = all.iter().filter(|s| s.agent_id == agent_id).collect();
        let running = mine.iter().filter(|s| s.state != "ended").count();
        (mine.len(), running)
    })
}

/// The question `agent remove` asks; `sessions` is what [`session_count`] found.
fn remove_question(name: &str, sessions: Option<(usize, usize)>) -> String {
    let mut question = format!("Remove \"{name}\"? This only removes it from Alweice Hub.");
    if let Some((n, running)) = sessions.filter(|(n, _)| *n > 0) {
        question.push_str(&format!(
            " Its {n} session(s) will also be removed from the list."
        ));
        if running > 0 {
            question.push_str(&format!(
                " {running} of them are running and will be ended."
            ));
        }
    }
    question
}

fn run_command(command: AgentCommand) -> Result<(), String> {
    let client = connect()?;
    let err = |e: ClientError| e.to_string();
    match command {
        AgentCommand::List { json } => {
            let (answer, agents) = client.list_agents().map_err(err)?;
            if json {
                println!("{}", answer.body);
            } else {
                print!("{}", list_text(&agents));
            }
        }
        AgentCommand::Scan { json } => {
            let (answer, scan) = client.scan().map_err(err)?;
            if json {
                println!("{}", answer.body);
            } else {
                print!("{}", scan_text(&scan));
            }
        }
        AgentCommand::Add { kind, dir, name } => {
            let cwd = std::env::current_dir()
                .map_err(|e| format!("Cannot read the working folder: {e}"))?;
            let dir = dir_argument(dir.as_deref(), &cwd);
            let agent = client
                .add_agent(&kind, dir.as_deref(), &name)
                .map_err(err)?;
            println!("Added \"{}\".", agent.name);
        }
        AgentCommand::Rename { name, new_name } => {
            let agent = find(&client, &name)?;
            let renamed = client.rename_agent(&agent.id, &new_name).map_err(err)?;
            println!("Renamed \"{}\" to \"{}\".", agent.name, renamed.name);
        }
        AgentCommand::Remove { name, yes } => {
            let agent = find(&client, &name)?;
            // Counting the sessions only matters when there is a question to ask.
            if !yes && io::stdin().is_terminal() {
                let sessions = session_count(client.list_sessions(), &agent.id);
                if !confirm(&remove_question(&agent.name, sessions)) {
                    return Err("Cancelled.".to_string());
                }
            }
            client.remove_agent(&agent.id).map_err(err)?;
            println!("Removed \"{}\".", agent.name);
        }
    }
    Ok(())
}

pub fn run(command: AgentCommand) -> ExitCode {
    match run_command(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
