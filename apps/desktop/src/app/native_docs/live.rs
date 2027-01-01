//! The live Markdown editor (zorite-editor): creating it for a document, reacting to its edits,
//! following its links, switching Live and Source, and keeping the caret on screen.

use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context, Entity, Pixels, Window, px};
use serde_json::json;
use zorite_editor::{EditorEvent, EditorState};

use super::state::{DocsFileKind, DocsMarkdownMode};
use crate::GhostexGpuiApp;

/// The text of an open document, from whichever editor it has.
pub(crate) fn document_text(
    document: &super::state::DocsDocument,
    cx: &gpui::App,
) -> Option<String> {
    if let Some(live) = document.live.as_ref() {
        return Some(live.read(cx).text().to_string());
    }
    Some(document.editor.as_ref()?.read(cx).value().to_string())
}

/// Backspace, Delete, the arrows, Enter, Tab and the editing shortcuts are key bindings in the
/// editor's own key context; typed text arrives without them, so an editor with none of them bound
/// takes letters but not a single Backspace or arrow key.
fn bind_editor_keys(cx: &mut gpui::App) {
    static BOUND: std::sync::Once = std::sync::Once::new();
    BOUND.call_once(|| zorite_editor::bind_keys(cx));
}

impl GhostexGpuiApp {
    /// Builds the live editor for a Markdown document whose text has arrived.
    pub(crate) fn native_docs_create_live_editor(
        &mut self,
        path: &str,
        initial: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        super::fonts::register(cx);
        crate::terminal_gpui_engine::register_gpui_terminal_engine_fonts(cx);
        bind_editor_keys(cx);
        let p = self
            .native_docs
            .palette
            .clone()
            .unwrap_or_else(|| super::palette::DocsPalette::current(window));
        let live_mode = self
            .native_docs
            .document(path)
            .is_none_or(|document| document.mode == DocsMarkdownMode::Live);
        let style = super::editor_style::syntax_style(&p);
        let editor = cx.new(|cx| {
            let mut editor = EditorState::new(window, cx).with_text(initial);
            editor.set_tab_indent(2);
            editor.set_labels(super::editor_style::labels(), cx);
            if live_mode {
                editor.set_markdown_style(style, cx);
            }
            editor
        });
        // A Mermaid card's expand button opens the app's larger diagram view.
        let app = cx.entity().downgrade();
        let expand: super::mermaid_widget::MermaidExpand = std::rc::Rc::new(move |source, cx| {
            let _ = app.update(cx, |this, cx| {
                this.open_gpui_mermaid_diagram_modal(&json!({ "source": source }), cx);
            });
        });
        // Images resolve beside the file on the resource origin, which reaches an outside file's
        // folder through its grant's mount.
        let resource_path = self.native_docs_resource_path(path);
        super::blocks::install(
            &editor,
            &self.native_docs.blocks,
            resource_path.clone(),
            p.light,
            super::editor_style::mermaid_colors(&p),
            expand,
            cx,
        );
        let subscription = cx.subscribe_in(&editor, window, Self::native_docs_on_live_event);
        if let Some(document) = self.native_docs.document_mut(path) {
            document.tracked_text = Some(editor.read(cx).text().to_string());
            document.live = Some(editor.clone());
            document._live_subscription = Some(subscription);
        }
        // The blocks of a file that was open before are still waiting and don't ask again.
        crate::app::drawings::again();
        let scope = self.manage_docs_resource_scope();
        super::blocks::prerender(
            &editor,
            &self.native_docs.blocks,
            &resource_path,
            p.light,
            scope,
            cx,
        );
        self.native_docs_load_git_base(path, cx);
    }

