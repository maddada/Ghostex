use super::state::NativeChatView;
use base64::Engine as _;
use gpui::{App, ClipboardEntry, ClipboardItem, Context, Entity, WeakEntity, Window};
use gpui_component::input::TextareaState;
use serde_json::json;

/// The field a paste lands in.
#[derive(Clone)]
pub(super) enum PasteInto {
    Composer,
    /// The async question's answer field: its key and state.
    Answer(String, Entity<TextareaState>),
    /// A question form's note or text box (`question_form.rs`), in the transcript or, with
    /// `modal`, in the Resources modal.
    Form {
        key: String,
        input: Entity<TextareaState>,
        modal: bool,
    },
    /// The Reply card's field (`reply_attachments.rs`).
    Reply(Entity<TextareaState>),
}

impl PasteInto {
    fn field(&self) -> Option<&Entity<TextareaState>> {
        match self {
            Self::Composer => None,
            Self::Answer(_, input) | Self::Form { input, .. } | Self::Reply(input) => Some(input),
        }
    }
}

impl NativeChatView {
    /// The `on_paste` hook of the composer (`answer: None`) and of the async question answer
    /// field (its key and state): pasted images and copied files become attachments, anything
    /// else falls through to the field as text.
    ///
    /// CDXC:Clipboard 2026-09-26 WHY: the paste is taken in the field's own `on_paste` hook, not by capturing the `Paste` action on the chat root, because in the browser a paste reaches the focused field as a DOM event carrying the clipboard item (GPUI's `InputHandler::paste`) and never dispatches the action. GPUI Kit offers that item to the same hook, deferred until after the field's own update, so the hook serves the desktop Cmd+V and the web paste alike and must not rely on running inside action dispatch.
    pub(super) fn paste_handler(
        chat: WeakEntity<Self>,
        answer: Option<(String, Entity<TextareaState>)>,
    ) -> impl Fn(&ClipboardItem, &mut Window, &mut App) -> bool + 'static {
        let target = answer.map_or(PasteInto::Composer, |(key, input)| {
            PasteInto::Answer(key, input)
        });
        move |clipboard, window, cx| {
            chat.update(cx, |chat, cx| {
                chat.paste_attachments(clipboard, target.clone(), window, cx)
            })
            .unwrap_or(false)
        }
    }

    /// The `on_paste` hook of a question form's note or text box: a pasted image or copied file
    /// is saved as the composer saves it and its reference written into the box
    /// (`finish_form_attachments`).
    pub(super) fn form_paste_handler(
        chat: WeakEntity<Self>,
        key: String,
        input: Entity<TextareaState>,
        modal: bool,
    ) -> impl Fn(&ClipboardItem, &mut Window, &mut App) -> bool + 'static {
        let target = PasteInto::Form { key, input, modal };
        move |clipboard, window, cx| {
            chat.update(cx, |chat, cx| {
                chat.paste_attachments(clipboard, target.clone(), window, cx)
            })
            .unwrap_or(false)
        }
    }

    /// Stamps when a `Paste` reached a chat field. The field reads the clipboard off the UI thread
    /// and hands the result to `paste_handler`, which logs a slow read
    /// (CDXC:Clipboard in helpers/clipboard_read.rs).
    pub(super) fn note_paste_started(
        &mut self,
        _: &gpui_component::input::Paste,
        _: &mut Window,
        _: &mut Context<Self>,
    ) {
        self.paste_started = Some(web_time::Instant::now());
    }

    /// Returns whether the paste was taken; `false` lets the field insert the text.
    ///
    /// CDXC:Clipboard 2026-11-06 WHY: User: "pasting an image here in chat on macos takes like 3 seconds for image to paste now". The image work is not what took the time: measured in release on a 3456x2234 Retina screenshot, the pasteboard read, the TIFF-to-PNG conversion, base64, gxserver's save and read back, the digest and the thumbnail come to about 120 ms, and CleanShot's copy (a file URL beside the picture) skips the upload entirely (`importNativeAttachments`). The chip appears after four trips through the one chat host thread (`attachmentsStarted`, the import's answer, `insertAttachments`, `loadImage`), and that thread was settling a long coordinator chat's whole transcript again, 20 to 30 seconds each time, whenever the sidebar's session order moved; the paste queued behind it. The fix is in the chat core (`same_names` in packages/gx-chat-core/src/event.rs, `ProjectionScope::seen_pictures` and `RecipientDirectory`); the user's own log showed the import-to-picture chain at about 50 ms with that thread free.
    pub(super) fn paste_attachments(
        &mut self,
        clipboard: &ClipboardItem,
        target: PasteInto,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        super::paste_watch::paste_arrived();
        if let Some(started) = self.paste_started.take() {
            crate::app::helpers::gpui_note_clipboard_read("chatPaste", started, Some(clipboard));
        }
        if !self.composer_ready {
            return false;
        }
        let images = clipboard
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::Image(image) => Some(image.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let external_paths = clipboard
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(&paths.0),
                _ => None,
            })
            .flatten()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        if images.is_empty() && external_paths.is_empty() {
            // Text the field inserts itself; references in it to files on another computer are
            // copied to the session's (carry_attachments.rs).
            if matches!(target, PasteInto::Composer) {
                let text = clipboard.text();
                if text
                    .as_deref()
                    .is_some_and(|value| self.offer_private_paste(value, window, cx))
                {
                    return true;
                }
                if self.take_long_paste(text.clone(), cx) {
                    return true;
                }
                if let Some(text) = text {
                    self.carry_pasted_attachments(&text, cx);
                }
            }
            return false;
        }
        if matches!(target, PasteInto::Answer(..))
            && (self.snapshot["asyncQuestions"]["submitting"] == true
                || self.snapshot["asyncQuestions"]["loading"] == true)
        {
            return true;
        }
        let selection = target.field().map(|input| {
            let state = input.read(cx);
            let text = state.value().to_string();
            let selected = state.selected_range();
            let start = super::byte_offset_to_utf16_clamped(&text, selected.start);
            let end = super::byte_offset_to_utf16_clamped(&text, selected.end);
            (text, start, end)
        });
        match &target {
            PasteInto::Answer(..) => {
                self.async_answer_echo.pending += 1;
                self.async_answer_echo.error = None;
                self.invoke(
                    json!({"type":"asyncQuestionImagesPending","pending":true}),
                    cx,
                );
                cx.notify();
            }
            PasteInto::Form { key, modal, .. } => self.form_paste_started(key, *modal, cx),
            PasteInto::Reply(input) => self.reply_paste_started(input, cx),
            PasteInto::Composer => {
                self.attach_to_composer(images, external_paths, cx);
                return true;
            }
        }
        let config = self.config.clone();
        let executor = cx.background_executor().clone();
        let task = cx.background_executor().spawn(async move {
            if config.machine_id != crate::app::gx_chat::LOCAL_MACHINE_ID
                && config.remote.is_none()
            {
                return (
                    Vec::new(),
                    Some("Connect to this computer to attach files or images.".to_owned()),
                );
            }
            let sleep = |delay| executor.timer(delay);
            if images.is_empty() {
                let params = json!({"paths":external_paths,"projectId":config.project_id,"sessionId":config.session_id});
                let imported = with_retries(
                    &SAVE_RETRY_DELAYS,
                    || async { super::attachments::import_paths(&config.remote, &params) },
                    sleep,
                )
                .await;
                return match imported {
                    Ok(paths) => (paths.as_array().cloned().unwrap_or_default(), None),
                    Err(error) => (Vec::new(), Some(error)),
                };
            }
            let mut paths = Vec::new();
            for (index, image) in images.into_iter().enumerate() {
                let prepared = match crate::app::helpers::clipboard_image::prepare_clipboard_image(
                    image.bytes(), image.format(),
                ) {
                    Ok(prepared) => prepared,
                    Err(error) => return (paths, Some(error)),
                };
                let params = json!({
                    "projectId":config.project_id, "sessionId":config.session_id,
                    "base64Data":base64::engine::general_purpose::STANDARD.encode(prepared.bytes),
                    "suggestedName":format!("clipboard-image-{}.{}", index+1, prepared.extension),
                });
                let saved = with_retries(
                    &SAVE_RETRY_DELAYS,
                    || async {
                        match super::rpc::request(config.remote.clone(), "/api/saveSessionChatImage", &params).await {
                            Ok(value) if value["path"].is_string() => Ok(value["path"].clone()),
                            Ok(_) => Err("The session machine did not return an image path".to_owned()),
                            Err(error) => Err(error["message"].as_str().unwrap_or("The image could not be attached").to_owned()),
                        }
                    },
                    sleep,
                )
                .await;
                match saved {
                    Ok(path) => paths.push(path),
                    Err(error) => return (paths, Some(error)),
                }
            }
            (paths, None)
        });
        cx.spawn_in(window, async move |chat, cx| {
            let (paths, error) = task.await;
            let _ = chat.update_in(cx, |chat, window, cx| match target {
                PasteInto::Answer(key, input) => chat.finish_answer_attachments(
                    key,
                    input,
                    selection.unwrap(),
                    paths,
                    error,
                    window,
                    cx,
                ),
                PasteInto::Form { key, modal, .. } => chat.finish_form_attachments(
                    key,
                    modal,
                    selection.unwrap(),
                    paths,
                    error,
                    window,
                    cx,
                ),
                PasteInto::Reply(input) => {
                    chat.finish_reply_attachments(input, selection.unwrap(), paths, error, cx)
                }
                // Taken by `attach_to_composer` above (composer_attach.rs).
                PasteInto::Composer => {}
            });
        })
        .detach();
        true
    }
}

