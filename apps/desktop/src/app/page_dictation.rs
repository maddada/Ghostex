//! Dictate in a Ghostex page's text boxes: the app gives a published page the app's own Dictate
//! (`voice_agent::Dictate`, the recording and gxserver's transcription the chat box uses), and
//! the page's question kit draws a microphone on each note, text and "Anything else?" box
//! (server/src/visual_pages/kit.rs). The kit asks through the page bridge (`page_dictation.js`);
//! the app answers with a `gx-dictation` event carrying the phase, the words or what went wrong,
//! and the kit types the words into the box the recording was started from. The floating page
//! window (app/window/visual_page_modal.rs) and the Files view's page
//! (app/native_docs/published_page.rs) each attach one to their page.
//!
//! CDXC:Dictate 2026-11-16 DECISION: User, of a page's questions form: "also can we get mic to be able to dictate in these fields in the inline html also". Every note box, text answer and "Anything else?" box of a page shows a microphone that dictates into that box, as the in-chat form's boxes do (Reply got one in 11.8.0, #627): press to record, press again to transcribe, Escape cancels, and so does the page leaving the screen (the recording is kept, as the chat box keeps it). The words go in at the caret (over the selection) the box had when the recording started, while its text is unchanged, and at its end otherwise. No new speech engine: the page reaches the app's Dictate, so the engine picked in Settings > Dictation transcribes, and the microphone shows only where the app dictates (`DICTATION_ENABLED`). The floating page window, the Files view's page and the phone's page sheet (apps/mobile/app/src/chat/native/cards/pageDictation.ts) all do this. A page cannot prove a press was the reader's, so a start is taken only while that page is on screen in the app the reader is using (`PageShown`); what it records goes back only into that page.
//! CDXC:Dictate 2026-11-16 SEE-ALSO: apps/desktop/src/app/native_chat/dictation.rs (the chat box's control and the switch), apps/desktop/src/app/voice_agent/dictation.rs (record first, transcribe second).
use crate::app::element::cef_surface::*;
use crate::app::pending_actions::PageSentFrom;
use crate::app::voice_agent::{Dictate, DictateEvent, DictatePhase};
use gpui::{App, AppContext as _, Entity, Subscription, Task};
use serde_json::{Value, json};
use std::rc::Rc;
use std::time::Duration;

/// Added to every document the page's browser loads, after the page bridge's queue.
const PAGE_DICTATION_SCRIPT: &str = include_str!("page_dictation.js");

/// Whether this build dictates: the chat box's switch, on the systems whose audio records.
const PAGE_DICTATION: bool = crate::app::native_chat::dictation::DICTATION_ENABLED
    && cfg!(any(
        target_os = "macos",
        target_os = "windows",
        target_os = "linux"
    ));

/// How often a running recording checks that its page is still on screen.
const SHOWN_CHECK: Duration = Duration::from_millis(500);

/// Whether the page is on screen in the window the reader is using: a start is taken only then,
/// and a recording whose page left the screen is cancelled.
pub(crate) type PageShown = Rc<dyn Fn(&mut App) -> bool>;

/// A page's Dictate and submit bridge, for as long as its browser lives.
pub(crate) struct PageDictation {
    dictate: Option<Entity<Dictate>>,
    /// Whether the page is on screen in the window the reader is using.
    shown: PageShown,
    _bridge: Option<Task<()>>,
    _watch: Option<Task<()>>,
    _events: Option<Subscription>,
    _phase: Option<Subscription>,
}

/// What the page's script adds for Dictate, for a window that installs one page bridge for
/// several readers (app/window/visual_page_modal/page_submit.rs).
pub(crate) const PAGE_DICTATION_BRIDGE_SCRIPT: &str = PAGE_DICTATION_SCRIPT;

