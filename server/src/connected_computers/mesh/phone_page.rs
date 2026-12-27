//! `/api/computerPhones`: a paired phone shows its card and reads how it reaches the user's other
//! computers.
//!
//! CDXC:RemotePairing 2026-12-26 WHY:
//! The answer tells a phone the others' addresses only once the owner's app let that phone in
//! (packages/pair-route/src/phones.rs). Until then the card just waits here: gxserver can't sign,
//! so nothing a phone sends opens anything.
//! SEE-ALSO: the phone's src/machines/groupComputers.ts.
use super::{mesh, phone_rows, requests::paired_phone, start, State, BROKEN};
use crate::{paths::GxserverPaths, security::Principal};
use anyhow::{ensure, Context, Result};
use ghostex_pair_route::{
    mesh::{Listed, Signed},
    phones::{is_row, row_id, Card},
};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

pub(crate) const ENDPOINT: &str = "/api/computerPhones";

const PHONES_ONLY: &str = "Only a paired phone can ask for this.";
const UPDATE: &str = "Update Ghostex on this computer to use this.";

pub(crate) fn phone_page(
    paths: &GxserverPaths,
    server_id: &str,
    caller: &Principal,
    params: &Value,
) -> Result<Value> {
    ensure!(params["version"] == 1, UPDATE);
    let Some(phone) = paired_phone(paths, caller)? else {
        // A phone on its SSH login alone pairs first, if there is anything to gain.
        ensure!(!matches!(caller, Principal::Device { .. }), PHONES_ONLY);
        let guard = mesh();
        let others = guard.as_ref().is_some_and(State::has_others_for_phones);
        let state = if others { "unpaired" } else { "none" };
        return Ok(json!({"version":1,"state":state,"serverId":server_id}));
    };
    let key = phone.device_key.context(PHONES_ONLY)?.public_key;
    if BROKEN.load(Ordering::SeqCst) && mesh().is_none() {
        return Ok(json!({"version":1,"state":"off","serverId":server_id}));
    }
    start(paths, server_id)?;
    let shown: Option<Signed> =
        serde_json::from_value(params["card"].clone()).context("Unreadable phone details.")?;
    // One that came in through another computer has shown its card there.
    let shown = shown.filter(|_| !is_row(&phone.id));
    let card = shown.map(|signed| Ok::<_, anyhow::Error>((Card::open(&signed)?, signed)));
    let card = card.transpose()?;
    let mut guard = mesh();
    let state = guard.as_mut().context(UPDATE)?;
    if let Some((card, signed)) = card {
        ensure!(card.device_key == key, "These aren’t this phone’s details.");
        state.phones.keep_card(&card, signed);
    }
    Ok(view(state, &key))
}

impl State {
    fn has_others_for_phones(&self) -> bool {
        self.takes_phones() && self.mesh().is_some_and(|mesh| mesh.members().len() > 1)
    }
}

fn view(state: &State, key: &str) -> Value {
    let phone = state.phones.phones().get(key);
    let is_live = state.phones.phones().is_live(key);
    let new_card = state.phones.has_new_card(key);
    let me = state.view.as_ref().map(|view| view.me.as_str());
    let word = match (state.mesh(), phone) {
        (None, _) => "none",
        (Some(_), Some(_)) if !is_live => "out",
        (Some(_), Some(_)) if !new_card => "in",
        // Its card waits for the owner in Ghostex on this computer.
        (Some(_), _) if state.has_others_for_phones() => "ask",
        _ => "off",
    };
    let live = phone.filter(|_| is_live && !new_card);
    let id = live.map(|p| p.id());
    let mut computers: Vec<(&Listed, Value)> = vec![];
    if let (Some(mesh), Some(id), true) = (state.mesh(), &id, state.takes_phones()) {
        for m in mesh.members() {
            if !phone_rows::open_to_phones(mesh, &m.id) {
                continue;
            }
            let end = &m.member.end;
            let host = state.phones.hosts().get(&m.id);
            let here = Some(m.id.as_str()) == me;
            let ready = host.as_ref().is_some_and(|h| h.ready.contains(id));
            let mut about = json!({
                "serverId":end.server_id, "name":end.name, "here":here, "ready":ready,
                "online":here || state.online(&m.id),
                "needsClick":host.as_ref().is_some_and(|h| h.waiting.contains(id)),
            });
            if let Some(host) = host.filter(|_| ready) {
                about["reach"] = json!({
                    "deviceId":row_id(&end.server_id, id),
                    "user":host.user, "platform":host.platform, "ssh":host.ssh,
                    "sshPort":host.ssh_port, "port":host.port, "tailscale":host.tailscale,
                    "easy":host.easy,
                });
            }
            computers.push((m, about));
        }
    }
    computers.sort_by_key(|(m, _)| (Some(m.id.as_str()) != me, m.member.end.name.to_lowercase()));
    let computers: Vec<Value> = computers.into_iter().map(|(_, about)| about).collect();
    json!({
        "version":1, "serverId":state.server_id, "name":super::super::this_computer_name(),
        "state":word, "computers":computers,
    })
}
