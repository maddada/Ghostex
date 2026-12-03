//! The Environment section: where the session runs, its folder, branch and account.
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User (Q13): Environment shows where the session runs ("This computer" or its box), its folder, its branch and its account, with no Remote Control switch (Ghostex's own phone app already reaches every session).

use std::path::Path;

use serde_json::{json, Value};

use crate::server::read_runtime_text;

/// `~/dev/app` for a folder under the home folder, else the path itself.
fn folder_label(folder: &str, home: &Path) -> String {
    match Path::new(folder).strip_prefix(home) {
        Ok(relative) if relative.as_os_str().is_empty() => "~".to_string(),
        Ok(relative) => format!("~/{}", relative.to_string_lossy()),
        Err(_) => folder.to_string(),
    }
}

/// The email Ghostex knows for Codex account slot `slot` (Settings > Accounts).
fn codex_slot_email(slot: &str) -> Option<String> {
    crate::accounts::runtime::current_snapshot()
        .accounts
        .into_iter()
        .find(|account| {
            account.provider == crate::accounts::model::Provider::Codex && account.selector == slot
        })
        .map(|account| account.email)
        .filter(|email| !email.is_empty())
}

/// `{location: {kind, label}, project, mainHub, folder, folderLabel, worktree, account, accountEmail,
/// accountName}`. `account` is the "account 5 (ST)" label; a Claude or Codex session's account
/// also carries the email Ghostex knows for that slot, which the panel shows instead.
pub(crate) fn read_environment(
    session: &Value,
    project: Option<&Value>,
    folder: Option<&str>,
    home: &Path,
    agent: Option<&str>,
) -> Value {
    let location = match crate::agentbox::session_agentbox(session) {
        Some(agentbox) => json!({
            "kind": "box",
            "label": crate::agentbox::provider_label(&agentbox.provider),
        }),
        None => json!({
            "kind": "local",
            "label": crate::connected_computers::this_computer_name(),
        }),
    };
    // CDXC:Chief 2026-11-19 DECISION:
    // User, of an Ask Ghostex chat's where pill reading "ghostex", "Not a git repository",
    // "~/.config/ghostex": a session listed under Main Hub (chief/home.rs `lists_under_main_hub`)
    // is shown as Main Hub, with its icon, never as the internal config folder's project; the
    // folder stays a row of its own for Copy path. `mainHub` tells the where pill and Session
    // details (gx-chat-core) so; an older gxserver sends neither.
    let main_hub = project.is_some_and(crate::chief::lists_under_main_hub);
    let project_name = if main_hub {
        // Renamed Ghostex AI on 2026-11-27 (the user's Q5286 note).
        Some("Ghostex AI".to_string())
    } else {
        project
            .and_then(|project| project.get("name"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    // A linked worktree's `.git` is a file pointing at the main checkout.
    let worktree = folder.is_some_and(|folder| Path::new(folder).join(".git").is_file())
        || project.is_some_and(|project| project.pointer("/worktree/parentProjectId").is_some());
    let slot = read_runtime_text(session, "accountSlot");
    let name = read_runtime_text(session, "accountName");
    let email = slot.as_deref().and_then(|slot| match agent {
        Some("claude") => crate::session_chat_notice::claude_slot_email(slot),
        Some("codex") => codex_slot_email(slot),
        _ => None,
    });
    // By its short name, else its email, never "account 3" when either is known
    // (CDXC:AgentProviders 2026-12-03 on `SavedAccount::display_name`).
    let account = match (&slot, &name) {
        (None, None) => None,
        (slot, name) => Some(crate::accounts::launch::account_label(
            slot.as_deref().unwrap_or_default(),
            name.as_deref()
                .filter(|name| !name.trim().is_empty())
                .or(email.as_deref())
                .unwrap_or_default(),
        )),
    };
    json!({
        "location": location,
        "project": project_name,
        "mainHub": main_hub,
        "folder": folder,
        "folderLabel": folder.map(|folder| folder_label(folder, home)),
        "worktree": worktree,
        "account": account,
        "accountEmail": email,
        "accountName": name,
    })
}
