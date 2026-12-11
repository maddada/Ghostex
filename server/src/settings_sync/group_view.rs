//! The sync group as GBots read it: the user's computers (no phones, none removed) and the main
//! computer, which is the primary computer Settings > Sync picks (gbots/main_computer/).

use ghostex_gx_core::settings_sync::{is_phone_member, primary_of, removed_key, Primary};
use serde_json::Value;

use crate::domain::DomainStateError;
use crate::server::AppState;

use super::store::SyncStore;

/// One of the user's computers in the sync group.
#[derive(Clone, Debug)]
pub(crate) struct GroupComputer {
    pub(crate) server_id: String,
    pub(crate) name: String,
    pub(crate) this_computer: bool,
}

/// The group's computers and the primary (main) computer, while one is set.
#[derive(Clone, Debug)]
pub(crate) struct GroupView {
    pub(crate) primary: Option<Primary>,
    pub(crate) computers: Vec<GroupComputer>,
}

/// Reads the group from this computer's synced entries. This computer is always listed, even
/// before its first sync round.
pub(crate) fn group_view(state: &AppState) -> Result<GroupView, DomainStateError> {
    let db =
        crate::storage::open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("SQLite gxserver state error: {error}"),
        })?;
    let store = SyncStore::load(&db)?;
    let this_id = state.metadata.server_id.clone();
    let mut computers: Vec<GroupComputer> = Vec::new();
    for (key, entry) in store.entries.range("group/member/".to_string()..) {
        let Some(server_id) = key.strip_prefix("group/member/") else {
            break;
        };
        let Some(member) = &entry.value else {
            continue;
        };
        let removed = store
            .entries
            .get(&removed_key(server_id))
            .is_some_and(|entry| entry.value.is_some());
        if is_phone_member(server_id) || removed {
            continue;
        }
        computers.push(GroupComputer {
            server_id: server_id.to_string(),
            name: member
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(server_id)
                .to_string(),
            this_computer: server_id == this_id,
        });
    }
    if !computers.iter().any(|computer| computer.this_computer) {
        computers.insert(
            0,
            GroupComputer {
                server_id: this_id,
                name: crate::connected_computers::this_computer_name(),
                this_computer: true,
            },
        );
    }
    Ok(GroupView {
        primary: primary_of(&store.entries),
        computers,
    })
}

/*
CDXC:GBots 2026-12-11 WHY:
User, after "Move your GBots to m7-arch" on the Mac answered "GBots not moved — m7-arch: m7-arch isn't your main computer any more": "fix it so the card and the move agree". The Mac's card read its own copy of the pick (made on the Mac two seconds earlier), while m7-arch, asked to run the move, read its copy, which the pick reaches only on the next sync round (and GBots kept that view for five seconds). The computer that asks the main computer to do something now sends its copy of the pick along (`main_computer_pick`), and the main computer takes it in as a sync round would, newest edit winning (`take_main_computer_pick`), before it checks that it is the main one. A newer pick on either side still wins, so a real change of main computer is never undone.
*/
/// This computer's copy of the main-computer pick (`group/primary`), to send with a call to the
/// main computer; `None` before any pick.
pub(crate) fn main_computer_pick(state: &AppState) -> Option<Value> {
    let db = crate::storage::open_gxserver_database(&state.paths).ok()?;
    let store = SyncStore::load(&db).ok()?;
    let entry = store
        .entries
        .get(ghostex_gx_core::settings_sync::PRIMARY_KEY)?;
    serde_json::to_value(entry).ok()
}

/// Takes in another computer's copy of the main-computer pick (`main_computer_pick` there) as a
/// sync round would, newest edit winning. Anything but the pick is ignored. `true` when the
/// stored pick changed.
pub(crate) fn take_main_computer_pick(state: &AppState, pick: &Value) -> bool {
    use ghostex_gx_core::settings_sync::{SyncEntry, PRIMARY_KEY};
    let Ok(entry) = serde_json::from_value::<SyncEntry>(pick.clone()) else {
        return false;
    };
    if entry.key != PRIMARY_KEY {
        return false;
    }
    super::engine::with_engine(state, |engine| {
        let before = engine.store.entries.get(PRIMARY_KEY).cloned();
        engine.export()?;
        engine.merge(vec![entry], false);
        let changed = engine.store.entries.get(PRIMARY_KEY).cloned() != before;
        if changed {
            engine.import()?;
        }
        Ok(changed)
    })
    .unwrap_or(false)
}
