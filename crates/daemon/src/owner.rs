//! Owner requests (invites, join decisions) and layout presets. A hosted session answers them
//! from its embedded coordinator directly; a server-hosted one gets them over the coordinator
//! link, and the daemon keeps the join requests the coordinator sent it.

use cc_ipc::ResponseBody;
use cc_net::wire::ToCoord;
use tokio::sync::oneshot;

use crate::actor::{Daemon, Session, error};

impl Daemon {
    /// The joined session we own but do not host.
    fn owned_remote(&mut self) -> Result<&mut Session, ResponseBody> {
        match self.session.as_mut() {
            Some(s) if s.joined && s.owner => Ok(s),
            Some(s) if s.joined => Err(error("only the session owner can do this")),
            _ => Err(error("not in a session")),
        }
    }

    /// Create an invite ticket; `reply` is answered when the coordinator sends it.
    pub(crate) fn invite(&mut self, reply: oneshot::Sender<ResponseBody>) {
        if let Some(c) = &self.hosting {
            let r = c.invite().map_or_else(
                |e| error(format!("{e:#}")),
                |ticket| ResponseBody::Ticket { ticket },
            );
            let _ = reply.send(r);
            return;
        }
        match self.owned_remote() {
            Ok(s) if s.invite_reply.is_some() => {
                let _ = reply.send(error("an invite is already being created"));
            }
            Ok(s) => {
                let _ = s.coord.tx.send(ToCoord::Invite);
                s.invite_reply = Some(reply);
            }
            Err(e) => {
                let _ = reply.send(e);
            }
        }
    }

    /// Pending join requests.
    pub(crate) fn join_requests(&mut self) -> ResponseBody {
        if let Some(c) = &self.hosting {
            return ResponseBody::JoinRequests {
                requests: c.pending(),
            };
        }
        match self.owned_remote() {
            Ok(s) => ResponseBody::JoinRequests {
                requests: s.requests.clone(),
            },
            Err(e) => e,
        }
    }

    /// Approve or deny a join request.
    pub(crate) fn decide_join(&mut self, id: u64, approve: bool) -> ResponseBody {
        if let Some(c) = &self.hosting {
            let r = if approve { c.approve(id) } else { c.deny(id) };
            return r.map_or_else(|e| error(e.to_string()), |()| ResponseBody::Ok);
        }
        let s = match self.owned_remote() {
            Ok(s) => s,
            Err(e) => return e,
        };
        let Some(i) = s.requests.iter().position(|r| r.id == id) else {
            return error(format!("no pending join request {id}"));
        };
        s.requests.remove(i);
        let _ = s.coord.tx.send(ToCoord::Decide {
            request: id,
            approve,
        });
        ResponseBody::Ok
    }

    /// Save, apply or delete a layout preset (`msg` is one of the three preset messages).
    pub(crate) fn preset(&self, msg: ToCoord) -> ResponseBody {
        let Some(s) = self.session.as_ref().filter(|s| s.joined) else {
            return error("not in a session");
        };
        match &msg {
            ToCoord::SavePreset { name } if name.trim().is_empty() => {
                return error("a preset needs a name");
            }
            ToCoord::ApplyPreset { name } | ToCoord::DeletePreset { name }
                if !s.presets.contains(name) =>
            {
                return error(format!("no preset named {name:?}"));
            }
            _ => {}
        }
        let _ = s.coord.tx.send(msg);
        ResponseBody::Ok
    }
}
