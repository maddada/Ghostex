//! The switch on an Autopilot row (transcript/autopilot_runs.rs): "Turn off" with its menu, or
//! "Turn on" once Autopilot is off for this chat.
//!
//! CDXC:Autopilot 2026-12-26 DECISION:
//! User: "I want it to be 'Turn off,' and when you click on it, it says 'This chat' or 'Always,' okay? Also, we need to add 'Configure' under there, under a separator line. There is a dropdown that says these three, please." This chat takes this session out of Autopilot, as its pill does. Always turns off Autopilot's own switch, the one in Settings > Autopilot, for every chat on this chat's computer. Configure opens Settings > Autopilot.
//!
//! CDXC:Autopilot 2026-12-26 WHY: With Autopilot off everywhere no chat but a coordinator's has the pill (autopilot.rs), so the row's own button is what turns it on again where it was turned off.

use serde_json::{json, Value};

use crate::extras::autopilot::{flag, OPEN_SETTINGS_COMMAND};
use crate::state::ChatState;

/// The core command of the button and its menu: `everywhere` for Autopilot's own switch instead of
/// this chat's, and `on`.
pub const SET_COMMAND: &str = "setAutopilot";

/// What the rows of this chat offer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Switch {
    /// gxserver has not said.
    #[default]
    Unknown,
    /// It looks after this chat.
    On,
    /// On, but not for this chat.
    OffHere,
    OffEverywhere,
}

fn set(everywhere: bool, on: bool) -> Value {
    json!({ "type": SET_COMMAND, "everywhere": everywhere, "on": on })
}

impl Switch {
    pub fn of(state: &ChatState) -> Self {
        match (flag(state, "on"), flag(state, "covered")) {
            (None, _) => Self::Unknown,
            (Some(false), _) => Self::OffEverywhere,
            (Some(true), Some(true)) => Self::On,
            (Some(true), _) => Self::OffHere,
        }
    }

    /// `{ label, command }`; "Turn off" has no command of its own, it opens [`Switch::menu`].
    pub fn button(self) -> Value {
        match self {
            Self::Unknown => Value::Null,
            Self::On => json!({ "label": "Turn off", "command": null }),
            Self::OffHere => json!({ "label": "Turn on", "command": set(false, true) }),
            Self::OffEverywhere => json!({ "label": "Turn on", "command": set(true, true) }),
        }
    }

    /// The menu's heading where no button names it: a right click, a hold on the phone.
    pub fn menu_title(self) -> &'static str {
        match self {
            Self::On => "Turn off Autopilot",
            _ => "Autopilot",
        }
    }

    pub fn menu(self) -> Value {
        let configure = json!({
            "label": "Configure",
            "icon": "settings",
            "command": { "type": OPEN_SETTINGS_COMMAND },
        });
        let line = json!({ "separator": true });
        match self {
            Self::Unknown => json!([configure]),
            Self::On => json!([
                { "label": "This chat", "icon": "message", "command": set(false, false) },
                { "label": "Always", "icon": "plane", "command": set(true, false) },
                line,
                configure,
            ]),
            Self::OffHere | Self::OffEverywhere => json!([
                { "label": "Turn on", "icon": "plane", "command": self.button()["command"] },
                line,
                configure,
            ]),
        }
    }
}
