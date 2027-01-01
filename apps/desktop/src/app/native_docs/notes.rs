//! Notes on documents (the Docs page's annotations): loading and saving the project's notes file,
//! adding, editing and removing notes, their highlights in the editor, and sending them to an
//! agent. The pure rules live in `annotations/`.

use std::time::{Duration, Instant};

use gpui::{
    AnyWindowHandle, AppContext as _, Bounds, ClipboardItem, Context, Entity, Hsla, Pixels,
    Subscription, Window, px, rgb,
};
use gpui_component::input::{InputEvent, TextareaState};
use serde_json::json;

use super::annotations::{
    DOCS_ANNOTATIONS_SAVE_DELAY_MS, DOCS_ANNOTATIONS_SIDECAR_PATH, DocsAnnotation,
    DocsAnnotationType, DocsFeedbackDocument, DocsFeedbackDocumentNames, DocsFeedbackScope,
    DocsNewAnnotation, DocsQuickLabelId, annotation_id, annotation_review_counts,
    capture_selection_quote, collect_annotation_ranges, format_annotation_feedback, now_ms,
    parse_docs_annotations_sidecar, random_hex_suffix, serialize_docs_annotations_sidecar_at,
};
use super::state::DocsFileKind;
use crate::GhostexGpuiApp;
use crate::app::helpers::{manage_chat_file_address, manage_chat_file_real_path};

/// How long Send's outcome stays on the button, and how long Clear stays armed.
pub(crate) const SEND_STATUS_DURATION: Duration = Duration::from_secs(4);
pub(crate) const CLEAR_ARM_DURATION: Duration = Duration::from_secs(3);
/// How long a note's text stays brighter after the Annotations list jumps to it.
pub(crate) const NOTE_FLASH_DURATION: Duration = Duration::from_millis(1200);

/// Where the last Send went, or why it did not.
#[derive(Clone, Debug)]
pub(crate) enum DocsSendStatus {
    Sending,
    Sent {
        delivery: &'static str,
        count: usize,
        files: usize,
    },
    Error(String),
    Notice(String),
}

/// The note composer: the text field and what the note will be attached to.
pub(crate) struct DocsComposer {
    /// The text field, made by the window that draws the composer (`native_docs_composer_input`).
    pub(crate) input: Option<DocsComposerInput>,
    /// What the field starts with, until it is made.
    pub(crate) initial: String,
    pub(crate) placeholder: &'static str,
    /// The selected source text; empty for a global comment.
    pub(crate) quote: String,
    /// The note being edited, if this is an edit rather than a new note.
    pub(crate) editing: Option<String>,
    /// Where the composer opens (the selection, or the global-comment button), in window
    /// coordinates. A composer about text in the document follows `range` instead.
    pub(crate) anchor: Bounds<Pixels>,
    /// The source range the note is about (the selection, or the edited note's text), which the
    /// composer is placed beside on every draw (`composer_placement.rs`).
    pub(crate) range: Option<std::ops::Range<usize>>,
    /// The document already scrolled (or did not need to) to show the text and the composer
    /// together; it scrolls once, when the composer opens.
    pub(crate) revealed: bool,
}

/// The composer's text field and the window it was made in. A text field starts its caret, and
/// notices focus, only in that window, so the composer's frosted window makes one of its own.
pub(crate) struct DocsComposerInput {
    pub(crate) state: Entity<TextareaState>,
    window: AnyWindowHandle,
    _subscription: Subscription,
}

/// A `#rrggbb` colour at `alpha`.
pub(crate) fn hex(color: &str, alpha: f32) -> Hsla {
    let value = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0xe2b340);
    Hsla::from(rgb(value)).opacity(alpha)
}

