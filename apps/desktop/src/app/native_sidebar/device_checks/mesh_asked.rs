//! Approve on the card of a phone's ask to change the mesh.
//!
//! CDXC:RemotePairing 2026-12-25 DECISION:
//! User: "The phone asks, a computer approves". The phone never gets the power itself.
//!
//! CDXC:RemotePairing 2026-12-25 WHY:
//! The card's words came from a gxserver, which may not decide the mesh. So this reads the change
//! off the card, holds it against the records this app checked itself, and signs the same record a
//! click in Devices would. The gxserver the phone asked takes it only for that ask, once.
//! SEE-ALSO: server/src/connected_computers/mesh/requests.rs.
use super::mesh::{Candidate, Card, Change, Done, Operation, look};
use super::mesh_phones::only_named;
use crate::GhostexGpuiApp;
use crate::app::{
    helpers::gpui_remote_machine_name_from_settings, model::GpuiRemoteGxserverRequestTarget,
    remote_conn::connected_computers::gpui_remote_machine_server_id,
};
use ghostex_gx_protocol::{
    approval::{ApprovalRequest, MeshChange, MeshChangeKind},
    plain_ask::plain_ask,
};
use std::time::Instant;

const NOT_HERE: &str = "This computer can’t change your computers. Check Settings › Devices.";
const MOVED_ON: &str = "Your computers changed after the phone asked. Ask again from the phone.";
const SHARED: &str =
    "Someone is using this computer’s screen from another device. Stop sharing it, then approve.";

/// That computer has others of its own, so this app's own card asks next (main_card.rs).
pub(crate) const ON_THE_CARD: &str =
    "That computer has others of its own. Ghostex asks about them next.";

/// A card's ask, with what only the app knows about the computers in it.
pub(crate) struct AskedMeshChange {
    id: String,
    asked: Option<MeshChange>,
    /// The computer the phone asked, when it isn't this one.
    machine: Option<GpuiRemoteGxserverRequestTarget>,
    /// This app's connections, by server id.
    connected: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
    /// What the system prompt says, when Approve asks for Touch ID or the password first.
    prompt: Option<String>,
    shared: bool,
    request: ApprovalRequest,
    /// The computers the phone's pairing card named, when its Approve stands for this one, too.
    named: Option<Vec<String>>,
    /// When Approve was pressed.
    pressed: Instant,
}

impl GhostexGpuiApp {
    pub(crate) fn asked_mesh_change(
        &self,
        request: &ApprovalRequest,
        machine: Option<GpuiRemoteGxserverRequestTarget>,
        prompt: Option<String>,
    ) -> AskedMeshChange {
        AskedMeshChange {
            id: request.id.clone(),
            asked: request.mesh_change.clone(),
            machine,
            connected: self.collect_pair_remote_targets(),
            prompt,
            shared: crate::app::remote_screen_state::this_screen_is_viewed(),
            request: request.clone(),
            named: None,
            pressed: Instant::now(),
        }
    }
}

impl AskedMeshChange {
    /// Without a card of its own, for the computers `named` on the phone's pairing card.
    pub(crate) fn named(self, named: Vec<String>) -> Self {
        Self {
            named: Some(named),
            ..self
        }
    }

    pub(crate) async fn approve(self, executor: &gpui::BackgroundExecutor) -> Result<(), String> {
        // The phone that asked could be the one pressing Approve, through this screen.
        if self.shared {
            return Err(SHARED.into());
        }
        let asked = self.asked.ok_or(NOT_HERE)?;
        // Without words of its own the card showed whatever that gxserver wrote.
        if asked.change != MeshChangeKind::Phone && plain_ask(&self.request, "").is_none() {
            return Err(NOT_HERE.into());
        }
        let shown = look(executor, false).await?;
        let mesh = shown.mesh.clone().ok_or(NOT_HERE)?;
        if mesh.id() != asked.mesh {
            return Err(NOT_HERE.into());
        }
        if hex::encode(mesh.version()) != asked.version {
            return Err(if self.machine.is_some() {
                // The two copies may only need a moment to agree.
                "Your computers just changed. Try again in a minute, or ask again from the phone."
                    .into()
            } else {
                MOVED_ON.into()
            });
        }
        let (server, name): (String, String) = match &self.machine {
            None => (shown.server().to_owned(), "this computer".into()),
            Some(target) => (
                gpui_remote_machine_server_id(&target.machine_id).ok_or(NOT_HERE)?,
                gpui_remote_machine_name_from_settings(&target.machine_id)
                    .unwrap_or_else(|| "that computer".into()),
            ),
        };
        if mesh
            .members()
            .iter()
            .all(|m| m.member.end.server_id != server)
        {
            return Err(NOT_HERE.into());
        }
        let me = shown.me().ok_or(NOT_HERE)?.id.clone();
        let member = || {
            mesh.member(asked.member.as_deref()?).filter(|m| {
                m.member.end.server_id == asked.server_id && m.member.end.name == asked.name
            })
        };
        if let Some(named) = &self.named
            && !(asked.change == MeshChangeKind::Phone && only_named(&mesh, shown.server(), named))
        {
            return Err(MOVED_ON.into());
        }
        let op = match (&asked.change, asked.on) {
            (MeshChangeKind::Phone, None) => None,
            (MeshChangeKind::Access, Some(on)) => {
                Some(Operation::Access(member().ok_or(MOVED_ON)?.id.clone(), on))
            }
            (MeshChangeKind::Remove, None) => {
                let gone = member().ok_or(MOVED_ON)?.id.clone();
                if gone == me {
                    return Err(format!(
                        "This would take this computer out. Approve it in Ghostex on {name}."
                    ));
                }
                Some(Operation::Remove(gone))
            }
            (MeshChangeKind::Add, Some(on)) => {
                let new = candidate(&asked, self.connected)?;
                Some(Operation::Add(new, on, None, None))
            }
            (MeshChangeKind::Easy, Some(on)) => Some(Operation::Easy(on)),
            _ => return Err(NOT_HERE.into()),
        };
        let mut change = Change::new(shown, executor, false).await?;
        change.card_easy = asked.easy;
        change.began = self.pressed;
        change.card = Some(Card {
            target: self.machine,
            name,
            server,
            id: self.id,
        });
        change.mine().await?;
        if let Some(reason) = self.prompt {
            executor
                .spawn(async move { ghostex_owner_keys::confirm_presence(&reason) })
                .await
                .map_err(|error| error.to_string())?;
        }
        let Some(op) = op else {
            return change
                .let_phone_in(&asked, &self.request, self.named.is_some())
                .await;
        };
        match change.run(op).await? {
            Done::Said(_) => Ok(()),
            Done::Asks(..) => Err(ON_THE_CARD.into()),
        }
    }
}

/// The computer to add as this app knows it: gxserver only named it.
fn candidate(
    asked: &MeshChange,
    connected: Vec<(String, GpuiRemoteGxserverRequestTarget)>,
) -> Result<Candidate, String> {
    let mut found = connected
        .into_iter()
        .filter(|(server, _)| *server == asked.server_id)
        .peekable();
    if found.peek().is_none() {
        return Err(format!(
            "{} isn’t connected to this computer. Connect it, then approve.",
            asked.name
        ));
    }
    let named = found.find(|(_, target)| {
        gpui_remote_machine_name_from_settings(&target.machine_id).as_ref() == Some(&asked.name)
    });
    let (server, target) =
        named.ok_or("That computer has another name here. Add it in Settings › Devices.")?;
    Ok(Candidate {
        server,
        machine: target.machine_id.clone(),
        name: asked.name.clone(),
        target: Some(target),
    })
}