/// The pauses before the second and third tries at saving a picture pasted into a Reply card,
/// a question form's box or the async answer field.
///
/// CDXC:Clipboard 2026-12-13 WHY: User: "when i paste an image here in the reply box i often see a
/// message saying pasting failed in red, but if i just paste again then it works, so please make
/// it retry". The red line came from `insertAnswerAttachments` sent to the chat host thread with
/// `ChatRuntimeWorker::query`, which answers nothing at once while that thread is busy (its
/// per-paint rule), and the thread is nearly always busy just after a paste; a second paste found
/// it idle. That edit is a pure function of its arguments, so it now runs right here
/// (`insert_answer_attachments`). A save that fails on the way (gxserver busy or reconnecting)
/// is also tried twice more before any error shows, as the chat box retries its own.
pub(super) const SAVE_RETRY_DELAYS: [std::time::Duration; 2] = [
    std::time::Duration::from_millis(150),
    std::time::Duration::from_millis(400),
];

/// Runs `attempt`, and again after each of `delays` while it keeps failing; the last answer.
pub(super) async fn with_retries<T, A, AF, S, SF>(
    delays: &[std::time::Duration],
    mut attempt: A,
    sleep: S,
) -> Result<T, String>
where
    A: FnMut() -> AF,
    AF: std::future::Future<Output = Result<T, String>>,
    S: Fn(std::time::Duration) -> SF,
    SF: std::future::Future<Output = ()>,
{
    let mut result = attempt().await;
    for delay in delays {
        if result.is_ok() {
            break;
        }
        sleep(*delay).await;
        result = attempt().await;
    }
    result
}

