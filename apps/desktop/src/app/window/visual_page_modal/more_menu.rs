//! The page window's ⋯ menu: Export page, Import answers, Open in browser and, while the page waits
//! for answers, Snooze with its lengths in a submenu, in one menu among the window's round
//! controls instead of a round button each.
//!
//! The page is a native CEF view that nothing drawn in this window can sit above, so the menu
//! always opens in a host window of its own (`FrostedHostKind::PageWindowMenu`) just under the ⋯
//! button: raised glass under window glass, a solid fill otherwise, with the page's title on top
//! and its rows in labelled sections (`more_menu_panel.rs`, CDXC:SessionChat 2026-11-25). On macOS
//! the host window casts the menu's soft shadow (`frosted_host.rs`).
//!
//! CDXC:SessionChat 2026-11-13 DECISION:
//! User: "in the desktop's floating Ghostex page window, add a ⋯ (three dots) button next to the close and minimize buttons, and move Export page, Import answers and Open externally (open in browser) into its menu instead of separate buttons. Same menu look as other Ghostex ⋯ menus." Supersedes the round Open in browser button of the 2026-11-04 DECISION in visual_page_modal.rs and the round Export button added the same day as exported pages (server/src/visual_pages/exported.rs). Since 2026-11-26 the Keep open pin sits between the ⋯ button and Hide (the user's "in live page swap pin with 3 dots button pls", the DECISION in visual_page_modal.rs `top_band`).
//! CDXC:SessionChat 2026-11-13 DECISION:
//! User: "add snooze to the inline page under the 3 dots menu (top). Also same, we need a snooze button for inline questions (Ghostex Forms)." Snooze is the dock's: For later with an end, the app's Snooze lengths (gx-protocol snooze.rs, gx-chat-core questions/later.rs `snooze_at`), sent to the session that published the page (gxserver's `readVisualPageSource` names it), so the page leaves the dock and the unanswered counts until gxserver brings it back, and the agent is told nothing. Snoozing closes the window. The form card's Snooze is apps/desktop/src/app/native_chat/question_form.rs.
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/menus.rs (the menu look), apps/desktop/src/app/native_chat/coordinator_board.rs `board_card_menu_panel` (the same rows in a host window), server/src/visual_pages/import.rs (Import answers).

use super::more_menu_panel::{
    MENU_WIDTH, MenuInk, MenuLine, SUBMENU_WIDTH, first_row_top, height, menu_lines, panel,
    row_letters, snooze_lines,
};
use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};
use crate::app::gx_store::gx_rpc;
use crate::app::window::frosted_host::{
    FrostedHostKind, hide_frosted_host, host_windows_blur, show_frosted_host,
};
use futures::FutureExt as _;
use ghostex_gx_protocol::snooze::{SNOOZE_CHOICES, SnoozeFor};
use gpui::{Bounds, Context, Pixels, Window, point, px, size};
use serde_json::json;
use std::rc::Rc;

/// Between the ⋯ button's bottom and the menu's top, and between the menu and its submenu.
const MENU_GAP: f32 = 6.0;
const SUBMENU_GAP: f32 = 4.0;
/// The answers an exported page gives are at most this long (gx-chat-core `page_import.rs`).
const ANSWERS_MAX_BYTES: u64 =
    ghostex_gx_chat_core::questions::page_import::EXPORTED_MAX_BYTES as u64;

