//! What the Chat Box and Chat Transcript previews show for the saved settings, and how each part a
//! change shows or hides is moving. It works as the Sidebar page's does (sidebar_look/motion.rs):
//! each frame's parts are compared with the last ones drawn, so a change made on the page, from a
//! chat's own menus or with `ghostex settings set` moves the preview alike.
use super::super::super::super::store::SettingsValues;
use crate::fold_motion::bezier;
use ghostex_settings_catalog::new_chats_open_in;
use std::collections::HashMap;
use std::time::Duration;
use web_time::Instant;

/// How long a part that appears takes to grow in.
const GROW: Duration = Duration::from_millis(450);
/// How long the highlight around a part that just appeared lasts.
const GLOW: Duration = Duration::from_millis(1600);
/// How long a part that goes away stays outlined before it folds out.
const HOLD: Duration = Duration::from_millis(550);
/// How long it then takes to fold out.
const SHRINK: Duration = Duration::from_millis(400);
/// How long the line under the preview names a change.
const NAMED: Duration = Duration::from_millis(4000);

/// A part of either preview one of the two pages' settings shows, hides or changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Part {
    // The Chat Box page.
    /// The chat box as a whole; outlined while a row about its size is pointed at.
    Composer,
    TerminalButton,
    MaximizeButton,
    /// The card above the chat box when the folder left the chat's branch.
    BranchCard,
    /// The Chat Status Line under the chat box, while its extension is on.
    StatusLine,
    /// Cmd+Enter (Ctrl+Enter) sends, so the hint under the box reads that way.
    ModEnterSends,
    /// A message Tab queued, above the chat box.
    QueuedMessage,
    /// More than one line in the empty chat box.
    MinLines,
    /// Tab indents the line in the chat box.
    TabIndents,
    /// A numbered list carried on in the chat box.
    AutoList,
    /// Two Escapes interrupt, so the working line asks for Esc twice.
    TwoEscapes,
    // The Chat Transcript page.
    /// A transcript width of your own instead of Auto.
    CustomWidth,
    /// Every message starts at the left edge.
    LeftAligned,
    /// Your messages on a full-width strip.
    Band,
    AgentBubble,
    /// The name line above the agent's reply and "You" above yours.
    SenderNames,
    Compact,
    /// The code lines in a file edit.
    FileEditCode,
    /// The work between two replies folded into one line.
    QuietLine,
    /// New chats open in Summary: an older reply shut to one line.
    Summary,
    /// New chats open with every line open.
    Detailed,
    /// The running turn open instead of one line.
    ExpandLast,
    /// The running turn as one line that counts its time.
    Calm,
    VariedWord,
    /// Selected text copied as you select it.
    CopyOnSelect,
    /// Typing with text selected opens the Reply box.
    TypeToReply,
}

impl Part {
    /// What the line under the preview calls the part.
    pub(super) fn label(self) -> &'static str {
        match self {
            Part::Composer => "Chat box",
            Part::TerminalButton => "Terminal button",
            Part::MaximizeButton => "Maximize button",
            Part::BranchCard => "Branch changed card",
            Part::StatusLine => "Chat Status Line",
            Part::ModEnterSends => "Send with Cmd+Enter",
            Part::QueuedMessage => "Tab to queue",
            Part::MinLines => "Lines in the chat box",
            Part::TabIndents => "Tab indents",
            Part::AutoList => "Auto List",
            Part::TwoEscapes => "Two Escapes to interrupt",
            Part::CustomWidth => "Transcript width",
            Part::LeftAligned => "Left aligned",
            Part::Band => "Band",
            Part::AgentBubble => "Agent reply bubble",
            Part::SenderNames => "Who sent it",
            Part::Compact => "Compact spacing",
            Part::FileEditCode => "File edit preview",
            Part::QuietLine => "Quiet View",
            Part::Summary => "Summary",
            Part::Detailed => "Detailed view",
            Part::ExpandLast => "Last turn open",
            Part::Calm => "Calm Quiet View",
            Part::VariedWord => "Varied thinking words",
            Part::CopyOnSelect => "Copy on select",
            Part::TypeToReply => "Type to reply",
        }
    }
}

