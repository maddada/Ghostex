//! What the page in the page window typed that its computer does not have yet, kept on this
//! computer's disk until it lands there.
//!
//! CDXC:SessionChat 2026-12-05 DECISION:
//! User approved Q548 A (no new UI): the desktop keeps a page's unsaved notes on disk until they land. While the window lives, shown or put aside, it reads the page's draft that has not reached its computer (`ghostex.__pending()` and its edit time, `__pendingAt()`, server/src/visual_pages/theme.rs) every couple of seconds and keeps it in the app's client storage; once the page says nothing is pending, the copy is removed. When that page opens in the window again, a copy left from before is posted to the page's `/draft` route first and the page loads after it, so a dropped link plus an app restart cannot lose what the reader typed.
//! CDXC:SessionChat 2026-12-05 WHY:
//! The page cannot keep a copy itself (it is sandboxed with an opaque origin, so its storage throws), and its last save at quit (`__flush`) has nowhere to go while the link to a remote page's computer is down. The copy carries the edit time, so gxserver keeps a later edit made elsewhere (the phone) over this older copy (store.rs `store_draft`). A page served by a gxserver from before `__pendingAt` gets the time it was read instead, which is never earlier than its edit.
//! SEE-ALSO: packages/client-storage/catalog.ts (`visualPageKeptDrafts`), apps/mobile/app/src/chat/native/cards/pageDrafts.ts (the phone keeps the same draft on its side), app/modals/modal_messages_and_toasts.rs `flush_gpui_quit_persistence` (the quit asks every page window to save before the links close).

use super::GpuiVisualPageModalWindow;
use crate::app::gx_store::{
    RecordRead, RecordStore, RecordWrite, read_record_raw, remove_record, write_record,
};
use futures::FutureExt as _;
use gpui::{Context, Task, Window};
use serde_json::{Value, json};
use std::time::Duration;

const MIB: i64 = 1024 * 1024;

/// `protectedDisk`: the reader's own words, never evicted. An entry has room for the largest draft
/// gxserver takes (1 MiB, which the catalog counts twice over as UTF-16).
const KEPT_DRAFTS: RecordStore = RecordStore {
    id: "visualPageKeptDrafts",
    version: 1,
    max_entry_bytes: 4 * MIB,
    max_bytes: 32 * MIB,
    max_entries: 500,
    max_age_ms: None,
};
const KEPT_DRAFT_PREFIX: &str = "ghostex.visualPage.keptDraft.";

/// How often the window asks the page what it has not saved yet.
const READ_EVERY: Duration = Duration::from_secs(2);
const ANSWER_TIMEOUT: Duration = Duration::from_secs(1);
/// How long the page waits for a copy from before to be sent before it loads anyway.
const SEND_TIMEOUT: Duration = Duration::from_secs(3);

/// The page's draft not saved on its computer yet and its edit time, or that nothing is pending,
/// or that the page has no page API (not loaded yet, or an error page while the link is down).
const READ_PENDING: &str = r#"(()=>{try{var g=window.ghostex;if(!g||typeof g.__pending!=="function")return JSON.stringify({api:false});var d=g.__pending();return JSON.stringify(d?{api:true,draft:d,editedAt:typeof g.__pendingAt==="function"?g.__pendingAt():null}:{api:true,draft:null});}catch(e){return JSON.stringify({api:false});}})()"#;

/// The window's side of it.
#[derive(Default)]
pub(super) struct KeptDraft {
    /// The copy's key, for a page gxserver serves (`…/visual/<id>`).
    key: Option<String>,
    /// The draft last kept, as JSON, so an unchanged one is not written again.
    written: Option<String>,
    /// The copy on disk came from this window's page, so the page saving it lets it go. A copy
    /// from before that could not be sent stays until a send lands.
    from_page: bool,
    /// A copy from before is being sent; the page loads after it (`create_surface`).
    sending: bool,
    create_when_sent: bool,
    _watch: Option<Task<()>>,
}

