//! Experience: Chill, Regular and Advanced, named sets of existing settings that decide how many
//! buttons and details each area of Ghostex shows (Settings > Experience). Picking a preset writes
//! its settings, and picking one for the whole app also saves it as `experienceLevel` (Advanced
//! shows the Power User Flags, `crate::power_user_flags`). Each area shows the preset its settings match, and says
//! Custom when they match none; the Experience row itself selects a preset only while every area
//! matches it, and says Custom otherwise. The desktop, the web build, `ghostex settings` and the
//! Help files read these tables; the phone keeps a copy in `src/settings/experience.ts`.
//!
//! CDXC:Experience 2026-11-15 DECISION:
//! The user answered the presets page (issue #618, Q3280 to Q3289). Q3284 one global choice plus a choice per area: "if i change settings below then it should not select any of the 3 main preset selections and should say "Custom" next to them". Q3285 picking a preset writes the settings and an area that no longer matches says Custom. Q3287 existing users: nothing moves, each area shows the preset its settings match. Q3288 no new syncing: each device keeps its settings. Q3289 the first areas are the chat box, the chat and the sessions list. Q3283, of the sessions list: "don't show number of files changed in advanced. i dont like that. make advanced match exactly my settings that i have set now basically for the stuff these presets touch", so every area's Advanced is the values the user's own computer had on 2026-11-15 (all chat box controls shown; Quiet View for coordinators and chats with the last turn open, no file edit previews, Normal view; the Sidebar's Detailed preset, which shows no changed-file count).
//! SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/general/experience.rs (the page), apps/mobile/app/src/settings/experience.ts (the phone's copy and its page), packages/settings-catalog/src/data/presets.rs (`SIDEBAR_SETTINGS_PRESETS`, the sessions list's three).

use crate::json::{ToJson, J};
use serde_json::Value;

/// The three presets, calmest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    Chill,
    Regular,
    Advanced,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Chill, Preset::Regular, Preset::Advanced];

    pub fn id(self) -> &'static str {
        match self {
            Preset::Chill => "chill",
            Preset::Regular => "regular",
            Preset::Advanced => "advanced",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Preset::Chill => "Chill",
            Preset::Regular => "Regular",
            Preset::Advanced => "Advanced",
        }
    }

    /// What the preset is for, as the first-run card and the Experience page say it.
    ///
    /// CDXC:Experience 2026-12-02 DECISION:
    /// User picked the new card copy on the Live page (Q5662 to Q5665): Chill, Regular and Advanced
    /// describe the chat box, chat, sidebar and (for Advanced) Settings Power User Flags, without
    /// mentioning the Terminal button since it only shows in terminal-based mode and is no longer
    /// recommended or the default. Supersedes the 2026-11-24 card copy while keeping the preset
    /// setting tables unchanged.
    pub fn description(self) -> &'static str {
        match self {
            Preset::Chill => "Minimal chat box in Auto mode, one-line status while agents work, and a clean sidebar with names only.",
            Preset::Regular => "Balanced default: mode picker and Maximize in the chat box, live tool calls, and full sidebar icons without extra clutter.",
            Preset::Advanced => "Full control: everything in Regular, plus last-active times on sessions and all Power User Flags in Settings.",
        }
    }

    pub fn from_id(id: &str) -> Option<Preset> {
        Preset::ALL.into_iter().find(|preset| preset.id() == id)
    }
}

/// The preset a new user starts on: the first-run card preselects it (Q3286 A).
pub const FIRST_RUN_PRESET: Preset = Preset::Regular;

/// The chat box's mode picker (the mode pill on the computer, the glyph in the phone's model pill).
pub const COMPOSER_MODE_PICKER_KEY: &str = "chatComposerModePicker";
/// The terminal button in the chat box's row; off, Terminal View is a row in the ••• menu.
pub const COMPOSER_TERMINAL_BUTTON_KEY: &str = "chatComposerTerminalButton";
/// The context ring (how full the agent's context is) in the chat box's row.
pub const COMPOSER_CONTEXT_RING_KEY: &str = "chatComposerContextRing";
/// The computer's Maximize button over the chat box.
pub const COMPOSER_MAXIMIZE_KEY: &str = "chatComposerMaximize";
/// Chill's Quiet View: the newest turn stays one line with its time, and lines name only reports.
pub const QUIET_VIEW_CALM_KEY: &str = "chatQuietViewCalm";

