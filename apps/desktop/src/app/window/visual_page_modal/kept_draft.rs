//! What a Live page typed that its computer does not have yet, kept on this computer's disk until
//! it lands there: for the page window (below) and for a page open in the Files view
//! (app/native_docs/published_page.rs).
//!
//! CDXC:SessionChat 2026-12-05 DECISION:
//! User approved Q548 A (no new UI): the desktop keeps a page's unsaved notes on disk until they land. While the window lives, shown or put aside, it reads the page's draft that has not reached its computer (`ghostex.__pending()` and its edit time, `__pendingAt()`, server/src/visual_pages/theme.rs) every couple of seconds and keeps it in the app's client storage; once the page says nothing is pending, the copy is removed. When that page opens in the window again, a copy left from before is posted to the page's `/draft` route first and the page loads after it, so a dropped link plus an app restart cannot lose what the reader typed.
//! CDXC:SessionChat 2026-12-05 DECISION:
//! User answered Q571 "Yes, add it": a page open in the Files view gets the same kept copy: read while it is open, kept on disk, sent before the page loads there again, removed once saved.
//! CDXC:SessionChat 2026-12-05 WHY:
//! The page cannot keep a copy itself (it is sandboxed with an opaque origin, so its storage throws), and its last save at quit (`__flush`) has nowhere to go while the link to a remote page's computer is down. The copy carries the edit time, so gxserver keeps a later edit made elsewhere (the phone) over this older copy (store.rs `store_draft`). A page served by a gxserver from before `__pendingAt` gets the time it was read instead, which is never earlier than its edit.
//! SEE-ALSO: packages/client-storage/catalog.ts (`visualPageKeptDrafts`), apps/mobile/app/src/chat/native/cards/pageDrafts.ts (the phone keeps the same draft on its side), app/modals/modal_messages_and_toasts.rs `flush_gpui_quit_persistence` (the quit asks every page window to save before the links close).

use super::{GpuiVisualPageModalWindow, open_timing};
use crate::app::element::CefSurface;
use crate::app::gx_store::{
    RecordRead, RecordStore, RecordWrite, read_record_raw, remove_record, scan_record_raw,
    write_record,
};
use futures::FutureExt as _;
use gpui::{AsyncApp, BackgroundExecutor, Context, Task, WeakEntity, Window};
use serde_json::{Value, json};
use std::time::Duration;

const MIB: i64 = 1024 * 1024;

/// `protectedDisk`: the reader's own words, never evicted for room. An entry has room for the
/// largest draft gxserver takes (1 MiB, which the catalog counts twice over as UTF-16). A copy whose
/// page was never opened here again in 30 days is let go.
const KEPT_DRAFTS: RecordStore = RecordStore {
    id: "visualPageKeptDrafts",
    version: 1,
    max_entry_bytes: 4 * MIB,
    max_bytes: 32 * MIB,
    max_entries: 500,
    max_age_ms: Some(30 * 24 * 60 * 60 * 1000),
};
const KEPT_DRAFT_PREFIX: &str = "ghostex.visualPage.keptDraft.";

/// How often an open page is asked what it has not saved yet.
pub(crate) const READ_EVERY: Duration = Duration::from_secs(2);
/// How often a hidden page with an unsaved offline draft checks whether its retry landed.
const HIDDEN_RETRY_READ_EVERY: Duration = Duration::from_secs(10);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(1);
/// How long a page waits for a copy from before to be sent before it loads anyway.
const SEND_TIMEOUT: Duration = Duration::from_secs(3);

/// The page's draft not saved on its computer yet and its edit time, or that nothing is pending,
/// or that the page has no page API (not loaded yet, or an error page while the link is down),
/// with the page's path, so a reader of a browser that moves between pages knows whose it is.
const READ_PENDING: &str = r#"(()=>{try{var g=window.ghostex,p=location.pathname;if(!g||typeof g.__pending!=="function")return JSON.stringify({api:false,path:p});var d=g.__pending();return JSON.stringify(d?{api:true,path:p,draft:d,editedAt:typeof g.__pendingAt==="function"?g.__pendingAt():null}:{api:true,path:p,draft:null});}catch(e){return JSON.stringify({api:false});}})()"#;

/// The window's side of it.
#[derive(Default)]
pub(super) struct KeptDraft {
    /// The copy's key, for a page gxserver serves (`…/visual/<id>`).
    key: Option<String>,
    copy: Option<PageCopy>,
    /// A copy from before is being sent; the page loads after it (`create_surface`).
    sending: bool,
    create_when_sent: bool,
    _watch: Option<Task<()>>,
}

