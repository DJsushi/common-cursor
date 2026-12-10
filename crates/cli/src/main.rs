//! `common-cursor`: the `daemon` subcommand runs the daemon; every other subcommand is a
//! short-lived IPC client (PLAN.md §9).
#![allow(clippy::print_stdout)] // a CLI prints

mod plan;

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use cc_ipc::client::{Client, default_socket_path};
use cc_ipc::{Event, RequestBody, ResponseBody, Status};
use clap::{Args, Parser, Subcommand};
use tokio::io::AsyncBufReadExt;

/// Multi-user software KVM.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Cli {
    /// Daemon socket (default `$XDG_RUNTIME_DIR/common-cursor.sock`).
    #[arg(long, global = true)]
    socket: Option<PathBuf>,
    /// What to do.
    #[command(subcommand)]
    command: Command,
}

/// Subcommands.
#[derive(Debug, Subcommand)]
enum Command {
    /// Run the daemon.
    Daemon(DaemonArgs),
    /// Print daemon events; answer control requests interactively.
    Watch,
    /// IPC client commands.
    #[command(flatten)]
    Client(plan::Client),
}

/// Options of `common-cursor daemon`.
#[derive(Debug, Args)]
struct DaemonArgs {
    /// Display name (default: host name).
    #[arg(long)]
    name: Option<String>,
    /// Relays: `n0` (n0's public relays, rate-limited), `disabled` (LAN only) or
    /// comma-separated relay URLs.
    #[arg(long, default_value = "n0")]
    relay: cc_daemon::RelayConfig,
    /// Do not advertise or discover sessions on the LAN.
    #[arg(long)]
    no_mdns: bool,
    /// Do not draw ghost cursors.
    #[arg(long)]
    no_overlay: bool,
    /// Floor handoff idle time in milliseconds.
    #[arg(long, default_value_t = 300)]
    handoff_ms: u64,
    /// Bind only this UDP address (default: all interfaces).
    #[arg(long)]
    bind: Option<SocketAddr>,
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let socket = cli.socket.unwrap_or_else(default_socket_path);
    match cli.command {
        Command::Daemon(a) => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| "info".into()),
                )
                // No color codes in the journal (systemd user service) or in log files.
                .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
                .init();
            let mut config = cc_daemon::Config {
                relay: a.relay,
                mdns: !a.no_mdns,
                handoff_idle: std::time::Duration::from_millis(a.handoff_ms),
                bind: a.bind,
                ..cc_daemon::Config::default()
            };
            if let Some(name) = a.name {
                config.name = name;
            }
            cc_daemon::run(config, socket, !a.no_overlay)
        }
        Command::Watch => runtime()?.block_on(watch(&socket)),
        Command::Client(c) => runtime()?.block_on(client(&socket, c)),
    }
}

/// A small runtime for client commands.
fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

/// Connect to the daemon.
async fn connect(socket: &Path) -> anyhow::Result<Client> {
    Client::connect(socket).await.with_context(|| {
        format!(
            "cannot reach the daemon at {} (is it running?)",
            socket.display()
        )
    })
}

/// Run one client command.
async fn client(socket: &Path, cmd: plan::Client) -> anyhow::Result<()> {
    let mut c = connect(socket).await?;
    let password = match &cmd {
        plan::Client::Host {
            password_stdin: true,
            ..
        }
        | plan::Client::Join {
            password_stdin: true,
            ..
        }
        | plan::Client::Create {
            password_stdin: true,
            ..
        } => {
            let mut line = String::new();
            tokio::io::BufReader::new(tokio::io::stdin())
                .read_line(&mut line)
                .await?;
            Some(line.trim_end_matches(['\r', '\n']).to_owned())
        }
        _ => None,
    };
    let mut lookup = plan::Lookup::default();
    if cmd.needs_members()
        && let ResponseBody::Status(s) = c.request(RequestBody::Status).await?
        && let Some(session) = s.session
    {
        lookup.devices = session.layout.devices.iter().map(|d| d.device).collect();
    }
    if cmd.needs_lan()
        && let ResponseBody::Sessions { sessions } = c.request(RequestBody::Sessions).await?
    {
        lookup.lan = sessions;
    }
    let is_join = matches!(cmd, plan::Client::Join { .. } | plan::Client::Create { .. });
    let list_presets = cmd
        == (plan::Client::Preset {
            action: plan::PresetAction::List,
        });
    let resp = c.request(plan::plan(cmd, password, &lookup)?).await?;
    if list_presets {
        if let ResponseBody::Status(s) = resp {
            let session = s.session.context("not in a session")?;
            for p in session.presets {
                println!("{p}");
            }
        }
        return Ok(());
    }
    print_response(resp)?;
    if is_join && let ResponseBody::Status(s) = c.request(RequestBody::Status).await? {
        if s.session.is_some() {
            println!("joined");
        } else {
            println!("waiting for the host's approval (see `common-cursor watch`)");
        }
    }
    Ok(())
}

