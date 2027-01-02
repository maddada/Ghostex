//! The chat box of every view one chat is open in (two windows, or the standard window and
//! Islands), kept the same: what is typed, sent or put back in one is what the others hold.
//!
//! CDXC:Drafts 2026-12-23 WHY:
//! The views of a chat share one core, but each keeps the text and the draft identity of its own
//! box, read once when it opened. Text typed in one never reached the other, and typing there then
//! went on from the older text under the same draft, whose revisions gxserver refuses to hold with
//! two texts. The host tells this what each view's calls and requests leave in its box, and hands a
//! view that is behind the draft it is `owed`, hidden views too: an upload that lands in a hidden
//! view is written into the text that view holds.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::effect::{HostRequest, RequestKind};

/// `HostRequest::method` of an owed draft: the view takes it without taking the keyboard, which
/// the `handoff` of the same kind does.
pub const FROM_ANOTHER_VIEW: &str = "view";

/// A chat box's text and its `{draftId, revision}`; no version for a box a send just emptied, which
/// starts a draft of its own.
#[derive(Clone, Debug, PartialEq)]
struct Held {
    text: Arc<str>,
    version: Value,
}

/// What the views of one chat hold, by the host's id for each.
#[derive(Clone, Debug, Default)]
pub struct ViewDrafts {
    current: Option<Held>,
    views: BTreeMap<u64, Held>,
}

impl ViewDrafts {
    /// `view` called the chat with `action`.
    pub fn called(&mut self, view: u64, action: &Value) {
        let version = &action["draftVersion"];
        match action["type"].as_str() {
            Some("editDraft") => {
                let text = action["text"].as_str().unwrap_or_default();
                self.set(view, text, version.clone());
            }
            // The box is empty from Enter on. The same message named again, while the view waits
            // to see it taken, finds the next draft there.
            Some("send" | "queue" | "compact") if action["sendRequestId"].is_string() => {
                let same_draft = self.current.as_ref().is_none_or(|current| {
                    current.version["draftId"] == version["draftId"] || current.version.is_null()
                });
                if same_draft {
                    self.set(view, "", Value::Null);
                }
            }
            _ => {}
        }
    }

    /// The chat asks `view` for `request`, some of which change its box.
    pub fn asked(&mut self, view: u64, request: &HostRequest) {
        let params = &request.params;
        let param = |name: &str| params.get(name).cloned().unwrap_or(Value::Null);
        match request.kind {
            RequestKind::ComposerInit => {
                let entry = param("entry");
                let empty = entry["parked"] == true || entry["submitted"] == true;
                let held = Held {
                    text: entry["text"]
                        .as_str()
                        .filter(|_| !empty)
                        .unwrap_or_default()
                        .into(),
                    version: entry["version"].clone(),
                };
                self.current.get_or_insert_with(|| held.clone());
                self.views.insert(view, held);
            }
            RequestKind::DraftReceived => {
                let previous = param("previous");
                let untouched = self
                    .views
                    .get(&view)
                    .is_some_and(|held| previous.as_str() == Some(&*held.text));
                if untouched {
                    let text = param("content");
                    self.set(view, text.as_str().unwrap_or_default(), param("version"));
                }
            }
            RequestKind::DraftSubmitted if request.method == "handoff" => {
                let version = param("version");
                let untouched = self
                    .views
                    .get(&view)
                    .is_some_and(|held| held.version == version);
                if untouched {
                    self.set(view, "", param("nextVersion"));
                }
            }
            _ => {}
        }
    }

    /// The draft `view` has not got, which it holds from now on.
    pub fn owed(&mut self, view: u64) -> Option<HostRequest> {
        let current = self.current.as_ref()?;
        let held = self.views.get_mut(&view)?;
        if held == current {
            return None;
        }
        let previous = std::mem::replace(held, current.clone());
        let params = json!({
            "content": &*current.text,
            "version": current.version,
            "previous": &*previous.text,
        });
        Some(HostRequest {
            id: None,
            kind: RequestKind::DraftReceived,
            method: FROM_ANOTHER_VIEW.to_string(),
            params: match params {
                Value::Object(params) => params,
                _ => Default::default(),
            },
        })
    }

    /// `view` closed.
    pub fn forget(&mut self, view: u64) {
        self.views.remove(&view);
    }