/// `insertAnswerAttachments(current, paths, original, start, end, others?)` as `{text, caret}`,
/// computed in place: it reads no chat state, so it never waits on (or fails for) a busy chat
/// host thread.
pub(super) fn insert_answer_attachments(
    arguments: &[serde_json::Value],
) -> Option<serde_json::Value> {
    let edit = ghostex_gx_chat_core::query::answer_attachments_edit(arguments)?;
    serde_json::to_value(&edit).ok()
}

/// `removeChatReference(current, start, end)` as `{text, caret}`, computed in place for the same
/// reason as [`insert_answer_attachments`]: a pill's remove must not do nothing while the chat
/// host thread is busy.
pub(super) fn remove_chat_reference(arguments: &[serde_json::Value]) -> Option<serde_json::Value> {
    let edit = ghostex_gx_chat_core::query::chat_reference_removal(arguments)?;
    serde_json::to_value(&edit).ok()
}

/// The uploading tiles of composer pastes, counted by the view itself.
///
/// CDXC:Clipboard 2026-11-06 WHY: the tile used to wait for the chat host to count the paste
/// (`attachmentsStarted` or `attachPaths` in the core's `pendingAttachments`), so a host busy with
/// another chat's transcript held the chip back for as long as that took (the 3 seconds the user
/// saw; CDXC:Clipboard on `paste_attachments`). The view counts each paste from the frame it
/// handles Cmd+V, until the chat box takes the paste's references or the paste ends without any,
/// and the tiles show the larger of its count and the host's. Only the composer's pastes: an
/// answer field or a form note already counts its own.
#[derive(Debug, Default)]
pub(super) struct PasteTiles {
    /// The id the next paste is named by, for the chat core (`attachmentsStarted`).
    next: u64,
    /// Pastes whose files are still being saved or imported, by id.
    saving: Vec<u64>,
    /// Pastes a send took while they were still on their way: their files go with that message
    /// (packages/gx-chat-core/src/composer/attaching.rs), so the chat box shows no tile for them.
    claimed: Vec<u64>,
    /// Saved pastes whose references the chat box has not received yet.
    inserting: u64,
}

