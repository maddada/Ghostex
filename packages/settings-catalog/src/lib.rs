//! The Settings catalog: every Settings search row (titles and subtitles are customer copy), the
//! setting defaults, option tables and ranges, and the hotkey catalog.
//!
//! The native Settings window, Quick Access (through gx-core), `ghostex settings` (gxserver) and the
//! Ghostex Help files (`cargo xtask help-generate`) all read this crate, so a row, default or hotkey
//! changes in one place.
//!
//! CDXC:Settings 2026-10-01 DECISION:
//! User (answer 33A, docs/2026-10-01/zero-ts/NEXT-STEPS.md): move the Settings search rows, defaults and hotkeys from TypeScript to Rust, so the native app owns them and the Help files are generated from Rust. This crate is that one source; it supersedes `CDXC:Settings 2026-09-28`, which kept `packages/core-ui/settings-modal/search-catalog.ts` as the source and embedded a generated JSON copy in the desktop.
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/catalog.rs, server/src/ghostex_cli/settings.rs, packages/gx-core/src/quick_access/hotkeys.rs, tooling/xtask/src/help.rs, server/src/ghostex_cli/guide/.
//!
//! To add a setting: give it a default in `data/defaults.rs`, a row in the `general/` or `pages/`
//! file of the page that shows it, and run `cargo xtask help-generate`.

pub mod agents_in_terminal;
pub mod availability;
pub mod built_in_extensions;
pub mod dark_chrome;
mod data;
pub mod default_agent;
pub mod download_proxy;
pub mod file_opening;
pub mod flow;
pub mod folder_trust;
mod general;
pub mod header_pins;
pub mod help;
pub mod hotkey_chords;
mod hotkey_definitions;
pub mod hotkey_label;
pub mod hotkeys;
pub mod interface_scale;
pub mod intros;
pub mod json;
pub mod key_icons;
pub mod layout;
pub mod modules;
pub mod never_stop;
pub mod new_rail;
pub mod new_views;
mod pages;
pub mod pages_list;
pub mod permission_level;
pub mod platform_text;
pub mod power_user_flags;
pub mod rows;
pub mod search;
mod search_keywords;
pub mod setups;
pub mod spaces;
pub mod swipe_keys;
pub mod terminal_look;
pub mod theme_colours;
pub mod theme_roles;
pub mod unsend;
pub mod update_checks;
pub mod windows_app;
pub use search_keywords::{search_keywords, section_search_keywords};

pub use data::{
    art_background_defaults, art_id_paints, artwork_by_id, artwork_file_name, clean_theme_fill,
    theme_gallery, your_image_key, Artwork, ARTWORKS, ARTWORK_RELEASE, BACKGROUNDS,
    BACKGROUND_KEYS, DEFAULT_CHAT_STATUS_LINE_FONT_SIZE_PX, DEFAULT_LOOK_ID, DEFAULT_LOOK_NAME,
    DEFAULT_POP_UP_SECONDS, MAX_CHAT_STATUS_LINE_FONT_SIZE_PX, MAX_POP_UP_SECONDS,
    MAX_WINDOW_ART_BLUR, MAX_WINDOW_ART_DIM, MIN_CHAT_STATUS_LINE_FONT_SIZE_PX, MIN_POP_UP_SECONDS,
    NOTIFICATION_SOUND_VOLUME_KEY, YOUR_IMAGE_ART_ID,
};
pub use hotkey_chords::{
    customized_normal_hotkey, hotkey_keystroke, platform_hotkey, terminal_hotkey,
};
pub use hotkey_label::{hotkey_label, hotkey_words};
pub use hotkeys::{
    default_hotkeys, hotkey_definition, hotkey_definitions, hotkey_has_normal_binding,
    hotkey_has_terminal_binding, terminal_default_key, windows_linux_terminal_default_key,
    HotkeyDefinition, TERMINAL_HOTKEYS_SETTING_KEY, TERMINAL_ONLY_HOTKEY_IDS,
    VIEW_SCOPED_HOTKEY_IDS,
};
pub use intros::page_intro;
pub use json::{Json, ToJson, J};
pub use layout::{general_group, general_navigation, GeneralGroup, NavItem, GENERAL_GROUPS};
pub use pages::{
    devices_page_title, DEVICES_PAGES, FLOW_ASK_BEFORE_WINDOW_CLOSE, FLOW_BACK_FORWARD, FLOW_PAGE,
};
pub use pages_list::{is_settings_page, settings_page, OLD_SETTINGS_PAGES, SETTINGS_PAGES};
pub use rows::{Page, RuntimeOptions, Section, SettingOption, SettingRow};

/// The desktop platform a catalog is built for: shortcut labels and a few rows differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    MacOs,
    Windows,
    Linux,
}

impl Platform {
    /// The platform this binary was built for.
    pub const fn current() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(target_os = "windows") {
            Platform::Windows
        } else {
            Platform::Linux
        }
    }
}

/// The General page's search sections, in definition order.
pub fn general_sections(platform: Platform) -> Vec<Section> {
    general::sections(platform)
}

/// The searchable pages other than General, Theme and Hotkeys.
pub fn extra_pages(platform: Platform) -> Vec<Page> {
    pages::pages(platform)
}

/// Whether Settings' own search lists a row for `key`: a row of the General (and Theme) sections
/// or of another searchable page. Keys the Help catalog adds without one (its supplemental rows and
/// app state) have none, so searching Settings for their title finds nothing.
pub fn has_search_row(platform: Platform, key: &str) -> bool {
    general_sections(platform)
        .iter()
        .any(|section| section.settings.iter().any(|row| row.key == key))
        || extra_pages(platform).iter().any(|page| {
            page.sections
                .iter()
                .any(|section| section.settings.iter().any(|row| row.key == key))
        })
}

/// Every setting key with its default value, in the order the settings file lists them.
pub fn defaults() -> &'static [(&'static str, J)] {
    data::DEFAULT_GHOSTEX_SETTINGS
}

pub fn default_value(key: &str) -> Option<&'static J> {
    data::DEFAULT_GHOSTEX_SETTINGS
        .iter()
        .find(|(name, _)| *name == key)
        .map(|(_, value)| value)
}

/// What resetting `key` saves: its default, except the Spaces switch, which resets to what a new
/// install saves (`spaces::NEW_PROFILE_ENABLED`) while its default stays on for older profiles.
pub fn reset_value(key: &str) -> Option<J> {
    if key == spaces::SWITCH_KEY {
        return Some(J::Bool(spaces::NEW_PROFILE_ENABLED));
    }
    default_value(key).copied()
}

/// Fills in Default to Detailed view (`sessionChatDetailedView`) from the default keys it replaced,
/// for a settings file that never saved it: a saved `sessionChatVerboseMode` true or
/// `sessionChatSimpleMode` false opened new chats in more detail than Simple, which is Detailed now.
/// The old keys are left alone; nothing reads them any more.
///
/// CDXC:SessionChat 2026-11-02 WHY: the user retired Verbose and renamed Simple to Normal (general/chat.rs has their words), and a preference saved under the old keys must not reset.
pub fn migrate_chat_view_default(settings: &mut serde_json::Map<String, serde_json::Value>) {
    if settings.contains_key("sessionChatDetailedView") {
        return;
    }
    let verbose = settings.get("sessionChatVerboseMode") == Some(&serde_json::Value::Bool(true));
    let not_simple = settings.get("sessionChatSimpleMode") == Some(&serde_json::Value::Bool(false));
    if verbose || not_simple {
        settings.insert(
            "sessionChatDetailedView".to_string(),
            serde_json::Value::Bool(true),
        );
    }
}

/// Drops the retired Faster rendering setting (`fasterRendering`). Returns whether it was saved.
///
/// CDXC:Settings 2026-12-11 DECISION: User, after Faster rendering was removed (GitHub #1564): "make sure ppl that had fast rendering on we switch it off for them". The desktop deletes the key from the settings file once at start (shared_settings/experimental_switches.rs), so going back to an older version finds no saved value and starts with it at that version's default, off.
pub fn drop_retired_faster_rendering(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    settings.remove("fasterRendering").is_some()
}

