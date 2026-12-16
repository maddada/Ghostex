//! The private values this app holds, registered with the screen mask (gx-chat-core
//! `screen_mask::set_known_values`) so Broadcast mode masks them wherever they show, also where
//! they do not look like a key or an email: in a terminal line, a chat message or a tooltip.
//!
//! CDXC:ScreenshotMode 2026-12-16 DECISION:
//! OrcDev, on the Broadcast mode plan (Names): "Hide the user name and home folder; computer names stay." So this computer's home folder and user name, the saved accounts' emails and names, the saved computers' SSH hosts, users and Easy Connect addresses, Tailscale names, addresses and the signed-in email, pairing codes and words, share passcodes and the 1Password account email are registered; a computer's display name never is.
//!
//! CDXC:ScreenshotMode 2026-12-16 WHY: the values live in many places (settings, the account list, the Devices page, the share popover, the Connect a device window), so each source contributes its own list under its own name (`contribute`) and the registry holds their union; the settings and accounts part is read again whenever their revisions change (`refresh_from_app`, called once per window draw, which only compares two numbers when nothing changed).

use std::collections::BTreeMap;
use std::sync::Mutex;

use ghostex_gx_chat_core::screen_mask::{KnownValue, set_known_values};
use serde_json::{Map, Value};

static SOURCES: Mutex<BTreeMap<&'static str, Vec<KnownValue>>> = Mutex::new(BTreeMap::new());
#[cfg(not(ghostex_web))]
static APP_FINGERPRINT: Mutex<Option<(u64, u64)>> = Mutex::new(None);

/// Replaces what `source` contributes and registers the union of every source.
pub(crate) fn contribute(source: &'static str, values: impl IntoIterator<Item = KnownValue>) {
    let values: Vec<KnownValue> = values
        .into_iter()
        .filter(|value| !value.text.trim().is_empty())
        .collect();
    let mut sources = SOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if sources.get(source) == Some(&values) {
        return;
    }
    if values.is_empty() {
        sources.remove(source);
    } else {
        sources.insert(source, values);
    }
    set_known_values(sources.values().flatten().cloned().collect::<Vec<_>>());
    drop(sources);
    // Open chats re-project with the new values while Broadcast mode is on (gx_chat/world.rs).
    crate::app::gx_chat::nudge_settings();
}

/// Plain values (matched as whole words) from strings.
pub(crate) fn values<'a>(texts: impl IntoIterator<Item = &'a str>) -> Vec<KnownValue> {
    texts
        .into_iter()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(KnownValue::value)
        .collect()
}

/// This computer's home folder and user name.
#[cfg(not(ghostex_web))]
fn this_computer() -> Vec<KnownValue> {
    let mut out = Vec::new();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| {
            home.to_string_lossy()
                .trim_end_matches(['/', '\\'])
                .to_string()
        })
        .filter(|home| home.len() > 1)
    {
        out.push(KnownValue::home_folder(home));
    }
    if let Some(user) = std::env::var_os(if cfg!(windows) { "USERNAME" } else { "USER" })
        .map(|user| user.to_string_lossy().to_string())
    {
        out.extend(values([user.as_str()]));
    }
    out
}

/// The saved computers' SSH hosts, users and Easy Connect addresses (never their names); the
/// web build registers them from the settings it reads (gx_store/shared_settings_sync.rs).
pub(crate) fn saved_computers(settings: &Map<String, Value>) -> Vec<KnownValue> {
    let Some(machines) = settings.get("remoteMachines").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut texts = Vec::new();
    for machine in machines {
        for field in ["sshHost", "sshUser", "easyConnectAddress"] {
            if let Some(text) = machine.get(field).and_then(Value::as_str) {
                texts.push(text.to_string());
            }
        }
    }
    values(texts.iter().map(String::as_str))
}

/// The saved accounts' emails and names (an account named after its agent, like "Claude", is
/// not private and would mask the word everywhere, so only names with a digit, `@` or `.`, or of
/// two words or more, are registered besides the emails).
#[cfg(not(ghostex_web))]
fn saved_accounts(accounts: &[Value]) -> Vec<KnownValue> {
    let mut texts = Vec::new();
    for account in accounts {
        if let Some(email) = account.get("email").and_then(Value::as_str) {
            texts.push(email.to_string());
        }
        if let Some(name) = account.get("name").and_then(Value::as_str) {
            let name = name.trim();
            let personal = name.contains('@')
                || name.contains('.')
                || name.chars().any(|c| c.is_ascii_digit())
                || name.split_whitespace().count() >= 2;
            if personal {
                texts.push(name.to_string());
            }
        }
    }
    values(texts.iter().map(String::as_str))
}

/// The web build reads no account list and runs on no computer of its own: its pages register
/// what they show (`contribute`), and gxserver's values come through the settings it reads.
#[cfg(not(ghostex_web))]
impl crate::GhostexGpuiApp {
    /// Registers this computer, the saved computers and the saved accounts again when the
    /// settings or the account list changed since the last call.
    pub(crate) fn refresh_broadcast_known_values_from_app(&self) {
        let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
        let fingerprint = (snapshot.content_hash(), self.titlebar_accounts_revision);
        {
            let mut last = APP_FINGERPRINT
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if *last == Some(fingerprint) {
                return;
            }
            *last = Some(fingerprint);
        }
        contribute("thisComputer", this_computer());
        contribute("savedComputers", saved_computers(snapshot.object()));
        contribute("savedAccounts", saved_accounts(&self.titlebar_accounts));
        // The macOS menu bar's Running Agents rows are sent to AppKit masked
        // (`status_indicator_shown_title`), and a settings change may have turned Broadcast mode
        // on or off; it is sent again only when that changed what it shows.
        self.apply_gpui_menu_bar_status_item_state();
    }
}