/// What an open page said it has not saved yet (`READ_PENDING`).
pub(crate) enum PageDraft {
    NoApi,
    Saved,
    Unsaved {
        draft: Value,
        edited_at: Option<u64>,
    },
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// `<machine>\u{1f}<page id>`: the page's id on the computer that serves it. A remote page's port
/// changes with every link, so the machine's id names it, not its address. The page window and
/// the Files view use the same key, so either sends what the other kept.
pub(crate) fn kept_key(machine_id: Option<&str>, page_id: &str) -> String {
    format!(
        "{KEPT_DRAFT_PREFIX}{}\u{1f}{page_id}",
        machine_id.unwrap_or("local")
    )
}

fn read_kept(key: &str) -> Option<String> {
    match read_record_raw(KEPT_DRAFTS, key, now_ms()) {
        Ok(RecordRead::Payload(raw)) => Some(raw),
        _ => None,
    }
}

/// Which pages have a kept copy on disk, held in memory so a page without one opens without
/// waiting for the client storage.
///
/// CDXC:SessionChat 2026-12-08 WHY:
/// Every page window open held its page until a background read of the client storage said whether a copy was kept (`send_kept_draft_first`), which took 44 to 211 ms on every open and 3 to 9 s while a large write held the storage. Nearly every page has no copy, so the window now asks this index first: it is read once from the storage (one prefix scan) and kept up to date by this file's own writes and removals, the only writers of these keys. A key it lists that is gone only costs the old wait; a key it misses never happens, because a write adds its key before the scan's result is merged in.
#[derive(Default)]
struct KeptIndex {
    /// The scan of the storage has been merged in.
    loaded: bool,
    keys: std::collections::HashSet<String>,
}

static KEPT_INDEX: std::sync::LazyLock<std::sync::Mutex<KeptIndex>> =
    std::sync::LazyLock::new(Default::default);

fn with_index<R>(f: impl FnOnce(&mut KeptIndex) -> R) -> R {
    let mut index = KEPT_INDEX
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    f(&mut index)
}

/// `Some(false)` when the index is loaded and has no copy for `key`; `None` while it is not loaded.
pub(crate) fn index_has(key: &str) -> Option<bool> {
    with_index(|index| index.loaded.then(|| index.keys.contains(key)))
}

/// Reads every kept key once (off the app's thread) and merges them into the index.
fn load_index() {
    if with_index(|index| index.loaded) {
        return;
    }
    let Ok(found) = scan_record_raw(KEPT_DRAFTS, KEPT_DRAFT_PREFIX, now_ms()) else {
        return;
    };
    with_index(|index| {
        index.keys.extend(found.into_iter().map(|(key, _)| key));
        index.loaded = true;
    });
}

/// Starts loading the index in the background, so the first page window opened after the app
/// started does not wait for it either.
pub(crate) fn warm_kept_index(background: &BackgroundExecutor) {
    if with_index(|index| index.loaded) {
        return;
    }
    background.spawn(async { load_index() }).detach();
}

fn index_remove(key: &str) {
    with_index(|index| {
        index.keys.remove(key);
    });
}

/// `(the page id of the page that answered, what it said)`.
fn read_answer(answer: &str) -> (Option<String>, PageDraft) {
    let Ok(answer) = serde_json::from_str::<Value>(answer) else {
        return (None, PageDraft::NoApi);
    };
    let page = answer["path"].as_str().and_then(super::page::page_id);
    if answer["api"].as_bool() != Some(true) {
        return (page, PageDraft::NoApi);
    }
    let draft = match answer.get("draft") {
        Some(draft) if draft.is_object() => PageDraft::Unsaved {
            draft: draft.clone(),
            edited_at: answer["editedAt"].as_u64(),
        },
        _ => PageDraft::Saved,
    };
    (page, draft)
}

/// The page's draft route, `<page address>/draft`, on the address the page loads from now.
fn draft_url(page_url: &str) -> String {
    let base = page_url
        .split(['?', '#'])
        .next()
        .unwrap_or(page_url)
        .trim_end_matches('/');
    format!("{base}/draft")
}

/// Posts `body` to the draft route: its status and answer, `None` when gxserver was not reached.
fn post_draft(agent: &ureq::Agent, url: &str, body: &str) -> Option<(u16, Value)> {
    let mut response = agent
        .post(url)
        .header("Content-Type", "application/json")
        .send(body)
        .ok()?;
    let status = response.status().as_u16();
    let answer = response
        .body_mut()
        .read_to_string()
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .unwrap_or(Value::Null);
    Some((status, answer))
}

/// Posts a kept copy as the page would (`{"draft", "editedAt"}`); true once gxserver settled it:
/// saved, no such page, or already answered, the page's own `settled`. When gxserver keeps a
/// later edit whose time is ahead of this computer's clock (another device's clock runs ahead), the
/// copy goes again just after it, as the page itself does (theme.rs `ahead`), so a slow clock here
/// never loses it.
fn post_kept(url: &str, body: &str) -> bool {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(SEND_TIMEOUT))
        .http_status_as_error(false)
        .proxy(None)
        .build();
    let agent = ghostex_gx_client::loopback_safe_agent(config);
    let Some((status, answer)) = post_draft(&agent, url, body) else {
        return false;
    };
    let settled = |status: u16| (200..300).contains(&status) || status == 404 || status == 409;
    if !settled(status) {
        return false;
    }
    if !(200..300).contains(&status) || answer["kept"].as_bool() != Some(false) {
        return true;
    }
    let stored = agent
        .get(url)
        .call()
        .ok()
        .and_then(|mut response| response.body_mut().read_to_string().ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|answer| answer["editedAt"].as_u64());
    let Some(stored) = stored.filter(|stored| *stored > now_ms().max(0) as u64) else {
        return true;
    };
    let Ok(mut again) = serde_json::from_str::<Value>(body) else {
        return true;
    };
    again["editedAt"] = json!(stored + 1);
    post_draft(&agent, url, &again.to_string()).is_some_and(|(status, _)| settled(status))
}

