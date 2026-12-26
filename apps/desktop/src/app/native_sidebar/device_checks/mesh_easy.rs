//! "Fall back to Easy Connect" for the user's computers, on this app's side: how the switch is now,
//! what a click on it signs, and the doors a computer without Tailscale needs before it comes in
//! (CDXC:RemotePairing 2026-12-26 DECISION in window/easy_fallback.rs).
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! gxserver keeps the rule and may not decide it, like the records (owner_security/mesh_sign.rs):
//! this app checks who signed it and signs a new one only for a click that moved the switch. A
//! screen left as it opened signs nothing.
//! SEE-ALSO: packages/pair-route/src/easy.rs, server/src/connected_computers/mesh/door.rs.
use super::mesh::{Candidate, Change, Shown, look, now_ms, too_old_there};
use super::*;
use crate::app::{
    owner_security::mesh_sign::{MeshNote, change_mesh_note, mesh_note},
    window::{EasyPick, OffThere},
};
use ghostex_pair_route::{
    easy::{Doors, Rules, SignedDoor},
    mesh::{Mesh, Record},
};
use serde::{Deserialize, Serialize};

/// What goes to a gxserver about Easy Connect beside the records.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct EasyParts {
    #[serde(default)]
    pub(super) rules: Rules,
    #[serde(default)]
    pub(super) doors: Doors,
}

impl EasyParts {
    fn rules(rules: Rules) -> Self {
        Self {
            rules,
            ..Self::default()
        }
    }
}

/// What to say while a computer's Easy Connect isn't ready yet: it is tried again soon.
fn setting_up(name: &str) -> String {
    ghostex_i18n::tr_args(
        "Easy Connect is still being set up on {name}. It comes in by itself then.",
        &[("name", name)],
    )
}

pub(super) fn is_setting_up(error: &str, name: &str) -> bool {
    error == setting_up(name) || error == setting_up(&this_computer())
}

fn this_computer() -> String {
    crate::host_name::local_computer_name()
}

/// Whether a computer's status says that it is off there, or that the user just turned it off.
pub(super) fn off_there(status: &Value) -> Option<OffThere> {
    let said = status["easy"]["said"].as_u64();
    (status["easy"]["on"] == false || said.is_some()).then_some(OffThere { said })
}

/// Whether gxserver's copy of an off that waits for a group isn't what the note says.
pub(super) fn off_differs(status: &Value, note: &MeshNote) -> bool {
    status["easy"]["said"].as_u64() != note.easy_off()
}

/// Keeps that copy like the note, so an app that brings
/// this computer in reads it there. Returns whether either changed.
pub(super) async fn say_off(
    status: &Value,
    executor: &gpui::BackgroundExecutor,
    background: bool,
) -> bool {
    let note = executor.spawn(async { mesh_note() }).await;
    let Ok(note) = note else { return false };
    if !off_differs(status, &note) {
        return false;
    }
    let waits = note.easy_off();
    if waits.is_some() && status["easy"]["answered"].as_u64() == waits {
        // The user read it on the other computer and chose there.
        let done = move |note: &mut MeshNote| {
            if note.easy_off() == waits {
                note.say_easy(None);
            }
        };
        return executor
            .spawn(async move { change_mesh_note(done) })
            .await
            .is_ok();
    }
    let params = json!({
        "action":"easyOff", "said":waits, "expected":status["serverId"], "background":background,
    });
    super::mesh::call(None, "this computer", params)
        .await
        .is_ok()
}

/// Whether a computer's answer says it has no Tailscale. One from before this doesn't say.
fn no_tailscale(easy: &Value) -> bool {
    easy["tailscale"] == false
}

/// What to say of `name`, whose door isn't there yet.
fn not_ready(name: &str, helper: &Value) -> String {
    if helper == "missing" {
        ghostex_i18n::tr_args(
            "{name} has no Tailscale, and Easy Connect couldn’t be set up there. Connect it to Tailscale.",
            &[("name", name)],
        )
    } else {
        setting_up(name)
    }
}

impl Shown {
    /// The rules that count for the mesh shown, checked here.
    fn easy_rules(&self) -> Rules {
        let mut rules = Rules::default();
        let offered = serde_json::from_value(self.status["easy"]["rules"].clone());
        if let (Some(mesh), Ok(offered)) = (&self.mesh, offered) {
            rules.merge(&offered, mesh);
        }
        rules
    }

    /// Whether the user's computers fall back to Easy Connect now, or will in the group this one
    /// starts.
    pub(super) fn easy_on(&self) -> bool {
        match self.easy_said() {
            Some(true) if self.mesh.is_none() => true,
            said => said != Some(false) && self.easy_by_rules(),
        }
    }

    /// The same by the rules alone. gxserver only gets to say no: it does when what it saved is
    /// damaged, and when it was off in the group this computer was in last.
    fn easy_by_rules(&self) -> bool {
        let mesh = self.mesh.as_ref();
        self.status["easy"]["on"] != false && mesh.is_none_or(|mesh| self.easy_rules().allow(mesh))
    }

    /// What the user said, while no rule says it yet.
    fn easy_said(&self) -> Option<bool> {
        self.own.as_ref().ok()?.note.easy
    }

    /// The switch for a screen that connects a computer.
    pub(super) fn easy_pick(&self) -> EasyPick {
        EasyPick::new(self.easy_on())
    }
}

impl Change {
    pub(super) fn easy_on(&self) -> bool {
        self.card_easy.unwrap_or_else(|| self.shown.easy_on())
    }

