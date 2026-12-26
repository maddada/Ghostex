//! Whether a built-in extension (an entry of `GHOSTEX_OFFICIAL_EXTENSIONS`) is on, and what a
//! whole-feature entry takes with it when it is off: its Settings pages, its rows on other pages and
//! its hotkeys. The desktop, the GPUI web build, gx-core (Quick Access) and gxserver (`ghostex`
//! verbs, `ghostex settings`) all ask here, so one switch means the same thing everywhere.
//!
//! A whole-feature entry has `placement: "feature"` and lists what it owns:
//! `settingsPages` (Settings page ids), `settingKeys` (rows on other pages) and `hotkeys` (hotkey
//! ids). `switchPage` names the Settings page with its switch when that is not its card on Settings >
//! Extensions. Adding another feature is one entry in `data/official_extensions.rs`; the readers below and
//! the Settings window pick it up without new code.
//!
//! CDXC:Extensions 2026-10-01 DECISION:
//! User: "We need to simplify the app." Actions, Open In and Spaces (Spaces left on 2026-11-10: spaces.rs) become built-in extensions with an on/off switch on Settings > Extensions. Turning one off disables the whole feature: its Settings pages and rows, its header button, its hotkeys, its Quick Access rows and menus, and its `ghostex` verbs (which say it is turned off). Its saved configuration is kept, so turning it back on restores everything. More features are expected to follow with one entry each.
//! SEE-ALSO: packages/settings-catalog/src/data/official_extensions.rs, apps/desktop/src/app/window/settings_modal/tabs/extensions/sections.rs, server/src/ghostex_cli/built_in_extensions.rs.

use crate::data::GHOSTEX_OFFICIAL_EXTENSIONS;
use crate::json::J;
use crate::Platform;
use serde_json::{Map, Value};

/// The Actions feature (Start button, Settings > Actions, action hotkeys). The id predates the
/// rename and is kept because view scopes are stored under it.
pub const ACTIONS: &str = "quickActions";
/// The Open In feature (Open button, Settings > Open In, Open In menus).
pub const OPEN_IN: &str = "openIn";
/// Cloud Boxes (Settings > Cloud Boxes, the new thread's Run on choice, Run in box menus, the
/// `ghostex agentbox` verbs). macOS and Linux only.
pub const CLOUD_BOXES: &str = "cloudBoxes";
/// Workspaces and work mode (the workspace tile, Settings > Workspaces, Work mode on projects,
/// Link to, Create Linear ticket, the Work view, the team's Slack flow, the `ghostex workspace`,
/// `work-mode`, `link-session`, `team` and `slack` verbs).
pub const WORKSPACES: &str = "workspaces";
/// Read aloud (the reply action, Auto-read in the chat's ⋯ menu, the Voice and Speed rows on
/// Settings > Chat, its two hotkeys); the phone learns it from `builtInFeatures`.
pub const READ_ALOUD: &str = "readAloud";
/// The voice agent (the header's headset and its arrow menu, voice calls about one session, the
/// call rows of Settings > Voice, its three hotkeys); on by default. gxserver refuses its
/// calls while it is off, and the phone learns it from `builtInFeaturesOff`. Dictate is not part
/// of it.
pub const VOICE_AGENT: &str = "voiceAgent";
/// Low memory and disk warnings (the sidebar notice, its bell rows and phone pushes); off by
/// default. gxserver reports nothing low while it is off (server/src/computer_load.rs).
pub const COMPUTER_LOAD_WARNINGS: &str = "computerLoadWarnings";
/// Freefall (a voice and screen agent Ghostex installs and runs: the rail's Freefall button, its
/// panel, Settings > Freefall). macOS, Linux (Hyprland and sway) and Windows, off by default; gxserver refuses to install or start it
/// while it is off (server/src/freefall/feature.rs).
pub const FREEFALL: &str = "freefall";
/// GBots, Ghostex's own bots under Ask Ghostex AI in Main Hub; off by default. gxserver refuses
/// `/api/gbots` and `ghostex gbots` while it is off (server/src/gbots/feature.rs).
pub const GBOTS: &str = "gbots";
/// Claude (claude.ai in a view opened from a header button, with an account bar to switch
/// between the saved Claude accounts' sign-ins). Off by default.
pub const CLAUDE_WEB: &str = "claudeWeb";
/// Codex Web, opened from the desktop sidebar rail. Off by default.
pub const CODEX_WEB: &str = "codexWeb";