/// Drops the retired Agent work (`chatAgentWorkStyle`) and Tool call cards (`chatToolCallCards`)
/// settings, and turns Quiet View on for other chats (`chatQuietViewChats`) for someone who had
/// Agent work Reduced or Quiet or Tool call cards on. Returns whether it changed anything; a
/// settings object without the old keys is left alone.
///
/// CDXC:SessionChat 2026-11-13 DECISION: The user answered the chat view modes page, Q2773, Q2774
/// and Q2775 "retire": Agent work Reduced, Agent work Quiet and the Tool call cards preview switch
/// are removed, anyone who had one of them picked lands on Quiet View, and their settings are
/// dropped. Quiet View is on for every chat by default since Q2771, so this matters only for a
/// file that saved `chatQuietViewChats` false; such a person had picked one of the retired looks
/// after that, so the look they wanted wins. The desktop saves this once at start
/// (shared_settings/experimental_switches.rs) and every reader applies it, as for
/// `migrate_experimental_features_switch`.
pub fn migrate_retired_chat_looks(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let work = settings.remove("chatAgentWorkStyle");
    let cards = settings.remove("chatToolCallCards");
    if work.is_none() && cards.is_none() {
        return false;
    }
    let picked = matches!(
        work.as_ref().and_then(serde_json::Value::as_str),
        Some("reduced" | "quiet")
    ) || cards.as_ref().and_then(serde_json::Value::as_bool) == Some(true);
    if picked {
        settings.insert(
            "chatQuietViewChats".to_string(),
            serde_json::Value::Bool(true),
        );
    }
    true
}

/// Which sessions mark their handovers (`markedHandovers`): the coordinators (the default), every
/// session, or none. A coordinator's threads mark their reports under all three.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkedHandovers {
    Off,
    Coordinators,
    Every,
}

impl MarkedHandovers {
    /// The saved value, read the way `migrate_marked_handovers` turns the old switch into it: true is
    /// Every session, false Coordinators only. Anything else (nothing saved, an unknown word) is the
    /// default, Coordinators only.
    pub fn from_setting(value: Option<&serde_json::Value>) -> Self {
        match value {
            Some(serde_json::Value::String(word)) if word == "off" => Self::Off,
            Some(serde_json::Value::String(word)) if word == "all" => Self::Every,
            Some(serde_json::Value::Bool(true)) => Self::Every,
            _ => Self::Coordinators,
        }
    }

    /// Whether coordinators write their replies as marked sections.
    pub fn coordinators(self) -> bool {
        self != Self::Off
    }

    /// Whether every other agent session Ghostex starts gets the note.
    pub fn every_session(self) -> bool {
        self == Self::Every
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Coordinators => "coordinators",
            Self::Every => "all",
        }
    }
}

/// Turns the old Marked handovers in every session switch (`markedHandovers` true or false) and
/// Coordinators answer without markers (`orchestratorPlainReplies`) into the three-value Marked
/// handovers: true is Every session; false or nothing is Coordinators only, or Off when coordinators
/// answered without markers. Returns whether it changed anything; a file that already holds a word
/// and no old key is left alone, so it runs once per file (and again only for an older computer's
/// synced switch).
///
/// CDXC:MarkedHandovers 2026-11-13 DECISION: User (Q2963 "A"): one setting, Off / Coordinators only /
/// Every session, default Coordinators only; an explicit true becomes Every session, false or unset
/// Coordinators only. The settings file stores every default, so `false` is what almost every file
/// holds and says nothing about a choice. Coordinators answer without markers only ever kept
/// coordinators on prose, so with the switch off it is Off; with the switch on, the explicit Every
/// session wins (the three values have no "everyone but coordinators"). The desktop saves this once
/// at start (shared_settings/experimental_switches.rs) and every reader applies it, as for
/// `migrate_experimental_features_switch`.
pub fn migrate_marked_handovers(settings: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let plain = settings.remove("orchestratorPlainReplies");
    let current = settings.get("markedHandovers");
    let next = match current {
        Some(serde_json::Value::String(_)) => None,
        Some(serde_json::Value::Bool(true)) => Some(MarkedHandovers::Every),
        Some(_) | None if plain.as_ref().and_then(serde_json::Value::as_bool) == Some(true) => {
            Some(MarkedHandovers::Off)
        }
        Some(_) => Some(MarkedHandovers::Coordinators),
        None => None,
    };
    if let Some(next) = next {
        settings.insert(
            "markedHandovers".to_string(),
            serde_json::Value::String(next.as_str().to_string()),
        );
    }
    plain.is_some() || next.is_some()
}

/// The switches Enable Experimental Features (`showBetaFeatures`) used to open, with the value of
/// each that means on, and whether it was on by default under the old switch.
const EXPERIMENTAL_FEATURE_SWITCHES: &[(&str, bool, bool)] = &[
    ("readAloudHidden", false, false),
    ("connectorsHidden", false, true),
    ("osIntegrationHidden", false, true),
    ("allAutomationsEnabled", true, true),
];

/// Replaces Enable Experimental Features (`showBetaFeatures`) with the switches it opened: each
/// gets the state it had, on only when the old switch was on and the switch itself was on (or
/// unset and on by default), and the old key is removed. Returns whether it changed anything; a
/// settings object without the old key is left alone, so it runs once per settings file.
///
/// CDXC:Extensions 2026-11-09 DECISION: User (Q2043 on the Extensions tabs page): "remove the
/// 'Experimental features' toggle itself and move toggling each of those individually here
/// instead", with each new switch off by default and someone who had the old switch on keeping
/// everything it showed. The settings file stores every default, so most files carry
/// `showBetaFeatures: false` and `connectorsHidden: false`: the old effective state is computed
/// from both rather than left to the new defaults. GBots and Main Hub kept their
/// own switch under the old one and are not touched. The desktop saves this once at start
/// (shared_settings/experimental_switches.rs); gxserver applies it to every settings read and
/// before saving the file itself, so a gxserver that starts before the app, or runs without one,
/// sees the same switches.
pub fn migrate_experimental_features_switch(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(legacy) = settings.remove("showBetaFeatures") else {
        return false;
    };
    let was_on = legacy.as_bool() == Some(true);
    for (key, on_value, on_by_default) in EXPERIMENTAL_FEATURE_SWITCHES {
        let switch_on = settings
            .get(*key)
            .and_then(serde_json::Value::as_bool)
            .map_or(*on_by_default, |value| value == *on_value);
        let now_on = was_on && switch_on;
        settings.insert(
            (*key).to_string(),
            serde_json::Value::Bool(if now_on { *on_value } else { !*on_value }),
        );
    }
    true
}

/// The secret-folder entries that keep agents out of the CLIProxyAPI hub profiles' key files, added
/// to the defaults with the hub (`homeSecretFolders`).
pub const HUB_SECRET_FOLDERS: &[&str] = &[
    "~/.claude-profiles/ghostex-*/.ghostex-hub-key",
    "~/.codex-profiles/ghostex-*/config.toml",
];

/// Adds [`HUB_SECRET_FOLDERS`] to a saved `homeSecretFolders` list that lacks them. Returns whether
/// it changed anything. The desktop runs it once, behind a marker file, so an entry the user
/// removes later stays removed.
///
/// CDXC:Chief 2026-11-19 WHY: the settings file stores every default, so almost everyone's file holds the list as it was before the hub entries existed and the new defaults would never reach them (re-review of the hub work).
pub fn add_hub_secret_folders(settings: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let Some(list) = settings
        .get_mut("homeSecretFolders")
        .and_then(serde_json::Value::as_array_mut)
    else {
        return false;
    };
    let mut changed = false;
    for entry in HUB_SECRET_FOLDERS {
        if !list.iter().any(|saved| saved.as_str() == Some(*entry)) {
            list.push(serde_json::Value::String((*entry).to_string()));
            changed = true;
        }
    }
    changed
}

/// The built-in views that became opt-in for new installs on 2026-11-24 (VS Code, Beads, Automate),
/// with the default each had before so existing users keep their enabled views on upgrade.
pub const OPT_IN_HEAVY_VIEWS_2026_11_24_OLD_DEFAULTS: &[(&str, J)] = &[
    ("codeViewTabHidden", J::Bool(false)),
    ("kanbanViewTabHidden", J::Bool(false)),
    ("automateViewTabHidden", J::Bool(false)),
];

