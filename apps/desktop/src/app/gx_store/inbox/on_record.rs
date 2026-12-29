//! The answers given in the Inbox that tell an agent something, from the press until gxserver says
//! what became of them: every open chat of the item shows the message meanwhile, and this device
//! keeps the answer, so a closed app or a lost connection never loses one.
//!
//! CDXC:Inbox 2026-12-29 DECISION:
//! User, of what the Inbox and clicks still took too long for: "can we speed up the slow ones
//! too?", with "A reply from the big Inbox window shows in an open chat only after the Undo time."
//! The chat has the message on the press (gx-chat-core `inbox_catch_up/elsewhere.rs`), Undo keeps
//! its full time and takes it out again. gxserver still waits out the Undo and sends the answer, so
//! nothing goes twice: every try of one answer carries the same `answerId`, and gxserver takes that
//! once. A written answer is tried until its computer has it (`KEEP_WORDS`); a press, such as
//! Merge, only as long as somebody would still expect it (`KEEP_PRESS`). What tells no agent
//! anything (Seen, Snooze, Dismiss) goes as it always did.
//! An answer that may have got there is asked after before anything else is done or said of it:
//! "not sent" for one that was sent makes the reader send it twice.
//! SEE-ALSO: server/src/server/inbox_http.rs (`answer`, `undo`, `outcome`), the phone's
//! src/inbox/onRecord.ts (the same rules), pending_actions.rs (a Live page's answers).

use std::sync::{Mutex, OnceLock};

use ghostex_gx_chat_core::extras::inbox_catch_up::items::REPLY;
use ghostex_gx_core::MachineId;
use gpui::{App, AsyncApp, Global, WeakEntity};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use web_time::Duration;

use super::{
    InboxAnswer, InboxItemRef, InboxWrite, OUT_OF_REACH, change_inbox, is_lost, undo_failed,
    update_inbox,
};
use crate::GhostexGpuiApp;
use crate::app::gx_store::{read_preference_value, write_client_document_value};
use crate::app::native_chat::state::{NativeChatConfig, NativeChatView};

const STORAGE_KEY: &str = "ghostex.inboxAnswers.v1";
/// gxserver's words for an answer it already has (server/src/server/inbox_http.rs).
const ALREADY_ANSWERED: &str = "This is already answered.";
/// Its words for a request that only a newer one knows.
const UNKNOWN_REQUEST: &str = "The Inbox doesn't know this request.";
/// The notice over an answer that did not go out, and over one nobody can say that of.
const NOT_SENT: &str = "Your answer was not sent";
const UNSURE: [&str; 2] = [
    "Couldn't confirm your answer",
    "It may have arrived. Look in the chat before you send it again.",
];
/// How long a written answer is tried again; after that its words are back in its box.
const KEEP_WORDS: Duration = Duration::from_secs(12 * 60 * 60);
const KEEP_PRESS: Duration = Duration::from_secs(60);
/// How long gxserver surely knows what it sent: its ledger keeps that for a day
/// (server/src/session_chat_send_requests.rs, `RETENTION_MS`).
const KNOWN_FOR: Duration = Duration::from_secs(23 * 60 * 60);
/// How long an older Ghostex, which can't be asked, surely takes an answer only once: it forgets one
/// ten minutes after it went out.
const OLDER_KNOWS_FOR: Duration = Duration::from_secs(9 * 60);
/// How long an Undo is told to a computer that does not answer: past the longest wait there.
const KEEP_UNDO: Duration = Duration::from_secs(100);
const RETRY_LONGEST: Duration = Duration::from_secs(8);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept {
    id: String,
    machine: MachineId,
    project_id: String,
    session_id: String,
    item: String,
    offer: String,
    command: Value,
    pressed_ms: i64,
    /// When it can no longer be undone.
    until_ms: i64,
    /// Taken back; its computer has not said yet that it heard so.
    #[serde(default)]
    undone: bool,
    /// The first try that may have got there, so that its computer can have it since then.
    #[serde(skip)]
    tried_ms: Option<i64>,
}