/// Sends the copy kept for `key` to the page at `page_url` and removes it once gxserver settled
/// it; a copy that could not be sent stays for the next open.
pub(crate) async fn send_kept(key: String, page_url: String, background: BackgroundExecutor) {
    background
        .spawn(async move {
            load_index();
            if index_has(&key) == Some(false) {
                return;
            }
            let Some(raw) = read_kept(&key) else {
                index_remove(&key);
                return;
            };
            // Nothing else writes the copy while its page has not loaded.
            if post_kept(&draft_url(&page_url), &raw)
                && read_kept(&key).as_deref() == Some(raw.as_str())
                && remove_record(&key).is_ok()
            {
                index_remove(&key);
            }
        })
        .await;
}

/// Asks the page in `surface` what it has not saved yet; `None` when it did not answer.
pub(crate) async fn read_page(
    surface: &WeakEntity<CefSurface>,
    cx: &mut AsyncApp,
) -> Option<(Option<String>, PageDraft)> {
    let mut pending = surface
        .update(cx, |surface, _| surface.evaluate_page_script(READ_PENDING))
        .ok()??;
    let timeout = cx.background_executor().timer(ANSWER_TIMEOUT);
    let answer = futures::select! {
        answer = (&mut pending.settled).fuse() => answer.ok().flatten(),
        _ = timeout.fuse() => None,
    };
    drop(pending);
    Some(read_answer(&answer?))
}

/// One page's copy on disk, as its reader keeps it.
pub(crate) struct PageCopy {
    key: String,
    /// The draft last kept, as JSON, so an unchanged one is not written again.
    written: Option<String>,
    /// The copy on disk came from this page as it is open now, so the page saving it lets it go.
    /// A copy from before that could not be sent stays until a send lands.
    from_page: bool,
}

impl PageCopy {
    pub(crate) fn new(key: String) -> Self {
        Self {
            key,
            written: None,
            from_page: false,
        }
    }

    /// Keeps what the page said it has not saved, or lets the copy go once the page saved it.
    pub(crate) async fn take(&mut self, draft: PageDraft, background: &BackgroundExecutor) {
        match draft {
            PageDraft::NoApi => {}
            PageDraft::Saved => {
                if self.from_page {
                    let key = self.key.clone();
                    background
                        .spawn(async move {
                            if remove_record(&key).is_ok() {
                                index_remove(&key);
                            }
                        })
                        .await;
                    self.written = None;
                    self.from_page = false;
                }
            }
            PageDraft::Unsaved { draft, edited_at } => {
                let draft_text = draft.to_string();
                if self.written.as_deref() == Some(draft_text.as_str()) {
                    return;
                }
                let edited_at = edited_at.unwrap_or(now_ms().max(0) as u64);
                let raw = json!({ "draft": draft, "editedAt": edited_at }).to_string();
                let key = self.key.clone();
                let stored = background
                    .spawn(async move {
                        // Listed before the write, so a scan merging in meanwhile never drops it.
                        with_index(|index| index.keys.insert(key.clone()));
                        matches!(
                            write_record(KEPT_DRAFTS, &key, &raw, now_ms()),
                            Ok(RecordWrite::Stored | RecordWrite::Unchanged)
                        )
                    })
                    .await;
                if stored {
                    self.written = Some(draft_text);
                    self.from_page = true;
                }
            }
        }
    }
}