/// Hermes Web opens the local Hermes Desktop workspace. Off by default.
pub const HERMES_WEB: &str = "hermesWeb";
/// Grok (grok.com in the same place as Claude, opened from its own header button, with a bar to
/// switch between Grok logins, each with its own browser profile). Off by default.
pub const GROK_WEB: &str = "grokWeb";
/// Grok Bot Integration (Settings > Grok Bot: a "Ghostex" bot in xAI's Grok Bot drives this computer's
/// agents, and they send it notes through its webhook). On by default; its page stays while it is
/// off, to turn it back on. gxserver refuses connect, test and notes while it is off
/// (server/src/grokbot/feature.rs).
pub const GROK_BOT: &str = "grokBot";
/// Connectors (Settings > Connectors, the `ghostex connectors` verbs and routes). Experimental, off
/// by default.
pub const CONNECTORS: &str = "connectors";
/// Session notes (a session's Note menu row and hover button, its card's note dot and tooltip
/// line, the chat's Session note row, the note dialog, its hotkey, `ghostex session-note`). Off by
/// default; the phone learns it from `builtInFeaturesOff`. Saved notes are kept while it is off.
pub const SESSION_NOTES: &str = "sessionNotes";
/// Session Tags (Tag As, the ☰ menu's tag filters, a tag's icon on a card, Quick Access's All tags,
/// Settings' Session Tags section); its switch is `sessionTagsEnabled`. Off by default; Favorite
/// stays while it is off. The phone learns it from `builtInFeaturesOff`.
pub const SESSION_TAGS: &str = "sessionTags";
/// Delayed Send (a message sent later: the session menus' Delayed Send, the chat's and terminal
/// bar's More actions row, its hotkey); its switch is `delayedSendEnabled`. Off by default;
/// gxserver refuses new delayed sends while it is off, and ones already scheduled still go out.
/// The phone learns it from `builtInFeaturesOff`.
pub const DELAYED_SEND: &str = "delayedSend";
/// Close After Done (a session closes itself after its agent finishes: the session menus' row,
/// the hover button, its hotkey); its switch is `closeAfterDoneEnabled`. Off by default; gxserver
/// refuses arming it while it is off, and a session already armed still closes. The phone learns
/// it from `builtInFeaturesOff`.
pub const CLOSE_AFTER_DONE: &str = "closeAfterDone";
/// The Chat Status Line (the line of pinned details under the chat box). Off by default.
pub const CHAT_STATUS_LINE: &str = "chatStatusLine";
/// Catch Me Up (the button at the top right of an empty chat box and its summary card); its switch
/// is `chatCatchMeUp`. Off by default; the phone learns it from the chat read's `catchUp`.
pub const CATCH_ME_UP: &str = "catchMeUp";
/// Ghostex Apps (HTML apps an agent builds with `ghostex app show`, opened like a Live page and
/// installable as their own small app; Settings > Installed apps). Beta, off by default; gxserver
/// refuses `/api/*GhostexApp*`, `/app/<id>` and `ghostex app` while it is off
/// (server/src/ghostex_apps/feature.rs).
pub const GHOSTEX_APPS: &str = "ghostexApps";
/// Default Apps (Settings > Default Apps; id `osIntegration`). Experimental, off by default.
pub const OS_INTEGRATION: &str = "osIntegration";
/// The Beads view (the view panel's Beads tab, Tree and Board, its Settings > Beads page, its
/// per-project fields and its Switch to Beads hotkey). A view, not a whole feature, so it is not
/// in [`enabled_features_with`]; gxserver adds it to the phone's `builtInFeatures` while it is on,
/// and the `ghostex session-chat-rpc` bridge refuses the Beads calls while it is off
/// (server/src/ghostex_cli/sessions/mobile_summary.rs, session_chat_rpc.rs).
pub const BEADS: &str = "kanban";
/// Debugging (Settings > Debugging). Listed while its switch is on; never gated.
pub const DEBUGGING: &str = "debugging";
/// CLIProxyAPI (a hub the user runs: its Settings > Accounts section, its accounts' usage, the On
/// the hub launch choice). Off by default; gxserver answers no hubs and refuses hub launches while
/// it is off (server/src/accounts/hub/).
pub const CLI_PROXY_API: &str = "cliProxyApi";
/// Floating Capture (the floating button over every app, its capture hotkeys, the Floating Capture
/// section of Settings > Integrations). Experimental; its switch is `ghostexCaptureEnabled`.
pub const FLOATING_CAPTURE: &str = "floatingCapture";
/// Ghostex Flow (the rail's two window buttons and the strips of chats, terminals and web pages the second one shows); its
/// switch is `islandsEnabled`. Beta, macOS only, off by default.
pub const ISLANDS: &str = "islands";
/// Gx Air (the simple window over the same chats: apps/desktop/src/app/gx_air/); its switch is
/// `gxAirEnabled`. Beta, off by default.
pub const GX_AIR: &str = "gxAir";

