//! The shared clipboard where the system's web view shows the screen (macOS and Windows): copies go
//! over as commands to the viewer page, which belongs to the viewed computer and may be older than
//! this app.

use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::clipboard_sync::{self, ClipboardSync};
use super::local_clipboard::Copied;

/// The page answers at once, unless it was loaded anew in between.
const ANSWER_IN: Duration = Duration::from_secs(5);
/// The page takes no copy while its picture is not live, so a refused one is offered again.
const AGAIN_AFTER: Duration = Duration::from_millis(500);

#[derive(Default)]
pub(super) struct PageClipboard {
    /// The page's screen is connected, may be controlled, and shares its clipboard.
    offered: bool,
    sync: Option<ClipboardSync>,
    /// The page takes pictures, and leaves this computer's clipboard to the app. An older page
    /// takes text only and writes what was copied there itself.
    newer_page: bool,
    /// It takes formatted text too.
    formatted: bool,
    /// The page was told that the app has the clipboard, and whether it is shared.
    told: Option<bool>,
    asked: u64,
    /// The copy the page has not answered for yet: its request, its number, and when.
    asking: Option<(String, u64, Instant)>,
    not_before: Option<Instant>,
}

impl PageClipboard {
    /// The page's `state`. `share`: its screen is connected, may be controlled, and shares its
    /// clipboard.
    pub(super) fn page_state(&mut self, share: bool, state: &Value) {
        let can = |what: &str| {
            state["capabilities"]
                .as_array()
                .is_some_and(|all| all.iter().any(|able| able == what))
        };
        if !share || !can("clipboardBridgeV1") {
            // A lost connection comes back, maybe with a page that was loaded anew. What was copied
            // here before is not newer than what is there by then, so the watch goes on meanwhile.
            self.offered = false;
            self.asking = None;
            self.told = None;
            return;
        }
        self.newer_page = can("clipboardHostV1");
        self.formatted = can("clipboardFormattedV1");
        self.offered = true;
    }

    /// The next command for the page, and whether a copy was too large to go over.
    pub(super) fn look(&mut self) -> (Option<Value>, bool) {
        let shared = clipboard_sync::shared();
        if !self.offered {
            // Only the newest copy waits, however long the screen is away.
            if let Some(sync) = self.sync.as_mut().filter(|_| shared) {
                sync.look();
            }
            return (None, false);
        }
        if !shared {
            self.sync = None;
            self.asking = None;
        }
        if self.told != Some(shared) {
            self.told = Some(shared);
            let command = if self.newer_page {
                json!({ "t": "clipboardHost", "on": true, "shared": shared })
            } else {
                json!({ "olderPageClipboard": shared })
            };
            return (Some(command), false);
        }
        if !shared {
            return (None, false);
        }
        let sync = self.sync.get_or_insert_with(ClipboardSync::start);
        let too_large = sync.look();
        let now = Instant::now();
        if self
            .asking
            .as_ref()
            .is_some_and(|(_, _, at)| now.duration_since(*at) < ANSWER_IN)
            || self.not_before.is_some_and(|at| now < at)
        {
            return (None, too_large);
        }
        let Some((number, copy)) = sync.waiting() else {
            return (None, too_large);
        };
        let id = format!("shared-{}", self.asked);
        let command = match copy {
            Copied::Text(text) => json!({ "t": "clipboardSet", "id": id, "text": text }),
            Copied::Formatted { text, html } if self.formatted => {
                json!({ "t": "clipboardSet", "id": id, "text": text, "html": html })
            }
            Copied::Formatted { text, .. } => {
                json!({ "t": "clipboardSet", "id": id, "text": text })
            }
            Copied::Picture(png) if self.newer_page => {
                json!({ "t": "clipboardPicture", "id": id, "png": STANDARD.encode(png) })
            }
            Copied::Picture(_) => {
                sync.sent(number);
                return (None, too_large);
            }
        };
        self.asked += 1;
        self.asking = Some((id, number, now));
        (Some(command), too_large)
    }

    /// Puts what `page_said` returned on this computer's clipboard.
    pub(super) fn put(&self, copy: Copied, cx: &gpui::App) {
        match &self.sync {
            Some(sync) => sync.put(copy, cx),
            None => copy.put(cx),
        }
    }

    /// The page's answer to a copy, or what was copied there: returned when it belongs on this
    /// computer's clipboard.
    pub(super) fn page_said(&mut self, message: &Value) -> Option<Copied> {
        let sync = self.sync.as_mut()?;
        match message["t"].as_str()? {
            "clipboardResult" => {
                let id = message["id"].as_str()?;
                let (_, number, _) = self.asking.take_if(|(asked, ..)| asked == id)?;
                let again = matches!(
                    message["reason"].as_str(),
                    Some("inputPaused" | "disconnected")
                );
                if again {
                    self.not_before = Some(Instant::now() + AGAIN_AFTER);
                } else {
                    sync.sent(number);
                }
                None
            }
            // An older page puts it on the clipboard itself, and says so here too.
            "clipboard" => {
                let text = message["text"].as_str()?.to_string();
                let copy = match message["html"].as_str() {
                    Some(html) => Copied::Formatted {
                        text,
                        html: html.to_string(),
                    },
                    None => Copied::Text(text),
                };
                (sync.arrived(&copy) && self.newer_page).then_some(copy)
            }
            "clipboardCopied" => {
                let png = STANDARD.decode(message["png"].as_str()?).ok()?;
                let copy = Copied::Picture(png);
                sync.arrived(&copy).then_some(copy)
            }
            _ => None,
        }
    }
}