/// One switch an area's presets set, as the Experience page names it: `label` is what the switch
/// shows when on, which is when the setting holds `shown_when` (the sessions list's `hide…` keys
/// show their part while false).
#[derive(Clone, Copy, Debug)]
pub struct Control {
    pub key: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub shown_when: bool,
}

impl Control {
    /// Whether the part shows for the setting's `value`.
    pub fn shown(&self, value: &Value) -> bool {
        value.as_bool() == Some(self.shown_when)
    }

    /// The setting's value that shows (`true`) or hides (`false`) the part.
    pub fn value_for(&self, shown: bool) -> Value {
        Value::Bool(if shown {
            self.shown_when
        } else {
            !self.shown_when
        })
    }
}

/// One area of the app and the settings each preset gives it.
#[derive(Clone, Copy, Debug)]
pub struct Area {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    /// Chill, Regular, Advanced, in that order; every preset names the same keys.
    pub presets: [&'static [(&'static str, J)]; 3],
    /// What each preset shows, in plain words (Chill, Regular, Advanced).
    pub words: [&'static str; 3],
    /// What the area always shows, whatever its preset.
    pub always: &'static [&'static str],
    /// The switches its presets set, in the order the page lists them (every key of `presets`).
    pub controls: &'static [Control],
}

impl Area {
    pub fn settings(&self, preset: Preset) -> &'static [(&'static str, J)] {
        self.presets[preset as usize]
    }

    /// The keys the area's presets set.
    pub fn keys(&self) -> impl Iterator<Item = &'static str> {
        self.presets[0].iter().map(|(key, _)| *key)
    }
}

/// CDXC:Experience 2026-11-15 DECISION:
/// Q3281 A, Chill's chat box keeps the model name (and kept the paperclip, until 2026-12-22 moved attaching into ••• everywhere: CDXC:SessionChat in apps/desktop/src/app/native_chat/toolbar.rs); and "we have to keep effort shown please always, and when mode is hidden in chill just always keep it on auto or bypass permissions based on the setting on that machine basically", so no preset hides the effort. With the mode picker off a new chat follows the computer's permission level (CDXC:Permissions 2026-12-06 in server/src/agents/permission_level.rs, which replaced the Auto-or-Bypass part of this rule). Q3282 A, off Advanced the terminal button leaves the row for a Terminal View row in •••. From the page's table: Regular also drops the context ring, and Chill drops the mode and the computer's Maximize.
const CHAT_BOX: Area = Area {
    id: "chatBox",
    label: "Chat box",
    description: "Chill: the field, the model, the effort, •••, the mic and Send. Regular adds the mode and Maximize chat box. Advanced adds the terminal button and the context ring (on the phone).",
    words: [
        "Just the field, the model, the effort, •••, the mic and Send. Sessions run in Auto.",
        "Adds the mode picker and Maximize chat box. The terminal stays in •••.",
        "Adds the terminal button and the context ring (on the phone).",
    ],
    always: &["Field", "Model", "Effort", "•••", "Attach", "Mic", "Send"],
    controls: &[
        Control { key: COMPOSER_MODE_PICKER_KEY, label: "Mode picker", hint: "Off, new chats follow the permission level in Settings > Permissions.", shown_when: true },
        Control { key: COMPOSER_MAXIMIZE_KEY, label: "Maximize chat box", hint: "The button that makes the chat box fill the chat.", shown_when: true },
        Control { key: COMPOSER_TERMINAL_BUTTON_KEY, label: "Terminal button", hint: "Off, Terminal View is in the ••• menu.", shown_when: true },
        Control { key: COMPOSER_CONTEXT_RING_KEY, label: "Context ring", hint: "On the phone. Off, it stays in ••• › More. On the computer the Session Details button at the top shows it.", shown_when: true },
    ],
    presets: [
        &[
            (COMPOSER_MODE_PICKER_KEY, J::Bool(false)),
            (COMPOSER_TERMINAL_BUTTON_KEY, J::Bool(false)),
            (COMPOSER_CONTEXT_RING_KEY, J::Bool(false)),
            (COMPOSER_MAXIMIZE_KEY, J::Bool(false)),
        ],
        &[
            (COMPOSER_MODE_PICKER_KEY, J::Bool(true)),
            (COMPOSER_TERMINAL_BUTTON_KEY, J::Bool(false)),
            (COMPOSER_CONTEXT_RING_KEY, J::Bool(false)),
            (COMPOSER_MAXIMIZE_KEY, J::Bool(true)),
        ],
        &[
            (COMPOSER_MODE_PICKER_KEY, J::Bool(true)),
            (COMPOSER_TERMINAL_BUTTON_KEY, J::Bool(true)),
            (COMPOSER_CONTEXT_RING_KEY, J::Bool(true)),
            (COMPOSER_MAXIMIZE_KEY, J::Bool(true)),
        ],
    ],
};