/// Writes the old default (`false`, visible) for any of `codeViewTabHidden`, `kanbanViewTabHidden`
/// or `automateViewTabHidden` missing from an existing user's settings file, while preserving any
/// explicit choice they already saved. Returns whether it changed anything.
///
/// CDXC:Extensions 2026-11-24 WHY:
/// Stored settings omit keys that were never changed from their default, so an existing user who
/// relied on VS Code, Beads or Automate being on by default would otherwise lose them on update.
/// The desktop runs this once at start-up, behind a marker file, only when a settings file already
/// exists from a finished setup (`keep_old_heavy_views_once` in
/// apps/desktop/src/shared_settings/heavy_views_default.rs); new installs get the opt-in defaults.
pub fn keep_old_heavy_views_for_existing_settings(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let mut changed = false;
    for (key, old_default) in OPT_IN_HEAVY_VIEWS_2026_11_24_OLD_DEFAULTS {
        if settings.contains_key(*key) {
            continue;
        }
        settings.insert(
            (*key).to_string(),
            serde_json::Value::Bool(*old_default == J::Bool(true)),
        );
        changed = true;
    }
    changed
}

/// An agent Ghostex can run Native as well as Terminal-based.
pub struct NativeAgent {
    pub family: &'static str,
    pub name: &'static str,
    /// The other ids it goes by.
    pub aliases: &'static [&'static str],
}

const fn native_agent_entry(
    family: &'static str,
    name: &'static str,
    aliases: &'static [&'static str],
) -> NativeAgent {
    NativeAgent {
        family,
        name,
        aliases,
    }
}

/// CDXC:AgentProviders 2026-12-27 SEE-ALSO:
/// The one list of agents with both modes: the Settings defaults, the hidden terminal agents (`agents_in_terminal.rs`) and the chat's Switch to Native offer (packages/gx-chat-core/src/extras/native_switch.rs) read it. The hosts themselves are server/src/acp/spec.rs. fx is not here: it only runs Native, so it has no mode to pick.
pub const NATIVE_AGENTS: [NativeAgent; 10] = [
    native_agent_entry("antigravity", "Antigravity", &["antigravity-cli", "agy"]),
    native_agent_entry("claude", "Claude Code", &["claude-code"]),
    native_agent_entry("codex", "Codex", &["codex-cli"]),
    native_agent_entry("opencode", "OpenCode", &["opencode-cli", "neon-hub"]),
    native_agent_entry("grok", "Grok Build", &["grok-build"]),
    native_agent_entry("hermes", "Hermes Agent", &["hermes-agent"]),
    native_agent_entry("pi", "Pi", &["pi-cli", "pi-agent"]),
    native_agent_entry("omp", "OMP", &["omp-cli", "oh-my-pi"]),
    native_agent_entry("kiro", "Kiro CLI", &["kiro-cli"]),
    native_agent_entry("muse", "Muse Code", &["muse-code"]),
];

/// Agent families that currently support Native mode (`agentSessionMode = "non-cli"`).
pub const NATIVE_MODE_FAMILIES: [&str; NATIVE_AGENTS.len()] = {
    let mut families = [""; NATIVE_AGENTS.len()];
    let mut index = 0;
    while index < families.len() {
        families[index] = NATIVE_AGENTS[index].family;
        index += 1;
    }
    families
};

/// The entry of [`NATIVE_AGENTS`] an agent id or alias names, in any case.
pub fn native_agent(raw: &str) -> Option<&'static NativeAgent> {
    static AGENTS: [NativeAgent; NATIVE_AGENTS.len()] = NATIVE_AGENTS;
    let raw = raw.trim();
    AGENTS.iter().find(|agent| {
        agent.family.eq_ignore_ascii_case(raw)
            || agent
                .aliases
                .iter()
                .any(|alias| alias.eq_ignore_ascii_case(raw))
    })
}

/// True when `preferredAgentInterface` selects Chat (or is absent, since Chat is the default).
pub fn preferred_interface_is_chat(settings: &serde_json::Map<String, serde_json::Value>) -> bool {
    !matches!(
        settings
            .get("preferredAgentInterface")
            .and_then(serde_json::Value::as_str)
            .map(str::trim),
        Some(value) if value.eq_ignore_ascii_case("terminal")
    )
}

/// Applies the fresh-install Native default: when `preferredAgentInterface` is Chat (not Terminal),
/// sets `agentSessionMode.<family> = "non-cli"` for every Native-capable family that does not
/// already have an explicit `agentSessionMode` or legacy `agentAcpMode` entry. Returns `true` if
/// `settings` changed.
pub fn apply_fresh_install_native_defaults(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    if !preferred_interface_is_chat(settings) {
        return false;
    }
    let legacy = settings
        .get("agentAcpMode")
        .and_then(serde_json::Value::as_object)
        .cloned();
    let mut modes = settings
        .get("agentSessionMode")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = false;
    for family in NATIVE_MODE_FAMILIES {
        let has_explicit = modes
            .get(family)
            .and_then(serde_json::Value::as_str)
            .is_some_and(|v| !v.trim().is_empty());
        let has_legacy = legacy
            .as_ref()
            .and_then(|map| map.get(family))
            .and_then(serde_json::Value::as_bool)
            .is_some();
        if !has_explicit && !has_legacy {
            modes.insert(
                family.to_string(),
                serde_json::Value::String("non-cli".to_string()),
            );
            changed = true;
        }
    }
    if changed {
        settings.insert(
            "agentSessionMode".to_string(),
            serde_json::Value::Object(modes),
        );
    }
    changed
}

/// Marks an existing desktop install's settings so the one-time Native mode announcement modal
/// opens once after updating. Returns `false` if the modal was already queued/shown or if Native
/// mode is already on for Antigravity, Claude Code, and Codex.
pub fn mark_existing_settings_for_native_mode_intro(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    if settings
        .get("nativeModeIntro")
        .and_then(serde_json::Value::as_str)
        .is_some_and(|value| !value.is_empty())
    {
        return false;
    }
    let already_all_native = settings
        .get("agentSessionMode")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|modes| {
            NATIVE_MODE_FAMILIES.iter().all(|family| {
                modes
                    .get(*family)
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|v| v.eq_ignore_ascii_case("non-cli"))
            })
        });
    if already_all_native {
        settings.insert(
            "nativeModeIntro".to_string(),
            serde_json::Value::String("done".to_string()),
        );
        return true;
    }
    settings.insert(
        "nativeModeIntro".to_string(),
        serde_json::Value::String("pending".to_string()),
    );
    true
}

/// Takes Notifications off the rail's saved pins (`sidebarRailPins`). Returns whether it changed
/// anything; a file without saved pins, or whose pins lack it, is left alone.
///
/// CDXC:Sidebar 2026-11-20 DECISION:
/// Coordinator, after the user put the bell in the sidebar's top bar with the rail on (Q4318 B): "avoid the double bell for everyone on 11.12.0. Add a one-time step (with its own marker, like the rail switch) that removes Notifications from saved rail pins, since 11.12.0 wrote it from the old defaults; after that, pinning it again from ⋯ sticks." 11.12.0 saved the whole list, defaults included, the first time anyone pinned, unpinned or dragged an icon, so a saved bell pin cannot be told from a chosen one. The desktop runs this once, behind its own marker file, at start-up (`migrate_sidebar_rail_bell_once`); a pin made after that is kept.
pub fn unpin_bell_from_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    let before = pins.len();
    pins.retain(|pin| pin.as_str() != Some("notifications"));
    pins.len() != before
}

/// The keys `sidebarRailPins` held for items that are no longer on the rail: the side panel views
/// and Notifications (gx-core's `RAIL_ITEMS` no longer lists them).
pub const RETIRED_RAIL_PIN_KEYS: &[&str] = &[
    "notifications",
    "files",
    "changes",
    "browser",
    "projectBoard",
    "devServers",
    "resources",
    "extensions",
];