/// The parts a setting changes, lit in the preview while its row is pointed at.
pub(super) fn parts_of(key: &str) -> &'static [Part] {
    match key {
        "chatComposerTerminalButton" => &[Part::TerminalButton],
        "chatComposerMaximize" => &[Part::MaximizeButton],
        "chatComposerMatchesTranscriptWidth" => &[Part::Composer],
        "chatEnterSends" => &[Part::ModEnterSends],
        "sessionChatConfirmEscapeInterrupt" => &[Part::TwoEscapes],
        "chatTabQueues" => &[Part::QueuedMessage],
        "chatComposerMinLines" => &[Part::MinLines],
        "chatTabIndents" => &[Part::TabIndents],
        "chatAutoList" => &[Part::AutoList],
        "chatBranchChangedCard" => &[Part::BranchCard],
        "chatStatusLineFontSize" => &[Part::StatusLine],
        "sessionChatTranscriptWidthPercent" => &[Part::CustomWidth],
        "chatMessageLayout" => &[Part::LeftAligned],
        "chatUserMessageStyle" => &[Part::Band],
        "chatAgentReplyBubble" => &[Part::AgentBubble],
        "chatShowMessageSender" => &[Part::SenderNames],
        "chatMessageSpacing" => &[Part::Compact],
        "sessionChatFileEditPreviews" => &[Part::FileEditCode],
        "sessionChatDetailedView" => &[Part::Summary, Part::Detailed],
        "chatQuietViewChats" => &[Part::QuietLine],
        "chatQuietViewExpandLast" => &[Part::ExpandLast],
        "chatQuietViewCalm" => &[Part::Calm],
        "chatVariedWorkingWords" => &[Part::VariedWord],
        "chatCopyOnSelect" => &[Part::CopyOnSelect],
        "chatTypeToReply" => &[Part::TypeToReply],
        _ => &[],
    }
}

/// Every part and whether `values` show it; `status_line` is whether the Chat Status Line
/// extension is on.
pub(super) fn parts(values: &SettingsValues, status_line: bool) -> HashMap<Part, bool> {
    let on = |key: &str| values.bool(key);
    let opens_in =
        new_chats_open_in::from_setting(Some(&values.value(new_chats_open_in::SETTING_KEY)));
    let detailed = opens_in == new_chats_open_in::DETAILED;
    // Quiet View folds the work between replies; Detailed view opens every line of it.
    let quiet = on("chatQuietViewChats") && !detailed;
    let band = values.string("chatUserMessageStyle") == "band";
    [
        (Part::Composer, true),
        (Part::TerminalButton, on("chatComposerTerminalButton")),
        (Part::MaximizeButton, on("chatComposerMaximize")),
        (Part::BranchCard, on("chatBranchChangedCard")),
        (Part::StatusLine, status_line),
        (Part::ModEnterSends, !on("chatEnterSends")),
        (
            Part::QueuedMessage,
            on("chatTabQueues") && !on("chatTabIndents"),
        ),
        (Part::TabIndents, on("chatTabIndents")),
        (Part::MinLines, values.f64("chatComposerMinLines") > 1.0),
        (Part::AutoList, on("chatAutoList")),
        (Part::TwoEscapes, on("sessionChatConfirmEscapeInterrupt")),
        (
            Part::CustomWidth,
            on("sessionChatCustomTranscriptWidthEnabled"),
        ),
        // Band also left-aligns your messages.
        (
            Part::LeftAligned,
            values.string("chatMessageLayout") == "left" || band,
        ),
        (Part::Band, band),
        (Part::AgentBubble, on("chatAgentReplyBubble")),
        (Part::SenderNames, on("chatShowMessageSender")),
        (
            Part::Compact,
            values.string("chatMessageSpacing") == "compact",
        ),
        (Part::FileEditCode, on("sessionChatFileEditPreviews")),
        (Part::QuietLine, quiet),
        (Part::Summary, opens_in == new_chats_open_in::SUMMARY),
        (Part::Detailed, detailed),
        (
            Part::ExpandLast,
            (quiet || detailed) && on("chatQuietViewExpandLast"),
        ),
        (Part::Calm, quiet && on("chatQuietViewCalm")),
        (Part::VariedWord, on("chatVariedWorkingWords")),
        (Part::CopyOnSelect, on("chatCopyOnSelect")),
        (Part::TypeToReply, on("chatTypeToReply")),
    ]
    .into_iter()
    .collect()
}

