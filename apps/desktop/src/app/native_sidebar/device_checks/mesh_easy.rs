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
use crate::app::window::EasyPick;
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

    /// Whether the user's computers fall back to Easy Connect now. gxserver only gets to say no:
    /// it does when what it saved is damaged.
    pub(super) fn easy_on(&self) -> bool {
        let mesh = self.mesh.as_ref();
        self.status["easy"]["on"] != false
            && mesh.is_none_or(|mesh| self.easy_rules().allow(mesh))
            && !self.turned_easy_off()
    }

    /// The user turned it off, and the records don't say so yet.
    fn turned_easy_off(&self) -> bool {
        self.own
            .as_ref()
            .is_ok_and(|own| own.note.easy_off.is_some())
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

    /// The signed rule for `mesh`, above every one there is.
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
        self.note(|note| note.easy_off = None).await.map(drop)
    }

    /// Does what the click on a screen with the switch said about it, before anything else. An off
    /// that has no group to say it in yet is remembered for that.
    pub(super) async fn with_easy(mut self, pick: EasyPick) -> Result<Self, String> {
        if !pick.changes() || self.shown.easy_on() == pick.on {
            return Ok(self);
        }
        if self.shown.mesh.is_some() && !self.shown.unconfirmed() {
            self.set_easy(pick.on).await?;
        } else {
            self.note(move |note| note.easy_off = (!pick.on).then(now_ms))
                .await?;
        }
        self.shown = look(&self.executor, self.background).await?;
        Ok(self)
    }

    /// Turns it off as the user said before there was a group.
    pub(super) async fn settle_easy(&self) -> Result<(), String> {
        let off = self.note(|_| {}).await?.easy_off.is_some();
        if off && self.shown.mesh.is_some() {
            self.set_easy(false).await?;
        }
        Ok(())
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