/// CDXC:Experience 2026-11-15 DECISION:
/// Q3280 B, Chill folds Quiet View further: the newest turn stays one line ("Working · 1m 12s") and lines name only reports; nothing changes for Regular or Advanced. Regular is today's defaults and Advanced the user's own values, which are the same here, so a chat set either way shows the preset the rest of Experience is on.
const CHAT: Area = Area {
    id: "chat",
    label: "Chat",
    description: "Chill: Quiet View keeps the running turn as one line and names only reports. Regular and Advanced: Quiet View with the last turn open.",
    words: [
        "Quiet View, and the running turn is one line: Working · 1m 12s. Lines name only reports.",
        "Quiet View with the newest turn open, so you see its tool calls.",
        "The same as Regular for now.",
    ],
    always: &["Your messages", "Replies"],
    controls: &[
        Control { key: "chatQuietViewExpandLast", label: "Newest turn open", hint: "The work after the newest reply stays open instead of one line.", shown_when: true },
        Control { key: QUIET_VIEW_CALM_KEY, label: "Calm Quiet View", hint: "The running turn is one line with its time, and lines name only reports.", shown_when: true },
        Control { key: "chatQuietViewCoordinators", label: "Quiet View for coordinators", hint: "The work between two replies folds into one line.", shown_when: true },
        Control { key: "chatQuietViewChats", label: "Quiet View for other chats", hint: "The same for every other chat. The preview above is a coordinator.", shown_when: true },
        Control { key: "sessionChatDetailedView", label: "Detailed view", hint: "New chats open with every folded line open.", shown_when: true },
        Control { key: "sessionChatFileEditPreviews", label: "File edit previews", hint: "The first seven code lines of each file edit.", shown_when: true },
    ],
    presets: [
        &[
            ("chatQuietViewCoordinators", J::Bool(true)),
            ("chatQuietViewChats", J::Bool(true)),
            ("chatQuietViewExpandLast", J::Bool(false)),
            (QUIET_VIEW_CALM_KEY, J::Bool(true)),
            ("sessionChatDetailedView", J::Bool(false)),
            ("sessionChatFileEditPreviews", J::Bool(false)),
        ],
        &[
            ("chatQuietViewCoordinators", J::Bool(true)),
            ("chatQuietViewChats", J::Bool(true)),
            ("chatQuietViewExpandLast", J::Bool(true)),
            (QUIET_VIEW_CALM_KEY, J::Bool(false)),
            ("sessionChatDetailedView", J::Bool(false)),
            ("sessionChatFileEditPreviews", J::Bool(false)),
        ],
        &[
            ("chatQuietViewCoordinators", J::Bool(true)),
            ("chatQuietViewChats", J::Bool(true)),
            ("chatQuietViewExpandLast", J::Bool(true)),
            (QUIET_VIEW_CALM_KEY, J::Bool(false)),
            ("sessionChatDetailedView", J::Bool(false)),
            ("sessionChatFileEditPreviews", J::Bool(false)),
        ],
    ],
};