    /// The signed rule for `mesh`. An on answers the offs this app read, and no other.
    pub(super) fn easy_rule(&self, mesh: &Mesh, me: &str, on: bool) -> Result<EasyParts, String> {
        let rule = self.shown.easy_rules().set(mesh, me, on, now_ms());
        let rule = rule.map_err(|error| error.to_string())?;
        self.signer.sign_rule(&rule).map(EasyParts::rules)
    }

    /// Turns the switch for all of the user's computers.
    pub(super) async fn set_easy(&self, on: bool) -> Result<(), String> {
        let (mesh, me) = self.mine().await?;
        let easy = self.easy_rule(&mesh, &me, on)?;
        self.apply(&mesh, &[], easy).await?;
        self.note(|note| note.say_easy(None)).await.map(drop)
    }

    /// Does what the click on a screen with the switch said about it, before anything else. What
    /// has no group to say it in yet is remembered for that.
    pub(super) async fn with_easy(mut self, pick: EasyPick) -> Result<Self, String> {
        let on = match pick.changes() {
            true => pick.on,
            false => self.shown.easy_on(),
        };
        let grouped = self.shown.mesh.is_some();
        if grouped && !self.shown.unconfirmed() {
            if on != self.shown.easy_by_rules() {
                self.set_easy(on).await?;
            } else if self.shown.easy_said().is_some() {
                self.note(|note| note.say_easy(None)).await?;
            } else {
                return Ok(self);
            }
        } else if pick.changes() {
            self.note(move |note| note.say_easy((!on || !grouped).then_some(on)))
                .await?;
        } else {
            return Ok(self);
        }
        self.shown = look(&self.executor, self.background).await?;
        Ok(self)
    }

    /// Turns it off as the user said before there was a group.
    pub(super) async fn settle_easy(&self) -> Result<(), String> {
        match self.note(|_| {}).await?.easy {
            Some(false) if self.shown.mesh.is_some() => self.set_easy(false).await,
            // It was for a group this app would have started.
            Some(true) if self.shown.mesh.is_some() => {
                self.note(|note| note.say_easy(None)).await.map(drop)
            }
            _ => Ok(()),
        }
    }

    /// The rule that keeps the switch on when the computer that turned it on goes with `records`.
    pub(super) fn easy_stays(
        &self,
        mesh: &Mesh,
        me: &str,
        records: &[Record],
    ) -> Result<EasyParts, String> {
        let rules = self.shown.easy_rules();
        let mut after = mesh.clone();
        after.preview(records).map_err(|error| error.to_string())?;
        if after.member(me).is_some() && rules.allow(mesh) && !rules.allow(&after) {
            self.easy_rule(mesh, me, true)
        } else {
            Ok(EasyParts::default())
        }
    }

    /// Whether one of the two has no Tailscale, so both need their doors now. Waits for them, and
    /// asks `new` again when its answer in `ready` came without one.
    pub(super) async fn doors_for(
        &self,
        new: &Candidate,
        ready: &mut Value,
        prepare: &impl AsyncFn(bool) -> Result<Value, String>,
    ) -> Result<bool, String> {
        // A gxserver from before this answers with an error, and then has Tailscale.
        let door = |wait: bool| self.local(json!({"action":"door","wait":wait}));
        let mut ours = door(false).await.unwrap_or_default();
        let without = match (no_tailscale(&ours), no_tailscale(&ready["easy"])) {
            (false, false) => return Ok(false),
            (true, _) => this_computer(),
            (false, true) => new.name.clone(),
        };
        if !self.easy_on() {
            return Err(ghostex_i18n::tr_args(
                "{name} has no Tailscale. Connect it to Tailscale, or turn on Fall back to Easy Connect.",
                &[("name", &without)],
            ));
        }
        if ready["easy"].is_null() {
            return Err(too_old_there(&new.name));
        }
        if ready["easy"]["door"].is_null() {
            *ready = prepare(true).await?;
            if ready["easy"]["door"].is_null() {
                return Err(not_ready(&new.name, &ready["easy"]["helper"]));
            }
        }
        if ours["ready"] != true {
            ours = door(true).await?;
            if ours["ready"] != true {
                return Err(not_ready(&this_computer(), &ours["helper"]));
            }
        }
        Ok(true)
    }

    /// What goes along with the records that bring a computer in: its door, and what the approved
    /// card said about the switch.
    pub(super) fn easy_for(
        &self,
        mesh: &Mesh,
        me: &str,
        place: &str,
        ready: &Value,
    ) -> Result<EasyParts, String> {
        let mut parts = match self.card_easy.filter(|on| *on != self.shown.easy_on()) {
            Some(on) => self.easy_rule(mesh, me, on)?,
            None => EasyParts::default(),
        };
        if let Ok(door) = serde_json::from_value::<SignedDoor>(ready["easy"]["door"].clone()) {
            parts.doors = Doors::one(place.to_owned(), door);
        }
        Ok(parts)
    }

    /// The rule and the doors a computer that comes in starts with. The others tell it about
    /// anything newer.
    pub(super) async fn easy_now(&self, doors: bool) -> Result<EasyParts, String> {
        let params = json!({"action":"door","wait":doors});
        let now = match self.local(params).await {
            Err(error) if doors => return Err(error),
            now => now.unwrap_or_default(),
        };
        Ok(serde_json::from_value(now["easy"].clone()).unwrap_or_default())
    }
}
