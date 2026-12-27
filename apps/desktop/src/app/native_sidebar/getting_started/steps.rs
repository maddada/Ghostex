//! The nine steps of Getting started: what each says, and what a press on it opens. gxserver
//! counts them (server/src/achievements/), under the same ids.

use gpui::Image;
use std::sync::Arc;

/// What pressing a step opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Opens {
    Coordinator,
    /// The coordinator's chat with these words typed, for the user to send. Without a coordinator
    /// it starts one first.
    Ask(&'static str),
    Inbox,
    CloudMachines,
}

pub(super) struct Step {
    pub(super) id: &'static str,
    pub(super) label: &'static str,
    /// The badge it earns.
    pub(super) badge: &'static str,
    pub(super) hint: &'static str,
    pub(super) opens: Opens,
    earned: &'static [u8],
    locked: &'static [u8],
}

impl Step {
    pub(super) fn picture(&self, earned: bool) -> Arc<Image> {
        let bytes = if earned { self.earned } else { self.locked };
        Arc::new(Image::from_bytes(gpui::ImageFormat::Svg, bytes.to_vec()))
    }
}

macro_rules! step {
    ($id:literal, $label:literal, $badge:literal, $hint:literal, $opens:expr) => {
        Step {
            id: $id,
            label: $label,
            badge: $badge,
            hint: $hint,
            opens: $opens,
            earned: include_bytes!(concat!("../../../../assets/achievements/", $id, "-24.svg")),
            locked: include_bytes!(concat!(
                "../../../../assets/achievements/",
                $id,
                "-24-locked.svg"
            )),
        }
    };
}

/// How many of [`STEPS`] are Getting started; the rest are Going further.
pub(super) const FIRST_STEPS: usize = 6;

pub(super) static STEPS: [Step; 9] = [
    step!(
        "captain-on-deck",
        "Start a coordinator",
        "Captain on Deck",
        "A coordinator hands the work to other agents. You only talk to it.",
        Opens::Coordinator
    ),
    step!(
        "show-me",
        "Ask it for a Live page",
        "Show Me",
        "A Live page shows you things you can look at and answer.",
        Opens::Ask(
            "Make me a Live page that shows where this project stands and what is left to do."
        )
    ),
    step!(
        "first-look",
        "Open it from your Inbox",
        "First Look",
        "New pages wait for you in the Inbox.",
        Opens::Inbox
    ),
    step!(
        "talking-back",
        "Reply on a Live page",
        "Talking Back",
        "Answer a question on the page or write a note, then send it.",
        Opens::Inbox
    ),
    step!(
        "second-draft",
        "Ask for changes on it",
        "Second Draft",
        "Say on the page what should be different.",
        Opens::Inbox
    ),
    step!(
        "for-your-eyes",
        "Get your first review",
        "For Your Eyes",
        "Finished work that needs your check comes to the Inbox.",
        Opens::Inbox
    ),
    step!(
        "full-crew",
        "Run 10 worker threads",
        "Full Crew",
        "They count all together, not at once.",
        Opens::Ask("Split the next piece of work over a few worker threads.")
    ),
    step!(
        "head-in-the-clouds",
        "Use a cloud machine",
        "Head in the Clouds",
        "A rented computer for heavy work. It costs money at the provider you choose.",
        Opens::CloudMachines
    ),
    step!(
        "mixed-crew",
        "Mix two agent makers",
        "Mixed Crew",
        "For example, Codex checks what Claude wrote.",
        Opens::Ask("Let an agent from another maker check the last piece of work.")
    ),
];
