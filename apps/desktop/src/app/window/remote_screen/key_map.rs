//! What this computer's own modifier keys are on a computer viewed from it (Settings > Devices >
//! Remote screen > Keys, and Change keys… in the viewer's Keys menu).
//!
//! CDXC:RemoteScreen 2026-12-27 DECISION: User: "when im using remote screen control from my mac
//! onto linux machine please map my cmd -> ctrl on that machine and ctrl -> super and option ->
//! alt (allow people to change these mappings in ui pls if possible in settings, should be
//! changeable in a pop up not in main settings ...) ... same everything for windows too ... do same
//! for all other os combinations like win control mac etc". On the page that asked: one computer
//! at a time in the pop-up, the same rule in a terminal as everywhere else, and only a Mac's left
//! Option is Alt while the right one types its characters.
//!
//! The choices belong to the computer the keyboard is on, one set for each kind of computer
//! viewed. They are saved under both names, so a settings file that reaches another kind of
//! computer changes nothing there.
//! SEE-ALSO: `keyMap` in the vendored page's web/src/client/keyboard.ts (macOS and Windows),
//! `plainLeftOption` in native/macos/GpuiRemoteScreenWebView.m, native_viewer.rs (Linux).

use std::sync::{LazyLock, Mutex};

use serde_json::{Map, Value, json};

use crate::shared_settings::SharedSidebarSettingsSnapshot;

pub(crate) const SETTING: &str = "remoteScreenKeys";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum System {
    Linux,
    Windows,
    Mac,
}

/// The systems a computer can be viewed on, in the pop-up's order.
pub(crate) const SYSTEMS: [System; 3] = [System::Linux, System::Windows, System::Mac];

impl System {
    pub(crate) const HERE: Self = if cfg!(target_os = "macos") {
        Self::Mac
    } else if cfg!(target_os = "windows") {
        Self::Windows
    } else {
        Self::Linux
    };

    /// By the name the viewed computer gives itself.
    pub(crate) fn named(os: &str) -> Self {
        match os {
            "macos" => Self::Mac,
            "windows" => Self::Windows,
            _ => Self::Linux,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Linux => "linux",
            Self::Windows => "windows",
            Self::Mac => "macos",
        }
    }
}

/// A modifier key by its place in X's names: `Super` is Command on a Mac and the Windows key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Modifier {
    Super,
    Control,
    Alt,
}

pub(crate) const MODIFIERS: [Modifier; 3] = [Modifier::Super, Modifier::Control, Modifier::Alt];

impl Modifier {
    fn key(self) -> &'static str {
        match self {
            Self::Super => "super",
            Self::Control => "control",
            Self::Alt => "alt",
        }
    }

    /// The keysym of this modifier's left or right key.
    #[cfg(target_os = "linux")]
    pub(super) fn keysym(self, right: bool) -> u32 {
        let left = match self {
            Self::Control => 0xffe3,
            Self::Alt => 0xffe9,
            Self::Super => 0xffeb,
        };
        left + u32::from(right)
    }
}

/// What each of this computer's modifiers is there, in the order of [`MODIFIERS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct KeyMap([Modifier; 3]);

impl KeyMap {
    /// The key next to the space bar runs shortcuts on a Mac and Ctrl does elsewhere, so between
    /// the two those trade places.
    pub(crate) fn standard(viewed: System) -> Self {
        if (System::HERE == System::Mac) == (viewed == System::Mac) {
            Self([Modifier::Super, Modifier::Control, Modifier::Alt])
        } else {
            Self([Modifier::Control, Modifier::Super, Modifier::Alt])
        }
    }

    pub(crate) fn sent(self, own: Modifier) -> Modifier {
        self.0[own as usize]
    }

    pub(crate) fn with(mut self, own: Modifier, sent: Modifier) -> Self {
        self.0[own as usize] = sent;
        self
    }

    /// The person's choices for this kind of computer, over the standard ones.
    pub(crate) fn saved(setting: Option<&Value>, viewed: System) -> Self {
        let mut map = Self::standard(viewed);
        let Some(chosen) = setting.and_then(|all| all.get(pair(viewed))) else {
            return map;
        };
        for own in MODIFIERS {
            let sent = chosen.get(own.key()).and_then(Value::as_str);
            if let Some(sent) = MODIFIERS.into_iter().find(|key| Some(key.key()) == sent) {
                map = map.with(own, sent);
            }
        }
        map
    }

    /// The whole setting with these choices in it. The standard ones are not kept, so they can
    /// follow a later Ghostex.
    pub(crate) fn save(self, setting: Option<&Value>, viewed: System) -> Value {
        let mut all = setting
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        if self == Self::standard(viewed) {
            all.remove(&pair(viewed));
        } else {
            let chosen: Map<String, Value> = MODIFIERS
                .into_iter()
                .map(|own| (own.key().to_string(), json!(self.sent(own).key())))
                .collect();
            all.insert(pair(viewed), Value::Object(chosen));
        }
        Value::Object(all)
    }

    /// The viewer page's command. A computer with an older page ignores it and keeps the keys it
    /// had.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn for_page(self) -> Value {
        json!({
            "t": "keyMap",
            "meta": self.sent(Modifier::Super).key(),
            "control": self.sent(Modifier::Control).key(),
            "alt": self.sent(Modifier::Alt).key(),
        })
    }
}

/// `macos>linux`: the kind of computer typed on, and the kind viewed.
fn pair(viewed: System) -> String {
    format!("{}>{}", System::HERE.key(), viewed.key())
}

static SAVED: LazyLock<Mutex<Option<Value>>> = LazyLock::new(Mutex::default);

/// Takes the choices from the saved settings, and says whether they changed.
pub(super) fn read(settings: &SharedSidebarSettingsSnapshot) -> bool {
    let next = settings.object().get(SETTING).cloned();
    let mut saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *saved != next;
    *saved = next;
    changed
}

/// What this computer's keys are on a computer of this kind now.
pub(super) fn current(viewed: System) -> KeyMap {
    let saved = SAVED.lock().unwrap_or_else(|e| e.into_inner());
    KeyMap::saved(saved.as_ref(), viewed)
}