impl PasteTiles {
    /// A paste began; answers the id the chat core knows it by.
    pub(super) fn started(&mut self) -> u64 {
        self.next += 1;
        self.saving.push(self.next);
        self.next
    }

    /// A send left the chat box: every paste still on its way goes with it, as the chat core
    /// counts it. Answers whether any did.
    pub(super) fn claim_all(&mut self) -> bool {
        let any = !self.saving.is_empty();
        self.claimed.append(&mut self.saving);
        any
    }

    /// Paste `id`'s files are saved; with `references`, its tile stays until they reach the chat
    /// box. Answers whether a send took it, so its references go to that message instead. A
    /// drop's import (which this view did not count) changes nothing.
    pub(super) fn finished(&mut self, id: Option<u64>, references: bool) -> bool {
        let Some(id) = id else {
            return false;
        };
        if let Some(at) = self.claimed.iter().position(|claimed| *claimed == id) {
            self.claimed.remove(at);
            return true;
        }
        let Some(at) = self.saving.iter().position(|saving| *saving == id) else {
            return false;
        };
        self.saving.remove(at);
        if references {
            self.inserting += 1;
        }
        false
    }

    /// The chat box received text from the core: a waiting paste's references are in it.
    pub(super) fn inserted(&mut self) {
        self.inserting = self.inserting.saturating_sub(1);
    }

    /// Pastes still on their way into the chat box itself.
    pub(super) fn in_flight(&self) -> usize {
        self.saving.len()
    }