    fn set(&mut self, view: u64, text: &str, version: Value) {
        let held = Held {
            text: text.into(),
            version,
        };
        self.current = Some(held.clone());
        self.views.insert(view, held);
    }
}

/// How long after its last letter a stored draft is still being typed.
const STILL_TYPING_MS: f64 = 10_000.0;

fn still_typing(written_at: Option<f64>, now_ms: f64) -> bool {
    written_at.is_some_and(|at| now_ms - at < STILL_TYPING_MS)
}

/// The stored draft a chat box opened with.
#[derive(Default)]
pub struct StoredDraft {
    text: String,
    /// It was being typed when the box opened, so letters typed ahead go on right behind it.
    still_typing: bool,
}

impl StoredDraft {
    pub fn new(text: &str, written_at: Option<f64>, now_ms: f64) -> Self {
        Self {
            text: text.to_string(),
            still_typing: still_typing(written_at, now_ms),
        }
    }
}

/// What a chat box holds that was typed in (`early`) before its stored draft was read. A draft
/// written a moment ago came over from another chat in the middle of a sentence
/// (`menus/draft_worktree_along.rs`), so the letters go on right behind it. An older one the user
/// did not see while typing, and a pill, stay apart from it.
pub fn join_early_text(draft: &str, written_at: Option<f64>, early: &str, now_ms: f64) -> String {
    if still_typing(written_at, now_ms) && !early.starts_with('[') {
        return format!("{draft}{early}");
    }
    crate::composer::review_comments::append_to_draft(draft, early)
}

/// What a chat box holds once the text its chat `starts` with is there, and what was `typed` for the
/// chat before it had a box. `draft` is what the box holds until then, which began as `stored`.
///
/// CDXC:Drafts 2026-12-28 WHY:
/// The text a chat starts with took the place of what the user had typed since. It goes first and apart, so that the rest goes on where they are typing.
pub fn opening_text(starts: &str, stored: &StoredDraft, typed: &str, draft: &str) -> String {
    let before = stored.text.as_str();
    let (before, last) = match draft.strip_prefix(before) {
        // Nothing was typed ahead: what the box holds is one text.
        _ if typed.is_empty() => ("", draft.to_string()),
        Some(since) if stored.still_typing => ("", format!("{before}{typed}{since}")),
        Some(since) if before.is_empty() => ("", format!("{typed}{since}")),
        Some(since) => (before, format!("{typed}{}", since.trim_start_matches('\n'))),
        // It was changed since.
        None => (draft, typed.to_string()),
    };
    let mut text = String::new();
    for part in [starts, before, last.as_str()] {
        if !part.trim().is_empty() {
            text = crate::composer::review_comments::append_to_draft(&text, part);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{opening_text, StoredDraft};

    fn stored(text: &str, still_typing: bool) -> StoredDraft {
        StoredDraft {
            text: text.to_string(),
            still_typing,
        }
    }

    #[test]
    fn nothing_typed_is_lost_when_the_starting_text_comes() {
        let none = stored("", false);
        let opens = |typed, draft| opening_text("Fix it.", &none, typed, draft);
        assert_eq!(opens("", "my wor"), "Fix it.\n\nmy wor");
        assert_eq!(opens("my w", "or"), "Fix it.\n\nmy wor");
        assert_eq!(opens("", ""), "Fix it.");
        assert_eq!(opening_text("", &none, "my w", "or"), "my wor");
    }

    #[test]
    fn a_stored_draft_the_user_goes_on_writing_stays_one_text() {
        for still_typing in [false, true] {
            let half = stored("please fix th", still_typing);
            assert_eq!(
                opening_text("Fix it.", &half, "", "please fix the bug"),
                "Fix it.\n\nplease fix the bug"
            );
        }
        let half = stored("please fix th", true);
        assert_eq!(
            opening_text("Fix it.", &half, "e b", "please fix thug"),
            "Fix it.\n\nplease fix the bug"
        );
    }

    #[test]
    fn an_older_draft_stays_apart_from_what_was_typed_ahead() {
        let old = stored("old", false);
        let opens = |typed, draft| opening_text("", &old, typed, draft);
        assert_eq!(opens("my w", "old\n\nor"), "old\n\nmy wor");
        assert_eq!(opens("my w", "changed"), "changed\n\nmy w");
        assert_eq!(opening_text("Fix it.", &old, "", "old"), "Fix it.\n\nold");
    }
}