/// Takes the retired items (`RETIRED_RAIL_PIN_KEYS`) off the rail's saved pins. Returns whether it
/// changed anything; a file without saved pins, or whose pins lack them, is left alone.
///
/// CDXC:Sidebar 2026-11-21 DECISION:
/// User: views on the rail "don't make sense", "even when I have a view open in the side panel, don't show it in the left-side rail"; the rail is for agents and hubs. The views and Notifications left the rail and its ⋯ menu, so the rail no longer reads them from the pins; the desktop runs this once, behind its own marker file, at start-up (`migrate_sidebar_rail_views_once`), so the settings file stops carrying them too (coordinator: "A one-time cleanup removes view ids from saved rail pins").
pub fn drop_retired_rail_pins(settings: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    let before = pins.len();
    pins.retain(|pin| {
        pin.as_str()
            .is_none_or(|key| !RETIRED_RAIL_PIN_KEYS.contains(&key))
    });
    pins.len() != before
}

/// Pins Settings (the gear at the rail's very bottom) on saved rail pins that lack it. Returns
/// whether it changed anything; a file without saved pins already gets it from the defaults.
///
/// CDXC:Sidebar 2026-11-25 DECISION:
/// The gear is on by default (gx-core `RAIL_FOOT_ITEM`), but a saved `sidebarRailPins` cannot tell
/// a gear never offered from one unpinned on purpose. The desktop runs this once, behind its own
/// marker file, at start-up (`migrate_sidebar_rail_settings_once`). Since 2026-12-27 the gear shows
/// whether it is in the pins or not; its pin is for older versions, which people can go back to.
pub fn pin_settings_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("settings")) {
        return false;
    }
    pins.push(serde_json::Value::String("settings".to_string()));
    true
}

/// Pins Usage (the line chart) on saved rail pins that lack it. Returns whether
/// it changed anything; a file without saved pins already gets it from the defaults.
///
/// CDXC:Sidebar 2026-12-03 DECISION:
/// User (Q5862 note): "Should be pinned by default". A saved `sidebarRailPins` cannot tell a Usage
/// button never offered from one unpinned on purpose, so the desktop runs this once, behind its own
/// marker file, at start-up (`migrate_sidebar_rail_usage_once`): everyone gets the button once and
/// unpinning it afterwards sticks. Same shape as `pin_settings_on_saved_rail_pins`.
pub fn pin_usage_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("usage")) {
        return false;
    }
    pins.push(serde_json::Value::String("usage".to_string()));
    true
}

/// Pins Docs (the book) on saved rail pins that lack it. Returns
/// whether it changed anything; a file without saved pins already gets it from the defaults. The
/// button is CDXC:GhostexDocs 2026-12-18 in gx-core `sidebar_rail.rs` ("one of the default
/// sidebar rail icons"); the desktop runs this once, behind its own marker file
/// (`migrate_sidebar_rail_docs_once`), so unpinning it afterwards sticks.
pub fn pin_docs_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("docs")) {
        return false;
    }
    pins.push(serde_json::Value::String("docs".to_string()));
    true
}

/// Pins Flow first on the rail's saved pins (`sidebarRailPins`), once, and keeps it in view
/// (`sidebarRailKept`). Returns whether it changed anything. Until 2026-12-27 the rail drew Classic
/// and Flow above its pins; both are ordinary icons since (gx-core `RAIL_FLOW_ITEM`), and Classic
/// starts behind the three dots. The desktop runs this behind its own marker file
/// (`migrate_sidebar_rail_flow_once`), so unpinning or moving Flow afterwards sticks.
pub fn pin_flow_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    pin_first_and_keep(settings, "flow", None)
}

/// Pins All panes on the rail's saved pins, right under Flow where Flow is among them and first
/// otherwise, and keeps it in view, once, when Flow's overview got its button (gx-core
/// `RAIL_ALL_PANES_ITEM`). Returns whether it changed anything. The desktop
/// runs this behind its own marker file (`migrate_sidebar_rail_all_panes_once`), so unpinning or
/// moving it afterwards sticks.
pub fn pin_all_panes_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    pin_first_and_keep(settings, "allPanes", Some("flow"))
}

/// For a rail that got All panes from a build of 2026-12-28, which put it above Flow: moves it under
/// Flow where it stands right above, and never pins it again.
pub fn move_all_panes_under_flow_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let mut moved = false;
    for key in ["sidebarRailPins", "sidebarRailKept"] {
        let Some(serde_json::Value::Array(keys)) = settings.get_mut(key) else {
            continue;
        };
        if let Some(at) = keys
            .windows(2)
            .position(|two| two[0] == "allPanes" && two[1] == "flow")
        {
            keys.swap(at, at + 1);
            moved = true;
        }
    }
    moved
}

/// Pins Live pages on the rail's saved pins, right under Search where that is pinned, and keeps it in
/// view, once, when it got its page (CDXC:LivePages 2026-12-29 on gx-core `RAIL_ITEMS`). Returns
/// whether it changed anything. The desktop runs this behind its own marker file
/// (`migrate_sidebar_rail_live_pages_once`), so unpinning or moving it afterwards sticks. A new
/// user's rail gets the pin only: what stays in view there is the user's own choice (new_rail.rs).
pub fn pin_live_pages_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let kept = new_rail::started_new(settings)
        .then(|| settings.get("sidebarRailKept").cloned())
        .flatten();
    let changed = pin_first_and_keep(settings, "livePages", Some("search"));
    if let Some(kept) = kept {
        settings.insert("sidebarRailKept".to_string(), kept);
    }
    changed
}

/// Pins `item` first, or right under `below` where that is pinned.
fn pin_first_and_keep(
    settings: &mut serde_json::Map<String, serde_json::Value>,
    item: &str,
    below: Option<&str>,
) -> bool {
    let mut changed = false;
    for key in ["sidebarRailPins", "sidebarRailKept"] {
        let Some(serde_json::Value::Array(keys)) = settings.get_mut(key) else {
            continue;
        };
        if !keys.iter().any(|saved| saved == item) {
            let above = below.and_then(|below| keys.iter().position(|saved| saved == below));
            keys.insert(above.map_or(0, |at| at + 1), serde_json::Value::from(item));
            changed = true;
        }
    }
    changed
}

/// Moves Docs and Usage, where they are pinned, to the end of the rail's upper icons, in that order.
/// Returns whether it changed anything. Until 2026-12-27 both were drawn at the rail's foot whatever
/// their places in `sidebarRailPins` (CDXC:Sidebar 2026-12-27 on gx-core `RAIL_FOOT_ITEM`), so those
/// places were never chosen. The desktop runs this once, behind its own marker file
/// (`migrate_sidebar_rail_docs_and_usage_up_once`); moves made afterwards stick, and one that was
/// unpinned stays unpinned.
pub fn move_docs_and_usage_up_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    let before = pins.clone();
    let moved: Vec<_> = ["docs", "usage"]
        .into_iter()
        .filter(|key| before.iter().any(|pin| pin == key))
        .map(serde_json::Value::from)
        .collect();
    pins.retain(|pin| !moved.contains(pin));
    let at = pins
        .iter()
        .position(|pin| pin == "slot:bottom")
        .unwrap_or(pins.len());
    pins.splice(at..at, moved);
    *pins != before
}

/// Pins Storage on the rail's saved pins (`sidebarRailPins`), once: at the end of the top group.
/// Returns whether it changed anything. The button is CDXC:Storage 2026-12-16 in gx-core
/// `sidebar_rail.rs`; it is drawn only while the Storage scanner is installed, and unpinning it
/// afterwards sticks (the desktop runs this behind its own marker file,
/// `migrate_sidebar_rail_storage_once`).
pub fn pin_storage_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("storage")) {
        return false;
    }
    pins.push(serde_json::Value::String("storage".to_string()));
    true
}

/// Pins Media Gen on the rail's saved pins (`sidebarRailPins`), once, right after Storage (or at
/// the end of the top group). Unpinning afterwards sticks.
pub fn pin_media_gen_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("mediaGen")) {
        return false;
    }
    let at = pins
        .iter()
        .position(|pin| pin.as_str() == Some("storage"))
        .map(|index| index + 1)
        .or_else(|| {
            pins.iter()
                .position(|pin| pin.as_str() == Some("slot:bottom"))
        })
        .unwrap_or(pins.len());
    pins.insert(at, serde_json::Value::String("mediaGen".to_string()));
    true
}