    fn native_docs_on_live_event(
        &mut self,
        editor: &Entity<EditorState>,
        event: &EditorEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self
            .native_docs
            .documents
            .iter()
            .find(|document| document.live.as_ref() == Some(editor))
            .map(|document| document.path.clone())
        else {
            return;
        };
        match event {
            EditorEvent::Changed => {
                let text = editor.read(cx).text().to_string();
                let read_only = self
                    .native_docs
                    .document(&path)
                    .is_some_and(|document| document.read_only);
                if let Some(document) = self.native_docs.document_mut(&path)
                    && document.review_session_title.is_none()
                    && !read_only
                {
                    document.dirty = document.saved_text != text;
                }
                self.native_docs_follow_edit(&path, editor, &text, cx);
                if !read_only {
                    self.native_docs_schedule_draft_write(&path, cx);
                }
                self.native_docs_refresh_find(cx);
                self.native_docs_keep_caret_visible(window, cx);
                self.native_docs_notify(cx);
            }
            EditorEvent::SelectionChanged => {
                // The caret arriving inside a folded heading's section unfolds it, as on the Docs
                // page (`headingCollapse.ts`).
                let folded_around_caret = {
                    let state = editor.read(cx);
                    let text = state.text();
                    let cursor = state.cursor().min(text.len());
                    let row = text.as_bytes()[..cursor]
                        .iter()
                        .filter(|byte| **byte == b'\n')
                        .count();
                    state
                        .heading_folds()
                        .into_iter()
                        .find(|(_, hidden, folded)| *folded && hidden.contains(&row))
                        .map(|(heading, _, _)| heading)
                };
                if let Some(heading) = folded_around_caret {
                    editor.update(cx, |state, cx| state.toggle_heading_fold(heading, cx));
                }
                self.native_docs_keep_caret_visible(window, cx);
                self.native_docs_notify(cx);
            }
            EditorEvent::OpenLink(target) => self.native_docs_open_link(&path, target, window, cx),
            EditorEvent::LinkMenu { url, position } => {
                let computer = self
                    .native_docs_remote_project()
                    .map(|project| project.remote_machine_id);
                crate::app::link_menu::show_link_menu(url, computer, *position, window, cx);
            }
            EditorEvent::OpenWikiLink(target) => {
                let wanted = target
                    .split(['#', '|'])
                    .next()
                    .unwrap_or(target)
                    .trim()
                    .to_lowercase();
                let found = self
                    .native_docs
                    .entries
                    .iter()
                    .find(|entry| {
                        let name = entry.name.to_lowercase();
                        name == format!("{wanted}.md") || name == wanted
                    })
                    .map(|entry| entry.path.clone());
                if let Some(found) = found {
                    self.native_docs_open_external(found, cx);
                }
            }
            _ => {}
        }
    }