impl Kept {
    fn item_ref(&self) -> InboxItemRef {
        InboxItemRef {
            session: ghostex_gx_core::SessionKey {
                machine: self.machine.clone(),
                project_id: self.project_id.clone(),
                session_id: self.session_id.clone(),
            },
            item: self.item.clone(),
        }
    }

    /// What the reader wrote, and in which box.
    fn words(&self) -> Option<(InboxWrite, String)> {
        written(&self.command)
    }

    fn too_old(&self, now: i64) -> bool {
        let keep = if self.words().is_some() {
            KEEP_WORDS
        } else {
            KEEP_PRESS
        };
        now - self.pressed_ms.max(self.until_ms) > keep.as_millis() as i64
    }

    /// A call `op` about it.
    fn about(&self, op: &str) -> Value {
        json!({
            "op": op,
            "projectId": self.project_id,
            "sessionId": self.session_id,
            "answerId": self.id,
        })
    }

    fn told_to_chat(&self) -> Value {
        json!({
            "type": "inboxAnswer",
            "op": "waits",
            "answerId": self.id,
            "item": self.item,
            "command": self.command,
            "leftMs": (self.until_ms - now_ms()).max(0),
        })
    }
}

/// The words of a Reply or a comment, and which of the two it is. An answer that was picked carries
/// words of its own, for the agent.
pub(super) fn written(command: &Value) -> Option<(InboxWrite, String)> {
    if command["type"] != REPLY {
        return None;
    }
    let write = match command["comment"] == true {
        true => InboxWrite::Comment,
        false => InboxWrite::Reply,
    };
    (command["text"].as_str()).map(|words| (write, words.to_string()))
}

#[derive(Default)]
struct OnRecord {
    read: bool,
    kept: Vec<Kept>,
    apps: Vec<WeakEntity<GhostexGpuiApp>>,
    chats: Vec<WeakEntity<NativeChatView>>,
}

impl Global for OnRecord {}

fn now_ms() -> i64 {
    crate::app::gx_chat::now_millis()
}

/// One change to what is stored, which every window and every tab of the web app shares: only its
/// own answers are touched.
enum Change {
    Keep(Box<Kept>),
    Forget(String),
}

fn store(change: Change, cx: &App) {
    static WAITING: OnceLock<Mutex<Vec<Change>>> = OnceLock::new();
    let waiting = || {
        (WAITING.get_or_init(Mutex::default).lock())
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    };
    waiting().push(change);
    let write = move || {
        // Held to the end: the changes reach the storage in the order they were made.
        let mut waiting = waiting();
        if waiting.is_empty() {
            return;
        }
        let mut stored = stored();
        for change in waiting.drain(..) {
            match change {
                Change::Keep(kept) => {
                    stored.retain(|other| other.id != kept.id);
                    stored.push(*kept);
                }
                Change::Forget(id) => stored.retain(|other| other.id != id),
            }
        }
        let raw = (!stored.is_empty()).then(|| serde_json::to_string(&stored).unwrap_or_default());
        let _ = write_client_document_value(STORAGE_KEY, raw.as_deref());
    };
    // The page's storage belongs to the page's own thread.
    #[cfg(ghostex_web)]
    write();
    #[cfg(not(ghostex_web))]
    cx.background_executor()
        .spawn(async move { write() })
        .detach();
    let _ = cx;
}