/// Pins Autopilot on the rail's saved pins (`sidebarRailPins`), once: right after Hermes, else
/// after Ask Ghostex AI, else at the end of the top group. Returns whether it changed anything.
///
/// CDXC:Autopilot 2026-12-05 DECISION:
/// User: "i think we only show the autopilot rows when i click on autopilot new icon in the rail". The Autopilot rows left the Ghostex AI entry for the rail's Autopilot button, so everyone gets the button once (the desktop runs this behind its own marker file, `migrate_sidebar_rail_autopilot_once`); unpinning it afterwards sticks. The button shows only while some computer has an Autopilot row.
pub fn pin_autopilot_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("autopilot")) {
        return false;
    }
    let after = |key: &str| pins.iter().position(|pin| pin.as_str() == Some(key));
    let at = after("hermes")
        .or_else(|| after("mainHub"))
        .map(|index| index + 1)
        .or_else(|| after("slot:bottom"))
        .unwrap_or(pins.len());
    pins.insert(at, serde_json::Value::String("autopilot".to_string()));
    true
}

/// Pins GBots on the rail's saved pins (`sidebarRailPins`), once: right after Ask Ghostex AI, else
/// at the end of the top group. Returns whether it changed anything.
///
/// CDXC:GBots 2026-12-10 DECISION:
/// User (Q1210 "Own space on the rail"): GBots leave Ghostex AI for a GBots button on the rail that fills the sidebar with the bots only, so everyone gets the button once (the desktop runs this behind its own marker file, `migrate_sidebar_rail_gbots_once`); unpinning it afterwards sticks. The button shows only while GBots are on.
pub fn pin_gbots_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("gbots")) {
        return false;
    }
    let after = |key: &str| pins.iter().position(|pin| pin.as_str() == Some(key));
    let at = after("mainHub")
        .map(|index| index + 1)
        .or_else(|| after("slot:bottom"))
        .unwrap_or(pins.len());
    pins.insert(at, serde_json::Value::String("gbots".to_string()));
    true
}

/// Pins Remote screen on the rail's saved pins (`sidebarRailPins`), once: right after All
/// Automations, else after Ask Ghostex AI, else at the end of the top group. Returns whether it
/// changed anything. The button is CDXC:RemoteScreen 2026-12-14 in gx-core `sidebar_rail.rs`;
/// unpinning it afterwards sticks.
pub fn pin_remote_screen_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("remoteScreen")) {
        return false;
    }
    let after = |key: &str| pins.iter().position(|pin| pin.as_str() == Some(key));
    let at = after("allAutomations")
        .or_else(|| after("mainHub"))
        .map(|index| index + 1)
        .or_else(|| after("slot:bottom"))
        .unwrap_or(pins.len());
    pins.insert(at, serde_json::Value::String("remoteScreen".to_string()));
    true
}

/// Pins Freefall on the rail's saved pins (`sidebarRailPins`), once: right after Voice Call when
/// it is pinned, else at the end of the top group. Returns whether it changed anything. The button
/// is CDXC:Freefall 2026-12-15 in gx-core `sidebar_rail.rs`; it is drawn only while Freefall is on,
/// and unpinning it afterwards sticks.
pub fn pin_freefall_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("freefall")) {
        return false;
    }
    let after = |key: &str| pins.iter().position(|pin| pin.as_str() == Some(key));
    let at = after("voiceCall")
        .map(|index| index + 1)
        .or_else(|| after("slot:bottom"))
        .unwrap_or(pins.len());
    pins.insert(at, serde_json::Value::String("freefall".to_string()));
    true
}

/// Pins Hey Ghostex on the rail's saved pins (`sidebarRailPins`), once: right after Agents Hub when
/// it is pinned, else at the end of the top group. Returns whether it changed anything. The button is
/// `heyGhostex` in gx-core `sidebar_rail.rs`, and unpinning it afterwards sticks.
pub fn pin_hey_ghostex_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    if pins.iter().any(|pin| pin.as_str() == Some("heyGhostex")) {
        return false;
    }
    let after = |key: &str| pins.iter().position(|pin| pin.as_str() == Some(key));
    let at = after("agentsHub")
        .map(|index| index + 1)
        .or_else(|| after("slot:bottom"))
        .unwrap_or(pins.len());
    pins.insert(at, serde_json::Value::String("heyGhostex".to_string()));
    true
}

/// Takes Devices (the rail key `remote`) off saved rail pins once.
///
/// CDXC:RemoteMachines 2026-12-14 DECISION:
/// User picked one home for computers and phones, Settings › Devices (Live page option A): Remote leaves the rail but stays in the rail's ⋯ list, where anyone can pin it again, and it opens that Settings page. Supersedes the 2026-12-13 step that pinned it on every saved rail.
pub fn unpin_remote_on_saved_rail_pins(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let Some(serde_json::Value::Array(pins)) = settings.get_mut("sidebarRailPins") else {
        return false;
    };
    let before = pins.len();
    pins.retain(|pin| pin != "remote");
    pins.len() != before
}

/// The look settings whose default changed on 2026-11-20 (the user's own dark look became the
/// default), each with the default it had before.
pub const DARK_LOOK_2026_11_20_OLD_DEFAULTS: &[(&str, J)] = &[
    ("darkThemePreset", J::Str("gray")),
    ("windowGlassSidebarOpacityDark", J::Num(94.0)),
    ("windowGlassWorkAreaTintDark", J::Num(94.0)),
    ("windowGlassSidebarOpacityLight", J::Num(97.0)),
    ("windowGlassWorkAreaTintLight", J::Num(97.0)),
    ("windowGlassBlurRadius", J::Num(60.0)),
    ("terminalGhosttyTheme", J::Str("GitHub Dark")),
    ("themeRoles", J::Obj(&[])),
    ("windowGlassLiveStyleDark", J::Str("aurora")),
    ("workspacePaneGap", J::Num(0.0)),
    ("windowGlassMenuBlurRadius", J::Num(20.0)),
];

/// The look settings whose default changed on 2026-11-21 (the user's Windows look, Inkstone's
/// colours on a Custom `#46506a` with Live Ink glass, replaced the Black look), each with the
/// default it had on 2026-11-20. Every key here not also in `DARK_LOOK_2026_11_20_OLD_DEFAULTS`
/// had that same default before 2026-11-20 too.
pub const DARK_LOOK_2026_11_21_OLD_DEFAULTS: &[(&str, J)] = &[
    ("darkThemePreset", J::Str("black")),
    (
        "customSidebarTitlebarBackgroundTintColor",
        J::Str("#808080"),
    ),
    (
        "themeRoles",
        J::Obj(&[(
            "dark",
            J::Obj(&[
                ("userMessage", J::Str("#0000006b")),
                ("border", J::Str("#3e3e3e6b")),
            ]),
        )]),
    ),
    ("workspaceActivePaneBorderColor", J::Str("#3b82f6")),
    ("windowGlassSource", J::Str("desktopAndWindows")),
    ("windowGlassLiveSpeed", J::Num(1.0)),
    ("windowGlassLiveBrightness", J::Num(60.0)),
];

/// The keep-old-look steps, oldest first: the day a dark look became the default and the
/// defaults it replaced. The desktop runs each once, in this order, behind its own marker file
/// (`keep_old_dark_look_once` in apps/desktop/src/shared_settings/dark_look_default.rs), so a
/// file the first step filled is not touched again by the second for the same key.
pub const DARK_LOOK_STEPS: &[(&str, &[(&str, J)])] = &[
    ("2026-11-20", DARK_LOOK_2026_11_20_OLD_DEFAULTS),
    ("2026-11-21", DARK_LOOK_2026_11_21_OLD_DEFAULTS),
];