impl KeptDraft {
    pub(super) fn new(page_id: Option<&str>, machine_id: Option<&str>) -> Self {
        Self {
            key: page_id.map(|page_id| kept_key(machine_id, page_id)),
            ..Self::default()
        }
    }

    /// The page waits for a copy from before to be sent; it is created once it was.
    pub(super) fn holds_page(&mut self) -> bool {
        if self.sending {
            self.create_when_sent = true;
        }
        self.sending
    }
}

impl GpuiVisualPageModalWindow {
    /// Sends a copy kept from before, then lets the page load; a copy that could not be sent stays
    /// for the next open. The copy is looked for off the app's thread, so a page with none waits
    /// only for that read.
    pub(super) fn send_kept_draft_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.kept.key.clone() else {
            return;
        };
        // No copy kept for this page: it loads at once (`KeptIndex`).
        if index_has(&key) == Some(false) {
            open_timing::mark("noKeptDraft");
            return;
        }
        self.kept.sending = true;
        let sent = send_kept(key, self.url.clone(), cx.background_executor().clone());
        cx.spawn_in(window, async move |this, cx| {
            sent.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.kept.sending = false;
                if std::mem::take(&mut this.kept.create_when_sent) {
                    this.create_surface(window, cx);
                }
            });
        })
        .detach();
    }

    /// Reads what the page has not saved yet every `READ_EVERY` while the window is shown. Once
    /// hidden, takes one final read (in case a remote link dropped right before hide), then pauses
    /// completely unless an unsaved offline draft is still waiting to land.
    pub(super) fn watch_pending_draft(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.kept.key.clone() else {
            return;
        };
        self.kept.copy = Some(PageCopy::new(key));
        self.spawn_pending_draft_watch(cx);
    }

    /// Resumes watching for unsaved drafts when a hidden page window is shown again.
    pub(super) fn resume_pending_draft_watch(&mut self, cx: &mut Context<Self>) {
        if self.kept.copy.is_some() && self.kept._watch.is_none() {
            self.spawn_pending_draft_watch(cx);
        }
    }

    fn spawn_pending_draft_watch(&mut self, cx: &mut Context<Self>) {
        self.kept._watch = Some(cx.spawn(async move |this, cx| {
            let mut hidden_checked = false;
            loop {
                let Ok(wait) = this.read_with(cx, |this, _| {
                    if this.hidden && hidden_checked {
                        HIDDEN_RETRY_READ_EVERY
                    } else {
                        READ_EVERY
                    }
                }) else {
                    return;
                };
                cx.background_executor().timer(wait).await;
                let Ok((hidden, surface)) = this.read_with(cx, |this, _| {
                    (
                        this.hidden,
                        this.surface.as_ref().map(|surface| surface.downgrade()),
                    )
                }) else {
                    return;
                };
                if !hidden {
                    hidden_checked = false;
                }
                let Some(surface) = surface else {
                    if hidden {
                        let _ = this.update(cx, |this, _| {
                            if this.hidden {
                                this.kept._watch = None;
                            }
                        });
                        return;
                    }
                    continue;
                };
                if let Some((_, draft)) = read_page(&surface, cx).await {
                    let Ok(Some(mut copy)) = this.update(cx, |this, _| this.kept.copy.take())
                    else {
                        return;
                    };
                    copy.take(draft, cx.background_executor()).await;
                    let has_unsaved = copy.written.is_some();
                    let stop = this
                        .update(cx, |this, _| {
                            this.kept.copy = Some(copy);
                            let pause = this.hidden && !has_unsaved;
                            if pause {
                                this.kept._watch = None;
                            }
                            pause
                        })
                        .unwrap_or(true);
                    if stop {
                        return;
                    }
                    if hidden {
                        hidden_checked = true;
                    }
                } else if hidden {
                    // Page couldn't answer while hidden; pause if no unsaved draft is held.
                    let stop = this
                        .update(cx, |this, _| {
                            let has_unsaved = this
                                .kept
                                .copy
                                .as_ref()
                                .is_some_and(|copy| copy.written.is_some());
                            let pause = this.hidden && !has_unsaved;
                            if pause {
                                this.kept._watch = None;
                            }
                            pause
                        })
                        .unwrap_or(true);
                    if stop {
                        return;
                    }
                    hidden_checked = true;
                }
            }
        }));
    }
}
