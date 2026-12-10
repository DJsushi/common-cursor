//! Mapping client subcommands to IPC requests. Pure, so it is unit-tested; device names
//! (short ids as `status` prints them) are resolved against a [`Lookup`].

use anyhow::{Context, bail};
use cc_core::{DeviceId, Point};
use cc_ipc::{
    ControlAnswer, HostPolicy, JoinTarget, LanSession, PermissionLevel, RequestBody, Secret,
};
use clap::Subcommand;

/// Client subcommands (everything except `daemon` and `watch`).
#[derive(Clone, Debug, PartialEq, Subcommand)]
pub(crate) enum Client {
    /// Show this daemon's status.
    Status,
    /// Host a new session (or resume a persisted one with this name).
    Host {
        /// Session name.
        name: String,
        /// Unknown devices wait for your approval (`requests`, `approve`, `deny`).
        #[arg(long)]
        approval: bool,
        /// Accept invite tickets (`invite`).
        #[arg(long)]
        tickets: bool,
        /// Read a session password from the first line of stdin.
        #[arg(long)]
        password_stdin: bool,
    },
    /// List sessions on the LAN.
    Sessions,
    /// Join a session: an invite ticket (`cc1…`) or the host id from `sessions`.
    Join {
        /// Ticket or host id.
        target: String,
        /// Read the session password from the first line of stdin.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Leave the session (stops hosting if you host it).
    Leave,
    /// Create an invite ticket for the hosted session.
    Invite,
    /// List pending join requests.
    Requests,
    /// Approve a join request.
    Approve {
        /// Request id from `requests`.
        id: u64,
    },
    /// Deny a join request.
    Deny {
        /// Request id from `requests`.
        id: u64,
    },
    /// Move a device on the canvas (its top-left corner to x, y).
    #[command(allow_negative_numbers = true)]
    Move {
        /// Device id as `status` shows it.
        device: String,
        /// Canvas x.
        x: f64,
        /// Canvas y.
        y: f64,
    },
    /// Set whether a device may control this PC.
    Permit {
        /// Device id as `status` shows it.
        device: String,
        /// `always`, `ask` or `never`.
        #[arg(value_parser = parse_level)]
        level: PermissionLevel,
    },
    /// Lock (kick everyone, deny all control) or unlock this PC.
    Lock {
        /// `on` or `off`.
        #[arg(value_parser = parse_on_off, action = clap::ArgAction::Set)]
        state: bool,
    },
    /// Answer a control request (also possible interactively in `watch`).
    Answer {
        /// Request id.
        request: u64,
        /// `allow-once`, `always` or `deny`.
        #[arg(value_parser = parse_answer)]
        answer: ControlAnswer,
    },
    /// Create a session on a common-cursor-server (its ticket) and own it.
    Create {
        /// The server ticket it printed at startup.
        server: String,
        /// Session name.
        name: String,
        /// Unknown devices wait for your approval.
        #[arg(long)]
        approval: bool,
        /// Accept invite tickets (`invite`).
        #[arg(long)]
        tickets: bool,
        /// Read a session password from the first line of stdin.
        #[arg(long)]
        password_stdin: bool,
    },
    /// Named layout presets of the session.
    Preset {
        /// What to do.
        #[command(subcommand)]
        action: PresetAction,
    },
}

/// `preset` subcommands.
#[derive(Clone, Debug, PartialEq, Subcommand)]
pub(crate) enum PresetAction {
    /// Save the current arrangement.
    Save {
        /// Preset name.
        name: String,
    },
    /// Arrange the devices as saved.
    Apply {
        /// Preset name.
        name: String,
    },
    /// Delete a preset.
    Delete {
        /// Preset name.
        name: String,
    },
    /// List the presets.
    List,
}

/// What device names resolve against.
#[derive(Debug, Default)]
pub(crate) struct Lookup {
    /// Session members (from `Status`).
    pub(crate) devices: Vec<DeviceId>,
    /// LAN sessions (from `Sessions`).
    pub(crate) lan: Vec<LanSession>,
}

impl Client {
    /// Whether [`plan`] needs the session members.
    pub(crate) fn needs_members(&self) -> bool {
        matches!(self, Client::Move { .. } | Client::Permit { .. })
    }