/// Writes the old default of every look setting in `old_defaults` (one of `DARK_LOOK_STEPS`) that
/// the settings of an existing user do not carry, so their window keeps the look it had. Returns
/// whether it changed anything; a saved value (whatever it is) is left alone.
///
/// CDXC:Theming 2026-11-20 DECISION:
/// User (Q4290), on whether long-time users who never touched these settings should get the new dark look on update: keep their current look. Stored settings leave a key out until it is saved, so without this every existing user with a key missing would switch to Black, 88 tints, a 4 point blur, Kanagawa Dragon, the dark theme colours, Ink, pane gap 6 and menu blur 17 on update. The desktop runs this once, behind a marker file, at start-up and only for a settings file that already exists from a finished setup (`keep_old_dark_look_once` in apps/desktop/src/shared_settings/dark_look_default.rs); a new install, or one whose setup never finished, gets the new defaults.
/// Three keys need more than their old default (Opus review of ce6b86fa1): Same for light and dark is worked out from the dark and light pairs when it was never saved, and the dark tints and Live background this adds would set them apart and turn it off, so its current answer is saved first. A file with no preset whose Custom colour was changed shows that colour (`dark_chrome_raw_controls`), so it gets "custom", not Gray. A work area tint is left out where the retired `windowGlassMainOpacity*` key still decides it (`store_work_area_glass_percent` in window_glass.rs).
/// CDXC:Theming 2026-11-21 WHY:
/// The 2026-11-21 step (the user's Windows look as the default) follows the same rule for the same reason: a long-time user, and anyone set up on the Black look of 2026-11-20, keeps the look they had. Before both steps a Custom colour with no tint saved drew Graphite's #808080, so "changed" is judged against that tint, not today's default.
pub fn keep_old_look_for_existing_settings(
    settings: &mut serde_json::Map<String, serde_json::Value>,
    old_defaults: &[(&str, J)],
) -> bool {
    use crate::json::ToJson;
    let mut changed = false;
    let sets_a_glass_pair = old_defaults.iter().any(|(key, _)| {
        WINDOW_GLASS_LIGHT_DARK_PAIRS
            .iter()
            .any(|(dark, light)| key == dark || key == light)
    });
    if sets_a_glass_pair && !settings.contains_key("windowGlassSameForLightAndDark") {
        let same = window_glass_same_for_light_and_dark_with_default(settings, true);
        settings.insert(
            "windowGlassSameForLightAndDark".to_string(),
            serde_json::Value::Bool(same),
        );
        changed = true;
    }
    let custom_colour_changed = theme_colours::custom_dark_chrome_controls_with_tint(
        settings,
        theme_colours::DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_TINT_RGB,
    ) != (
        theme_colours::DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_DARKNESS_PERCENT,
        theme_colours::DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_TINT_RGB,
    );
    for (key, old_default) in old_defaults {
        if settings.contains_key(*key) {
            continue;
        }
        // CDXC:Theming 2026-11-22 WHY: a key with its own default on this platform (`windowGlass` is Off on Windows) never took the shared default a step replaced, so writing that old shared default would change the look instead of keeping it.
        if availability::platform_default(Platform::current(), key).is_some() {
            continue;
        }
        let legacy_tint = match *key {
            "windowGlassWorkAreaTintDark" => Some("windowGlassMainOpacityDark"),
            "windowGlassWorkAreaTintLight" => Some("windowGlassMainOpacityLight"),
            _ => None,
        };
        if legacy_tint.is_some_and(|legacy| settings.contains_key(legacy)) {
            continue;
        }
        let value = if *key == "darkThemePreset" && custom_colour_changed {
            serde_json::Value::String("custom".to_string())
        } else {
            old_default.to_json().to_value()
        };
        settings.insert((*key).to_string(), value);
        changed = true;
    }
    changed
}

/// Updates a saved default theme's `accent` role from the 2026-11-22 defaults (`#5581a9` dark,
/// `#8da101` light) to `#95d7f6` (dark) and `#0c74a6` (light), only when that appearance still
/// matches the built-in default preset and tint. Returns whether anything changed.
///
/// CDXC:Theming 2026-11-24 DECISION: User: the default theme's notification bell blue (`#5581a9`)
/// is too dark; everyone using the default theme moves to `#95d7f6` (and matching `#0c74a6` in
/// light mode). Run once at startup behind a marker file (`migrate_default_theme_accent_once` in
/// apps/desktop/src/shared_settings/dark_look_default.rs) so any later manual choice is preserved.
pub fn migrate_default_theme_accent(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    let matches_str = |key: &str, expected: &str| {
        settings
            .get(key)
            .and_then(serde_json::Value::as_str)
            .is_none_or(|value| value.trim().eq_ignore_ascii_case(expected))
    };
    let dark_default = matches_str("darkThemePreset", "custom")
        && matches_str("customSidebarTitlebarBackgroundTintColor", "#404e78");
    let light_default = matches_str("lightThemePreset", "custom")
        && matches_str("customSidebarTitlebarLightBackgroundTintColor", "#fcf3da");
    let Some(roles) = settings
        .get_mut(theme_roles::THEME_ROLES_SETTING)
        .and_then(serde_json::Value::as_object_mut)
    else {
        return false;
    };
    let mut changed = false;
    let mut upgrade = |appearance: &str, allowed: bool, old: &str, new: &str| {
        if !allowed {
            return;
        }
        let Some(mode) = roles
            .get_mut(appearance)
            .and_then(serde_json::Value::as_object_mut)
        else {
            return;
        };
        if mode
            .get("accent")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|value| value.trim().eq_ignore_ascii_case(old))
        {
            mode.insert(
                "accent".to_string(),
                serde_json::Value::String(new.to_string()),
            );
            changed = true;
        }
    };
    upgrade("dark", dark_default, "#5581a9", "#95d7f6");
    upgrade("light", light_default, "#8da101", "#0c74a6");
    changed
}

/// The window colours (`customSidebarTitlebarBackgroundTintColor`) the removed named dark presets
/// wrote, over every version they shipped in.
const REMOVED_PRESET_DARK_TINTS: &[&str] = &[
    "#002934", "#121d20", "#141c21", "#161414", "#171820", "#171a23", "#171b23", "#181921",
    "#181924", "#181a22", "#181a23", "#191a22", "#1a1a1a", "#1a1a22", "#1a1b22", "#1c1c2c",
    "#1d1d26", "#202234", "#222538", "#222639", "#262626", "#262834", "#2b3339", "#2c323e",
    "#2e3244",
];

/// The light window colours (`customSidebarTitlebarLightBackgroundTintColor`) the removed named
/// light presets wrote. `#fcf3da` (an early Everforest and Solarized Light colour) is left out: it
/// is the default light colour now.
const REMOVED_PRESET_LIGHT_TINTS: &[&str] = &[
    "#d7d8df", "#e6e4d6", "#eaecf2", "#eee6a6", "#efecde", "#f8f3e5", "#faecb4", "#fdfaeb",
    "#fffae4",
];

/// Whether `colour` (`#rrggbb`) is a window colour a removed named preset wrote, for dark mode or
/// light mode: [`migrate_removed_theme_presets`] takes Custom with such a colour to mean "still on
/// the preset" and puts that appearance back to Default, and so does every phone
/// (`removedThemePresets.ts`, which also knows `#fcf3da`). A community theme may not carry one
/// (server/src/theme/community_rules.rs), or it would undo itself on the next settings read.
pub fn is_removed_preset_window_colour(dark: bool, colour: &str) -> bool {
    let colour = colour.trim().to_ascii_lowercase();
    if dark {
        REMOVED_PRESET_DARK_TINTS.contains(&colour.as_str())
    } else {
        colour == "#fcf3da" || REMOVED_PRESET_LIGHT_TINTS.contains(&colour.as_str())
    }
}

/// The artworks of the removed presets (`windowArt`, `windowArtLight` values).
const REMOVED_PRESET_ARTWORKS: &[&str] = &[
    "mocha",
    "macchiato",
    "frappe",
    "latte",
    "dracula",
    "alucard",
    "sol-dark",
    "sol-light",
    "tn-night",
    "tn-storm",
    "tn-moon",
    "tn-day",
    "nord",
    "kg-wave",
    "kg-dragon",
    "kg-lotus",
    "ef-dark",
    "ef-light",
    "gm-dark",
];

