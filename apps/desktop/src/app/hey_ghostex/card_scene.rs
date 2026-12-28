//! What the card shows for where the talk is. The card keeps the last one while it closes, when
//! there is no talk any more.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ghostex_hey_ghostex::words::{self, Ending, Target};
use gpui::RenderImage;

use super::chats::{Look, Mark as ChatMark};
use super::drawing::Tool;
use super::state::{Picked, Stage, Talk, Why};
use crate::GhostexGpuiApp;
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::ComputerGlyph;

/// On the left of the bottom row.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Mark {
    /// Bars that follow the voice.
    Voice,
    /// The same on a card to type in, where a click ends it.
    Talks,
    /// A button that turns the microphone on.
    Microphone,
    /// The seconds until the message goes out.
    Countdown,
    Ghostex,
    /// The icon is beside the words already.
    Nothing,
    Sent,
    Failed,
}

#[derive(Clone)]
pub(super) enum Title {
    /// One quiet line.
    Hint(String),
    Chat {
        name: String,
        /// Its project, or what it leads.
        place: String,
        mark: Option<ChatMark>,
        computer: Option<ComputerGlyph>,
    },
    /// Which chat isn't known yet.
    Finding,
    Note {
        title: String,
        detail: String,
    },
}

impl PartialEq for Title {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Hint(one), Self::Hint(other)) => one == other,
            (Self::Chat { name: one, .. }, Self::Chat { name: other, .. }) => one == other,
            (Self::Finding, Self::Finding) => true,
            (
                Self::Note { title, detail },
                Self::Note {
                    title: other,
                    detail: more,
                },
            ) => title == other && detail == more,
            _ => false,
        }
    }
}

/// The quieter button beside the main one.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Beside {
    /// Cleans the screen for another picture.
    NextPicture,
    Change,
    AnotherChat,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Main {
    Send,
    SendNow,
    PickNow,
    SendIt,
    TryAgain,
}

impl Main {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Send => "Send",
            Self::SendNow => "Send now",
            Self::PickNow => "Pick now",
            Self::SendIt => "Send it",
            Self::TryAgain => "Try again",
        }
    }
}

#[derive(Clone)]
pub(super) struct List {
    pub(super) targets: Vec<Target>,
    pub(super) looks: HashMap<String, Look>,
    pub(super) picked: usize,
}

/// A picture on the card.
#[derive(Clone)]
pub(super) struct Small {
    /// `Picture::id` while it can still be removed.
    pub(super) id: Option<u32>,
    /// The numbers on it.
    pub(super) marks: Vec<u32>,
    pub(super) picture: Arc<RenderImage>,
    /// What is drawn next goes on it.
    pub(super) open: bool,
}

/// The strip above the card.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Tools {
    /// `None` for the mouse.
    pub(super) tool: Option<Tool>,
    /// What Tab does.
    pub(super) tab: Option<&'static str>,
}

pub(super) struct Scene {
    /// With what was drawn as `words::parts` reads it; `None` for a card without words.
    pub(super) said: Option<String>,
    pub(super) pictures: Vec<Small>,
    pub(super) tools: Option<Tools>,
    /// A line above the bottom row, and whether it tells of a problem.
    pub(super) caption: Option<(String, bool)>,
    pub(super) list: Option<List>,
    pub(super) mark: Mark,
    /// When the message goes out, and how long the whole countdown is.
    pub(super) count: Option<(Instant, Duration)>,
    /// When the main button presses itself, while its last seconds are counted in it.
    pub(super) sends: Option<Instant>,
    /// Above the title.
    pub(super) label: Option<String>,
    pub(super) title: Title,
    pub(super) beside: Option<Beside>,
    pub(super) main: Option<Main>,
}

fn chat(talk: &Talk, id: &str, title: &str) -> Title {
    let look = talk.looks.get(id);
    Title::Chat {
        name: masked_string(title.to_string()),
        place: look.map_or_else(String::new, |look| masked_string(look.place.clone())),
        mark: look.map(|look| look.mark.clone()),
        computer: look.and_then(|look| look.computer),
    }
}

/// The pictures of a message, with the numbers its text gives them.
fn sent(text: &str, pictures: &[(u32, Arc<RenderImage>)]) -> Vec<Small> {
    let marks = words::marks_on_pictures(text);
    pictures
        .iter()
        .map(|(number, picture)| Small {
            id: None,
            marks: marks
                .iter()
                .filter(|(image, _)| image == number)
                .flat_map(|(_, marks)| marks.clone())
                .collect(),
            picture: picture.clone(),
            open: false,
        })
        .collect()
}