fn stored() -> Vec<Kept> {
    (read_preference_value(STORAGE_KEY).ok().flatten())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

/// Whether another tab or an earlier run took `id` back, or saw it through.
async fn still_stored(id: &str, cx: &mut AsyncApp) -> bool {
    #[cfg(ghostex_web)]
    let stored = {
        let _ = &cx;
        stored()
    };
    #[cfg(not(ghostex_web))]
    let stored = cx.background_executor().spawn(async { stored() }).await;
    stored.iter().any(|kept| kept.id == id && !kept.undone)
}

fn find(id: &str, cx: &App) -> Option<Kept> {
    let kept = &cx.try_global::<OnRecord>()?.kept;
    kept.iter().find(|kept| kept.id == id).cloned()
}

fn forget(id: &str, cx: &mut App) {
    cx.default_global::<OnRecord>()
        .kept
        .retain(|kept| kept.id != id);
    store(Change::Forget(id.to_string()), cx);
}

/// `app` while its window is open, or another window's.
fn open_app(app: &WeakEntity<GhostexGpuiApp>, cx: &App) -> Option<WeakEntity<GhostexGpuiApp>> {
    let apps = &cx.try_global::<OnRecord>()?.apps;
    let mut apps = std::iter::once(app).chain(apps);
    apps.find(|app| app.upgrade().is_some()).cloned()
}

/// The same, waiting for a window to open while there is none: the window an answer was given in
/// can be closed long before its computer says what became of it.
async fn an_app(app: &WeakEntity<GhostexGpuiApp>, cx: &mut AsyncApp) -> WeakEntity<GhostexGpuiApp> {
    loop {
        if let Some(open) = cx.update(|cx| open_app(app, cx)) {
            return open;
        }
        cx.background_executor().timer(Duration::from_secs(1)).await;
    }
}

/// Tells every open chat of the item `kept` answers. Deferred: one of them may be what is being
/// updated right now.
fn tell_chats(kept: &Kept, say: Value, cx: &mut App) {
    let (machine, session) = (kept.machine.clone(), kept.session_id.clone());
    cx.defer(move |cx| {
        let chats = cx.default_global::<OnRecord>().chats.clone();
        for chat in chats.iter().filter_map(WeakEntity::upgrade) {
            if shows(&chat.read(cx).config, &machine, &session) {
                chat.update(cx, |chat, cx| chat.invoke(say.clone(), cx));
            }
        }
    });
}

fn shows(config: &NativeChatConfig, machine: &MachineId, session: &str) -> bool {
    let of = config.machine_id.as_str();
    config.session_id == session
        && match machine {
            MachineId::Local => of.is_empty() || of == ghostex_gx_core::LOCAL_MACHINE_ID,
            MachineId::Remote(id) => of == id,
        }
}

/// A chat was opened: what it has to be told of the answers on their way to its items.
pub(crate) fn chat_opened(
    config: &NativeChatConfig,
    chat: WeakEntity<NativeChatView>,
    cx: &mut App,
) -> Vec<Value> {
    let record = cx.default_global::<OnRecord>();
    record.chats.retain(|known| known.upgrade().is_some());
    if !record.chats.contains(&chat) {
        record.chats.push(chat);
    }
    (record.kept.iter())
        .filter(|kept| !kept.undone && shows(config, &kept.machine, &kept.session_id))
        .map(Kept::told_to_chat)
        .collect()
}

/// Whether an answer to the chat of `config` can still be undone: its notice may stand over the end
/// of the messages.
pub(crate) fn can_be_undone(config: &NativeChatConfig, cx: &App) -> bool {
    let now = now_ms();
    cx.try_global::<OnRecord>().is_some_and(|record| {
        record.kept.iter().any(|kept| {
            !kept.undone && kept.until_ms > now && shows(config, &kept.machine, &kept.session_id)
        })
    })
}

/// Whether `id` is an answer kept here.
pub(super) fn has(id: &str, cx: &App) -> bool {
    find(id, cx).is_some()
}

/// Takes `answer`, called `id`, which can be undone for `wait`: the chats show it from now on, and
/// it goes to its computer.
pub(super) fn give(
    id: String,
    answer: &InboxAnswer,
    wait: Duration,
    app: WeakEntity<GhostexGpuiApp>,
    cx: &mut App,
) {
    let session = &answer.item.session;
    let kept = Kept {
        id: id.clone(),
        machine: session.machine.clone(),
        project_id: session.project_id.clone(),
        session_id: session.session_id.clone(),
        item: answer.item.item.clone(),
        offer: answer.offer.clone(),
        command: answer.command.clone(),
        pressed_ms: now_ms(),
        until_ms: now_ms() + wait.as_millis() as i64,
        undone: false,
        tried_ms: None,
    };
    tell_chats(&kept, kept.told_to_chat(), cx);
    store(Change::Keep(Box::new(kept.clone())), cx);
    cx.default_global::<OnRecord>().kept.push(kept);
    cx.spawn(async move |cx| see_through(id, app, false, cx).await)
        .detach();
}

/// Undo on `id`: it leaves the chats now, and its computer is told until it answers.
pub(super) fn take_back(id: &str, cx: &mut App) {
    let record = cx.default_global::<OnRecord>();
    let Some(kept) = record.kept.iter_mut().find(|kept| kept.id == id) else {
        return;
    };
    kept.undone = true;
    let kept = kept.clone();
    store(Change::Keep(Box::new(kept.clone())), cx);
    tell_chats(
        &kept,
        json!({ "type": "inboxAnswer", "op": "back", "answerId": id }),
        cx,
    );
}

/// Its computer knows of the Undo of `id`, or was told long enough. Whether that computer can have
/// the answer at all.
pub(super) fn taken_back(id: &str, cx: &mut App) -> bool {
    let tried = find(id, cx).is_some_and(|kept| kept.tried_ms.is_some());
    forget(id, cx);
    tried
}

/// Reads what an earlier run left, once, and sees it through. Every window of the app comes by.
pub(super) fn start(app: WeakEntity<GhostexGpuiApp>, cx: &mut App) {
    let record = cx.default_global::<OnRecord>();
    if !record.apps.contains(&app) {
        record.apps.retain(|app| app.upgrade().is_some());
        record.apps.push(app.clone());
    }
    if std::mem::replace(&mut record.read, true) {
        return;
    }
    cx.spawn(async move |cx| {
        #[cfg(ghostex_web)]
        let left = stored();
        #[cfg(not(ghostex_web))]
        let left = cx.background_executor().spawn(async { stored() }).await;
        cx.update(|cx| {
            for kept in left {
                // Given since the read began.
                if has(&kept.id, cx) {
                    continue;
                }
                let id = kept.id.clone();
                let app = app.clone();
                if !kept.undone {
                    tell_chats(&kept, kept.told_to_chat(), cx);
                    // Its row stays out of the list, as it was when the app closed.
                    let item = kept.item_ref();
                    let _ = app.update(cx, |app, cx| {
                        app.gx_store.inbox.leaving.push(item);
                        app.gx_store_join_inbox(cx);
                    });
                }
                let undone = kept.undone;
                let kept = Kept {
                    tried_ms: Some(kept.until_ms),
                    ..kept
                };
                cx.default_global::<OnRecord>().kept.push(kept);
                cx.spawn(async move |cx| match undone {
                    true => tell_undo(id, app, cx).await,
                    false => see_through(id, app, true, cx).await,
                })
                .detach();
            }
        });
    })
    .detach();
}

/// What became of an answer, as far as its computer knows.
enum Became {
    /// It went out, as this message when it became one.
    Sent(Value),
    Undone,
    Refused(String),
    /// It never went out.
    Unknown,
    /// gxserver stopped while it went out.
    Cut,
    Waiting,
    NoAnswer,
    /// An older Ghostex, which says nothing of it.
    Older,
}

async fn what_became(kept: &Kept, app: &WeakEntity<GhostexGpuiApp>, cx: &mut AsyncApp) -> Became {
    let route = app.update(cx, |app, _| app.gx_store_inbox_route(&kept.machine));
    match update_inbox(route.ok().flatten(), kept.about("outcome")).await {
        Ok(outcome) => match outcome["answer"].as_str() {
            Some("sent") => Became::Sent(outcome["message"].clone()),
            Some("undone") => Became::Undone,
            Some("refused") => {
                Became::Refused(outcome["words"].as_str().unwrap_or_default().to_string())
            }
            Some("cut") => Became::Cut,
            Some("waiting") => Became::Waiting,
            _ => Became::Unknown,
        },
        Err(words) if words == UNKNOWN_REQUEST => Became::Older,
        Err(_) => Became::NoAnswer,
    }
}

/// How it ends with an answer.
enum End {
    /// It went out, as this message when it became one.
    Landed(Value),
    /// It was taken back.
    Back,
    /// It did not go out, or nobody can say: a title and its line.
    CameBack([String; 2]),
}

impl End {
    fn not_sent(why: &str) -> Self {
        Self::CameBack([NOT_SENT.to_string(), why.to_string()])
    }

    fn unsure() -> Self {
        Self::CameBack(UNSURE.map(str::to_string))
    }
}

/// Brings the answer `id` to its computer and stays with it until that says what became of it.
/// `again` for one an earlier run gave, which gxserver or another window may have by now.
async fn see_through(id: String, app: WeakEntity<GhostexGpuiApp>, again: bool, cx: &mut AsyncApp) {
    let Some(end) = how_it_ends(&id, &app, again, cx).await else {
        return;
    };
    let app = an_app(&app, cx).await;
    cx.update(|cx| {
        // Taken back meanwhile, which says so itself.
        let Some(kept) = find(&id, cx).filter(|kept| !kept.undone) else {
            return;
        };
        match end {
            End::Landed(message) => {
                let landed = json!({ "op": "landed", "message": message });
                ended(&id, &app, landed, cx);
            }
            End::Back => ended(&id, &app, json!({ "op": "back" }), cx),
            End::CameBack([title, line]) => came_back(&kept, &app, [&title, &line], cx),
        }
    });
}

/// `None` once it was taken back here.
async fn how_it_ends(
    id: &str,
    app: &WeakEntity<GhostexGpuiApp>,
    again: bool,
    cx: &mut AsyncApp,
) -> Option<End> {
    if again {
        // The window it was given in may still take it back.
        wait_for_undo(id, Duration::from_secs(4), cx).await;
        if !still_stored(id, cx).await {
            return Some(End::Back);
        }
    }
    let mut tries = 0;
    'give: loop {
        let app = an_app(app, cx).await;
        let wanted = |cx: &mut AsyncApp| cx.update(|cx| find(id, cx).filter(|kept| !kept.undone));
        let kept = wanted(cx)?;
        // One that may have got there is asked after first. `cut`: it may have arrived all the same.
        let mut cut = false;
        if let Some(tried_ms) = kept.tried_ms {
            let became = what_became(&kept, &app, cx).await;
            wanted(cx)?;
            let now = now_ms();
            match became {
                Became::Sent(message) => return Some(End::Landed(message)),
                Became::Undone => return Some(End::Back),
                Became::Refused(words) => return Some(End::not_sent(&words)),
                Became::Waiting => continue,
                Became::NoAnswer if !kept.too_old(now) => {
                    rest(&mut tries, cx).await;
                    continue;
                }
                Became::NoAnswer => return Some(End::unsure()),
                Became::Cut => cut = true,
                // It would take one it has forgotten a second time.
                Became::Older => {
                    let since = now - tried_ms.max(kept.until_ms);
                    if since > OLDER_KNOWS_FOR.as_millis() as i64 || kept.too_old(now) {
                        return Some(End::unsure());
                    }
                }
                Became::Unknown => {}
            }
        }
        let now = now_ms();
        if kept.too_old(now) {
            let forgotten = now - kept.pressed_ms > KNOWN_FOR.as_millis() as i64;
            return Some(match cut || (kept.tried_ms.is_some() && forgotten) {
                true => End::unsure(),
                false => End::not_sent(OUT_OF_REACH[1]),
            });
        }
        let mut params = kept.about("answer");
        params["item"] = json!(kept.item);
        params["offer"] = json!(kept.offer);
        params["command"] = kept.command.clone();
        params["waitMs"] = json!((kept.until_ms - now).max(0));
        let given = change_inbox(&app, &kept.machine, params, cx).await;
        // Without an answer its window was closed meanwhile, and the call may have got there.
        if !matches!(&given, Some((_, Err(words))) if words == OUT_OF_REACH[0]) {
            cx.update(|cx| note_tried(id, now, cx));
        }
        let Some((call, answer)) = given else {
            continue;
        };
        // It took it now. Otherwise an earlier try got there, or somebody was first.
        let taken = answer.is_ok();
        match answer {
            Err(words) if is_lost(&words) => {
                rest(&mut tries, cx).await;
                continue;
            }
            Err(words) if words != ALREADY_ANSWERED || kept.tried_ms.is_none() => {
                return Some(match cut {
                    true => End::unsure(),
                    false => End::not_sent(&words),
                });
            }
            answer => {
                tries = 0;
                let _ = app.update(cx, |app, cx| {
                    let item = kept.item_ref();
                    let host = &mut app.gx_store.inbox;
                    host.leaving.retain(|leaving| *leaving != item);
                    if let Ok(list) = answer {
                        host.hold(&kept.machine, call, Some(list));
                    }
                    app.gx_store_join_inbox(cx);
                });
            }
        }
        wait_for_undo(id, Duration::ZERO, cx).await;
        loop {
            wanted(cx)?;
            let app = an_app(&app, cx).await;
            let became = what_became(&kept, &app, cx).await;
            wanted(cx)?;
            return Some(match became {
                Became::Waiting => continue,
                // Started again meanwhile, so what waited there is lost: it is given again.
                Became::Unknown | Became::Cut if taken => continue 'give,
                Became::Unknown if !cut => End::not_sent(
                    "This is already answered. Look in the chat before you send it again.",
                ),
                Became::Unknown | Became::Cut => End::unsure(),
                Became::Refused(words) => End::not_sent(&words),
                Became::Undone => End::Back,
                Became::NoAnswer if !kept.too_old(now_ms()) => {
                    rest(&mut tries, cx).await;
                    continue;
                }
                Became::NoAnswer => End::unsure(),
                Became::Sent(message) => End::Landed(message),
                // It has the answer, and says no more than that.
                Became::Older => End::Landed(Value::Null),
            });
        }
    }
}