    /// Whether [`plan`] needs the LAN sessions.
    pub(crate) fn needs_lan(&self) -> bool {
        matches!(self, Client::Join { target, .. } if !target.starts_with("cc1"))
    }
}

/// The request for a subcommand. `password` is what `--password-stdin` read.
pub(crate) fn plan(
    cmd: Client,
    password: Option<String>,
    lookup: &Lookup,
) -> anyhow::Result<RequestBody> {
    Ok(match cmd {
        Client::Status => RequestBody::Status,
        Client::Host {
            name,
            approval,
            tickets,
            ..
        } => RequestBody::Host {
            name,
            policy: HostPolicy {
                approval,
                tickets,
                password: password.map(Secret),
            },
        },
        Client::Sessions => RequestBody::Sessions,
        Client::Join { target, .. } => {
            let target = if target.starts_with("cc1") {
                JoinTarget::Ticket { ticket: target }
            } else {
                let s = lookup
                    .lan
                    .iter()
                    .find(|s| s.host.to_string() == target)
                    .with_context(|| format!("no LAN session hosted by {target}"))?;
                JoinTarget::Lan { host: s.host }
            };
            RequestBody::Join {
                target,
                password: password.map(Secret),
            }
        }
        Client::Leave => RequestBody::LeaveSession,
        Client::Invite => RequestBody::Invite,
        Client::Requests => RequestBody::JoinRequests,
        Client::Approve { id } => RequestBody::ApproveJoin { id },
        Client::Deny { id } => RequestBody::DenyJoin { id },
        Client::Move { device, x, y } => RequestBody::MoveDevice {
            device: resolve(&device, &lookup.devices)?,
            origin: Point::new(x, y),
        },
        Client::Permit { device, level } => RequestBody::SetPermission {
            device: resolve(&device, &lookup.devices)?,
            level,
        },
        Client::Lock { state } => RequestBody::Lock { locked: state },
        Client::Answer { request, answer } => RequestBody::AnswerControl { request, answer },
        Client::Create {
            server,
            name,
            approval,
            tickets,
            ..
        } => RequestBody::CreateOnServer {
            server,
            name,
            policy: HostPolicy {
                approval,
                tickets,
                password: password.map(Secret),
            },
        },
        Client::Preset { action } => match action {
            PresetAction::Save { name } => RequestBody::SavePreset { name },
            PresetAction::Apply { name } => RequestBody::ApplyPreset { name },
            PresetAction::Delete { name } => RequestBody::DeletePreset { name },
            PresetAction::List => RequestBody::Status,
        },
    })
}

/// The device whose short id is `name`.
fn resolve(name: &str, devices: &[DeviceId]) -> anyhow::Result<DeviceId> {
    let mut found = devices.iter().filter(|d| d.to_string() == name);
    match (found.next(), found.next()) {
        (Some(d), None) => Ok(*d),
        (None, _) => bail!("no session member {name} (see `common-cursor status`)"),
        (Some(_), Some(_)) => bail!("{name} is ambiguous"),
    }
}

/// `always` / `ask` / `never`.
fn parse_level(s: &str) -> Result<PermissionLevel, String> {
    match s {
        "always" => Ok(PermissionLevel::Always),
        "ask" => Ok(PermissionLevel::Ask),
        "never" => Ok(PermissionLevel::Never),
        _ => Err("expected always, ask or never".into()),
    }
}

/// `on` / `off`.
fn parse_on_off(s: &str) -> Result<bool, String> {
    match s {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err("expected on or off".into()),
    }
}

/// `allow-once` / `always` / `deny`.
pub(crate) fn parse_answer(s: &str) -> Result<ControlAnswer, String> {
    match s {
        "allow-once" | "a" => Ok(ControlAnswer::AllowOnce),
        "always" | "A" => Ok(ControlAnswer::Always),
        "deny" | "d" => Ok(ControlAnswer::Deny),
        _ => Err("expected allow-once, always or deny".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cli;
    use cc_core::session::SessionId;
    use clap::Parser;

    /// Parse a client command line.
    fn client(args: &[&str]) -> Client {
        let mut line = vec!["common-cursor"];
        line.extend_from_slice(args);
        match Cli::try_parse_from(line).unwrap().command {
            crate::Command::Client(c) => c,
            other => panic!("not a client command: {other:?}"),
        }
    }

    fn lookup() -> Lookup {
        Lookup {
            devices: vec![DeviceId([0; 32]), DeviceId([0xff; 32])],
            lan: vec![LanSession {
                host: DeviceId([0xff; 32]),
                session: SessionId([1; 16]),
                name: "office".into(),
            }],
        }
    }

    #[test]
    fn command_line_definition_is_valid() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn simple_commands_map_one_to_one() {
        let l = Lookup::default();
        let cases = [
            (vec!["status"], RequestBody::Status),
            (vec!["sessions"], RequestBody::Sessions),
            (vec!["leave"], RequestBody::LeaveSession),
            (vec!["invite"], RequestBody::Invite),
            (vec!["requests"], RequestBody::JoinRequests),
            (vec!["approve", "3"], RequestBody::ApproveJoin { id: 3 }),
            (vec!["deny", "4"], RequestBody::DenyJoin { id: 4 }),
            (vec!["lock", "on"], RequestBody::Lock { locked: true }),
            (vec!["lock", "off"], RequestBody::Lock { locked: false }),
            (
                vec!["answer", "7", "always"],
                RequestBody::AnswerControl {
                    request: 7,
                    answer: ControlAnswer::Always,
                },
            ),
        ];
        for (args, want) in cases {
            assert_eq!(plan(client(&args), None, &l).unwrap(), want, "{args:?}");
        }
    }

    #[test]
    fn host_and_join() {
        let l = lookup();
        assert_eq!(
            plan(
                client(&["host", "office", "--approval", "--password-stdin"]),
                Some("pw".into()),
                &l
            )
            .unwrap(),
            RequestBody::Host {
                name: "office".into(),
                policy: HostPolicy {
                    approval: true,
                    tickets: false,
                    password: Some(Secret("pw".into())),
                },
            }
        );
        assert_eq!(
            plan(client(&["join", "cc1abc"]), None, &l).unwrap(),
            RequestBody::Join {
                target: JoinTarget::Ticket {
                    ticket: "cc1abc".into()
                },
                password: None,
            }
        );
        let host = DeviceId([0xff; 32]).to_string();
        assert_eq!(
            plan(client(&["join", &host]), None, &l).unwrap(),
            RequestBody::Join {
                target: JoinTarget::Lan {
                    host: DeviceId([0xff; 32])
                },
                password: None,
            }
        );
        assert!(plan(client(&["join", "nobody"]), None, &l).is_err());
    }

    #[test]
    fn create_and_presets() {
        let l = Lookup::default();
        assert_eq!(
            plan(
                client(&[
                    "create",
                    "endpointabc",
                    "office",
                    "--tickets",
                    "--password-stdin"
                ]),
                Some("pw".into()),
                &l
            )
            .unwrap(),
            RequestBody::CreateOnServer {
                server: "endpointabc".into(),
                name: "office".into(),
                policy: HostPolicy {
                    approval: false,
                    tickets: true,
                    password: Some(Secret("pw".into())),
                },
            }
        );
        let cases = [
            (
                vec!["preset", "save", "desk"],
                RequestBody::SavePreset {
                    name: "desk".into(),
                },
            ),
            (
                vec!["preset", "apply", "desk"],
                RequestBody::ApplyPreset {
                    name: "desk".into(),
                },
            ),
            (
                vec!["preset", "delete", "desk"],
                RequestBody::DeletePreset {
                    name: "desk".into(),
                },
            ),
            (vec!["preset", "list"], RequestBody::Status),
        ];
        for (args, want) in cases {
            assert_eq!(plan(client(&args), None, &l).unwrap(), want, "{args:?}");
        }
    }

    #[test]
    fn device_names_resolve_against_members() {
        let l = lookup();
        let id = DeviceId([0; 32]).to_string();
        assert_eq!(
            plan(client(&["move", &id, "10", "-20"]), None, &l).unwrap(),
            RequestBody::MoveDevice {
                device: DeviceId([0; 32]),
                origin: Point::new(10.0, -20.0),
            }
        );
        assert_eq!(
            plan(client(&["permit", &id, "never"]), None, &l).unwrap(),
            RequestBody::SetPermission {
                device: DeviceId([0; 32]),
                level: PermissionLevel::Never,
            }
        );
        assert!(plan(client(&["permit", "zzzz", "never"]), None, &l).is_err());
        assert!(Cli::try_parse_from(["common-cursor", "permit", &id, "maybe"]).is_err());
    }
}