impl Scene {
    pub(super) fn of(app: &GhostexGpuiApp) -> Option<Self> {
        let talk = app.hey_ghostex.talk.as_ref()?;
        let shown = talk.shown.as_ref();
        let quiet = Self {
            said: shown.map(|shown| shown.text.clone()),
            pictures: shown.map_or_else(Vec::new, |shown| sent(&shown.text, &shown.pictures)),
            tools: None,
            caption: None,
            list: None,
            mark: Mark::Ghostex,
            count: None,
            sends: None,
            label: None,
            title: Title::Finding,
            beside: None,
            main: None,
        };
        Some(match &talk.stage {
            Stage::Talking => {
                let over = matches!(talk.ending(), Ending::Over(_)) && talk.stroke.is_none();
                let said = Self::saying(talk, quiet);
                if over {
                    let now = Instant::now();
                    let due = now + talk.wait.saturating_sub(talk.quiet(now));
                    said.counting(talk, talk.goes_at(due))
                } else {
                    said
                }
            }
            Stage::Finishing { .. } => {
                // After a pause the seconds begin once the chat is known: until then the ring turns.
                let at = match talk.due {
                    _ if talk.by_pause => talk.began,
                    Some(due) => talk.goes_at(due),
                    None => talk.goes_at(Instant::now()),
                };
                Self::saying(talk, quiet).counting(talk, at)
            }
            Stage::Choosing {
                targets,
                picked,
                why,
                ..
            } => {
                let sends = talk.by_itself.and_then(|wait| wait.at());
                let how = if sends.is_some() && talk.recording.is_some() {
                    "Say \u{201c}no\u{201d} to stop it, or another chat\u{2019}s name."
                } else if sends.is_some() && app.hey_ghostex.card.keyboard {
                    "Click another one, or press Esc to stop it."
                } else if sends.is_some() {
                    "Click another one to change it."
                } else if talk.recording.is_some() {
                    "Say a name or a number, or click one."
                } else if app.hey_ghostex.card.keyboard {
                    "Click one, or press Enter."
                } else {
                    "Click one."
                };
                let caption = match why {
                    Why::Moving(from) => format!(
                        "{} will be told to drop it. {how}",
                        masked_string(from.title.clone())
                    ),
                    Why::Held { went_on: true } => {
                        format!(
                            "Nothing was sent. What you said since is only in Past recordings. {how}"
                        )
                    }
                    Why::Back | Why::Held { .. } => format!("Nothing was sent. {how}"),
                    Why::Unsure if sends.is_some() => format!("This is my guess. {how}"),
                    Why::Unsure => format!("Who is this for? {how}"),
                    Why::Again => how.to_string(),
                };
                let target = targets.get(*picked);
                let looks = targets
                    .iter()
                    .filter_map(|target| {
                        let look = talk.looks.get(&target.id)?;
                        Some((target.id.clone(), look.clone()))
                    })
                    .collect();
                Self {
                    caption: Some((caption, false)),
                    list: Some(List {
                        targets: targets.clone(),
                        looks,
                        picked: *picked,
                    }),
                    mark: if talk.recording.is_some() {
                        Mark::Voice
                    } else if quiet.said.is_some() {
                        Mark::Nothing
                    } else {
                        Mark::Ghostex
                    },
                    label: Some("Send it to".to_string()),
                    title: target.map_or(Title::Finding, |target| {
                        chat(talk, &target.id, &target.title)
                    }),
                    sends,
                    main: Some(Main::SendIt),
                    ..quiet
                }
            }
            Stage::Going { message, at } => Self {
                mark: Mark::Countdown,
                count: Some((*at, talk.count_of_going())),
                label: Some("Going to".to_string()),
                title: chat(talk, &message.target, &message.title),
                beside: Some(Beside::Change),
                main: Some(Main::SendNow),
                ..quiet
            },
            Stage::Moving { message, .. } => Self {
                mark: Mark::Sent,
                label: Some("Moving to".to_string()),
                title: chat(talk, &message.target, &message.title),
                ..quiet
            },
            Stage::Failed {
                message, problem, ..
            } => Self {
                said: Some(message.text.clone()).filter(|text| !text.is_empty()),
                caption: Some((problem.clone(), true)),
                mark: Mark::Failed,
                label: Some("Couldn't send to".to_string()),
                title: chat(talk, &message.target, &message.title),
                beside: Some(Beside::AnotherChat),
                main: Some(Main::TryAgain),
                ..quiet
            },
            Stage::Note { title, detail, .. } => Self {
                said: None,
                pictures: Vec::new(),
                title: Title::Note {
                    title: title.clone(),
                    detail: detail.clone(),
                },
                ..quiet
            },
        })
    }