/// Waits until `id` can no longer be undone, and `more`.
async fn wait_for_undo(id: &str, more: Duration, cx: &mut AsyncApp) {
    /// The longest a clock set back can make it wait.
    const MOST: i64 = 95_000;
    let left = cx.update(|cx| find(id, cx).map(|kept| kept.until_ms - now_ms()));
    let left = left.unwrap_or_default().clamp(0, MOST) as u64;
    if left > 0 || !more.is_zero() {
        let wait = Duration::from_millis(left) + more;
        cx.background_executor().timer(wait).await;
    }
}

async fn rest(tries: &mut u32, cx: &mut AsyncApp) {
    let wait = Duration::from_millis(500 * 2_u64.pow((*tries).min(5)));
    *tries += 1;
    let wait = wait.min(RETRY_LONGEST);
    cx.background_executor().timer(wait).await;
}

/// Kept in memory alone: a run that ended says nothing of its tries, so they count as made.
fn note_tried(id: &str, at_ms: i64, cx: &mut App) {
    let kept = &mut cx.default_global::<OnRecord>().kept;
    if let Some(kept) = kept.iter_mut().find(|kept| kept.id == id) {
        kept.tried_ms.get_or_insert(at_ms);
    }
}

/// Is done with `id`, and tells its chats what became of it.
fn let_go(id: &str, mut say: Value, cx: &mut App) {
    let Some(kept) = find(id, cx) else {
        return;
    };
    say["type"] = json!("inboxAnswer");
    say["answerId"] = json!(id);
    tell_chats(&kept, say, cx);
    forget(id, cx);
}