#[derive(Clone, Copy)]
enum MoreAction {
    ShareLink,
    Export,
    Import,
    OpenInBrowser,
    Snooze,
    Star,
    CopyReference,
    ReferenceInChat,
    AskForChanges,
    SkipAll,
    Dismiss,
    Theme(&'static str),
}

/// The menu's actions, in the order of the panel's rows (`more_menu_panel::menu_lines`): Snooze
/// first while the page waits for answers.
fn actions(
    snooze: bool,
    star: Option<bool>,
    reference: (bool, bool),
    ask_for_changes: bool,
    skip_all: bool,
    dismiss: bool,
    theme: Option<&str>,
) -> Vec<MoreAction> {
    let mut actions = Vec::with_capacity(10);
    if snooze {
        actions.push(MoreAction::Snooze);
    }
    if dismiss {
        actions.push(MoreAction::Dismiss);
    }
    if star.is_some() {
        actions.push(MoreAction::Star);
    }
    if reference.0 {
        actions.push(MoreAction::CopyReference);
    }
    if reference.1 {
        actions.push(MoreAction::ReferenceInChat);
    }
    if ask_for_changes {
        actions.push(MoreAction::AskForChanges);
    }
    if skip_all {
        actions.push(MoreAction::SkipAll);
    }
    if theme.is_some() {
        actions.extend([MoreAction::Theme("dark"), MoreAction::Theme("light")]);
    }
    actions.extend([
        MoreAction::ShareLink,
        MoreAction::Export,
        MoreAction::Import,
        MoreAction::OpenInBrowser,
    ]);
    actions
}

/// The open menu: where it is, its window, and whether its Snooze lengths show beside it.
#[derive(Clone, Copy)]
pub(super) struct OpenMoreMenu {
    pub(super) frame: Bounds<Pixels>,
    pub(super) parent: gpui::AnyWindowHandle,
    pub(super) snooze: bool,
    /// The page had the keyboard when the menu opened, so it gets it back after Escape.
    pub(super) page_had_keys: bool,
}

impl GpuiVisualPageModalWindow {
    /// Whether the menu offers Ask for changes: gxserver says the page can take one, or the page's
    /// bar shows it and the window's row has no room for it.
    fn offers_ask_for_changes(&self) -> bool {
        self.can_ask_for_changes || self.send_bar.ask_folded()
    }

    /// Whether the menu offers Snooze: the page still waits for answers and gxserver named the
    /// session that published it.
    fn can_snooze(&self) -> bool {
        self.questions_left && self.page_session.is_some()
    }

    /// Whether the menu offers Dismiss: the page is still on a list and gxserver named the session
    /// that published it.
    fn can_dismiss(&self) -> bool {
        self.can_withdraw && self.page_session.is_some()
    }

    /// Whether the page is starred, for the menu's Star page or Unstar page; `None` (no row) until
    /// gxserver named the page's session and said.
    fn star_state(&self) -> Option<bool> {
        self.page_session.as_ref().and(self.page_starred)
    }

    /// Whether the menu offers Copy reference (the page has an id) and Reference in chat (it also
    /// knows the chat whose card opened it).
    fn reference_rows(&self) -> (bool, bool) {
        let copy = self.page_id.is_some();
        (copy, copy && self.owner_chat.is_some())
    }

    /// The page's link for the chat box: `[<its title>](page:<id>)` (gx-chat-core
    /// `item_references.rs`, CDXC:SessionChat 2026-11-25 there).
    fn page_reference(&self) -> Option<String> {
        ghostex_gx_chat_core::transcript::item_references::page_link(
            &self.title,
            self.page_id.as_deref()?,
        )
    }

    /// The menu's lines for this page as it is now.
    fn more_menu_lines(&self) -> Vec<MenuLine> {
        let age = self.page_created_ms.map(|created| {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(created, |now| now.as_millis() as i64);
            match ghostex_gx_chat_core::transcript::message_time::age_label(now, created).as_str() {
                "now" => "just now".to_string(),
                "yesterday" => "yesterday".to_string(),
                label => format!("{label} ago"),
            }
        });
        menu_lines(
            &self.title,
            age.as_deref(),
            self.can_snooze(),
            self.star_state(),
            self.reference_rows(),
            self.offers_ask_for_changes(),
            self.send_bar.skip_all_folded(),
            self.can_dismiss(),
            self.page_theme,
        )
    }