fn entry(id: &str) -> Option<&'static J> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .find(|entry| entry.get("id").and_then(J::as_str) == Some(id))
}

fn strings(entry: &'static J, key: &str) -> impl Iterator<Item = &'static str> {
    entry
        .get(key)
        .map(J::as_array)
        .unwrap_or(&[])
        .iter()
        .filter_map(J::as_str)
}

fn features() -> impl Iterator<Item = &'static J> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .filter(|entry| entry.get("placement").and_then(J::as_str) == Some("feature"))
}

/// The setting that switches `id` on or off, and whether `true` means on (`settingsKeyEnables`)
/// rather than the usual inverted "hidden" key.
pub fn switch_key(id: &str) -> Option<(&'static str, bool)> {
    let entry = entry(id)?;
    let key = entry.get("settingsKey").and_then(J::as_str)?;
    Some((key, entry.get("settingsKeyEnables") == Some(&J::Bool(true))))
}

/// Whether built-in extension `id` exists on `platform` (its `platforms` list; none means every
/// platform; an `unreleased` entry exists on none). One that does not is left off the Extensions
/// page and is always off there.
pub fn available_on(id: &str, platform: Platform) -> bool {
    if entry(id).and_then(|entry| entry.get("unreleased")) == Some(&J::Bool(true)) {
        return false;
    }
    let Some(platforms) = entry(id).and_then(|entry| entry.get("platforms")) else {
        return true;
    };
    let name = crate::help::platform_id(platform);
    platforms
        .as_array()
        .iter()
        .any(|value| value.as_str() == Some(name))
}

/// The Help sentence for an entry that exists on some platforms only.
pub fn availability_note(id: &str) -> Option<String> {
    entry(id)?.get("platforms")?;
    let names: Vec<&str> = [Platform::MacOs, Platform::Windows, Platform::Linux]
        .into_iter()
        .filter(|platform| available_on(id, *platform))
        .map(crate::availability::platform_name)
        .collect();
    Some(format!("Only on {}.", names.join(" and ")))
}

/// The built-in extension whose switch is setting `key`, if any.
pub fn feature_switched_by(key: &str) -> Option<&'static str> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .find(|entry| entry.get("settingsKey").and_then(J::as_str) == Some(key))
        .and_then(|entry| entry.get("id").and_then(J::as_str))
}

/// Whether setting `key` belongs to a built-in extension that does not exist on `platform`: its
/// Extensions card row (keyed by its id), its switch or a row it owns on another page.
pub fn key_unavailable_on(platform: Platform, key: &str) -> bool {
    GHOSTEX_OFFICIAL_EXTENSIONS.as_array().iter().any(|entry| {
        let id = entry.get("id").and_then(J::as_str);
        id.is_some_and(|id| !available_on(id, platform))
            && (id == Some(key)
                || entry.get("settingsKey").and_then(J::as_str) == Some(key)
                || strings(entry, "settingKeys").any(|owned| owned == key))
    })
}

/// Whether Settings page `page_id` exists on `platform`: no feature owns it or has its switch
/// there, or that feature does.
pub fn page_available_on(page_id: &str, platform: Platform) -> bool {
    feature_owning_page(page_id)
        .or_else(|| feature_switched_on_page(page_id))
        .is_none_or(|id| available_on(id, platform))
}

/// The Settings page with built-in extension `id`'s switch (`switchPage`), when that is a page of
/// its own and not its card on Settings > Extensions. The page shows while the extension is off
/// too, so it can be turned on there.
pub fn switch_page(id: &str) -> Option<&'static str> {
    entry(id)?.get("switchPage").and_then(J::as_str)
}

fn switch_page_title(id: &str) -> Option<&'static str> {
    let page_id = switch_page(id)?;
    crate::pages::pages(Platform::current())
        .into_iter()
        .find(|page| page.id == page_id)
        .map(|page| page.title)
}