/// [`let_go`], and the list says of its row what its computer says: a window that did not give the
/// answer itself kept the row out until here.
fn ended(id: &str, app: &WeakEntity<GhostexGpuiApp>, say: Value, cx: &mut App) {
    let Some(kept) = find(id, cx) else {
        return;
    };
    let_go(id, say, cx);
    let item = kept.item_ref();
    let _ = app.update(cx, |app, cx| {
        let leaving = &mut app.gx_store.inbox.leaving;
        let before = leaving.len();
        leaving.retain(|leaving| *leaving != item);
        if leaving.len() != before {
            app.gx_store_join_inbox(cx);
            app.gx_store_refresh_inbox(kept.machine.clone(), cx);
        }
    });
}

/// `kept` was refused, never reached its computer, or nobody can say (`why`, a title and its line):
/// its message leaves the chats, its row is back, and what was written is in its box again.
fn came_back(kept: &Kept, app: &WeakEntity<GhostexGpuiApp>, why: [&str; 2], cx: &mut App) {
    let_go(&kept.id, json!({ "op": "back" }), cx);
    let item = kept.item_ref();
    let _ = app.update(cx, |app, cx| {
        let host = &mut app.gx_store.inbox;
        host.leaving.retain(|leaving| *leaving != item);
        app.gx_store_let_go_of_held(&item, &[]);
        if let Some(words) = kept.words() {
            app.gx_store.inbox.keep_words(&item, words);
        }
        app.gx_store_join_inbox(cx);
        // The row may have changed under the click: what it is now.
        app.gx_store_refresh_inbox(kept.machine.clone(), cx);
        app.dispatch_gpui_app_modal_toast("error", why[0], why[1], cx);
    });
}

