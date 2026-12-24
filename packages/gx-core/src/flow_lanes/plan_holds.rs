//! The edits of what a Space holds (`holds.rs`), as [`super::plan`] works out the others.

use serde_json::json;

use super::document::FlowSpaceRef;
use super::holds::{choice, FlowHeld, FlowHolds};
use super::keys::{is_id, ACCOUNTS, BROWSER, CONNECTED, CONNECTORS};
use super::plan::{quoted, Plan, Planned};

impl Plan<'_> {
    pub(super) fn space_account(
        &mut self,
        space: &FlowSpaceRef,
        account: &FlowHeld,
        on: bool,
    ) -> Planned {
        let mut held = self.held_now(space, account)?.accounts;
        let had = held.len();
        held.retain(|known| !known.is(account));
        if on {
            held.push(account.clone());
        }
        let some = !held.is_empty();
        self.choose(ACCOUNTS, space, "held", some.then(|| json!(held)));
        let space = quoted(&space.name);
        let name = named(account, "an account");
        self.say(match (on, some) {
            (true, _) => format!("Chats in {space} use {name}"),
            (false, false) if had > 0 => format!("Chats in {space} can use any account again"),
            _ => format!("Chats in {space} don't use {name}"),
        });
        Ok(())
    }

    pub(super) fn space_connector(
        &mut self,
        space: &FlowSpaceRef,
        app: &FlowHeld,
        on: bool,
        others: &[FlowHeld],
    ) -> Planned {
        let now = self.held_now(space, app)?.connectors;
        let mut held = now.unwrap_or_else(|| others.to_vec());
        held.retain(|known| known.id != app.id);
        if on {
            held.push(app.clone());
        }
        held.sort_by(|left, right| left.id.cmp(&right.id));
        held.dedup_by(|left, right| left.id == right.id);
        self.choose(CONNECTORS, space, "held", Some(json!(held)));
        let (space, name) = (quoted(&space.name), named(app, "an app"));
        self.say(match on {
            true => format!("Chats in {space} get {name}"),
            false => format!("Chats in {space} don't get {name}"),
        });
        Ok(())
    }

    pub(super) fn space_every_connector(&mut self, space: &FlowSpaceRef) -> Planned {
        a_space(space)?;
        self.choose(CONNECTORS, space, "held", None);
        let space = quoted(&space.name);
        self.say(format!("Chats in {space} get the same apps as every chat"));
        Ok(())
    }

    pub(super) fn connected_in_space(&mut self, space: &FlowSpaceRef, app: &FlowHeld) -> Planned {
        let now = self.held_now(space, app)?.connectors;
        self.put(CONNECTED, &app.id, Some(json!(space)));
        if let Some(mut held) = now.filter(|held| held.iter().all(|known| known.id != app.id)) {
            held.push(app.clone());
            held.sort_by(|left, right| left.id.cmp(&right.id));
            self.choose(CONNECTORS, space, "held", Some(json!(held)));
        }
        let (space, name) = (quoted(&space.name), named(app, "an app"));
        self.say(format!("Connected {name} for {space}"));
        Ok(())
    }

    pub(super) fn space_browser(
        &mut self,
        space: &FlowSpaceRef,
        own: bool,
        profile: Option<&FlowHeld>,
    ) -> Planned {
        a_space(space)?;
        let name = quoted(&space.name);
        match profile {
            _ if own => {
                self.choose(BROWSER, space, "own", Some(json!(true)));
                self.say(format!("Pages in {name} have sign-ins of their own"));
            }
            Some(profile) if is_id(&profile.id) => {
                let from = named(profile, "another profile");
                self.choose(BROWSER, space, "profile", Some(json!(profile)));
                self.say(format!("Pages in {name} use the sign-ins of {from}"));
            }
            Some(_) => return Err("That browser profile is not there any more.".to_string()),
            None => {
                self.choose(BROWSER, space, "own", None);
                self.say(format!("Pages in {name} share the sign-ins of every page"));
            }
        }
        Ok(())
    }

    fn held_now(&self, space: &FlowSpaceRef, held: &FlowHeld) -> Result<FlowHolds, String> {
        a_space(space)?;
        match is_id(&held.id) {
            true => Ok(self.document.space_holds(space, self.spaces)),
            false => Err("That is not there any more.".to_string()),
        }
    }

    /// Saves one choice of a Space, or removes it.
    fn choose(
        &mut self,
        kind: &'static str,
        space: &FlowSpaceRef,
        field: &str,
        what: Option<serde_json::Value>,
    ) {
        let id = self.document.choice_id(kind, space, self.spaces);
        self.put(kind, &id, what.map(|what| choice(space, field, what)));
    }
}

fn a_space(space: &FlowSpaceRef) -> Planned {
    match is_id(&space.id) {
        true => Ok(()),
        false => Err("Pick a Space first.".to_string()),
    }
}

fn named(held: &FlowHeld, unnamed: &str) -> String {
    let unnamed = match held.id.split('-').next() {
        Some("claude") => "a Claude account",
        Some("codex") => "a Codex account",
        _ => unnamed,
    };
    match held.name.trim() {
        "" => unnamed.to_string(),
        name => quoted(name),
    }
}