/// What a removed preset wrote for one appearance, which goes back to its default.
const REMOVED_PRESET_DARK_KEYS: &[&str] = &[
    "darkThemePreset",
    "customSidebarTitlebarBackgroundTintColor",
    "customSidebarTitlebarBackgroundDarknessPercent",
    "terminalGhosttyTheme",
];
const REMOVED_PRESET_LIGHT_KEYS: &[&str] = &[
    "lightThemePreset",
    "customSidebarTitlebarLightBackgroundTintColor",
    "customSidebarTitlebarLightBackgroundLightnessPercent",
    "terminalGhosttyLightTheme",
];
/// What a preset wrote for both appearances (Colourfulness Full, Follow theme).
const REMOVED_PRESET_SHARED_KEYS: &[&str] = &[
    "themeSidebarContrast",
    "themeWorkAreaContrast",
    "terminalBackgroundMode",
];

/// Moves whoever is on one of the twenty removed named presets (Catppuccin, Dracula, Alucard,
/// Solarized, Tokyo Night, Nord, Kanagawa, Everforest, Gruvbox Material) to Default: an appearance
/// whose colour is Custom with a window colour only a preset wrote gets that appearance's colour,
/// depth, terminal palette and theme colours back to their defaults (with the contrast and terminal
/// background the preset set for both), and an artwork of a removed preset in `windowArt` or
/// `windowArtLight` goes back to the default artwork. Returns whether it changed anything; once
/// moved, nothing matches any more, so it runs once per file, and again for an older computer's
/// synced settings.
///
/// CDXC:Theming 2026-11-28 DECISION: User: "Remove all the 'Presets' themes, no need for those they aren't best." A preset was never a saved choice (it wrote the colour settings), so the window colour it wrote is what says someone is on it: a person who changed that colour afterwards is no longer on the preset and keeps their colours. Every reader applies this like `migrate_marked_handovers`, and the desktop saves it once at start (shared_settings/experimental_switches.rs), so a settings file or a synced value from an older computer lands on Default with no error. SEE-ALSO: packages/settings-catalog/src/data/themes.rs (the 2026-11-28 decision).
pub fn migrate_removed_theme_presets(
    settings: &mut serde_json::Map<String, serde_json::Value>,
) -> bool {
    fn text(settings: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<String> {
        settings
            .get(key)
            .and_then(serde_json::Value::as_str)
            .map(|value| value.trim().to_ascii_lowercase())
    }
    fn on_preset(
        settings: &serde_json::Map<String, serde_json::Value>,
        preset_key: &str,
        tint_key: &str,
        tints: &[&str],
    ) -> bool {
        text(settings, preset_key).as_deref() == Some("custom")
            && text(settings, tint_key).is_some_and(|tint| tints.contains(&tint.as_str()))
    }
    let dark = on_preset(
        settings,
        "darkThemePreset",
        "customSidebarTitlebarBackgroundTintColor",
        REMOVED_PRESET_DARK_TINTS,
    );
    let light = on_preset(
        settings,
        "lightThemePreset",
        "customSidebarTitlebarLightBackgroundTintColor",
        REMOVED_PRESET_LIGHT_TINTS,
    );
    fn reset(settings: &mut serde_json::Map<String, serde_json::Value>, key: &str) -> bool {
        let Some(value) = availability::default_value_on(Platform::current(), key) else {
            return false;
        };
        let value = value.to_json().to_value();
        if settings.get(key) == Some(&value) {
            return false;
        }
        settings.insert(key.to_string(), value);
        true
    }
    let mut changed = false;
    let mut appearances: Vec<(&str, &[&str])> = Vec::new();
    if dark {
        appearances.push(("dark", REMOVED_PRESET_DARK_KEYS));
    }
    if light {
        appearances.push(("light", REMOVED_PRESET_LIGHT_KEYS));
    }
    for (appearance, keys) in &appearances {
        for key in keys.iter().chain(REMOVED_PRESET_SHARED_KEYS) {
            changed |= reset(settings, key);
        }
        let default_roles = default_value(theme_roles::THEME_ROLES_SETTING)
            .and_then(|roles| roles.get(appearance))
            .map(|roles| roles.to_json().to_value())
            .unwrap_or_else(|| serde_json::Value::Object(serde_json::Map::new()));
        if let Some(roles) = settings
            .get_mut(theme_roles::THEME_ROLES_SETTING)
            .and_then(serde_json::Value::as_object_mut)
        {
            if roles.get(*appearance) != Some(&default_roles) {
                roles.insert((*appearance).to_string(), default_roles);
                changed = true;
            }
        }
    }
    for key in ["windowArt", "windowArtLight"] {
        if text(settings, key).is_some_and(|art| REMOVED_PRESET_ARTWORKS.contains(&art.as_str())) {
            changed |= reset(settings, key);
        }
    }
    changed
}

/// The dark-mode glass keys and their light-mode twins that Same for light and dark folds into one
/// (CDXC:Settings 2026-10-29 DECISION, cleanup Q19, in packages/settings-catalog/src/general/theme.rs).
pub const WINDOW_GLASS_LIGHT_DARK_PAIRS: [(&str, &str); 5] = [
    ("windowGlassImageDark", "windowGlassImageLight"),
    ("windowGlassVideoDark", "windowGlassVideoLight"),
    ("windowGlassLiveStyleDark", "windowGlassLiveStyleLight"),
    (
        "windowGlassSidebarOpacityDark",
        "windowGlassSidebarOpacityLight",
    ),
    (
        "windowGlassWorkAreaTintDark",
        "windowGlassWorkAreaTintLight",
    ),
];

/// Whether light mode uses the dark-mode picture, video, Live background and tints
/// (`windowGlassSameForLightAndDark`). When the switch is unset and no dark/light pair was saved,
/// it falls back to the catalog default (`windowGlassSameForLightAndDark`); otherwise a file whose
/// saved pairs match counts as on and one whose sides were set apart counts as off.
pub fn window_glass_same_for_light_and_dark(
    object: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    let default_same = match default_value("windowGlassSameForLightAndDark") {
        Some(J::Bool(flag)) => *flag,
        _ => true,
    };
    window_glass_same_for_light_and_dark_with_default(object, default_same)
}

fn window_glass_same_for_light_and_dark_with_default(
    object: &serde_json::Map<String, serde_json::Value>,
    default_same: bool,
) -> bool {
    if let Some(same) = object
        .get("windowGlassSameForLightAndDark")
        .and_then(serde_json::Value::as_bool)
    {
        return same;
    }
    if WINDOW_GLASS_LIGHT_DARK_PAIRS
        .iter()
        .all(|(dark, light)| !object.contains_key(*dark) && !object.contains_key(*light))
    {
        return default_same;
    }
    WINDOW_GLASS_LIGHT_DARK_PAIRS.iter().all(|(dark, light)| {
        match (object.get(*dark), object.get(*light)) {
            (None, None) => true,
            (dark, light) => dark == light,
        }
    })
}

/// The key light mode reads for `light`: its dark twin while Same for light and dark is on.
pub fn window_glass_light_key<'a>(
    object: &serde_json::Map<String, serde_json::Value>,
    light: &'a str,
) -> &'a str {
    if !window_glass_same_for_light_and_dark(object) {
        return light;
    }
    WINDOW_GLASS_LIGHT_DARK_PAIRS
        .iter()
        .find(|(_, twin)| *twin == light)
        .map_or(light, |(dark, _)| *dark)
}

/// Rows a page folds into its collapsed Advanced section (`isAdvancedMainSetting`).
pub fn is_advanced_setting(key: &str) -> bool {
    data::ADVANCED_MAIN_SETTING_KEYS.contains(&key)
}

/// Rows a page keeps in its Power User Flags section (`power_user_flags`).
pub fn is_power_user_flag(key: &str) -> bool {
    power_user_flags::is_flag(key)
}

/// Rows that carry a "Not recommended" label (`NOT_RECOMMENDED_SETTING_KEYS`).
pub fn is_not_recommended_setting(key: &str) -> bool {
    data::NOT_RECOMMENDED_SETTING_KEYS.contains(&key)
}

/// The setting keys each General group renders, for groups whose sections are not listed in `GENERAL_GROUPS`.
pub fn general_group_setting_keys(group: &str) -> &'static [&'static str] {
    data::MAIN_SETTINGS_SECTION_SETTING_KEYS
        .iter()
        .find(|(id, _)| *id == group)
        .map(|(_, keys)| *keys)
        .unwrap_or(&[])
}

