//! The composer footer pills: what the model pill and the options pill read.
//!
//! Port of `packages/shared/session-chat-presentation/option-pills.ts`.

use serde::Serialize;

use crate::menus::accounts_data::AccountsState;
use crate::menus::catalog::{
    truncate_agent_model_label, AgentModelCatalog, AGENT_MODEL_LABEL_MAX_CHARS,
};
use crate::menus::option_catalog::{OptionDescriptor, SessionOptionCatalog, MODES_SECTION_LABEL};
use crate::menus::option_menu::{is_mode_button, OptionSection};
use crate::menus::option_values::{option_value_label, options_pill_label, OptionState};

/// The account mark the model pill draws beside the provider logo: the account this session is
/// bound to, by its own two-character indicator or, without one, its slot selector. `-` hides the
/// mark, and a session with no bound account (or an agent that has no accounts) leaves the logo
/// plain.
///
/// SEE-ALSO: packages/core-ui/project-agent-launcher-icon.tsx (deleted 2026-10-01),
/// packages/core-ui/accounts/indicator.tsx (deleted 2026-10-01), apps/desktop/src/app/native_chat/option_pills.rs.
pub fn account_indicator(accounts: Option<&AccountsState>) -> Option<String> {
    let accounts = accounts?;
    let session_account_id = accounts
        .session
        .as_ref()
        .and_then(|session| session.account_id.as_deref());
    let active = accounts.accounts.iter().find(|account| {
        account.id.as_deref().is_some() && account.id.as_deref() == session_account_id
    })?;
    // `account.indicator || account.selector`: a blank indicator falls through to the selector.
    let value = match active.indicator.as_deref() {
        Some(indicator) if !indicator.is_empty() => indicator,
        _ => active.selector.as_deref().unwrap_or(""),
    };
    if value.is_empty() || value == "-" {
        None
    } else {
        Some(value.to_string())
    }
}

/// Whether `value` is a short account mark: up to two letters or digits, as gxserver accepts them,
/// or a slot number (`12`, a hub login's `H3`). Broadcast mode shows an account's mark only when it
/// is one, so a longer value from an older or another computer never puts a name on screen.
pub fn is_account_mark(value: &str) -> bool {
    let slot = value.strip_prefix('H').unwrap_or(value);
    let short = value.chars().count() <= 2 && value.chars().all(char::is_alphanumeric);
    !value.is_empty() && (short || (!slot.is_empty() && slot.chars().all(|c| c.is_ascii_digit())))
}

/// The model pill's tooltip line while the account this session is bound to needs signing in on
/// the session's computer: gxserver reads it `loginRequired` or `identityChanged`, or
/// `unavailable` for an account synced from another computer that was never signed in on this one
/// (a plain `unavailable`, a saved login missing for another reason, is not called signed out).
/// `computer` is the session's computer's name, `None` for this computer. The account's name is
/// masked when Settings hides account emails. `None` while the account is signed in, or the
/// session has none.
///
/// CDXC:AgentProviders 2026-11-19 DECISION:
/// User (Q4198 A, the signed-out accounts page): "i need to know (per machine) if the session is
/// active or not and if i send will it work or not". The chat box says it on hover: the model
/// pill's logo wears an amber dot and its tooltip names the computer the account is signed out
/// on and that sending won't work until it signs in there. The accounts the chat reads are the
/// session's own computer's (its gxserver answers `agentAccounts`), so this is that computer's
/// state, not this one's.
pub fn account_sign_in_note(
    accounts: Option<&AccountsState>,
    computer: Option<&str>,
    hide_account_emails: bool,
) -> Option<String> {
    let accounts = accounts?;
    let session_account_id = accounts
        .session
        .as_ref()
        .and_then(|session| session.account_id.as_deref())?;
    let active = accounts
        .accounts
        .iter()
        .find(|account| account.id.as_deref() == Some(session_account_id))?;
    let signed_out = match active.status.as_deref() {
        Some("loginRequired" | "identityChanged") => true,
        Some("unavailable") => active.synced_from.is_some(),
        _ => false,
    };
    if !signed_out {
        return None;
    }
    // Its short name (indicator, then nickname), else its email; never the bare slot number the
    // pill's mark falls back to (CDXC:AgentProviders 2026-12-03 in server/src/accounts/model.rs).
    let known = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "-")
            .map(str::to_string)
    };
    let label = known(active.indicator.as_deref())
        .or_else(|| known(Some(active.name.as_str())))
        .or_else(|| known(active.email.as_deref()))
        .unwrap_or_else(|| "This account".to_string());
    let place = match computer.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => format!("on {name}"),
        None => "on this computer".to_string(),
    };
    let label = crate::menus::native_accounts::account_text(hide_account_emails, &label);
    Some(format!(
        "{label} is signed out {place}. Sending won't work until it signs in there."
    ))
}

/// `sessionChatOptionsTitle`: the options pill's tooltip, one section name per configured group.
pub fn options_title(
    sections: &[OptionSection],
    fast: bool,
    plan: bool,
    picker_shortcut_suffix: &str,
) -> String {
    let mut parts: Vec<String> = sections
        .iter()
        .filter(|section| section.label != MODES_SECTION_LABEL)
        .map(|section| {
            let suffix = if section
                .descriptors
                .iter()
                .any(|descriptor| descriptor.id == "effort")
            {
                picker_shortcut_suffix
            } else {
                ""
            };
            format!("{}{suffix}", section.label)
        })
        .collect();
    if fast {
        parts.push("Fast enabled".to_string());
    }
    if plan {
        parts.push("Plan mode".to_string());
    }
    let joined = parts.join(" • ");
    if joined.is_empty() {
        "Options".to_string()
    } else {
        joined
    }
}