enum PageDraft {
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
/// changes with every link, so the machine's id names it, not its address.
fn kept_key(machine_id: Option<&str>, page_id: &str) -> String {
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

fn read_answer(answer: &str) -> PageDraft {
    let Ok(answer) = serde_json::from_str::<Value>(answer) else {
        return PageDraft::NoApi;
    };
    if answer["api"].as_bool() != Some(true) {
        return PageDraft::NoApi;
    }
    match answer.get("draft") {
        Some(draft) if draft.is_object() => PageDraft::Unsaved {
            draft: draft.clone(),
            edited_at: answer["editedAt"].as_u64(),
        },
        _ => PageDraft::Saved,
    }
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

/// Posts a kept copy as the page would (`{"draft", "editedAt"}`); true once gxserver settled it:
/// saved (or a later edit kept), no such page, or already answered, the page's own `settled`.
fn post_kept(url: &str, body: &str) -> bool {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(SEND_TIMEOUT))
        .http_status_as_error(false)
        .build();
    match ureq::Agent::new_with_config(config)
        .post(url)
        .header("Content-Type", "application/json")
        .send(body)
    {
        Ok(response) => {
            let status = response.status().as_u16();
            (200..300).contains(&status) || status == 404 || status == 409
        }
        Err(_) => false,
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
    /// for the next open.
    pub(super) fn send_kept_draft_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(key) = self.kept.key.clone() else {
            return;
        };
        let Some(raw) = read_kept(&key) else {
            return;
        };
        self.kept.sending = true;
        let url = draft_url(&self.url);
        let sent = cx
            .background_executor()
            .spawn(async move { post_kept(&url, &raw).then_some(raw) });
        cx.spawn_in(window, async move |this, cx| {
            let sent = sent.await;
            if let Some(raw) = sent {
                // Nothing else writes the copy while the page has not loaded.
                if read_kept(&key).as_deref() == Some(raw.as_str()) {
                    let _ = remove_record(&key);
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.kept.sending = false;
                if std::mem::take(&mut this.kept.create_when_sent) {
                    this.create_surface(window, cx);
                }
            });
        })
        .detach();
    }

    /// Reads what the page has not saved yet every `READ_EVERY` while the window lives.
    pub(super) fn watch_pending_draft(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.kept.key.clone() else {
            return;
        };
        self.kept._watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(READ_EVERY).await;
                let Ok(Some(mut pending)) = this.update(cx, |this, cx| {
                    this.surface
                        .as_ref()
                        .and_then(|surface| surface.read(cx).evaluate_page_script(READ_PENDING))
                }) else {
                    if this.upgrade().is_none() {
                        return;
                    }
                    continue;
                };
                let timeout = cx.background_executor().timer(ANSWER_TIMEOUT);
                let answer = futures::select! {
                    answer = (&mut pending.settled).fuse() => answer.ok().flatten(),
                    _ = timeout.fuse() => None,
                };
                drop(pending);
                let Some(answer) = answer else {
                    continue;
                };
                let Ok((written, from_page)) = this.update(cx, |this, _| {
                    (this.kept.written.clone(), this.kept.from_page)
                }) else {
                    return;
                };
                match read_answer(&answer) {
                    PageDraft::NoApi => {}
                    PageDraft::Saved => {
                        if from_page {
                            let key = key.clone();
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = remove_record(&key);
                                })
                                .await;
                            let _ = this.update(cx, |this, _| {
                                this.kept.written = None;
                                this.kept.from_page = false;
                            });
                        }
                    }
                    PageDraft::Unsaved { draft, edited_at } => {
                        let draft_text = draft.to_string();
                        if written.as_deref() == Some(draft_text.as_str()) {
                            continue;
                        }
                        let edited_at = edited_at.unwrap_or(now_ms().max(0) as u64);
                        let raw = json!({ "draft": draft, "editedAt": edited_at }).to_string();
                        let key = key.clone();
                        let stored = cx
                            .background_executor()
                            .spawn(async move {
                                matches!(
                                    write_record(KEPT_DRAFTS, &key, &raw, now_ms()),
                                    Ok(RecordWrite::Stored | RecordWrite::Unchanged)
                                )
                            })
                            .await;
                        if stored {
                            let _ = this.update(cx, |this, _| {
                                this.kept.written = Some(draft_text);
                                this.kept.from_page = true;
                            });
                        }
                    }
                }
            }
        }));
    }
}
