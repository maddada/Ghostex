//! What the effort slider says about Claude's effort levels, on every client: the words are the
//! core's, each renderer only draws them.
//!
//! CDXC:ModelPicker 2026-12-22 DECISION:
//! User: "please we need to show max and ultracode here in ghostex like claude code does", with pictures of Claude Code's own list. Claude's levels carry its guidance: a line on top about what higher effort costs, "Recommended" beside High, a note behind an ⓘ on Max, and Ultracode under a hairline with its description. Only Claude Code's levels; other agents' lists stay as they were. Since the levels stand on a slider (2026-12-30) what a level says is in its tooltip and Ultracode stands a little apart at the end; the line on top shows only over a list of levels, no longer in the ⓘ (Q3810, native_modal_kit/icons_and_keys.rs).
//! SEE-ALSO: apps/desktop/src/app/window/native_modal_kit/effort_slider.rs, apps/mobile/app/src/chat/native/composer/effortSteps.ts.

use serde::{Deserialize, Serialize};

use crate::menus::orchestrator_effort::{orchestrator_may_use, UNAVAILABLE_TEXT};

/// The line above Claude's levels.
const CLAUDE_INTRO: &str =
    "Higher effort is more thorough, but slower and uses your limits faster.";

/// What one level's row says beside its name. Every key is absent on a level with nothing to say.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffortGuide {
    /// A small tag beside the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<String>,
    /// A note behind an ⓘ beside the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<String>,
    /// A muted line under the name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Drawn apart from the levels above it, under a hairline.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub set_apart: bool,
    /// Why this chat can't use the level: the row is dimmed, can't be picked, and says this on
    /// hover (on the phone, on a tap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

impl EffortGuide {
    /// Dims `effort` in a coordinator's chat when a coordinator can't run on it. The reason takes
    /// the place of the ⓘ's note, so the row has one hover text.
    pub(crate) fn for_coordinator(&mut self, effort: &str) {
        if !orchestrator_may_use(effort) {
            self.info = None;
            self.unavailable = Some(UNAVAILABLE_TEXT.to_string());
        }
    }
}

/// The line above `agent`'s levels, when Ghostex has one.
pub fn effort_intro(agent: &str) -> Option<String> {
    (agent == "claude").then(|| CLAUDE_INTRO.to_string())
}

/// What `agent`'s level `effort` says beside its name.
pub fn effort_guide(agent: &str, effort: &str) -> EffortGuide {
    if agent != "claude" {
        return EffortGuide::default();
    }
    match effort {
        "high" => EffortGuide {
            badge: Some("Recommended".to_string()),
            ..EffortGuide::default()
        },
        "max" => EffortGuide {
            info: Some(
                "Can use a lot of tokens, take long to answer and reach your limits. Use it sparingly, for the hardest tasks."
                    .to_string(),
            ),
            ..EffortGuide::default()
        },
        "ultracode" => EffortGuide {
            description: Some(
                "Big coding tasks. Claude plans and runs the workflow.".to_string(),
            ),
            set_apart: true,
            ..EffortGuide::default()
        },
        _ => EffortGuide::default(),
    }
}