impl PageDictation {
    /// Gives `surface`'s page the microphone (where enabled), video bridge, and Live page submit
    /// handoff into `pending_actions`. `change_sent` runs once the reader's request for a change is
    /// on its way, for the Files view to close the page (CDXC:LivePages 2026-12-24 in
    /// server/src/visual_pages/kit/setup.js), `show_again` shows the page after Undo on what it sent,
    /// and `ask_changes` hears the page's messages about its
    /// "Ask for changes" box (app/page_change_box.rs) while it is on screen.
    pub(crate) fn attach(
        surface: &Entity<CefSurface>,
        shown: PageShown,
        page_url: String,
        machine_id: Option<String>,
        change_sent: Rc<dyn Fn(&mut App)>,
        show_again: Rc<dyn Fn(&mut App)>,
        ask_changes: Rc<dyn Fn(&Value, &mut App)>,
        cx: &mut App,
    ) -> Option<Self> {
        // The Files viewer shares its single queue with the same submit + video host as the popup.
        let submit = crate::app::window::visual_page_modal::PAGE_SUBMIT_SCRIPT;
        let (permit, video) = CefSurface::video_bridge();
        let script = if PAGE_DICTATION {
            format!("{submit}\n{PAGE_DICTATION_SCRIPT}\n{video}")
        } else {
            format!("{submit}\n{video}")
        };
        let mut bridge = CefSurface::install_page_bridge(surface, &script, cx)?;
        let page = surface.downgrade();
        let mut dictation = Self::without_bridge(surface, shown.clone(), cx).unwrap_or(Self {
            dictate: None,
            shown,
            _bridge: None,
            _watch: None,
            _events: None,
            _phase: None,
        });
        let handle_dictation = dictation.message_handler();
        let on_screen = dictation.shown.clone();
        dictation._bridge = Some(cx.spawn(async move |cx| {
            while let Some(message) = bridge.next().await {
                let Ok(message) = serde_json::from_str::<Value>(&message) else {
                    continue;
                };
                let _ = cx.update(|cx| {
                    if message["permit"].as_str() == Some(&permit)
                        && message["payload"]["type"] == "liveVideo"
                    {
                        if let Some(page) = page.upgrade()
                            && let Some((handle, _)) = page.read(cx).video_bounds.get()
                        {
                            let _ = cx.update_window(handle, |_, window, cx| {
                                page.update(cx, |view, cx| {
                                    view.video_message(&page_url, &message["payload"], window, cx)
                                });
                            });
                        }
                        return;
                    }
                    if crate::app::page_change_box::is_change_box_message(&message) {
                        let expected = crate::app::window::visual_page_modal::page_id(&page_url);
                        if expected.is_some()
                            && message["path"]
                                .as_str()
                                .and_then(crate::app::window::visual_page_modal::page_id)
                                == expected
                            && on_screen(cx)
                        {
                            ask_changes(&message, cx);
                        }
                        return;
                    }
                    if crate::app::pending_actions::is_page_hand_off(&message) {
                        if let Some(expected_id) =
                            crate::app::window::visual_page_modal::page_id(&page_url)
                        {
                            let from_this_page = message["path"]
                                .as_str()
                                .and_then(crate::app::window::visual_page_modal::page_id)
                                .is_some_and(|id| id == expected_id);
                            if let Some(body) = message["body"].as_str().filter(|_| from_this_page)
                            {
                                let subject = message["title"]
                                    .as_str()
                                    .map(str::trim)
                                    .filter(|title| !title.is_empty())
                                    .unwrap_or("Page")
                                    .to_string();
                                crate::app::pending_actions::enqueue_live_page_hand_off(
                                    &message,
                                    &expected_id,
                                    &page_url,
                                    body,
                                    subject,
                                    machine_id.clone(),
                                    PageSentFrom::Page(show_again.clone()),
                                    cx,
                                );
                                if message["type"] == "change" {
                                    change_sent(cx);
                                }
                            }
                        }
                        return;
                    }
                    handle_dictation(&message, cx);
                });
            }
        }));
        Some(dictation)
    }