/// Print a response; an error response becomes the command's error.
fn print_response(resp: ResponseBody) -> anyhow::Result<()> {
    match resp {
        ResponseBody::Ok => {}
        ResponseBody::Error { message } => bail!(message),
        ResponseBody::Status(s) => print_status(&s),
        ResponseBody::Sessions { sessions } => {
            if sessions.is_empty() {
                println!("no sessions found on the LAN");
            }
            for s in sessions {
                println!("{}  {}", s.host, s.name);
            }
        }
        ResponseBody::Ticket { ticket } => println!("{ticket}"),
        ResponseBody::JoinRequests { requests } => {
            if requests.is_empty() {
                println!("no pending join requests");
            }
            for r in requests {
                println!("{}  {}  {}", r.id, r.device, r.name);
            }
        }
    }
    Ok(())
}

/// Print a status.
fn print_status(s: &Status) {
    // Full hex id: what a server's `allow` list takes.
    let hex = serde_json::to_string(&s.device).unwrap_or_default();
    println!(
        "device    {} ({}), id {}",
        s.device,
        s.name,
        hex.trim_matches('"')
    );
    println!("platform  {}", s.platform.as_deref().unwrap_or("none"));
    println!("locked    {}", s.locked);
    if let Some(owner) = s.floor_owner {
        println!("driven by {owner}");
    }
    let Some(session) = &s.session else {
        println!("session   none");
        return;
    };
    println!(
        "session   {} ({}){}",
        session.name,
        session.id,
        if session.hosting {
            ", hosting"
        } else if session.owner {
            ", owner"
        } else {
            ""
        }
    );
    if !session.presets.is_empty() {
        println!("presets   {}", session.presets.join(", "));
    }
    for m in &session.members {
        let origin = session
            .layout
            .screens(m.device)
            .map(|d| format!(" at {},{}", d.origin.x + 0.0, d.origin.y + 0.0)) // no "-0"
            .unwrap_or_default();
        let state = if m.online { "online" } else { "offline" };
        println!("  {}  {}  {state}{origin}", m.device, m.name);
    }
    for p in &s.paths {
        let rtt = p.rtt_ms.map(|r| format!(", {r:.1} ms")).unwrap_or_default();
        let path = if p.relay { "relay" } else { "direct" };
        println!("  path to {}: {path}{rtt}", p.peer);
    }
}

/// Print events; answer control requests typed on stdin.
async fn watch(socket: &Path) -> anyhow::Result<()> {
    let mut events = connect(socket).await?;
    events.subscribe().await?;
    let mut answers = connect(socket).await?;
    let mut stdin = tokio::io::BufReader::new(tokio::io::stdin()).lines();
    // After stdin ends (e.g. `watch < /dev/null`), only print events: polling it again spins.
    let mut stdin_open = true;
    println!(
        "watching; answer control requests with `a <id>` (allow once), `A <id>` (always) or `d <id>` (deny)"
    );
    loop {
        tokio::select! {
            ev = events.next_event() => match ev? {
                Some(ev) => print_event(&ev),
                None => return Ok(()),
            },
            line = stdin.next_line(), if stdin_open => {
                let Some(line) = line? else {
                    stdin_open = false;
                    continue;
                };
                let mut words = line.split_whitespace();
                let (Some(a), Some(id), None) = (words.next(), words.next(), words.next()) else {
                    println!("expected `<a|A|d> <id>`");
                    continue;
                };
                let (Ok(answer), Ok(request)) = (plan::parse_answer(a), id.parse()) else {
                    println!("expected `<a|A|d> <id>`");
                    continue;
                };
                if let Err(e) = print_response(
                    answers.request(RequestBody::AnswerControl { request, answer }).await?,
                ) {
                    println!("{e}");
                }
            }
        }
    }
}

/// Print one event.
fn print_event(ev: &Event) {
    match ev {
        Event::ControlRequest {
            request,
            device,
            name,
        } => println!("control request {request}: {name} ({device}) wants to control this PC"),
        Event::JoinRequest(r) => println!(
            "join request {}: {} ({}) — `common-cursor approve {}`",
            r.id, r.name, r.device, r.id
        ),
        Event::FloorChanged { receiver, owner } => match owner {
            Some(o) => println!("floor of {receiver}: {o}"),
            None => println!("floor of {receiver}: free"),
        },
        other => println!(
            "{}",
            serde_json::to_string(other).unwrap_or_else(|e| e.to_string())
        ),
    }
}