/// `sessionChatOptionPillValues`, in the key order `JSON.stringify` writes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionPillValues {
    /// The model label, or `null` when nothing is known.
    pub model: Option<String>,
    /// The same label cut to the pill's width.
    pub model_display: Option<String>,
    /// Every other known value joined by " · ".
    pub options: Option<String>,
    /// The Shift+Tab mode's label, or `null`.
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_icon: Option<String>,
    pub fast: bool,
    pub plan: bool,
}

/// `sessionChatOptionPillValues`.
pub fn option_pill_values(
    model_catalog: &AgentModelCatalog,
    catalog: Option<&SessionOptionCatalog>,
    descriptors: &[OptionDescriptor],
    state: &OptionState,
) -> OptionPillValues {
    let model =
        catalog.and_then(|catalog| option_value_label(model_catalog, &catalog.model, state));
    let mode = descriptors
        .iter()
        .find(|descriptor| is_mode_button(descriptor));
    let others: Vec<OptionDescriptor> = descriptors
        .iter()
        .filter(|descriptor| !is_mode_button(descriptor))
        .cloned()
        .collect();
    // An Any ACP agent's catalog is keyed `acp-<id>`, which has no artwork: its pill draws the robot.
    let icon = catalog.map(|catalog| {
        if ghostex_gx_protocol::session_chat_agents::is_local_acp_agent_label(&catalog.model_icon) {
            "acp".to_string()
        } else {
            catalog.model_icon.clone()
        }
    });
    let codex = icon.as_deref() == Some("codex");
    // CDXC:SessionChat 2026-12-03 DECISION:
    // GitHub #1047, user pick "bolt in model pill" (Q5730 on the "Fast mode sign and the phone's
    // Session details" page): a Claude chat in fast mode shows the bolt in its model pill as a
    // Codex chat already did, on the desktop and the phone alike. The `fastMode` state comes from
    // Claude's status line `fast_mode` (gxserver `selection_sources.rs`) or a pick in the picker.
    // The session row shows no sign (Q5731 "no row sign").
    let fast_agent = codex || icon.as_deref() == Some("claude");
    OptionPillValues {
        model_display: model
            .as_deref()
            .map(|label| truncate_agent_model_label(label, AGENT_MODEL_LABEL_MAX_CHARS)),
        model,
        options: options_pill_label(model_catalog, &others, state),
        mode: mode.and_then(|mode| option_value_label(model_catalog, mode, state)),
        mode_value: mode.and_then(|mode| state.get(&mode.id).map(|entry| entry.value.clone())),
        agent_icon: icon,
        fast: fast_agent && state.get("fastMode").map(|entry| entry.value.as_str()) == Some("on"),
        plan: codex
            && ["mode", crate::menus::option_menu::NATIVE_PLAN_MODE_ID]
                .iter()
                .any(|id| state.get(*id).map(|entry| entry.value.as_str()) == Some("plan")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn accounts(status: &str) -> AccountsState {
        AccountsState::from_value(&json!({
            "accounts": [
                {"id": "claude-ms", "provider": "claude", "indicator": "MS", "name": "MS", "registered": true, "status": "ready"},
                {"id": "claude-st", "provider": "claude", "indicator": "ST", "name": "ST", "registered": true, "status": status},
            ],
            "session": {"provider": "claude", "accountId": "claude-st"},
        }))
    }

    #[test]
    fn a_signed_out_account_on_a_remote_computer_names_it() {
        assert_eq!(
            account_sign_in_note(Some(&accounts("loginRequired")), Some("Windows PC"), false)
                .as_deref(),
            Some("ST is signed out on Windows PC. Sending won't work until it signs in there.")
        );
        assert_eq!(
            account_sign_in_note(Some(&accounts("identityChanged")), None, false).as_deref(),
            Some("ST is signed out on this computer. Sending won't work until it signs in there.")
        );
    }

    #[test]
    fn a_signed_in_or_unbound_session_has_no_note() {
        assert_eq!(
            account_sign_in_note(Some(&accounts("ready")), None, false),
            None
        );
        let mut unbound = accounts("loginRequired");
        unbound.session = None;
        assert_eq!(account_sign_in_note(Some(&unbound), None, false), None);
        assert_eq!(account_sign_in_note(None, None, false), None);
    }

    /// A plain `unavailable` is not signed out; one synced from another computer is.
    #[test]
    fn unavailable_is_signed_out_only_when_synced() {
        assert_eq!(
            account_sign_in_note(Some(&accounts("unavailable")), None, false),
            None
        );
        let mut synced = accounts("unavailable");
        synced.accounts[1].synced_from = Some("Windows PC".into());
        assert!(account_sign_in_note(Some(&synced), None, false).is_some());
    }

    /// An account named by its email is masked when Settings hides account emails.
    #[test]
    fn the_note_masks_an_email_name() {
        let mut named = accounts("loginRequired");
        named.accounts[1].indicator = Some("-".into());
        named.accounts[1].selector = None;
        named.accounts[1].name = "someone@example.com".into();
        let note = account_sign_in_note(Some(&named), None, true).unwrap();
        assert!(!note.contains("someone@example.com"), "{note}");
        assert!(note.starts_with("s•••e@"), "{note}");
    }
}