    fn saying(talk: &Talk, quiet: Self) -> Self {
        // The microphone is on, and the pause is about to end the message.
        let sends = talk.by_itself.and_then(|pause| pause.at());
        let sends = sends.filter(|_| talk.recording.is_some());
        let pauses = talk.by_itself.is_some();
        let hint = if sends.is_some() {
            "Keep talking to add more"
        } else if pauses && talk.no_pen {
            "Say \u{201c}over\u{201d} or stop talking to send. No drawing on this screen"
        } else if pauses {
            "Say \u{201c}over\u{201d} or stop talking to send"
        } else if talk.no_pen {
            "Say \u{201c}over\u{201d} to send. No drawing on this screen"
        } else {
            "Say \u{201c}over\u{201d} to send"
        };
        // Without the "over", which would fill a line and go again.
        let said = match (&talk.finished, talk.ending()) {
            (Some(finished), _) => finished,
            (None, Ending::Over(before)) => before,
            (None, _) => &talk.words,
        };
        let types = talk.types();
        let hint = match &talk.deaf {
            Some(problem) if types => problem,
            _ if types => "Press Enter to send",
            _ => hint,
        };
        Self {
            // The field shows the words as they are.
            said: Some(if types {
                talk.words.clone()
            } else {
                words::with_pieces(said, &talk.pieces(|drawing| drawing.after))
            }),
            pictures: talk
                .pictures
                .iter()
                .map(|picture| Small {
                    id: Some(picture.id),
                    marks: talk.mark_numbers(picture.id),
                    picture: picture.preview.clone(),
                    open: picture.open,
                })
                .collect(),
            tools: (!talk.no_pen).then(|| Tools {
                tool: (!talk.screens.is_empty() || talk.opening_pen).then_some(talk.tool),
                tab: types.then_some(if talk.draws {
                    "Tab to type"
                } else {
                    "Tab to draw"
                }),
            }),
            mark: match talk.typed {
                Some(_) if types => Mark::Microphone,
                Some(_) => Mark::Talks,
                None => Mark::Voice,
            },
            // Where it would go so far, so a wrong chat shows before anything is sent.
            label: talk.likely.as_ref().map(|_| hint.to_string()),
            title: match &talk.likely {
                Some(target) => chat(talk, &target.id, &target.title),
                None => Title::Hint(hint.to_string()),
            },
            beside: talk.has_open_picture().then_some(Beside::NextPicture),
            sends,
            main: Some(Main::Send),
            ..quiet
        }
    }

    /// The user is done talking: which chat it goes to, and in how long.
    fn counting(self, talk: &Talk, at: Instant) -> Self {
        let answer = talk.pick.as_ref().and_then(|pick| pick.answer.as_ref());
        let counting = Self {
            mark: Mark::Countdown,
            count: Some((at, talk.wait)),
            tools: None,
            sends: None,
            beside: None,
            main: Some(Main::SendNow),
            ..self
        };
        match answer {
            Some(Picked::One(target)) => Self {
                label: Some("Going to".to_string()),
                title: chat(talk, &target.id, &target.title),
                // CDXC:HeyGhostex 2026-12-26 DECISION: User: "the word is not undo. You need another word, not undo, when I'm at the stage of it's already at the stage of sending it." Nothing was sent yet, so this is Change; "undo" is for a message a chat has.
                beside: Some(Beside::Change),
                ..counting
            },
            // The list comes next.
            Some(Picked::Ask { .. }) => Self {
                title: Title::Note {
                    title: "Then you pick a chat".to_string(),
                    detail: if talk.by_pause {
                        "What you say now isn\u{2019}t added".to_string()
                    } else {
                        "Keep talking to add more".to_string()
                    },
                },
                main: Some(Main::PickNow),
                ..counting
            },
            None => Self {
                label: Some("Going to".to_string()),
                title: Title::Finding,
                ..counting
            },
        }
    }
}