/// How a part is drawn this frame.
#[derive(Clone, Copy)]
pub(super) struct Look {
    /// How much of its size it takes, 0 (gone) to 1.
    pub(super) size: f32,
    /// The strength of the highlight around a part that just appeared, 0 to 1.
    pub(super) glow: f32,
    /// Outlined as going away.
    pub(super) leaving: bool,
    /// Outlined because the row of a setting that changes it is pointed at.
    pub(super) lit: bool,
}

#[derive(Default)]
pub(crate) struct ChatLookMotion {
    /// What the last frame showed; `None` before the first.
    last: Option<HashMap<Part, bool>>,
    /// When each part last appeared (`true`) or went away.
    changes: HashMap<Part, (bool, Instant)>,
    /// The row the pointer is on, by its key; its parts are outlined in the preview.
    pub(super) lit: Option<&'static str>,
}

impl ChatLookMotion {
    /// Takes this frame's parts: a part that shows or hides since the last frame starts moving
    /// (`animate` false settles it at once).
    pub(super) fn observe(&mut self, now: &HashMap<Part, bool>, animate: bool) {
        if let Some(last) = &self.last {
            let at = Instant::now();
            for (part, shown) in now {
                if last.get(part) != Some(shown) {
                    if animate {
                        self.changes.insert(*part, (*shown, at));
                    } else {
                        self.changes.remove(part);
                    }
                }
            }
        }
        self.last = Some(now.clone());
    }

    /// How `part` is drawn now that the settings `show` it or not.
    pub(super) fn look(&self, part: Part, show: bool) -> Look {
        let lit = self.lit.is_some_and(|key| parts_of(key).contains(&part));
        let settled = Look {
            size: if show { 1.0 } else { 0.0 },
            glow: 0.0,
            leaving: false,
            lit,
        };
        let Some((appeared, at)) = self.changes.get(&part).copied() else {
            return settled;
        };
        if appeared != show {
            return settled;
        }
        let elapsed = at.elapsed();
        let fraction = |from: Duration, length: Duration| {
            (elapsed.saturating_sub(from).as_secs_f32() / length.as_secs_f32()).min(1.0)
        };
        if appeared {
            Look {
                size: bezier(fraction(Duration::ZERO, GROW), 0.22, 1.0, 0.36, 1.0),
                glow: 1.0 - fraction(Duration::ZERO, GLOW),
                leaving: false,
                lit,
            }
        } else if elapsed < HOLD + SHRINK {
            Look {
                size: 1.0 - bezier(fraction(HOLD, SHRINK), 0.22, 1.0, 0.36, 1.0),
                glow: 0.0,
                leaving: true,
                lit,
            }
        } else {
            settled
        }
    }

    /// The parts that changed in the last few seconds, newest first, and whether each now shows.
    pub(super) fn recent(&self) -> Vec<(Part, bool)> {
        let mut recent: Vec<(Part, bool, Instant)> = self
            .changes
            .iter()
            .filter(|(_, (_, at))| at.elapsed() < NAMED)
            .map(|(part, (shown, at))| (*part, *shown, *at))
            .collect();
        recent.sort_by(|a, b| b.2.cmp(&a.2));
        recent
            .into_iter()
            .map(|(part, shown, _)| (part, shown))
            .collect()
    }

    /// Whether anything still moves or a change is still named, so the page asks for a frame.
    pub(super) fn animating(&self) -> bool {
        let longest = GLOW.max(HOLD + SHRINK).max(NAMED);
        self.changes.values().any(|(_, at)| at.elapsed() < longest)
    }
}
