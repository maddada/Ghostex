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