/// Tells the computer of `id` that an earlier run took it back.
async fn tell_undo(id: String, app: WeakEntity<GhostexGpuiApp>, cx: &mut AsyncApp) {
    let Some(kept) = cx.update(|cx| find(&id, cx)) else {
        return;
    };
    let answer = keep_telling(&app, &kept.machine, kept.about("undo"), cx).await;
    let app = an_app(&app, cx).await;
    let _ = app.update(cx, |app, cx| match answer {
        Some((call, Ok(list))) => {
            app.gx_store.inbox.hold(&kept.machine, call, Some(list));
            app.gx_store_join_inbox(cx);
        }
        // The reader thinks it was taken back.
        Some((_, Err(words))) => {
            let (title, words) = undo_failed(words);
            app.dispatch_gpui_app_modal_toast("error", title, &words, cx);
        }
        None => {}
    });
    cx.update(|cx| taken_back(&id, cx));
}

/// An Undo, told again while its computer does not answer: the answer waits there and would go out.
/// Through another window once `app`'s is closed; `None` only when none was open to the end.
pub(super) async fn keep_telling(
    app: &WeakEntity<GhostexGpuiApp>,
    machine: &MachineId,
    params: Value,
    cx: &mut AsyncApp,
) -> Option<(u64, Result<Value, String>)> {
    let began = web_time::Instant::now();
    let mut tries = 0;
    loop {
        let open = cx.update(|cx| open_app(app, cx));
        let answer = match open {
            Some(app) => change_inbox(&app, machine, params.clone(), cx).await,
            None => None,
        };
        let lost = match &answer {
            Some((_, Err(words))) => is_lost(words),
            Some(_) => false,
            None => true,
        };
        if !lost || began.elapsed() >= KEEP_UNDO {
            return answer;
        }
        rest(&mut tries, cx).await;
    }
}