/// The built-in extension whose switch is on Settings page `page_id`, if any.
pub fn feature_switched_on_page(page_id: &str) -> Option<&'static str> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .find(|entry| entry.get("switchPage").and_then(J::as_str) == Some(page_id))
        .and_then(|entry| entry.get("id").and_then(J::as_str))
}

/// Whether built-in extension `id` is on, reading saved values through `read` and falling back to
/// the catalog default. An unknown id counts as on; one this platform does not have is off.
pub fn enabled_with(id: &str, read: impl Fn(&str) -> Option<bool>) -> bool {
    if !available_on(id, Platform::current()) {
        return false;
    }
    let Some((key, enables)) = switch_key(id) else {
        return true;
    };
    let value = read(key).unwrap_or_else(|| crate::default_value(key) == Some(&J::Bool(true)));
    value == enables
}

/// Whether built-in extension `id` is on and its gate (`gatedBy`) is open: what the user gets.
pub fn on_with(id: &str, read: impl Fn(&str) -> Option<bool>) -> bool {
    enabled_with(id, &read) && gate_open_with(id, &read)
}

/// The ids of every whole-feature entry (`placement: "feature"`) that is on, in catalog order,
/// reading saved values through `read`. gxserver sends this to the phone as `builtInFeatures`.
pub fn enabled_features_with(read: impl Fn(&str) -> Option<bool>) -> Vec<&'static str> {
    features()
        .filter_map(|entry| entry.get("id").and_then(J::as_str))
        .filter(|id| on_with(id, &read))
        .collect()
}

/// The catalog's own copy of `id` when it is a built-in extension that has an on/off switch, so a
/// caller holding a runtime string gets back a `&'static str` that can only be a catalog id.
pub fn switchable_id(id: &str) -> Option<&'static str> {
    entry(id)
        .filter(|entry| entry.get("settingsKey").is_some())
        .and_then(|entry| entry.get("id").and_then(J::as_str))
}

/// The id and title of every built-in extension with an on/off switch, in catalog order.
pub fn switchable() -> impl Iterator<Item = (&'static str, &'static str)> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .filter(|entry| entry.get("settingsKey").is_some())
        .filter_map(|entry| {
            Some((
                entry.get("id").and_then(J::as_str)?,
                entry.get("title").and_then(J::as_str)?,
            ))
        })
}

/// The ids of every built-in extension with an on/off switch that is on and whose gate is open,
/// in catalog order, reading saved values through `read`. An entry without a switch is always on
/// and says nothing about what someone chose, so it is left out. gxserver's daily analytics
/// heartbeat sends this list.
pub fn enabled_ids_with(read: impl Fn(&str) -> Option<bool>) -> Vec<&'static str> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .filter(|entry| entry.get("settingsKey").is_some())
        .filter_map(|entry| entry.get("id").and_then(J::as_str))
        .filter(|id| on_with(id, &read))
        .collect()
}

/// The ids of every whole-feature entry that is off, the complement of
/// [`enabled_features_with`]. gxserver sends this to the phone as `builtInFeaturesOff`.
///
/// CDXC:VoiceMode 2026-10-25 WHY: a phone treats a feature missing from `builtInFeatures` as off, which suits features that are off by default (Read aloud) but would hide the voice agent, which is on by default, on every computer built before its switch existed. Such a computer sends no `builtInFeaturesOff`, so a phone reads the voice agent as off only when the computer says so.
pub fn disabled_features_with(read: impl Fn(&str) -> Option<bool>) -> Vec<&'static str> {
    features()
        .filter_map(|entry| entry.get("id").and_then(J::as_str))
        .filter(|id| !on_with(id, &read))
        .collect()
}

/// The setting that must also be on before built-in extension `id` shows at all (`gatedBy`:
/// none since Enable Experimental Features became one switch each on 2026-11-09).
/// Its switch sits on top of that gate; while the gate is closed its Store card is left out.
pub fn gate_key(id: &str) -> Option<&'static str> {
    entry(id)?.get("gatedBy").and_then(J::as_str)
}

/// Whether the gate of built-in extension `id` is open (none counts as open), reading saved values
/// through `read` and falling back to the catalog default.
pub fn gate_open_with(id: &str, read: impl Fn(&str) -> Option<bool>) -> bool {
    gate_key(id).is_none_or(|key| {
        read(key).unwrap_or_else(|| crate::default_value(key) == Some(&J::Bool(true)))
    })
}