    /// Asks the page for its theme and whether the reader may switch it (`page::READ_PAGE_THEME`),
    /// then draws the open menu again with Dark and Light, or without them.
    pub(super) fn read_page_theme(&mut self, cx: &mut Context<Self>) {
        let Some(surface) = self.surface.as_ref().map(|surface| surface.downgrade()) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let Some(mut pending) = surface
                .update(cx, |surface, _| {
                    surface.evaluate_page_script(super::page::READ_PAGE_THEME)
                })
                .ok()
                .flatten()
            else {
                return;
            };
            let timeout = cx
                .background_executor()
                .timer(std::time::Duration::from_secs(1));
            let answer = futures::select! {
                answer = (&mut pending.settled).fuse() => answer.ok().flatten(),
                _ = timeout.fuse() => None,
            };
            drop(pending);
            let theme = answer.as_deref().and_then(super::page::switchable_theme);
            let _ = this.update(cx, |this, cx| {
                if this.page_theme != theme {
                    this.page_theme = theme;
                    this.refresh_more_menu(cx);
                }
            });
        })
        .detach();
    }

    /// Draws the open menu again at the height of its rows (Snooze, Star page or the page's age
    /// changed).
    pub(super) fn refresh_more_menu(&mut self, cx: &mut Context<Self>) {
        // Snooze or Star page may have come or gone since the menu opened: its height follows its
        // rows, so no row is cut off and no gap is left at the bottom.
        let menu_height = px(height(&self.more_menu_lines()));
        if let Some(menu) = self.more_menu.as_mut() {
            menu.frame.size.height = menu_height;
            self.show_more_menu(cx);
        }
        cx.notify();
    }

    /// The ⋯ button: opens the menu under it, or closes it when it is open.
    pub(super) fn toggle_more_menu(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.more_menu.is_some() {
            self.dismiss_more_menu(cx);
            return;
        }
        let Some(button) = self.more_button.get() else {
            return;
        };
        // The page may hold the keyboard (a text box in it), and the menu's letters are read here.
        let page_had_keys = self
            .surface
            .as_ref()
            .is_some_and(|surface| surface.read(cx).has_keyboard());
        if let Ok(root) = crate::app::helpers::cef_parent_native_view(window) {
            crate::cef::focus_gpui_root_view(root);
        }
        let lines = self.more_menu_lines();
        let left = (button.right() - px(MENU_WIDTH)).max(px(8.0));
        let frame = Bounds::new(
            point(left, button.bottom() + px(MENU_GAP)),
            size(px(MENU_WIDTH), px(height(&lines))),
        );
        self.more_menu = Some(OpenMoreMenu {
            frame,
            parent: window.window_handle(),
            snooze: false,
            page_had_keys,
        });
        self.show_more_menu(cx);
        self.read_page_theme(cx);
        cx.notify();
    }

    /// Shows the menu (and its Snooze lengths when open) in its host windows.
    pub(super) fn show_more_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.more_menu else {
            return;
        };
        let snooze = self.can_snooze();
        let lines = self.more_menu_lines();
        // Taken with the lines, so a click runs the row it was on even when the rows change
        // before the menu is drawn again.
        let shown: Rc<[MoreAction]> = self.more_actions().into();
        let light = self.glass.light;
        let view = cx.entity();
        show_frosted_host(
            FrostedHostKind::PageWindowMenu,
            menu.parent,
            menu.frame,
            None,
            Rc::new(move |_, _| {
                let view = view.clone();
                let shown = shown.clone();
                panel(
                    "visual-page-more-menu",
                    menu_ink(light),
                    lines.clone(),
                    (menu.snooze && snooze).then_some(0),
                    Rc::new(move |index, cx| {
                        if let Some(action) = shown.get(index).copied() {
                            view.update(cx, |this, cx| this.run_more_action(action, cx));
                        }
                    }),
                )
            }),
            None,
            cx,
        );
        if !(menu.snooze && snooze) {
            hide_frosted_host(FrostedHostKind::PageWindowSubmenu, cx);
            return;
        }
        let sub_lines = snooze_lines();
        let sub = self.snooze_lengths_frame(&menu);
        let view = cx.entity();
        show_frosted_host(
            FrostedHostKind::PageWindowSubmenu,
            menu.parent,
            sub,
            None,
            Rc::new(move |_, _| {
                let view = view.clone();
                panel(
                    "visual-page-snooze-menu",
                    menu_ink(light),
                    sub_lines.clone(),
                    None,
                    Rc::new(move |index, cx| {
                        view.update(cx, |this, cx| this.pick_snooze_length(index, cx));
                    }),
                )
            }),
            None,
            cx,
        );
    }

    /// Where the Snooze lengths show: beside the menu's Snooze row, on the side toward the page.
    /// The menu sits at the window's right, so its lengths open to its left. Snooze is the menu's
    /// first row: the lengths' first row lines up with it.
    fn snooze_lengths_frame(&self, menu: &OpenMoreMenu) -> Bounds<Pixels> {
        let lines = snooze_lines();
        let row_top =
            menu.frame.top() + px(first_row_top(&self.more_menu_lines()) - first_row_top(&lines));
        Bounds::new(
            point(
                (menu.frame.left() - px(SUBMENU_WIDTH + SUBMENU_GAP)).max(px(8.0)),
                row_top,
            ),
            size(px(SUBMENU_WIDTH), px(height(&lines))),
        )
    }

    /// What the menu's rows do now, in order.
    fn more_actions(&self) -> Vec<MoreAction> {
        actions(
            self.can_snooze(),
            self.star_state(),
            self.reference_rows(),
            self.offers_ask_for_changes(),
            self.send_bar.skip_all_folded(),
            self.can_dismiss(),
            self.page_theme,
        )
    }

    /// A press on the Snooze lengths' row `index`.
    fn pick_snooze_length(&mut self, index: usize, cx: &mut Context<Self>) {
        match SNOOZE_CHOICES.get(index) {
            Some(choice) => self.snooze_page(choice.length, cx),
            None => {
                if let Some(menu) = self.more_menu {
                    let lengths = self.snooze_lengths_frame(&menu);
                    self.open_snooze_popover(lengths, cx);
                }
            }
        }
    }

    /// A row's letter pressed while the menu is up: the row it is in, in the Snooze lengths
    /// when they show.
    pub(super) fn pick_more_letter(&mut self, letter: char, cx: &mut Context<Self>) {
        let Some(menu) = self.more_menu else {
            return;
        };
        let lengths = menu.snooze && self.can_snooze();
        let lines = if lengths {
            snooze_lines()
        } else {
            self.more_menu_lines()
        };
        let row = row_letters(&lines)
            .iter()
            .position(|row| row.is_some_and(|row| row.letter == letter));
        match row {
            Some(row) if lengths => self.pick_snooze_length(row, cx),
            Some(row) => {
                if let Some(action) = self.more_actions().get(row).copied() {
                    self.run_more_action(action, cx);
                }
            }
            None => {}
        }
    }

    /// Takes the menu and its submenu down, if they are up.
    pub(super) fn close_more_menu(&mut self, cx: &mut Context<Self>) {
        self.close_snooze_popover(cx);
        if self.more_menu.take().is_some() {
            hide_frosted_host(FrostedHostKind::PageWindowMenu, cx);
            hide_frosted_host(FrostedHostKind::PageWindowSubmenu, cx);
            cx.notify();
        }
    }

    /// [`Self::close_more_menu`] when the reader is still on the page: a text box they were typing
    /// in gets the keyboard back.
    pub(super) fn dismiss_more_menu(&mut self, cx: &mut Context<Self>) {
        let page_had_keys = self.more_menu.is_some_and(|menu| menu.page_had_keys);
        self.close_more_menu(cx);
        if page_had_keys && let Some(surface) = &self.surface {
            surface.update(cx, |surface, _| surface.focus());
        }
    }

    fn run_more_action(&mut self, action: MoreAction, cx: &mut Context<Self>) {
        if let MoreAction::Snooze = action {
            // The Snooze row opens its lengths on a press, and a press again folds them (no chat
            // menu opens a submenu on hover, CDXC:ContextMenus in native_chat/option_menu/render.rs).
            if let Some(menu) = self.more_menu.as_mut() {
                menu.snooze = !menu.snooze;
            }
            self.show_more_menu(cx);
            return;
        }
        match action {
            MoreAction::Star | MoreAction::CopyReference | MoreAction::Theme(_) => {
                self.dismiss_more_menu(cx)
            }
            _ => self.close_more_menu(cx),
        }
        match action {
            MoreAction::ShareLink => {
                if let Some(page_id) = self.page_id.clone() {
                    let title = if self.title.trim().is_empty() {
                        "Live page".to_string()
                    } else {
                        self.title.clone()
                    };
                    crate::app::window::share_link_popover::open_share_link_popover(
                        crate::app::window::share_link_popover::ShareLinkTarget::Page {
                            page_id,
                            title,
                        },
                        self.remote.clone(),
                        cx,
                    );
                } else {
                    (self.host)(
                        VisualPageModalCommand::Notice {
                            level: "warning",
                            title: "This page cannot be shared".to_string(),
                            message: "Only published Live pages can be shared with a link."
                                .to_string(),
                        },
                        cx,
                    );
                }
            }
            // The page's own address, as the page card's Export sends it: `/api/exportVisualPage
            // {url}` (server/src/visual_pages/exported.rs `export_url`) reads a page address, and
            // refused this window's `<page>/export` as "That is not a page address", so Export
            // page in the window saved nothing for any page.
            MoreAction::Export => {
                let end = self.url.find(['?', '#']).unwrap_or(self.url.len());
                let url = self.url[..end].trim_end_matches('/').to_string();
                (self.host)(VisualPageModalCommand::ExportPage { url }, cx);
            }
            MoreAction::OpenInBrowser => {
                let url = self.url.clone();
                (self.host)(VisualPageModalCommand::OpenInBrowser { url }, cx);
            }
            MoreAction::CopyReference => {
                if let Some(link) = self.page_reference() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                }
            }
            // The page's pill at the end of the chat box of the chat that opened it; the window is
            // put aside so the chat box is in reach.
            MoreAction::ReferenceInChat => {
                if let (Some(text), Some(owner)) = (self.page_reference(), self.owner_chat.clone())
                {
                    (self.host)(VisualPageModalCommand::ReferenceInChat { owner, text }, cx);
                    (self.host)(VisualPageModalCommand::Hide, cx);
                }
            }
            MoreAction::Import => self.import_answers(cx),
            MoreAction::Theme(theme) => {
                if let Some(surface) = &self.surface {
                    let script = super::page::set_page_theme_script(theme);
                    surface.update(cx, |surface, _| surface.execute_app_owned_script(&script));
                }
                self.page_theme = Some(theme);
            }
            MoreAction::AskForChanges => {
                if let Some(surface) = &self.surface {
                    surface.update(cx, |surface, _| {
                        // The box is typed in at once.
                        surface.focus();
                        surface.execute_app_owned_script(
                            "window.__ghostexKit&&window.__ghostexKit.openChangeBox&&window.__ghostexKit.openChangeBox();",
                        )
                    });
                }
            }
            MoreAction::SkipAll => self.press_send_bar("skip", cx),
            MoreAction::Dismiss => self.dismiss_page(cx),
            MoreAction::Star => self.star_page(cx),
            MoreAction::Snooze => {}
        }
    }

    /// Dismisses the page as its Inbox row's Dismiss does (gx-chat-core `extras/inbox_menu.rs`),
    /// then closes this window: gxserver takes it out of every chat that shows it, and Recent keeps
    /// it for a day with Mark as unread.
    fn dismiss_page(&mut self, cx: &mut Context<Self>) {
        let (Some(page_id), Some((project_id, session_id))) =
            (self.page_id.clone(), self.page_session.clone())
        else {
            return;
        };
        // Saved first, so the page keeps what the reader picked for when it comes back.
        self.flush_draft(cx);
        let remote = self.remote.clone();
        let own_window = self.window_handle;
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(
                remote,
                "/api/answerSessionChatPrompt",
                json!({
                    "kind": "questionRemove",
                    "questionId": page_id,
                    "dismissed": true,
                    "projectId": project_id,
                    "sessionId": session_id,
                }),
            )
            .await;
            match answer {
                Ok(_) => {
                    super::fade_out_and_close(this, own_window, cx).await;
                }
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        (this.host)(
                            VisualPageModalCommand::Notice {
                                level: "warning",
                                title: "The page was not dismissed".to_string(),
                                message: error.message,
                            },
                            cx,
                        );
                    });
                }
            }
        })
        .detach();
    }

    /// Stars the page in the chat of the session that published it, or takes its star off (every
    /// version of its file, server/src/session_chat_open_questions.rs `set_starred`). The menu
    /// reads the new state at once; a refusal puts it back and says why.
    fn star_page(&mut self, cx: &mut Context<Self>) {
        let (Some(page_id), Some((project_id, session_id)), Some(starred)) = (
            self.page_id.clone(),
            self.page_session.clone(),
            self.page_starred,
        ) else {
            return;
        };
        self.page_starred = Some(!starred);
        let remote = self.remote.clone();
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(
                remote,
                "/api/answerSessionChatPrompt",
                json!({
                    "kind": "pageStar",
                    "questionId": page_id,
                    "starred": !starred,
                    "projectId": project_id,
                    "sessionId": session_id,
                }),
            )
            .await;
            if let Err(error) = answer {
                let _ = this.update(cx, |this, cx| {
                    this.page_starred = Some(starred);
                    (this.host)(
                        VisualPageModalCommand::Notice {
                            level: "warning",
                            title: "The page's star was not changed".to_string(),
                            message: error.message,
                        },
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    /// Snoozes the page for `length` on the session that published it, then closes the window; a
    /// refusal says why and leaves the window open.
    pub(super) fn snooze_page(&mut self, length: SnoozeFor, cx: &mut Context<Self>) {
        self.close_more_menu(cx);
        let (Some(page_id), Some((project_id, session_id))) =
            (self.page_id.clone(), self.page_session.clone())
        else {
            return;
        };
        let mut request = json!({
            "kind": "questionForLater",
            "questionId": page_id,
            "later": true,
            "projectId": project_id,
            "sessionId": session_id,
        });
        if let Some(params) = request.as_object_mut() {
            length.write(params, chrono::Utc::now().timestamp_millis());
        }
        let remote = self.remote.clone();
        // Saved first, so the page keeps what the reader picked for when it comes back.
        self.flush_draft(cx);
        cx.spawn(async move |this, cx| {
            let answer = gx_rpc(remote, "/api/answerSessionChatPrompt", request).await;
            let _ = this.update(cx, |this, cx| match answer {
                Ok(_) => (this.host)(VisualPageModalCommand::Close, cx),
                Err(error) => (this.host)(
                    VisualPageModalCommand::Notice {
                        level: "warning",
                        title: "The page was not snoozed".to_string(),
                        message: error.message,
                    },
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Import answers: the `.json` an exported copy of a page gave goes to the page's gxserver
    /// (`/api/importVisualPageAnswers`), which sends the agent the page's answers message and marks
    /// it answered; this page then reloads to show it.
    fn import_answers(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import answers".into()),
        });
        let remote = self.remote.clone();
        let remote_page = remote.is_some();
        let own_page = self.page_id.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let text = std::fs::metadata(&path)
                .ok()
                .filter(|metadata| metadata.len() <= ANSWERS_MAX_BYTES)
                .and_then(|_| std::fs::read_to_string(&path).ok());
            let outcome = match text {
                None => Err("The file could not be read, or is too large to be answers.".to_string()),
                Some(text) => gx_rpc(
                    remote,
                    "/api/importVisualPageAnswers",
                    json!({ "exported": text }),
                )
                .await
                .map_err(|error| {
                    // A computer with an older Ghostex has no import (404, unknown endpoint).
                    let lower = error.message.to_ascii_lowercase();
                    if remote_page
                        && (lower.contains("not found")
                            || lower.contains("unknown")
                            || lower.contains("404")
                            || lower.contains("importvisualpageanswers"))
                    {
                        "Update Ghostex on the page's computer to import answers.".to_string()
                    } else if error.message.contains("projectId") {
                        "These answers are for a page this computer doesn't know. Drop the file on the chat box instead.".to_string()
                    } else {
                        error.message
                    }
                }),
            };
            let _ = this.update(cx, |this, cx| match outcome {
                Ok(result) => {
                    let title = result["title"].as_str().unwrap_or("the page").to_string();
                    let (level, message) = match result["error"].as_str() {
                        Some(error) => ("warning", format!("Answers to \"{title}\" were imported. {error}")),
                        None => ("success", format!("Answers to \"{title}\" were sent to the agent.")),
                    };
                    (this.host)(
                        VisualPageModalCommand::Notice {
                            level,
                            title: "Answers imported".to_string(),
                            message,
                        },
                        cx,
                    );
                    // This page took the answers: reload it so it shows them.
                    if own_page.is_some() && result["pageId"].as_str() == own_page.as_deref() {
                        this.reload_page(cx);
                    }
                }
                Err(message) => (this.host)(
                    VisualPageModalCommand::Notice {
                        level: "warning",
                        title: "Answers not imported".to_string(),
                        message,
                    },
                    cx,
                ),
            });
        })
        .detach();
    }
}

/// The menus' colours: raised grey glass, white glass in light mode; solid without window glass.
///
/// CDXC:SessionChat 2026-11-13 DECISION:
/// User, of the ⋯ menu and its Snooze lengths drawn in the app's dark menu fill over the page's dusk: the user hates black on the glass design, so both take a frosted light-gray glass (white in light mode) like the page's own controls. Same day, "put snooze as top option here": Snooze is the menu's first row (`more_menu_panel::menu_lines`).
///
/// CDXC:SessionChat 2026-11-25 DECISION:
/// User, picking option A of the menu mockup: "A (but bit darker bg in darkmode pls)". Light mode is A's white glass at 70%; dark mode is a step darker than A's grey glass (#3A3A40 at 60%): #2C2C32 at 70%, still grey glass and well above the app's #171717 pop-ups.
///
/// CDXC:SessionChat 2026-12-01 DECISION:
/// User, asking for the Live page ⋯ menu to be darker on Windows and macOS ("please make this kind of dropdown darker on windows and mac"), picked option B (Q5629, "deep-charcoal"): #1A1A1E at 80% on macOS and 88% on Windows (higher alpha on Windows counters DWM Acrylic's grey luminosity wash), solid #1A1A1E without glass. Light mode is unchanged. Supersedes the 2026-11-25 dark-mode #2C2C32 at 70% fill.
pub(super) fn menu_ink(light: bool) -> MenuInk {
    let frosted = host_windows_blur();
    if light {
        MenuInk {
            foreground: gpui::rgb(0x18181b).into(),
            muted: gpui::rgb(0x71717b).into(),
            icon: gpui::rgb(0x3f3f46).into(),
            hover: gpui::black().opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA),
            border: gpui::rgba(0x00000014).into(),
            line: gpui::rgba(0x00000014).into(),
            top_edge: gpui::rgba(0xffffffe6).into(),
            fill: if frosted {
                gpui::rgba(0xffffffb3).into()
            } else {
                gpui::rgb(0xf7f7f8).into()
            },
        }
    } else {
        MenuInk {
            foreground: gpui::rgb(0xf4f4f5).into(),
            muted: gpui::rgb(0xa6a6ae).into(),
            icon: gpui::rgb(0xd4d4d8).into(),
            hover: gpui::white().opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA),
            border: gpui::rgba(0xffffff1f).into(),
            line: gpui::rgba(0xffffff14).into(),
            top_edge: gpui::rgba(0xffffff13).into(),
            fill: if frosted {
                gpui::rgba(if cfg!(target_os = "windows") {
                    0x1a1a1ee0
                } else {
                    0x1a1a1ecc
                })
                .into()
            } else {
                gpui::rgb(0x1a1a1e).into()
            },
        }
    }
}