    /// A clicked link. Web pages open where chat links open (the "Open links in embedded
    /// browser" setting), email in the mail app, a link to another app asks first, and a link to
    /// a file (absolute, `~/`, `file://` or relative to this document, with or without a
    /// `#heading` or `:line`) opens in Files, in a tab beside this one.
    ///
    /// CDXC:Docs 2026-11-10 DECISION:
    /// User: "when i click on this it should open it in a new files tab". A click on a link to a local file opens that file in a new Files tab beside the current one (a file already open is shown in its own tab), a path that is not there says so in a notice, and a web link follows the chat's "Open links in embedded browser" setting. A plain click follows a link, like the view's other clickable things; on the link the caret is in (its raw `[text](url)` showing) a plain click places the caret, and Cmd-click (Ctrl-click off macOS) opens it.
    fn native_docs_open_link(
        &mut self,
        doc_path: &str,
        target: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = target.trim().trim_start_matches('<').trim_end_matches('>');
        if target.is_empty() || target.starts_with('#') {
            return;
        }
        if crate::app::helpers::gpui_terminal_link_is_web_url(target) {
            if crate::app::slack_links::open_clicked(target, None, cx) {
                return;
            }
            let remote_project = self.native_docs_remote_project();
            self.open_web_link(target, remote_project, false, false, window, cx);
            return;
        }
        let is_file_url = target
            .get(..7)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case("file://"));
        if !is_file_url && (target.contains("://") || target.starts_with("mailto:")) {
            if crate::app::helpers::gpui_link_is_web_or_email(target) {
                crate::app::helpers::gpui_open_external_url(target, cx);
            } else {
                // The link text hides the target (CDXC:Navigation 2026-11-05 in
                // session_chat/runnable_links.rs).
                self.open_other_app_link_after_confirming(
                    target.to_string(),
                    crate::app::session_chat::OtherAppLinkSource::Document,
                    window,
                    cx,
                );
            }
            return;
        }
        let Some(path) = self.native_docs_link_file_path(doc_path, target) else {
            self.dispatch_gpui_workspace_action_toast(
                "error",
                "Couldn't open that link",
                &format!("Files can't tell which file {target} points to."),
                cx,
            );
            return;
        };
        if window.modifiers().alt {
            self.native_docs_open_link_in_default_app(&path, cx);
            return;
        }
        let before = self.native_docs.documents.len();
        let shown = self.native_docs.active.as_deref().and_then(|active| {
            self.native_docs
                .documents
                .iter()
                .position(|d| d.path == active)
        });
        self.native_docs_open_absolute_path(&path, cx);
        // A newly opened file's tab goes right after the tab the link was clicked in.
        if self.native_docs.documents.len() == before + 1
            && let Some(shown) = shown
            && shown + 1 < before
        {
            let opened = self.native_docs.documents.remove(before);
            self.native_docs.documents.insert(shown + 1, opened);
            self.native_docs_persist_open_files(cx);
            self.native_docs_notify(cx);
        }
    }

    /// The project Files shows, when it is on another computer.
    fn native_docs_remote_project(
        &self,
    ) -> Option<crate::app::helpers::remote::types::GpuiRemoteProjectReference> {
        let project = self.native_docs.project.as_ref()?;
        crate::app::helpers::gpui_remote_project_reference_from_project_id(&project.project_id)
    }

    /// Opens a linked file (or folder) in this computer's default app for it, as Option-click
    /// (Alt-click off macOS) on a file link does.
    ///
    /// CDXC:Docs 2026-11-18 DECISION:
    /// User picked "Add Option-click (Alt-click) on a file link to open it in the default app": in Files, Option-click (Alt-click on Windows and Linux) on a link to a file, inside or outside the project, opens it in the system's default app instead of a Files tab; a plain or Cmd-click still opens it in Files (Q3888, Q3889).
    fn native_docs_open_link_in_default_app(&mut self, path: &Path, cx: &mut Context<Self>) {
        let remote = self.native_docs.project.as_ref().is_some_and(|project| {
            crate::app::helpers::gpui_remote_project_reference_from_project_id(&project.project_id)
                .is_some()
        });
        let error = if remote {
            Some("This file is on another computer, so it can't open in this computer's apps. A plain click opens it in Files.".to_string())
        } else if !path.exists() {
            Some(format!("Nothing exists at {}.", path.display()))
        } else {
            crate::app::helpers::gpui_spawn_os_open(path.as_os_str())
                .err()
                .map(|_| format!("Your computer couldn't open {}.", path.display()))
        };
        if let Some(error) = error {
            self.dispatch_gpui_workspace_action_toast(
                "error",
                "Couldn't open in the default app",
                &error,
                cx,
            );
        }
    }

    /// The file a link names, as an absolute path: `file://` and `~/` expanded, a relative link
    /// joined to the clicked document's folder, and a `#heading` or `:line` dropped when the path
    /// without it is the one that exists (on a remote project, which this computer cannot check,
    /// always dropped).
    fn native_docs_link_file_path(&self, doc_path: &str, target: &str) -> Option<PathBuf> {
        let project = self.native_docs.project.as_ref()?;
        let remote =
            crate::app::helpers::gpui_remote_project_reference_from_project_id(&project.project_id)
                .is_some();
        let absolute = |link: &str| -> Option<PathBuf> {
            if let Some(path) = super::open_file::typed_absolute_path(link) {
                return Some(path);
            }
            let Some(resolved) = super::blocks::resolve_image_path(doc_path, link) else {
                // A relative link that climbs above the project folder (#645): resolved from the
                // document's real folder, so it opens like a file outside the project does.
                if link.contains("://") || link.starts_with('/') {
                    return None;
                }
                let document = Path::new(doc_path);
                let document = if document.is_absolute() {
                    document.to_path_buf()
                } else {
                    project.absolute_path(document)
                };
                return Some(join_relative_link(document.parent()?, link));
            };
            let resolved = Path::new(&resolved);
            Some(if resolved.is_absolute() {
                resolved.to_path_buf()
            } else {
                project.absolute_path(resolved)
            })
        };
        let mut candidates = Vec::new();
        let without_heading = target.split_once('#').map_or(target, |(path, _)| path);
        for link in [target, without_heading] {
            let decoded = percent_encoding::percent_decode_str(link)
                .decode_utf8()
                .map(|text| text.into_owned())
                .unwrap_or_else(|_| link.to_string());
            for link in [link.to_string(), decoded] {
                let short = without_line_suffix(&link).to_string();
                candidates.push(link);
                candidates.push(short);
            }
        }
        let fallback = absolute(without_line_suffix(without_heading));
        if remote {
            return fallback;
        }
        candidates
            .iter()
            .filter(|link| !link.is_empty())
            .filter_map(|link| absolute(link))
            .find(|path| path.exists())
            .or(fallback)
    }

    /// Scrolls the document so the caret stays on screen after an edit or a caret move.
    pub(crate) fn native_docs_keep_caret_visible(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.native_docs.caret_follows += 1;
        let asked = self.native_docs.caret_follows;
        cx.on_next_frame(window, move |this, window, cx| {
            // Once per picture: each key since the last one would scroll from the same old place.
            if this.native_docs.caret_follows != asked {
                return;
            }
            // CDXC:Docs 2026-12-28 WHY: a line far from the view has a place and a height, but its text is laid out only once it comes near, so the caret's place in it is unknown. Giving up there left the page where it was after Ctrl+End and typing at once, or an undo further down: the line comes into view first, and the caret in it on the picture after.
            if !this.native_docs_scroll_to_caret(cx) && this.native_docs_scroll_to_caret_line(cx) {
                cx.on_next_frame(window, |this, _, cx| {
                    this.native_docs_scroll_to_caret(cx);
                });
            }
        });
    }

    /// Whether the caret's place is known; then it is on screen now.
    fn native_docs_scroll_to_caret(&mut self, cx: &mut Context<Self>) -> bool {
        let caret = (self.native_docs.active_document())
            .and_then(|document| document.live.as_ref())
            .and_then(|live| live.read(cx).caret_screen_bounds());
        let Some(caret) = caret else {
            return false;
        };
        self.native_docs_scroll_into_view(caret.top(), caret.bottom(), cx);
        true
    }

    fn native_docs_scroll_to_caret_line(&mut self, cx: &mut Context<Self>) -> bool {
        let top = (self.native_docs.active_document())
            .and_then(|document| document.live.as_ref())
            .and_then(|live| {
                let state = live.read(cx);
                state.offset_screen_top(state.cursor())
            });
        let Some(top) = top else {
            return false;
        };
        self.native_docs_scroll_into_view(top, top, cx);
        true
    }

    fn native_docs_scroll_into_view(
        &mut self,
        top: Pixels,
        bottom: Pixels,
        cx: &mut Context<Self>,
    ) {
        let Some(document) = self.native_docs.active_document() else {
            return;
        };
        let scroll = document.scroll.clone();
        let viewport = scroll.bounds();
        let mut offset = scroll.offset();
        let (top_margin, bottom_margin) = (px(24.0), px(96.0));
        if bottom + bottom_margin > viewport.bottom() {
            offset.y -= bottom + bottom_margin - viewport.bottom();
        } else if top - top_margin < viewport.top() {
            offset.y = (offset.y + (viewport.top() - (top - top_margin))).min(px(0.0));
        } else {
            return;
        }
        scroll.set_offset(offset);
        cx.notify();
    }

    /// Live or Source for a Markdown document: the same editor, with or without its rendering.
    pub(crate) fn native_docs_toggle_live(&mut self, path: &str, cx: &mut Context<Self>) {
        let p = self.native_docs.palette.clone();
        let Some(document) = self.native_docs.document_mut(path) else {
            return;
        };
        document.mode = match document.mode {
            DocsMarkdownMode::Live => DocsMarkdownMode::Source,
            DocsMarkdownMode::Source => DocsMarkdownMode::Live,
        };
        let live_mode = document.mode == DocsMarkdownMode::Live;
        if let (Some(editor), Some(p)) = (document.live.clone(), p) {
            editor.update(cx, |editor, cx| {
                if live_mode {
                    editor.set_markdown_style(super::editor_style::syntax_style(&p), cx);
                } else {
                    editor.clear_markdown_style(cx);
                }
            });
        }
        self.native_docs.highlights_stale = true;
        self.native_docs_notify(cx);
    }

    /// Re-applies the palette to every live editor after the appearance changed.
    pub(crate) fn native_docs_restyle_live_editors(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.native_docs.palette.clone() else {
            return;
        };
        let style = super::editor_style::syntax_style(&p);
        for document in &self.native_docs.documents {
            if document.kind != DocsFileKind::Markdown || document.mode != DocsMarkdownMode::Live {
                continue;
            }
            if let Some(editor) = document.live.clone() {
                let style = style.clone();
                editor.update(cx, |editor, cx| editor.set_markdown_style(style, cx));
            }
        }
    }

    /// The file's text at HEAD, for the git change stripe.
    fn native_docs_load_git_base(&mut self, path: &str, cx: &mut Context<Self>) {
        if super::entry::is_review_path(path) {
            return;
        }
        let generation = self.native_docs.generation;
        let request = self.native_docs_request("gitBaseline", json!({ "path": path }));
        let path = path.to_string();
        self.run_docs_files_request(request.to_string(), cx, move |this, response, cx| {
            if this.native_docs.generation != generation {
                return;
            }
            let baseline = &response["gitBaseline"];
            let base = (baseline["available"].as_bool() == Some(true))
                .then(|| baseline["baseText"].as_str().map(str::to_string))
                .flatten();
            let text = this
                .native_docs
                .document(&path)
                .and_then(|document| document_text(document, cx));
            if let Some(document) = this.native_docs.document_mut(&path) {
                document.changes_task = None;
                document.changes = base
                    .as_deref()
                    .zip(text.as_deref())
                    .map(|(base, text)| super::gutter::diff(base, text));
                document.git_base = base;
            }
            this.native_docs_notify(cx);
        });
    }
}

/// `link` (relative, `/`-separated) joined to `folder`, with its `.` and `..` folded in by name, as
/// the link reads: a `..` above the top of the computer stays at the top.
fn join_relative_link(folder: &Path, link: &str) -> PathBuf {
    let mut path = folder.to_path_buf();
    for segment in link.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            other => path.push(other),
        }
    }
    path
}

/// `link` without a trailing `:line` or `:line:column`.
fn without_line_suffix(link: &str) -> &str {
    let mut rest = link;
    for _ in 0..2 {
        match rest.rsplit_once(':') {
            Some((head, tail))
                if !head.is_empty()
                    && !tail.is_empty()
                    && tail.bytes().all(|b| b.is_ascii_digit()) =>
            {
                rest = head;
            }
            _ => break,
        }
    }
    rest
}