impl GhostexGpuiApp {
    /// Reads the project's notes file. A missing or unreadable file is an empty set of notes.
    pub(crate) fn native_docs_load_notes(&mut self, cx: &mut Context<Self>) {
        let generation = self.native_docs.generation;
        let request = self.native_docs_request(
            "read",
            json!({ "path": DOCS_ANNOTATIONS_SIDECAR_PATH, "deferGitBaseline": true }),
        );
        self.run_docs_files_request(request.to_string(), cx, move |this, response, cx| {
            if this.native_docs.generation != generation {
                return;
            }
            let content = response["file"]["content"].as_str().unwrap_or_default();
            let mut notes = parse_docs_annotations_sidecar(content, now_ms());
            this.native_docs.notes_saved_key = notes.stable_key();
            // Notes saved under an outside file's old `.ghostex-chat-file/<id>/` address move to
            // its real path; the next save writes them there.
            if let Some(project) = this.native_docs.project.as_ref() {
                let legacy = notes
                    .paths()
                    .filter(|path| manage_chat_file_address(path).is_some())
                    .map(str::to_string)
                    .collect::<Vec<_>>();
                for path in legacy {
                    if let Some(real) = manage_chat_file_real_path(&project.project_id, &path) {
                        notes.remap_for_move(&path, &real);
                    }
                }
            }
            this.native_docs.notes = notes;
            this.native_docs.notes_loaded = true;
            this.native_docs.highlights_stale = true;
            this.native_docs_notify(cx);
        });
    }