/// CDXC:Experience 2026-11-15 DECISION:
/// Q3283 A, the sessions list reuses the Sidebar's presets: Chill is Minimal, Regular is Recommended, Advanced is Detailed (which shows no changed-file count). The Sidebar's own Preset row keeps its four, Codex included.
const SESSIONS_LIST: Area = Area {
    id: "sessionsList",
    label: "Sessions list",
    description:
        "Chill is the Sidebar's Minimal preset, Regular its Recommended and Advanced its Detailed.",
    words: [
        "Names only. Agent icons show when you point at a row. No times, no +/− counts.",
        "Adds project icons, agent icons and +/− counts.",
        "Adds last active times.",
    ],
    always: &["Session names", "Computer"],
    controls: &[
        Control {
            key: "showProjectIcons",
            label: "Project icons",
            hint: "Project artwork beside each project's name.",
            shown_when: true,
        },
        Control {
            key: "hideSessionAgentIconUntilHover",
            label: "Agent icons",
            hint: "Off, they show when you point at a row.",
            shown_when: false,
        },
        Control {
            key: "hideProjectHeaderDiffStats",
            label: "Project +/− counts",
            hint: "Lines added and removed beside each project.",
            shown_when: false,
        },
        Control {
            key: "hideLastActiveTimeOnSessionCards",
            label: "Last active time",
            hint: "How long ago each session was active.",
            shown_when: false,
        },
        Control {
            key: "showProjectEditorDiffFileCount",
            label: "Changed-file count",
            hint: "Off in all three levels.",
            shown_when: true,
        },
    ],
    presets: [
        &[
            ("showProjectIcons", J::Bool(false)),
            ("hideSessionAgentIconUntilHover", J::Bool(true)),
            ("hideLastActiveTimeOnSessionCards", J::Bool(true)),
            ("hideProjectHeaderDiffStats", J::Bool(true)),
            ("showProjectEditorDiffFileCount", J::Bool(false)),
        ],
        &[
            ("showProjectIcons", J::Bool(true)),
            ("hideSessionAgentIconUntilHover", J::Bool(false)),
            ("hideLastActiveTimeOnSessionCards", J::Bool(true)),
            ("hideProjectHeaderDiffStats", J::Bool(false)),
            ("showProjectEditorDiffFileCount", J::Bool(false)),
        ],
        &[
            ("showProjectIcons", J::Bool(true)),
            ("hideSessionAgentIconUntilHover", J::Bool(false)),
            ("hideLastActiveTimeOnSessionCards", J::Bool(false)),
            ("hideProjectHeaderDiffStats", J::Bool(false)),
            ("showProjectEditorDiffFileCount", J::Bool(false)),
        ],
    ],
};

/// The areas Experience covers so far (Q3289), in the order the page lists them.
pub const AREAS: [Area; 3] = [CHAT_BOX, CHAT, SESSIONS_LIST];

pub fn area(id: &str) -> Option<&'static Area> {
    AREAS.iter().find(|area| area.id == id)
}

/// The presets whose every setting `value` (a key's current value, its default when unsaved)
/// matches. Regular and Advanced give the chat the same settings, so a chat can match both.
pub fn area_matches(area: &Area, value: &dyn Fn(&str) -> Value) -> Vec<Preset> {
    Preset::ALL
        .into_iter()
        .filter(|preset| {
            area.settings(*preset)
                .iter()
                .all(|(key, wanted)| wanted.to_json().to_value() == value(key))
        })
        .collect()
}

/// The preset every area matches, which the Experience row selects; `None` is Custom.
pub fn overall(value: &dyn Fn(&str) -> Value) -> Option<Preset> {
    let matches: Vec<Vec<Preset>> = AREAS.iter().map(|area| area_matches(area, value)).collect();
    Preset::ALL
        .into_iter()
        .find(|preset| matches.iter().all(|area| area.contains(preset)))
}

/// What the computer and the web say when a hotkey asks for the switch Regular does not offer
/// (`offers_switch_to_terminal_based`).
pub const SWITCH_NOT_OFFERED_TITLE: &str = "Regular keeps chats Native";
pub const SWITCH_NOT_OFFERED_DETAIL: &str =
    "To switch to Terminal-based, pick Chill or Advanced in Settings > Experience.";

