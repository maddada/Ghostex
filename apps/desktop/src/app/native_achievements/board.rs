//! What gxserver says about the badges (`/api/achievements`), and what the app tells it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::gx_store::gx_rpc;

/// How often gxserver is asked for the badge to tell about; it lets one go every few minutes.
const NOTICE_EVERY: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub(super) struct Badge {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) how: String,
    pub(super) group: String,
    pub(super) main: bool,
    pub(super) secret: bool,
    pub(super) needed: u64,
    pub(super) progress: u64,
    pub(super) earned_at: Option<String>,
}

impl Badge {
    pub(super) fn earned(&self) -> bool {
        self.earned_at.is_some()
    }

    /// Whether its name and how to get it stay unsaid.
    pub(super) fn hidden(&self) -> bool {
        self.secret && !self.earned()
    }

    /// Its drawing; `large` is drawn sharp enough for its card.
    pub(super) fn picture(&self, large: bool) -> String {
        let id = if self.hidden() { "secret" } else { &self.id };
        let locked = if self.earned() { "" } else { "-locked" };
        let large = if large { "@large" } else { "" };
        format!("achievements/{id}{locked}{large}.svg")
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Board {
    pub(super) badges: Vec<Badge>,
    pub(super) earned: u64,
    pub(super) needed: u64,
    /// The free call is on.
    pub(super) offer: bool,
}

impl Board {
    pub(super) fn read(answer: &Value) -> Option<Self> {
        let text = |entry: &Value, key: &str| entry[key].as_str().unwrap_or_default().to_string();
        let badges = answer["achievements"]
            .as_array()?
            .iter()
            .map(|entry| Badge {
                id: text(entry, "id"),
                name: text(entry, "name"),
                how: text(entry, "how"),
                group: text(entry, "group"),
                main: entry["main"] == true,
                secret: entry["secret"] == true,
                needed: entry["needed"].as_u64().unwrap_or(1),
                progress: entry["progress"].as_u64().unwrap_or(0),
                earned_at: entry["earnedAt"].as_str().map(str::to_string),
            })
            .collect();
        Some(Self {
            badges,
            earned: answer["fullSet"]["earned"].as_u64()?,
            needed: answer["fullSet"]["needed"].as_u64()?,
            offer: answer["fullSet"]["offer"] == true,
        })
    }

    pub(super) fn full(&self) -> bool {
        self.needed > 0 && self.earned >= self.needed
    }

    /// The groups on the page and their badges, in order: the extras only with the full set.
    pub(super) fn groups(&self) -> Vec<(&str, Vec<&Badge>)> {
        let mut groups: Vec<(&str, Vec<&Badge>)> = Vec::new();
        let shown = |badge: &&Badge| !badge.group.is_empty() && (badge.main || self.full());
        for badge in self.badges.iter().filter(shown) {
            match groups.last_mut() {
                Some((name, badges)) if *name == badge.group => badges.push(badge),
                _ => groups.push((&badge.group, vec![badge])),
            }
        }
        groups
    }

    pub(super) fn badge(&self, id: &str) -> Option<&Badge> {
        self.badges.iter().find(|badge| badge.id == id)
    }
}

/// A badge the user has just earned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) how: String,
}

impl Notice {
    fn read(answer: &Value) -> Option<Self> {
        let id = answer["notice"].as_str()?;
        let badge = Board::read(answer)?.badge(id)?.clone();
        Some(Self {
            id: badge.id,
            name: badge.name,
            how: badge.how,
        })
    }
}

/// The badge whose card the page opens with.
static OPEN_WITH: Mutex<Option<String>> = Mutex::new(None);

pub(super) fn open_with(id: Option<String>) {
    *OPEN_WITH.lock().unwrap_or_else(|error| error.into_inner()) = id;
}

pub(super) fn take_open_with() -> Option<String> {
    OPEN_WITH
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .take()
}

pub(super) async fn ask(params: Value) -> Option<Value> {
    gx_rpc(None, "/api/achievements", params).await.ok()
}

/// Tells gxserver about something only the app sees. gxserver keeps the first time; a missed one
/// is not worth an error.
pub(crate) fn note_achievement(id: &'static str, cx: &gpui::App) {
    static TOLD: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    {
        let mut told = TOLD.lock().unwrap_or_else(|error| error.into_inner());
        if told.contains(&id) {
            return;
        }
        told.push(id);
    }
    cx.spawn(async move |_| {
        if ask(json!({ "note": id })).await.is_none() {
            TOLD.lock()
                .unwrap_or_else(|error| error.into_inner())
                .retain(|told| *told != id);
        }
    })
    .detach();
}

/// Search opened a chat (`message`): by something said in it when it names the message found.
pub(crate) fn note_found_chat(message: &Value, cx: &gpui::App) {
    if message["messageId"]
        .as_str()
        .is_some_and(|id| !id.is_empty())
    {
        note_achievement("found-it", cx);
    }
}

/// Asks now and then for a new badge to tell about, until there is nothing left to earn. One
/// window asks for all.
pub(crate) fn keep_notices_coming(cx: &mut gpui::Context<GhostexGpuiApp>) {
    static ASKING: AtomicBool = AtomicBool::new(false);
    if ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(NOTICE_EVERY).await;
            let Ok(seen) = this.update(cx, |app, cx| {
                #[cfg(not(ghostex_web))]
                if app.two_chats_side_by_side() {
                    note_achievement("side-by-side", cx);
                }
                app.sees_achievement_notice(cx)
            }) else {
                break;
            };
            // Nobody is looking at the sidebar: the badge waits, so it is not told to no one.
            if !seen {
                continue;
            }
            let Some(answer) = ask(json!({ "takeNotice": true })).await else {
                continue;
            };
            if let Some(notice) = Notice::read(&answer) {
                let shown = this.update(cx, |app, cx| app.show_achievement_notice(notice, cx));
                if shown.is_err() {
                    break;
                }
            }
            if answer["settled"] == true {
                return;
            }
        }
        ASKING.store(false, Ordering::SeqCst);
    })
    .detach();
}