    /// The microphone for a page whose bridge (with `PAGE_DICTATION_BRIDGE_SCRIPT` in it) its
    /// window installed and reads itself, handing Dictate's messages to `take_message`; `None`
    /// where the app doesn't dictate.
    pub(crate) fn without_bridge(
        surface: &Entity<CefSurface>,
        shown: PageShown,
        cx: &mut App,
    ) -> Option<Self> {
        if !PAGE_DICTATION {
            return None;
        }
        let dictate = cx.new(|_| Dictate::new());
        let watch = cx.spawn({
            let dictate = dictate.downgrade();
            let shown = shown.clone();
            async move |cx| {
                loop {
                    cx.background_executor().timer(SHOWN_CHECK).await;
                    let alive = cx.update(|cx| {
                        let Some(dictate) = dictate.upgrade() else {
                            return false;
                        };
                        if dictate.read(cx).recording() && !shown(cx) {
                            dictate.update(cx, |dictate, cx| dictate.cancel(cx));
                        }
                        true
                    });
                    if !alive {
                        return;
                    }
                }
            }
        });
        let page = surface.downgrade();
        let events = cx.subscribe(&dictate, {
            let page = page.clone();
            move |_, event, cx| {
                let detail = match event {
                    DictateEvent::Text(text) => json!({ "text": text }),
                    DictateEvent::Failure { title, message } => {
                        json!({ "error": title, "message": message })
                    }
                    DictateEvent::MicrophoneNotAllowed => json!({
                        "error": "Allow the microphone first",
                        "message": "macOS blocks it. Allow it in Settings > System > Permissions.",
                    }),
                };
                tell_page(&page, &detail, cx);
            }
        });
        // The page hears of a phase only when it changes. Dictate notifies on every 50 ms level
        // tick while it records (for the chat box's waveform), and the kit redraws its microphone
        // on each phase it hears.
        //
        // CDXC:Dictate 2026-11-21 WHY: User: "pressing on this button to stop transcription often does nothing (until after few clicks)". Every tick went to the page as `{phase:"recording"}` and the kit rewrote the button's icon, so a press longer than 50 ms ended on a new icon and Chromium fired no click (a press under 50 ms got through, hence "after a few clicks").
        let told = std::cell::Cell::new(("", false));
        let phase = cx.observe(&dictate, move |dictate, cx| {
            let phase = dictate.read(cx).phase();
            let restorable = matches!(phase, DictatePhase::Cancelled { .. });
            let phase = match phase {
                DictatePhase::Starting => "starting",
                DictatePhase::Recording => "recording",
                DictatePhase::Transcribing => "transcribing",
                DictatePhase::Idle
                | DictatePhase::Failed { .. }
                | DictatePhase::Unavailable { .. }
                | DictatePhase::Notice { .. }
                | DictatePhase::Cancelled { .. } => "idle",
            };
            if told.replace((phase, restorable)) == (phase, restorable) {
                return;
            }
            // `restorable`: a cancel kept the recording, and "restore" brings it back
            // (CDXC:Dictate 2026-11-21 on `DictatePhase::Cancelled`). Older kits ignore it.
            tell_page(
                &page,
                &json!({ "phase": phase, "restorable": restorable }),
                cx,
            );
        });
        Some(Self {
            dictate: Some(dictate),
            shown,
            _bridge: None,
            _watch: Some(watch),
            _events: Some(events),
            _phase: Some(phase),
        })
    }

    /// The bridge can dispatch a message without borrowing the page that owns Dictate.
    pub(crate) fn message_handler(&self) -> impl Fn(&Value, &mut App) + use<> {
        let dictate = self.dictate.as_ref().map(Entity::downgrade);
        let shown = self.shown.clone();
        move |message, cx| {
            if let Some(dictate) = dictate.as_ref().and_then(gpui::WeakEntity::upgrade) {
                take_message(&dictate, &shown, message, cx);
            }
        }
    }

    /// Stops a recording without typing it (kept as dismissed); a transcription in flight types
    /// nothing either.
    pub(crate) fn cancel(&self, cx: &mut App) {
        if let Some(dictate) = &self.dictate {
            dictate.update(cx, |dictate, cx| dictate.cancel(cx));
        }
    }
}

/// A start or a restore only from a page on screen (the DECISION at the top).
fn take_message(dictate: &Entity<Dictate>, shown: &PageShown, message: &Value, cx: &mut App) {
    if message["type"] != "dictate" {
        return;
    }
    match message["action"].as_str().unwrap_or_default() {
        "cancel" => dictate.update(cx, |dictate, cx| dictate.cancel(cx)),
        // Restore after a cancel, from a page on screen like a start.
        "restore" if shown(cx) => dictate.update(cx, |dictate, cx| dictate.restore(cx)),
        "toggle" if shown(cx) => dictate.update(cx, |dictate, cx| dictate.toggle(cx)),
        _ => {}
    }
}

/// Hands the page a `gx-dictation` event with `detail`.
fn tell_page(page: &gpui::WeakEntity<CefSurface>, detail: &Value, cx: &mut App) {
    let (Some(page), Ok(detail)) = (page.upgrade(), serde_json::to_string(detail)) else {
        return;
    };
    let script =
        format!("window.dispatchEvent(new CustomEvent('gx-dictation',{{detail:{detail}}}));");
    page.update(cx, |page, _| page.execute_app_owned_script(&script));
}
