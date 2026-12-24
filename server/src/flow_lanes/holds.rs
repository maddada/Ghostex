//! What a Space holds, as its panel and `ghostex lanes holds` read it.

use ghostex_gx_core::flow_lanes::{FlowBrowser, FlowDocument, FlowSpaceRef};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::domain::DomainStateError;
use crate::security::Principal;

/// The accounts to tick, the ids of the apps the Space's chats get and don't get, and its pages'
/// sign-ins.
pub(super) fn of_space(
    db: &Connection,
    document: &FlowDocument,
    mut space: FlowSpaceRef,
    caller: &Principal,
) -> Result<Value, DomainStateError> {
    let spaces = super::space::local_spaces(db)?;
    if space.is_home() {
        space = FlowSpaceRef::home();
    }
    if let Some(known) = spaces.iter().find(|known| known.id == space.id) {
        space.name.clone_from(&known.name);
    }
    let holds = document.space_holds(&space, &spaces);
    let mut accounts = crate::accounts::rows_for_space(db, &holds.accounts)?;
    if matches!(caller, Principal::Session { .. }) {
        for account in &mut accounts {
            account["email"] = Value::Null;
            if account["name"]
                .as_str()
                .is_some_and(|name| name.contains('@'))
            {
                account["name"] = json!("an account");
            }
        }
    }
    Ok(json!({
        "space": space,
        "accounts": accounts,
        "connectors": holds.connectors,
        "elsewhere": holds.elsewhere,
        "browser": sign_ins_value(&holds.browser),
    }))
}

/// `None` for the sign-ins every page has.
pub(super) fn sign_ins_value(browser: &FlowBrowser) -> Option<Value> {
    match browser {
        FlowBrowser::Shared => None,
        FlowBrowser::Own(id) => Some(json!({ "own": id })),
        FlowBrowser::Profile(profile) => Some(json!({ "profile": profile })),
    }
}