    /// Whether any composer paste or upload is still saving, claimed by an optimistic send
    /// awaiting `attachmentsFinished`, or waiting for its references to land in the chat box.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(super) fn has_pending(&self) -> bool {
        !self.saving.is_empty() || !self.claimed.is_empty() || self.inserting > 0
    }

    /// How many uploading tiles to show, given what the host counts.
    pub(super) fn shown(&self, host_pending: u64) -> u64 {
        host_pending.max(self.saving.len() as u64 + self.inserting)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        PasteTiles, SAVE_RETRY_DELAYS, insert_answer_attachments, remove_chat_reference,
        with_retries,
    };
    use serde_json::json;
    use std::cell::{Cell, RefCell};

    #[test]
    fn a_save_that_fails_once_is_tried_again_before_any_error_shows() {
        let tries = Cell::new(0);
        let slept = RefCell::new(Vec::new());
        let result = futures::executor::block_on(with_retries(
            &SAVE_RETRY_DELAYS,
            || {
                tries.set(tries.get() + 1);
                let n = tries.get();
                async move { if n < 2 { Err("busy".to_owned()) } else { Ok(n) } }
            },
            |delay| {
                slept.borrow_mut().push(delay);
                async {}
            },
        ));
        assert_eq!(result, Ok(2));
        assert_eq!(tries.get(), 2);
        assert_eq!(*slept.borrow(), vec![SAVE_RETRY_DELAYS[0]]);
    }

    #[test]
    fn a_save_that_keeps_failing_shows_its_last_error_after_three_tries() {
        let tries = Cell::new(0);
        let result: Result<(), String> = futures::executor::block_on(with_retries(
            &SAVE_RETRY_DELAYS,
            || {
                tries.set(tries.get() + 1);
                let n = tries.get();
                async move { Err(format!("fail {n}")) }
            },
            |_| async {},
        ));
        assert_eq!(result, Err("fail 3".to_owned()));
        assert_eq!(tries.get(), 3);
    }

    #[test]
    fn a_save_that_works_at_once_never_waits() {
        let result = futures::executor::block_on(with_retries(
            &SAVE_RETRY_DELAYS,
            || async { Ok::<_, String>(1) },
            |_| -> std::future::Ready<()> { panic!("no wait expected") },
        ));
        assert_eq!(result, Ok(1));
    }

    #[test]
    fn a_picture_reference_is_removed_without_the_chat_host() {
        let text = "see [Image #1](/tmp/a.png) now";
        let start = "see ".encode_utf16().count();
        let end = "see [Image #1](/tmp/a.png)".encode_utf16().count();
        let result =
            remove_chat_reference(&[json!(text), json!(start), json!(end)]).expect("an edit");
        let left = result["text"].as_str().expect("text");
        assert!(!left.contains("/tmp/a.png"), "{left}");
        assert!(result["caret"].as_u64().is_some());
    }

    #[test]
    fn the_pasted_picture_reference_is_written_without_the_chat_host() {
        let result = insert_answer_attachments(&[
            json!("hi "),
            json!(["/tmp/a.png"]),
            json!("hi "),
            json!(3),
            json!(3),
        ])
        .expect("an edit");
        let text = result["text"].as_str().expect("text");
        assert!(text.starts_with("hi "), "{text}");
        assert!(text.contains("[Image #1](/tmp/a.png)"), "{text}");
        assert!(result["caret"].as_u64().is_some());
    }

    #[test]
    fn a_paste_shows_its_tile_before_the_host_counts_it_until_its_references_arrive() {
        let mut tiles = PasteTiles::default();
        let id = tiles.started();
        assert_eq!(tiles.shown(0), 1);
        tiles.finished(Some(id), true);
        // Saved, the host has not answered yet: the tile stays.
        assert_eq!(tiles.shown(0), 1);
        tiles.inserted();
        assert_eq!(tiles.shown(0), 0);
        // The host's own count still shows when it is the larger.
        assert_eq!(tiles.shown(2), 2);
    }

    #[test]
    fn a_failed_paste_or_a_drop_leaves_no_tile_behind() {
        let mut tiles = PasteTiles::default();
        let id = tiles.started();
        tiles.finished(Some(id), false);
        assert_eq!(tiles.shown(0), 0);
        // A drop's import finishing, and text the chat box gets for other reasons, count nothing.
        tiles.finished(None, true);
        tiles.inserted();
        assert_eq!(tiles.shown(0), 0);
    }
}