/// Whether a Native chat offers Switch to Terminal-based, read from a settings file's saved keys
/// (`settings`; a key it does not hold reads as its default). Off only while the whole of
/// Experience is on Regular, as the Experience row shows it.
///
/// CDXC:Experience 2026-12-03 DECISION:
/// User: "when user picks "Regular" experience please don't show this [Switch to Terminal-based] just show switching from terminal based to native, not other way around". On Regular a Native chat offers no way to Terminal-based (its ••• row, its chat box button, the cards' Terminal view buttons, the toggle hotkey); Switch to Native stays. Chill and Advanced keep both. The phone reads its own Experience the same way (apps/mobile/app src/settings/experience.ts `composerRowSettings`).
/// SEE-ALSO: packages/gx-chat-core/src/extras/native_switch.rs (`switch_to_terminal_based_hidden`), apps/desktop/src/app/session_chat/drafts_and_attachments.rs (the host gate).
pub fn offers_switch_to_terminal_based(settings: &serde_json::Map<String, Value>) -> bool {
    overall(&|key: &str| {
        settings
            .get(key)
            .cloned()
            .or_else(|| crate::default_value(key).map(|value| value.to_json().to_value()))
            .unwrap_or(Value::Null)
    }) != Some(Preset::Regular)
}

/// The preset an area's row selects; `None` is Custom. An area that matches several presets shows
/// the one the whole of Experience is on, else the one most other areas match, else the calmest.
pub fn shown(area: &Area, value: &dyn Fn(&str) -> Value) -> Option<Preset> {
    let matches = area_matches(area, value);
    if matches.len() <= 1 {
        return matches.first().copied();
    }
    if let Some(preset) = overall(value).filter(|preset| matches.contains(preset)) {
        return Some(preset);
    }
    let votes = |preset: &Preset| {
        AREAS
            .iter()
            .filter(|other| other.id != area.id)
            .filter(|other| area_matches(other, value) == vec![*preset])
            .count()
    };
    let most = matches.iter().map(votes).max().unwrap_or(0);
    matches.into_iter().find(|preset| votes(preset) == most)
}

/// The settings picking `preset` for `area` writes.
pub fn writes(area: &Area, preset: Preset) -> Vec<(&'static str, Value)> {
    area.settings(preset)
        .iter()
        .map(|(key, value)| (*key, value.to_json().to_value()))
        .collect()
}

/// The level to save after a pick on the Experience page (a level card, an area's level or one of
/// its Custom switches) leaves the settings at `value`: the preset every area then matches, or
/// `None` (Custom), which keeps the saved level.
pub fn level_after_pick(value: &dyn Fn(&str) -> Value) -> Option<(&'static str, Value)> {
    overall(value).map(|preset| {
        (
            crate::power_user_flags::LEVEL_KEY,
            Value::String(preset.id().to_string()),
        )
    })
}

/// The settings picking `preset` for the whole of Experience writes: every area's, and the level
/// itself (`power_user_flags::LEVEL_KEY`).
///
/// CDXC:Settings 2026-12-05 DECISION:
/// Experience remembers the level picked for the whole app: Advanced shows every page's Power User
/// Flags, and Chill or Regular hides them again (`crate::power_user_flags` has the user's words).
/// The user saw the flags while Experience said Chill, because picking a level one area at a time
/// left the saved level as it was. User, Q564: "A. Fix both": a pick on the Experience page that
/// leaves all three areas on one preset saves that preset as the level too (`level_after_pick`),
/// so the cards and the flags agree. Supersedes the 2026-11-27 rule that a pick for one area never
/// changes the level.
pub fn writes_all(preset: Preset) -> Vec<(&'static str, Value)> {
    AREAS
        .iter()
        .flat_map(|area| writes(area, preset))
        .chain(std::iter::once((
            crate::power_user_flags::LEVEL_KEY,
            Value::String(preset.id().to_string()),
        )))
        .collect()
}