    /// Records a change to the notes: highlights refresh now, the file is written a moment later.
    pub(crate) fn native_docs_notes_changed(&mut self, cx: &mut Context<Self>) {
        self.native_docs.highlights_stale = true;
        if !self.native_docs.notes_loaded {
            return;
        }
        let generation = self.native_docs.generation;
        self.native_docs.notes_save_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(DOCS_ANNOTATIONS_SAVE_DELAY_MS))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.native_docs.generation != generation {
                    return;
                }
                let key = this.native_docs.notes.stable_key();
                if key == this.native_docs.notes_saved_key {
                    return;
                }
                // Review documents' notes live only in memory.
                let mut stored = this.native_docs.notes.clone();
                for path in stored.paths().map(str::to_string).collect::<Vec<_>>() {
                    if super::entry::is_review_path(&path) {
                        stored.remove(&path);
                    }
                }
                let content = serialize_docs_annotations_sidecar_at(&stored, now_ms());
                let request = this.native_docs_request(
                    "save",
                    json!({ "path": DOCS_ANNOTATIONS_SIDECAR_PATH, "content": content }),
                );
                this.run_docs_files_request(request.to_string(), cx, move |this, response, cx| {
                    if let Some(error) = response["error"].as_str() {
                        this.dispatch_gpui_workspace_action_toast(
                            "error",
                            "Couldn't save the notes",
                            error,
                            cx,
                        );
                    } else {
                        this.native_docs.notes_saved_key = key;
                    }
                });
            });
        }));
        self.native_docs_notify(cx);
    }

    /// The open document's notes.
    pub(crate) fn native_docs_active_notes(&self) -> &[DocsAnnotation] {
        self.native_docs
            .active
            .as_deref()
            .and_then(|path| self.native_docs.notes.get(path))
            .unwrap_or(&[])
    }

    /// The open Markdown document's editor text, which is what notes anchor into.
    fn native_docs_active_text(&self, cx: &gpui::App) -> Option<String> {
        let document = self.native_docs.active_document()?;
        (document.kind == DocsFileKind::Markdown).then_some(())?;
        super::live::document_text(document, cx)
    }

    /// Adds a note to the open document. `None` fields fall back to the selection.
    pub(crate) fn native_docs_add_note(
        &mut self,
        input: DocsNewAnnotation,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.native_docs.active.clone() else {
            return;
        };
        let now = now_ms();
        let Some(note) =
            DocsAnnotation::create(input, annotation_id(now, &random_hex_suffix()), now)
        else {
            return;
        };
        let mut notes = self
            .native_docs
            .notes
            .get(&path)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        notes.push(note);
        self.native_docs.notes.set(&path, notes);
        self.native_docs_notes_changed(cx);
    }

    /// The selected source text as a note quote, when the open Markdown editor has a selection,
    /// and where the selection is on screen.
    pub(crate) fn native_docs_selection_quote(
        &self,
        cx: &gpui::App,
    ) -> Option<(String, Bounds<Pixels>)> {
        let document = self.native_docs.active_document()?;
        if document.kind != DocsFileKind::Markdown {
            return None;
        }
        let editor = document.live.as_ref()?.read(cx);
        let range = editor.selected_range();
        if range.is_empty() {
            return None;
        }
        let quote = capture_selection_quote(editor.text(), range.start, range.end)?;
        let start = editor.bounds_for_offset(range.start)?;
        let end = editor.bounds_for_offset(range.end).unwrap_or(start);
        Some((quote, start.union(&end)))
    }

    /// A note from the selection toolbar (a redline or a quick label) needs no composer.
    pub(crate) fn native_docs_quick_note(
        &mut self,
        kind: DocsAnnotationType,
        label: Option<DocsQuickLabelId>,
        cx: &mut Context<Self>,
    ) {
        let Some((quote, _)) = self.native_docs_selection_quote(cx) else {
            return;
        };
        self.native_docs_add_note(
            DocsNewAnnotation {
                kind,
                quote,
                label_id: label,
                ..Default::default()
            },
            cx,
        );
    }

    /// Opens the composer for a new note on the selection (or a global one when `global`), or to
    /// edit an existing note. `initial` pre-fills the field (a key typed over the selection).
    pub(crate) fn native_docs_open_composer(
        &mut self,
        global_anchor: Option<Bounds<Pixels>>,
        editing: Option<String>,
        initial: &str,
        cx: &mut Context<Self>,
    ) {
        let (quote, anchor, range, text) = if let Some(id) = editing.as_deref() {
            let notes = self.native_docs_active_notes();
            let Some(index) = notes.iter().position(|note| note.id == id) else {
                return;
            };
            let note = &notes[index];
            let anchor = global_anchor.unwrap_or_default();
            // The edited note's text in the document, so the composer opens beside it.
            let range = self
                .native_docs
                .note_ranges
                .iter()
                .find(|found| found.annotation_index == index)
                .map(|found| found.range.clone());
            (note.quote.clone(), anchor, range, note.note.clone())
        } else if let Some(anchor) = global_anchor {
            (String::new(), anchor, None, initial.to_string())
        } else {
            let Some((quote, anchor)) = self.native_docs_selection_quote(cx) else {
                return;
            };
            let range = self
                .native_docs
                .active_document()
                .and_then(|document| Some(document.live.as_ref()?.read(cx).selected_range()));
            (quote, anchor, range, initial.to_string())
        };
        let placeholder = if quote.is_empty() {
            "Add a global comment"
        } else {
            "Add a comment"
        };
        self.native_docs.composer = Some(DocsComposer {
            input: None,
            initial: text,
            placeholder,
            quote,
            editing,
            anchor,
            range,
            revealed: false,
        });
        self.native_docs_notify(cx);
    }

    /// The composer's text field for `window`, the window drawing the composer. The first draw in
    /// a window makes the field there and focuses it; a field made in another window (the
    /// composer moved into or out of its frosted window) hands its text over.
    pub(crate) fn native_docs_composer_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<TextareaState>> {
        let composer = self.native_docs.composer.as_mut()?;
        let here = window.window_handle();
        if let Some(input) = composer.input.as_ref().filter(|input| input.window == here) {
            return Some(input.state.clone());
        }
        let text = composer.input.as_ref().map_or_else(
            || composer.initial.clone(),
            |input| input.state.read(cx).value().to_string(),
        );
        let placeholder = composer.placeholder;
        let state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .default_value(text)
        });
        let subscription = cx.subscribe_in(
            &state,
            window,
            |this: &mut Self, _input, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter {
                    secondary: true, ..
                } = event
                {
                    this.native_docs_commit_composer(window, cx);
                }
            },
        );
        let focus = state.clone();
        window.on_next_frame(move |window, cx| {
            focus.update(cx, |input, cx| input.focus(window, cx));
        });
        composer.input = Some(DocsComposerInput {
            state: state.clone(),
            window: here,
            _subscription: subscription,
        });
        Some(state)
    }

    /// The composer's text field when it was made for `window`.
    pub(crate) fn native_docs_composer_input_in(
        &self,
        window: AnyWindowHandle,
    ) -> Option<Entity<TextareaState>> {
        let input = self.native_docs.composer.as_ref()?.input.as_ref()?;
        (input.window == window).then(|| input.state.clone())
    }

    /// Add (or Save when editing): stores the note and closes the composer.
    ///
    /// CDXC:Docs 2026-09-15 DECISION:
    /// User: the composer button says "Add" while annotating, not "Submit", because a note is added to the list of annotations and only the Send action submits them to the agent. The OS chord (Cmd+Enter, Ctrl+Enter on Windows and Linux) that adds the note is shown to the left of the button, outside it, and the button itself is a plain neutral button, not a colored one. The label stays "Save" when editing an existing note.
    pub(crate) fn native_docs_commit_composer(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(composer) = self.native_docs.composer.take() else {
            return;
        };
        let text = composer.input.as_ref().map_or(composer.initial, |input| {
            input.state.read(cx).value().to_string()
        });
        if let Some(id) = composer.editing {
            if let Some(path) = self.native_docs.active.clone()
                && let Some(notes) = self.native_docs.notes.get_mut(&path)
                && let Some(note) = notes.iter_mut().find(|note| note.id == id)
            {
                note.edit_note(&text, now_ms());
                self.native_docs_notes_changed(cx);
            }
            return;
        }
        self.native_docs_add_note(
            DocsNewAnnotation {
                kind: DocsAnnotationType::Comment,
                quote: composer.quote,
                note: text,
                ..Default::default()
            },
            cx,
        );
        self.native_docs_notify(cx);
    }

    pub(crate) fn native_docs_close_composer(&mut self, cx: &mut Context<Self>) {
        if self.native_docs.composer.take().is_some() {
            self.native_docs_notify(cx);
        }
    }

    pub(crate) fn native_docs_remove_note(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(path) = self.native_docs.active.clone() else {
            return;
        };
        let notes: Vec<DocsAnnotation> = self
            .native_docs_active_notes()
            .iter()
            .filter(|note| note.id != id)
            .cloned()
            .collect();
        self.native_docs.notes.set(&path, notes);
        self.native_docs_notes_changed(cx);
    }

    /// Clear: the first click arms it for a few seconds, the second clears every note on the file.
    pub(crate) fn native_docs_clear_notes(&mut self, cx: &mut Context<Self>) {
        let armed = self
            .native_docs
            .clear_armed_until
            .is_some_and(|until| until > Instant::now());
        if !armed {
            self.native_docs.clear_armed_until = Some(Instant::now() + CLEAR_ARM_DURATION);
            self.native_docs_notify_after(CLEAR_ARM_DURATION, cx);
            self.native_docs_notify(cx);
            return;
        }
        self.native_docs.clear_armed_until = None;
        if let Some(path) = self.native_docs.active.clone() {
            self.native_docs.notes.set(&path, Vec::new());
            self.native_docs_notes_changed(cx);
        }
    }

    /// Recomputes the open editor's note highlights, and `note_ranges`, when its text or the notes
    /// changed.
    ///
    /// CDXC:Docs 2026-10-16 WHY:
    /// Finding the notes' quotes normalizes the whole document (2 to 3 ms for a 230 KB file with 5 to 30 notes in an optimized build, 14 to 17 ms in the dev build). The card over the note under the caret used to do that on every draw (each caret blink, scroll frame and keystroke), which made a long Markdown file sluggish once it had notes; it now looks the caret up in the ranges found here.
    pub(crate) fn native_docs_refresh_highlights(&mut self, cx: &mut Context<Self>) {
        if !self.native_docs.highlights_stale {
            return;
        }
        self.native_docs.highlights_stale = false;
        self.native_docs.note_ranges.clear();
        let Some(editor) = self
            .native_docs
            .active_document()
            .filter(|document| document.kind == DocsFileKind::Markdown)
            .and_then(|document| document.live.clone())
        else {
            return;
        };
        self.native_docs.note_ranges =
            collect_annotation_ranges(editor.read(cx).text(), self.native_docs_active_notes());
        let highlights = self.native_docs_note_highlights();
        editor.update(cx, |editor, cx| editor.set_note_highlights(highlights, cx));
    }

    /// A click on a card in the Annotations list: scrolls the document so the note's text sits a
    /// third of the way down (when it is not already comfortably in view) and briefly brightens
    /// its highlight. A global note, or one whose quote is no longer in the text, has nowhere to
    /// go. The list stays open so the next card is one click away.
    ///
    /// CDXC:Docs 2026-11-08 DECISION:
    /// GitHub #511: "Clicking an annotation does not take me to it." Clicking an annotation in the Files view's Annotations list scrolls the file to that annotation's text and briefly highlights it.
    pub(crate) fn native_docs_reveal_note(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(range) = self
            .native_docs
            .note_ranges
            .iter()
            .find(|found| found.annotation_index == index)
            .map(|found| found.range.clone())
        else {
            return;
        };
        let Some(document) = self.native_docs.active_document() else {
            return;
        };
        let Some(editor) = document.live.clone() else {
            return;
        };
        let scroll = document.scroll.clone();
        if let Some(top) = editor.read(cx).offset_screen_top(range.start) {
            let viewport = scroll.bounds();
            let header_bottom = super::document_view::HEADER_BOUNDS
                .with(|cell| cell.get())
                .bottom();
            let view_top = viewport.top().max(header_bottom);
            if top < view_top + px(24.0) || top > viewport.bottom() - px(96.0) {
                let target = view_top + (viewport.bottom() - view_top) / 3.0;
                let max = scroll.max_offset().y;
                let mut offset = scroll.offset();
                offset.y = (offset.y - (top - target)).clamp(-max, px(0.0));
                scroll.set_offset(offset);
            }
        }
        let started = Instant::now();
        self.native_docs.note_flash = Some((index, started));
        let highlights = self.native_docs_note_highlights();
        editor.update(cx, |editor, cx| editor.set_note_highlights(highlights, cx));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTE_FLASH_DURATION).await;
            let _ = this.update(cx, |this, cx| {
                // A later click restarted the flash; its own timer ends it.
                if this.native_docs.note_flash.map(|(_, at)| at) != Some(started) {
                    return;
                }
                this.native_docs.note_flash = None;
                let highlights = this.native_docs_note_highlights();
                if let Some(editor) = this
                    .native_docs
                    .active_document()
                    .and_then(|document| document.live.clone())
                {
                    editor.update(cx, |editor, cx| editor.set_note_highlights(highlights, cx));
                }
            });
        })
        .detach();
        self.native_docs_notify(cx);
    }

    /// The editor's highlights for `note_ranges`, in the open document's notes' colours.
    pub(crate) fn native_docs_note_highlights(
        &self,
    ) -> Vec<(std::ops::Range<usize>, Hsla, Option<Hsla>)> {
        let notes = self.native_docs_active_notes();
        let flash = self
            .native_docs
            .note_flash
            .filter(|(_, at)| at.elapsed() < NOTE_FLASH_DURATION)
            .map(|(index, _)| index);
        self.native_docs
            .note_ranges
            .iter()
            .filter_map(|found| {
                let note = notes.get(found.annotation_index)?;
                let color = note.color();
                let sent = !note.is_pending();
                let flashing = flash == Some(found.annotation_index);
                let alpha = if flashing {
                    0.6
                } else if sent {
                    0.14
                } else {
                    0.28
                };
                Some((
                    found.range.clone(),
                    hex(color, alpha),
                    (note.kind == DocsAnnotationType::Redline).then(|| hex(color, 0.82)),
                ))
            })
            .collect()
    }

    /// Send: new notes while there are any, else all of them again, to the agent session last
    /// clicked in the sidebar (or the clipboard).
    ///
    /// CDXC:Docs 2026-09-15 DECISION:
    /// User: the Send button can be pressed again and again. It sends the new notes while there are any, and once everything has been sent it sends all the notes again, instead of going dark with "Nothing new to send".
    pub(crate) fn native_docs_send_notes(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.native_docs.active.clone() else {
            return;
        };
        let notes = self.native_docs_active_notes().to_vec();
        if notes.is_empty() {
            self.native_docs_set_send_status(
                DocsSendStatus::Notice("Nothing to send".to_string()),
                cx,
            );
            return;
        }
        let counts = annotation_review_counts(&notes);
        let scope = if counts.pending > 0 {
            DocsFeedbackScope::Pending
        } else {
            DocsFeedbackScope::All
        };
        let content = self.native_docs_active_text(cx);
        let mut names = DocsFeedbackDocumentNames::new();
        let name = names.add(&path, &self.native_docs_display_path(&path));
        let feedback = format_annotation_feedback(
            &[DocsFeedbackDocument {
                name: &name,
                content: content.as_deref(),
                annotations: &notes,
            }],
            scope,
        );
        let ids_by_path = names.ids_by_path(&feedback);
        let origin = self
            .native_docs
            .active_document()
            .and_then(|document| document.origin_session.clone());
        self.native_docs_deliver_feedback(
            feedback.text,
            feedback.count,
            feedback.document_count,
            ids_by_path,
            origin,
            cx,
        );
    }

    fn native_docs_deliver_feedback(
        &mut self,
        text: String,
        count: usize,
        files: usize,
        ids_by_path: Vec<(String, Vec<String>)>,
        origin: Option<ghostex_gx_core::SessionKey>,
        cx: &mut Context<Self>,
    ) {
        self.native_docs_set_send_status(DocsSendStatus::Sending, cx);
        let generation = self.native_docs.generation;
        self.deliver_docs_annotation_feedback(text, origin, cx, move |this, delivery, cx| {
            if this.native_docs.generation != generation {
                return;
            }
            match delivery {
                Ok(delivery) => {
                    let sent_at = super::annotations::model::iso_timestamp_from_ms(now_ms());
                    if this.native_docs.notes.mark_sent(&ids_by_path, &sent_at) {
                        this.native_docs_notes_changed(cx);
                    }
                    this.native_docs_set_send_status(
                        DocsSendStatus::Sent {
                            delivery,
                            count,
                            files,
                        },
                        cx,
                    );
                }
                Err(error) => this.native_docs_set_send_status(DocsSendStatus::Error(error), cx),
            }
        });
    }

    fn native_docs_set_send_status(&mut self, status: DocsSendStatus, cx: &mut Context<Self>) {
        let transient = !matches!(status, DocsSendStatus::Sending);
        self.native_docs.send_status = Some((status, Instant::now()));
        if transient {
            self.native_docs_notify_after(SEND_STATUS_DURATION, cx);
        }
        self.native_docs_notify(cx);
    }

    /// Copy feedback: every note on the file to the clipboard, without marking any sent.
    pub(crate) fn native_docs_copy_feedback(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.native_docs.active.clone() else {
            return;
        };
        let notes = self.native_docs_active_notes().to_vec();
        let content = self.native_docs_active_text(cx);
        let mut names = DocsFeedbackDocumentNames::new();
        let name = names.add(&path, &self.native_docs_display_path(&path));
        let feedback = format_annotation_feedback(
            &[DocsFeedbackDocument {
                name: &name,
                content: content.as_deref(),
                annotations: &notes,
            }],
            DocsFeedbackScope::All,
        );
        cx.write_to_clipboard(ClipboardItem::new_string(feedback.text));
        crate::app::helpers::gpui_copy_feedback(cx);
    }
}