/// [`enabled_with`] over a settings object (the settings file or the desktop's snapshot).
pub fn enabled(settings: &Map<String, Value>, id: &str) -> bool {
    enabled_with(id, |key| settings.get(key).and_then(Value::as_bool))
}

/// [`enabled`] over any settings value; a missing or non-object value reads the defaults.
pub fn enabled_in_value(settings: Option<&Value>, id: &str) -> bool {
    enabled_with(id, |key| {
        settings
            .and_then(|settings| settings.get(key))
            .and_then(Value::as_bool)
    })
}

/// The built-in extension that owns Settings page `page_id`, if any.
pub fn feature_owning_page(page_id: &str) -> Option<&'static str> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .find(|entry| strings(entry, "settingsPages").any(|page| page == page_id))
        .and_then(|entry| entry.get("id").and_then(J::as_str))
}

/// The built-in extension that owns hotkey `hotkey_id`, if any.
pub fn feature_owning_hotkey(hotkey_id: &str) -> Option<&'static str> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .find(|entry| strings(entry, "hotkeys").any(|owned| owned == hotkey_id))
        .and_then(|entry| entry.get("id").and_then(J::as_str))
}

/// Every row (setting key) owned by a built-in extension that is off or behind a closed gate, for
/// a Settings search to leave out.
pub fn hidden_setting_keys_with(read: impl Fn(&str) -> Option<bool>) -> Vec<&'static str> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .filter(|entry| {
            entry
                .get("id")
                .and_then(J::as_str)
                .is_some_and(|id| !on_with(id, &read))
        })
        .flat_map(|entry| strings(entry, "settingKeys"))
        .chain(
            (!crate::spaces::enabled_with(&read))
                .then_some(crate::spaces::SETTING_KEYS)
                .unwrap_or(&[])
                .iter()
                .copied(),
        )
        .collect()
}

/// Settings page `page_id` shows: no feature owns it, or its feature is on.
/// A page with a feature's switch on it shows wherever that feature exists, on or off.
pub fn page_shown_with(page_id: &str, read: impl Fn(&str) -> Option<bool>) -> bool {
    page_available_on(page_id, Platform::current())
        && feature_owning_page(page_id).is_none_or(|id| enabled_with(id, read))
}

/// Hotkey `hotkey_id` is listed and fires: no feature owns it, or its feature is on and its gate
/// is open.
/// The Go to Space hotkeys follow the Spaces switch the same way (spaces.rs).
pub fn hotkey_shown_with(hotkey_id: &str, read: impl Fn(&str) -> Option<bool>) -> bool {
    if crate::spaces::HOTKEYS.contains(&hotkey_id) && !crate::spaces::enabled_with(&read) {
        return false;
    }
    feature_owning_hotkey(hotkey_id).is_none_or(|id| on_with(id, read))
}

/// Whether setting `key` exists on some platform; the generated Help leaves out one that does not
/// (an `unreleased` built-in extension's switch and rows).
pub fn key_exists_somewhere(key: &str) -> bool {
    [Platform::MacOs, Platform::Windows, Platform::Linux]
        .into_iter()
        .any(|platform| !key_unavailable_on(platform, key))
}

/// Whether hotkey `hotkey_id` exists on some platform: no feature owns it, or its feature does.
pub fn hotkey_exists_somewhere(hotkey_id: &str) -> bool {
    feature_owning_hotkey(hotkey_id).is_none_or(|id| {
        [Platform::MacOs, Platform::Windows, Platform::Linux]
            .into_iter()
            .any(|platform| available_on(id, platform))
    })
}

/// The customer-facing name of built-in extension `id` (its card title).
pub fn title(id: &str) -> &'static str {
    entry(id)
        .and_then(|entry| entry.get("title").and_then(J::as_str))
        .unwrap_or("This feature")
}

/// A built-in extension that takes Settings pages or rows away while it is off: its id, the
/// Settings pages it owns (`settingsPages`) and its rows on other pages (`settingKeys`).
pub struct SettingsGate {
    pub id: &'static str,
    pub pages: Vec<&'static str>,
    pub keys: Vec<&'static str>,
}