#[cfg(test)]
mod chat_view_default_tests {
    use super::migrate_chat_view_default;
    use serde_json::{json, Map, Value};

    fn migrated(value: Value) -> Option<Value> {
        let mut settings: Map<String, Value> = serde_json::from_value(value).unwrap();
        migrate_chat_view_default(&mut settings);
        settings.get("sessionChatDetailedView").cloned()
    }

    #[test]
    fn old_verbose_or_not_simple_defaults_become_detailed() {
        assert_eq!(
            migrated(json!({"sessionChatVerboseMode": true})),
            Some(json!(true))
        );
        assert_eq!(
            migrated(json!({"sessionChatSimpleMode": false})),
            Some(json!(true))
        );
        assert_eq!(migrated(json!({"sessionChatSimpleMode": true})), None);
        assert_eq!(migrated(json!({})), None);
        // A saved choice of the new switch wins over the old keys.
        assert_eq!(
            migrated(json!({"sessionChatDetailedView": false, "sessionChatVerboseMode": true})),
            Some(json!(false))
        );
    }
}

#[cfg(test)]
mod dark_look_tests {
    use super::{
        default_value, keep_old_look_for_existing_settings, theme_colours, window_glass_light_key,
        window_glass_same_for_light_and_dark, ToJson,
    };
    use serde_json::{json, Map, Value};

    fn settings(value: Value) -> Map<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    fn keep_old_dark_look_for_existing_settings(settings: &mut Map<String, Value>) -> bool {
        keep_old_look_for_existing_settings(settings, super::DARK_LOOK_2026_11_20_OLD_DEFAULTS)
    }

    /// Every step in order, as the desktop runs them over one file.
    fn every_step(settings: &mut Map<String, Value>) {
        for (_, old_defaults) in super::DARK_LOOK_STEPS {
            keep_old_look_for_existing_settings(settings, old_defaults);
        }
    }

    /// The tint a key reads as: its saved value, else the catalog default.
    fn tint(object: &Map<String, Value>, key: &str) -> f64 {
        object
            .get(key)
            .cloned()
            .or_else(|| default_value(key).map(|value| value.to_json().to_value()))
            .and_then(|value| value.as_f64())
            .unwrap()
    }

    /// The four tints as the app reads them: light mode reads the dark key while Same for light
    /// and dark is on.
    fn tints(object: &Map<String, Value>) -> [f64; 4] {
        [
            tint(object, "windowGlassSidebarOpacityDark"),
            tint(object, "windowGlassWorkAreaTintDark"),
            tint(
                object,
                window_glass_light_key(object, "windowGlassSidebarOpacityLight"),
            ),
            tint(
                object,
                window_glass_light_key(object, "windowGlassWorkAreaTintLight"),
            ),
        ]
    }

    /// A set-up file with none of the 11 keys keeps what the version before the new dark look
    /// showed: Gray, Same for light and dark on, and 94 everywhere (light mode reads the dark tints).
    #[test]
    fn a_file_without_the_look_keys_keeps_the_old_look() {
        let before = settings(json!({"sidebarWidth": 320}));
        let mut after = before.clone();
        assert!(keep_old_dark_look_for_existing_settings(&mut after));
        let gray =
            theme_colours::dark_chrome_raw_controls(&settings(json!({"darkThemePreset": "gray"})));
        assert_eq!(theme_colours::dark_chrome_raw_controls(&after), gray);
        assert!(!window_glass_same_for_light_and_dark(&before));
        assert!(window_glass_same_for_light_and_dark(&after));
        assert_eq!(tints(&after), [94.0; 4]);
        // Runs once: a second pass finds every key saved.
        assert!(!keep_old_dark_look_for_existing_settings(
            &mut after.clone()
        ));
    }

    /// A file with no preset and a changed Custom colour shows that colour, before and after.
    #[test]
    fn a_custom_colour_without_a_preset_is_kept() {
        let before = settings(json!({
            "customSidebarTitlebarBackgroundTintColor": "#46506a",
            "customSidebarTitlebarBackgroundDarknessPercent": 90,
        }));
        let mut after = before.clone();
        keep_old_dark_look_for_existing_settings(&mut after);
        assert_eq!(after.get("darkThemePreset"), Some(&json!("custom")));
        assert_eq!(
            theme_colours::dark_chrome_raw_controls(&after),
            theme_colours::dark_chrome_raw_controls(&before)
        );
        assert_eq!(
            theme_colours::dark_chrome_raw_controls(&after),
            theme_colours::custom_dark_chrome_controls(&before)
        );
    }

    /// A new install (nothing saved) draws the 2026-11-22 look: the Custom #404e78 at depth 96.
    #[test]
    fn a_new_install_draws_the_windows_look() {
        assert_eq!(
            theme_colours::dark_chrome_raw_controls(&Map::new()),
            (96.0, 0x404e78)
        );
        assert_eq!(theme_colours::default_custom_dark_tint_rgb(), 0x404e78);
    }

    /// A file set up on the 2026-11-20 Black look (its first step already ran) keeps Black, its
    /// two theme colours, the blue pane outline and Desktop and windows glass.
    #[test]
    fn a_file_from_the_black_look_keeps_it() {
        let mut after = settings(json!({"sidebarWidth": 320}));
        keep_old_look_for_existing_settings(&mut after, super::DARK_LOOK_2026_11_21_OLD_DEFAULTS);
        let black =
            theme_colours::dark_chrome_raw_controls(&settings(json!({"darkThemePreset": "black"})));
        assert_eq!(theme_colours::dark_chrome_raw_controls(&after), black);
        assert_eq!(
            after.get("themeRoles"),
            Some(&json!({"dark": {"userMessage": "#0000006b", "border": "#3e3e3e6b"}}))
        );
        assert_eq!(
            after.get("windowGlassSource"),
            Some(&json!("desktopAndWindows"))
        );
        assert_eq!(after.get("windowGlassLiveBrightness"), Some(&json!(60)));
        assert_eq!(after.get("windowGlassLiveSpeed"), Some(&json!(1)));
        assert_eq!(
            after.get("workspaceActivePaneBorderColor"),
            Some(&json!("#3b82f6"))
        );
        // No glass pair changes, so Same for light and dark is left to be worked out as before.
        assert!(!after.contains_key("windowGlassSameForLightAndDark"));
    }

    /// A file from before 2026-11-20 runs both steps at one start and keeps Gray, no theme
    /// colours and Desktop and windows glass: the first step's values win for the keys both name.
    #[test]
    fn a_file_from_before_both_looks_keeps_gray() {
        let mut after = settings(json!({"sidebarWidth": 320}));
        every_step(&mut after);
        assert_eq!(after.get("darkThemePreset"), Some(&json!("gray")));
        assert_eq!(after.get("themeRoles"), Some(&json!({})));
        assert_eq!(
            after.get("windowGlassSource"),
            Some(&json!("desktopAndWindows"))
        );
        assert_eq!(
            after.get("customSidebarTitlebarBackgroundTintColor"),
            Some(&json!("#808080"))
        );
        assert_eq!(tints(&after), [94.0; 4]);
    }

    /// A Custom colour picked with no tint saved drew Graphite's #808080 before 2026-11-21; it
    /// still does after the steps, and an untouched Custom with no preset is not taken for one.
    #[test]
    fn a_custom_preset_without_a_tint_keeps_graphite() {
        let mut after = settings(json!({"darkThemePreset": "custom"}));
        every_step(&mut after);
        assert_eq!(
            theme_colours::dark_chrome_raw_controls(&after),
            (
                96.0,
                theme_colours::DEFAULT_CUSTOM_SIDEBAR_TITLEBAR_BACKGROUND_TINT_RGB
            )
        );
        let mut untouched = settings(json!({"sidebarWidth": 320}));
        keep_old_look_for_existing_settings(
            &mut untouched,
            super::DARK_LOOK_2026_11_21_OLD_DEFAULTS,
        );
        assert_eq!(untouched.get("darkThemePreset"), Some(&json!("black")));
    }
}