/// An attachment's `data:image/…;base64,` bytes and file extension.
fn attachment_bytes(
    attachment: &super::annotations::DocsAnnotationImage,
) -> Option<(Vec<u8>, &'static str)> {
    use base64::Engine as _;
    let (header, data) = attachment.data_url.split_once(',')?;
    let mime = header.strip_prefix("data:")?.split(';').next()?;
    let extension = match mime {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        _ => return None,
    };
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.trim())
        .ok()?;
    Some((bytes, extension))
}

thread_local! {
    /// Decoded attachment thumbnails by attachment id, so a card redraw reuses its picture.
    static ATTACHMENT_IMAGES: std::cell::RefCell<std::collections::HashMap<String, std::sync::Arc<gpui::Image>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// The picture of a note's image attachment, for its card.
pub(crate) fn attachment_image(
    attachment: &super::annotations::DocsAnnotationImage,
) -> Option<std::sync::Arc<gpui::Image>> {
    ATTACHMENT_IMAGES.with(|cache| {
        if let Some(image) = cache.borrow().get(&attachment.id) {
            return Some(image.clone());
        }
        let (bytes, extension) = attachment_bytes(attachment)?;
        let format = match extension {
            "png" => gpui::ImageFormat::Png,
            "jpg" => gpui::ImageFormat::Jpeg,
            "gif" => gpui::ImageFormat::Gif,
            "webp" => gpui::ImageFormat::Webp,
            "svg" => gpui::ImageFormat::Svg,
            _ => gpui::ImageFormat::Bmp,
        };
        let image = std::sync::Arc::new(gpui::Image::from_bytes(format, bytes));
        cache
            .borrow_mut()
            .insert(attachment.id.clone(), image.clone());
        Some(image)
    })
}

/// Opens a note's image attachment in the system's image viewer (the Docs page opened its
/// `data:` URL in a browser tab), from a copy in the temporary folder.
pub(crate) fn open_attachment(
    attachment: &super::annotations::DocsAnnotationImage,
    cx: &mut gpui::App,
) {
    let Some((bytes, extension)) = attachment_bytes(attachment) else {
        return;
    };
    let safe: String = attachment
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    let path = std::env::temp_dir().join(format!("ghostex-annotation-{safe}.{extension}"));
    if std::fs::write(&path, bytes).is_ok() {
        cx.open_with_system(&path);
    }
}