/// Every built-in extension that takes Settings pages or rows away while it is off and exists on
/// `platform`, in catalog order, for a Settings search to say what turning it on would show.
pub fn settings_gates(platform: Platform) -> Vec<SettingsGate> {
    GHOSTEX_OFFICIAL_EXTENSIONS
        .as_array()
        .iter()
        .filter_map(|entry| {
            let id = entry.get("id").and_then(J::as_str)?;
            let pages: Vec<&'static str> = strings(entry, "settingsPages").collect();
            let keys: Vec<&'static str> = strings(entry, "settingKeys").collect();
            (entry.get("settingsKey").is_some()
                && (!pages.is_empty() || !keys.is_empty())
                && available_on(id, platform))
            .then_some(SettingsGate { id, pages, keys })
        })
        .collect()
}

/// The line under a Settings search result for built-in extension `id` while it is off: what it
/// is and what turning it on shows (`page`: its own Settings page, else rows on other pages).
///
/// CDXC:Settings 2026-12-08 DECISION:
/// User (Q917 "search hit"): "for searching in settings, when enabling an extension would show something related to the search term then list it". A Settings search that matches the page or rows of an extension that is off (or Collab, not installed) lists one row for that extension, with the button Settings > Extensions has for it (Turn on, Install Collab). The page list and the rows themselves stay hidden until it is on, as before.
pub fn off_search_line(id: &str, page: bool) -> String {
    let state =
        if entry(id).and_then(|entry| entry.get("category")) == Some(&J::Str("experimental")) {
            "Beta and off"
        } else {
            "Off"
        };
    let what = if page { "its page" } else { "its settings" };
    format!("{state}. Turn it on to see {what}.")
}

/// The one sentence every surface shows when something belongs to a feature that is off.
pub fn turned_off_message(id: &str) -> String {
    let page = switch_page_title(id).unwrap_or("Extensions");
    format!(
        "{} is turned off. Turn it on in Settings > {page}.",
        title(id)
    )
}

/*
CDXC:Extensions 2026-11-21 DECISION:
User (GitHub #695, Q4326 = A): Main Hub and GBots are switched on per computer, so turning them on in the laptop's app left a headless server's Chief of Staff refusing to start with no way to turn them on there. Settings > Extensions gets the machine picker Agents and Integrations have, and the owner's own app turns these switches on or off for a connected computer through that computer's gxserver (`/api/machineExtensions`, server/src/machine_extensions.rs); agents still can't. The refusal names the computer and says to pick it in Settings > Extensions. CLIProxyAPI joins them: its switch is per computer and, like Main Hub's, only the user may flip it. GBots' switch stays agent-writable, as decided on 10 Nov; "agents still can't" is about this route.
SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/extensions/remote_machine.rs, apps/desktop/src/app/remote_conn/settings_rpc.rs.
*/
/// The built-in extensions whose switch the owner's app may flip on a connected computer from
/// Settings > Extensions with that computer picked: features gxserver itself turns on or off on
/// the computer it runs on.
pub const COMPUTER_SWITCHES: &[&str] = &[GBOTS, CLI_PROXY_API];

/// [`turned_off_message`] naming the computer whose switch is off, for a refusal that may reach
/// another computer's app: where to turn it on, there or from a computer connected to it.
pub fn turned_off_on_message(id: &str, computer: &str) -> String {
    if let Some(page) = switch_page_title(id) {
        return format!(
            "{} is turned off on {computer}. Turn it on in Settings > {page} on that computer.",
            title(id)
        );
    }
    format!(
        "{} is turned off on {computer}. Turn it on in Settings > Extensions; from another computer, pick {computer} at the top of that page first.",
        title(id)
    )
}

/*
CDXC:Extensions 2026-11-09 WHY:
"Connectors is turned off … From a terminal: ghostex settings set connectorsHidden false" sent people
to a command the CLI refuses: Connectors' switch is not agent-writable (only the owner turns it on, in
the Settings window). A switch the CLI may write keeps the `set` command; any other points to
`ghostex settings open <key>`, which opens its Settings page for the user to flip it there.
*/
/// " From a terminal: …" for turning `key` to `value`: `ghostex settings set` when agents and the
/// CLI may write that setting, `ghostex settings open` (its page in the Settings window) when only
/// the owner may.
pub fn terminal_hint(key: &str, value: bool) -> String {
    let writable = crate::help::catalog()
        .settings
        .into_iter()
        .any(|entry| entry.key == key && entry.agent_writable);
    if writable {
        format!(" Run `ghostex settings set {key} {value}`.")
    } else {
        format!(" Open it with `ghostex settings open {key}`.")
    }
}
