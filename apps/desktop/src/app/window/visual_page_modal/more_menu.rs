//! The page window's ⋯ menu: Snooze with its lengths and Dismiss while the page is on a list, Copy
//! reference, Share, Open in browser, and More with the rest, in one menu among the window's
//! round controls instead of a round button each.
//!
//! The page is a native CEF view that nothing drawn in this window can sit above, so the menu
//! always opens in a host window of its own (`FrostedHostKind::PageWindowMenu`) just under the ⋯
//! button, and the panel a row opens in another beside it: raised glass under window glass, a solid
//! fill otherwise (`more_menu_panel.rs`, which holds its rows and their order). On macOS the host
//! window casts the menu's soft shadow (`frosted_host.rs`).
//!
//! CDXC:SessionChat 2026-11-13 DECISION:
//! User: "in the desktop's floating Ghostex page window, add a ⋯ (three dots) button next to the close and minimize buttons, and move Export page, Import answers and Open externally (open in browser) into its menu instead of separate buttons. Same menu look as other Ghostex ⋯ menus." Supersedes the round Open in browser button of the 2026-11-04 DECISION in visual_page_modal.rs and the round Export button added the same day as exported pages (server/src/visual_pages/exported.rs). Since 2026-11-26 the Keep open pin sits between the ⋯ button and Hide (the user's "in live page swap pin with 3 dots button pls", the DECISION in visual_page_modal.rs `top_band`). Since 2027-01-01 Export page and Import answers are in the Share window (the DECISION in gx-chat-core `extras/page_menu.rs`).
//! CDXC:SessionChat 2026-11-13 DECISION:
//! User: "add snooze to the inline page under the 3 dots menu (top). Also same, we need a snooze button for inline questions (Ghostex Forms)." Snooze is the dock's: For later with an end, the app's Snooze lengths (gx-protocol snooze.rs, gx-chat-core questions/later.rs `snooze_at`), sent to the session that published the page (gxserver's `readVisualPageSource` names it), so the page leaves the dock and the unanswered counts until gxserver brings it back, and the agent is told nothing. Snoozing closes the window. The form card's Snooze is apps/desktop/src/app/native_chat/question_form.rs.
//! SEE-ALSO: apps/desktop/src/app/native_sidebar/menus.rs (the menu look), apps/desktop/src/app/native_chat/coordinator_board/card_menu.rs `board_card_menu_panel` (the same rows in a host window), server/src/visual_pages/import.rs (Import answers).

use super::more_menu_panel::{
    MENU_TEXT, MORE_WIDTH, MenuInk, MenuLine, SUBMENU_WIDTH, height, menu_lines, menu_width,
    more_lines, panel, row_actions, row_letters, row_top, snooze_lines,
};
use super::{GpuiVisualPageModalWindow, VisualPageModalCommand};
use crate::app::gx_store::gx_rpc;
use crate::app::hotkeys::gpui_configured_hotkey_label;
use crate::app::native_inbox::{PageAnswerChange, import_page_answers};
use crate::app::window::frosted_host::{
    FrostedHostKind, hide_frosted_host, host_windows_blur, show_frosted_host,
};
use futures::FutureExt as _;
use ghostex_gx_chat_core::extras::page_menu::{FIND_HOTKEY, PageAction, PageAnswer, PageOffers};
use ghostex_gx_core::MachineId;
use ghostex_gx_core::pending_actions::PendingActionKind;
use ghostex_gx_protocol::snooze::{SNOOZE_CHOICES, SnoozeFor};
use gpui::{Bounds, Context, Pixels, Window, point, px, size};
use serde_json::json;
use std::rc::Rc;

/// Between the ⋯ button's bottom and the menu's top, and between the menu and its submenu.
/// The ⋯ button, as `menu_press` knows it.
pub(super) const MORE_BUTTON: &str = "visual-page-more";
const MENU_GAP: f32 = 6.0;
const SUBMENU_GAP: f32 = 4.0;

/// The open menu: where it is, its window, and which row's panel shows beside it (Snooze or More).
#[derive(Clone, Copy)]
pub(super) struct OpenMoreMenu {
    pub(super) frame: Bounds<Pixels>,
    pub(super) parent: gpui::AnyWindowHandle,
    pub(super) open: Option<PageAction>,
    /// The page had the keyboard when the menu opened, so it gets it back after Escape.
    pub(super) page_had_keys: bool,
}

impl GpuiVisualPageModalWindow {
    /// Whether the menu offers Ask for changes: the page's bar has no room for its button, or has
    /// none and gxserver says the page can take one.
    fn offers_ask_for_changes(&self) -> bool {
        if self.send_bar.page_has_bar() {
            // The page has it itself, in Send's menu; only the bar of an older gxserver's
            // page brings it here.
            self.send_bar.ask_folded()
        } else {
            self.can_ask_for_changes
        }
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

    /// The page's link for Copy reference: `[<its title>](page:<id>)` (gx-chat-core
    /// `item_references.rs`, CDXC:SessionChat 2026-11-25 there).
    fn page_reference(&self) -> Option<String> {
        ghostex_gx_chat_core::transcript::item_references::page_link(
            &self.title,
            self.page_id.as_deref()?,
        )
    }

    /// The rows this page has now.
    fn menu_offers(&self) -> PageOffers {
        PageOffers {
            sender: self.sender.is_some(),
            answer: self.page_answer,
            snooze: self.can_snooze(),
            dismiss: self.can_dismiss(),
            ask_for_changes: self.offers_ask_for_changes(),
            copy_reference: self.page_id.is_some(),
            starred: self.star_state(),
            light: self.page_theme.map(|theme| theme == "light"),
            find: self.surface.is_some(),
            reload: true,
        }
    }

    /// The menu's lines for this page as it is now.
    fn more_menu_lines(&self) -> Vec<MenuLine> {
        let mut lines = menu_lines(&self.menu_offers());
        if let (Some(sender), Some(MenuLine::Row(row))) = (&self.sender, lines.first_mut()) {
            sender.name_row(row, self.glass.light);
        }
        lines
    }

    /// The menu's size, wider for a long name of the sender's chat.
    fn more_menu_size(&self, cx: &gpui::App) -> gpui::Size<Pixels> {
        let lines = self.more_menu_lines();
        let name = match lines.first() {
            Some(MenuLine::Row(row)) if self.sender.is_some() => row.label.as_ref(),
            _ => "",
        };
        let text = cx.text_system();
        let font = text.resolve_font(&gpui::font(crate::ui_fonts::UI_FONT));
        let name: f32 = name
            .chars()
            .map(|letter| f32::from(text.layout_width(font, px(MENU_TEXT), letter)))
            .sum();
        size(px(menu_width(name)), px(height(&lines)))
    }

    /// Asks the page for its theme and whether the reader may switch it (`page::READ_PAGE_THEME`),
    /// then draws the open menu again with the row that switches it, or without it.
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

    /// Draws the open menu again at the height of its rows (Snooze, Dismiss or the star changed).
    pub(super) fn refresh_more_menu(&mut self, cx: &mut Context<Self>) {
        // Snooze or Dismiss may have come or gone since the menu opened: its height follows its
        // rows, so no row is cut off and no gap is left at the bottom.
        let size = self.more_menu_size(cx);
        if let Some(menu) = self.more_menu.as_mut() {
            // Its right edge stays under the ⋯ button.
            menu.frame = Bounds::new(
                point(
                    (menu.frame.right() - size.width).max(px(8.0)),
                    menu.frame.top(),
                ),
                size,
            );
            self.show_more_menu(cx);
        }
        cx.notify();
    }

    /// The ⋯ button: opens the menu under it, or closes what it opened: the menu, or the Custom…
    /// snooze picker that took its place.
    pub(super) fn toggle_more_menu(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.more_menu.is_some() || self.snooze_popover.is_some() {
            self.dismiss_more_menu(cx);
            return;
        }
        if crate::app::window::menu_press::closed_by_this_press(MORE_BUTTON) {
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
        let size = self.more_menu_size(cx);
        let left = (button.right() - size.width).max(px(8.0));
        let frame = Bounds::new(point(left, button.bottom() + px(MENU_GAP)), size);
        self.more_menu = Some(OpenMoreMenu {
            frame,
            parent: window.window_handle(),
            open: None,
            page_had_keys,
        });
        self.show_more_menu(cx);
        self.read_page_theme(cx);
        cx.notify();
    }

    /// Shows the menu, and the panel its Snooze or More opened, in their host windows.
    pub(super) fn show_more_menu(&mut self, cx: &mut Context<Self>) {
        let Some(menu) = self.more_menu else {
            return;
        };
        let lines = self.more_menu_lines();
        // Taken with the lines, so a click runs the row it was on even when the rows change
        // before the menu is drawn again.
        let shown: Rc<[Option<PageAction>]> = row_actions(&lines).into();
        let open = menu
            .open
            .and_then(|open| shown.iter().position(|row| *row == Some(open)));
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
                    open,
                    None,
                    Rc::new(move |index, alt, cx| {
                        let action = shown.get(index).copied().flatten();
                        view.update(cx, |this, cx| match action {
                            Some(PageAction::OpenSender) => this.open_sender(alt, cx),
                            Some(action) => this.run_more_action(action, cx),
                            None => {}
                        });
                    }),
                )
            }),
            None,
            cx,
        );
        let Some((lines, frame)) = self.beside_menu(&menu) else {
            hide_frosted_host(FrostedHostKind::PageWindowSubmenu, cx);
            return;
        };
        let shown: Rc<[Option<PageAction>]> = row_actions(&lines).into();
        let view = cx.entity();
        show_frosted_host(
            FrostedHostKind::PageWindowSubmenu,
            menu.parent,
            frame,
            None,
            Rc::new(move |_, _| {
                let view = view.clone();
                let shown = shown.clone();
                panel(
                    "visual-page-more-submenu",
                    menu_ink(light),
                    lines.clone(),
                    None,
                    gpui_configured_hotkey_label(FIND_HOTKEY),
                    Rc::new(move |index, _, cx| {
                        let action = shown.get(index).copied().flatten();
                        view.update(cx, |this, cx| match action {
                            Some(action) => this.run_more_action(action, cx),
                            None => this.pick_snooze_length(index, cx),
                        });
                    }),
                )
            }),
            None,
            cx,
        );
    }

    /// The panel beside the menu, its lines and where it shows, while a row that opens one is open:
    /// on the side toward the page (the menu sits at the window's right, so to its left), its first
    /// row level with the row that opened it.
    fn beside_menu(&self, menu: &OpenMoreMenu) -> Option<(Vec<MenuLine>, Bounds<Pixels>)> {
        let open = menu.open?;
        let menu_lines = self.more_menu_lines();
        let row = row_actions(&menu_lines)
            .iter()
            .position(|row| *row == Some(open))?;
        let (lines, width) = match open {
            PageAction::Snooze => (snooze_lines(), SUBMENU_WIDTH),
            PageAction::More => (more_lines(&self.menu_offers()), MORE_WIDTH),
            _ => return None,
        };
        let top = menu.frame.top() + px(row_top(&menu_lines, row) - row_top(&lines, 0));
        let frame = Bounds::new(
            point(
                (menu.frame.left() - px(width + SUBMENU_GAP)).max(px(8.0)),
                top,
            ),
            size(px(width), px(height(&lines))),
        );
        Some((lines, frame))
    }

    /// A press on the Snooze lengths' row `index`.
    fn pick_snooze_length(&mut self, index: usize, cx: &mut Context<Self>) {
        match SNOOZE_CHOICES.get(index) {
            Some(choice) => self.snooze_page(choice.length, cx),
            None => {
                let beside = self.more_menu.and_then(|menu| self.beside_menu(&menu));
                if let Some((_, lengths)) = beside {
                    self.open_snooze_popover(lengths, cx);
                }
            }
        }
    }

    /// A row's letter pressed while the menu is up: the row it is in, in the panel beside the menu
    /// while one shows. The letters of the rows under More work before it is opened too, as they did
    /// when those rows were in the menu itself.
    pub(super) fn pick_more_letter(&mut self, letter: char, cx: &mut Context<Self>) {
        let Some(menu) = self.more_menu else {
            return;
        };
        let row_of = |lines: &[MenuLine]| {
            row_letters(lines)
                .iter()
                .position(|row| row.is_some_and(|row| row.letter == letter))
        };
        let action_of = |lines: Vec<MenuLine>| {
            row_of(&lines).and_then(|row| row_actions(&lines).get(row).copied().flatten())
        };
        let more = || more_lines(&self.menu_offers());
        let action = match menu.open {
            Some(PageAction::Snooze) if self.can_snooze() => {
                if let Some(row) = row_of(&snooze_lines()) {
                    self.pick_snooze_length(row, cx);
                }
                return;
            }
            Some(PageAction::More) => action_of(more()),
            _ => action_of(self.more_menu_lines()).or_else(|| action_of(more())),
        };
        if let Some(action) = action {
            self.run_more_action(action, cx);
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

    fn run_more_action(&mut self, action: PageAction, cx: &mut Context<Self>) {
        let page_window = self.more_menu.map(|menu| menu.parent);
        match action {
            // The row opens its panel on a press, and a press again folds it (no chat menu opens a
            // submenu on hover, CDXC:ContextMenus in native_chat/option_menu/render.rs).
            PageAction::Snooze | PageAction::More => {
                if let Some(menu) = self.more_menu.as_mut() {
                    menu.open = (menu.open != Some(action)).then_some(action);
                }
                self.show_more_menu(cx);
                return;
            }
            PageAction::Star
            | PageAction::Unstar
            | PageAction::CopyReference
            | PageAction::Light
            | PageAction::Dark
            | PageAction::Reload => self.dismiss_more_menu(cx),
            _ => self.close_more_menu(cx),
        }
        match action {
            PageAction::ShareLink => {
                self.open_share(page_window, cx);
            }
            PageAction::OpenInBrowser => {
                let url = self.url.clone();
                (self.host)(VisualPageModalCommand::OpenInBrowser { url }, cx);
            }
            PageAction::CopyReference => {
                if let Some(link) = self.page_reference() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                }
            }
            PageAction::OpenSender => self.open_sender(false, cx),
            PageAction::TakeBack => self.change_answer(false, cx),
            PageAction::PutBack => self.change_answer(true, cx),
            PageAction::AskForChanges => {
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
            PageAction::Dismiss => self.dismiss_page(cx),
            PageAction::Star | PageAction::Unstar => self.star_page(cx),
            PageAction::Light | PageAction::Dark => self.switch_page_theme(cx),
            PageAction::Reload => self.reload_page(cx),
            // The field takes the keyboard, so the menu does not give it back to the page.
            PageAction::Find => self.open_find(cx),
            // The browser's own.
            PageAction::Export | PageAction::Snooze | PageAction::More => {}
        }
    }

    /// The Share window, from the bar's Share button and the menu's row. It is put over `page_window`.
    pub(super) fn open_share(
        &mut self,
        page_window: Option<gpui::AnyWindowHandle>,
        cx: &mut Context<Self>,
    ) {
        use crate::app::window::share_link_popover::{
            ShareLinkTarget, SharedPage, open_share_link_popover,
        };
        let Some(page_id) = self.page_id.clone() else {
            (self.host)(
                VisualPageModalCommand::Notice {
                    level: "warning",
                    title: "This page can't be shared".to_string(),
                    message: "Only Live pages can be shared.".to_string(),
                },
                cx,
            );
            return;
        };
        let title = match self.title.trim() {
            "" => "Live page".to_string(),
            title => title.to_string(),
        };
        let (printing, importing) = (cx.weak_entity(), cx.weak_entity());
        let page = SharedPage {
            page_id,
            title,
            // Without what the window adds to it: `/api/exportVisualPage {url}`
            // (server/src/visual_pages/exported.rs `export_url`) reads a page address, and refused
            // this window's `<page>/export` as "That is not a page address".
            url: self.page_address(),
            print: Some(std::rc::Rc::new(move |cx| {
                let _ = printing.update(cx, |this, cx| {
                    let surface = this.surface.clone();
                    (this.host)(VisualPageModalCommand::ExportPdf { surface }, cx);
                });
            })),
            import: Some(std::rc::Rc::new(move |cx| {
                let _ = importing.update(cx, |this, cx| this.import_answers(cx));
            })),
        };
        open_share_link_popover(
            ShareLinkTarget::Page(page),
            self.remote.clone(),
            page_window,
            cx,
        );
    }

    /// The page's address without what the window adds to it.
    fn page_address(&self) -> String {
        let end = self.url.find(['?', '#']).unwrap_or(self.url.len());
        self.url[..end].trim_end_matches('/').to_string()
    }

    /// Turns the page light, or dark again.
    fn switch_page_theme(&mut self, cx: &mut Context<Self>) {
        let Some(theme) = self.page_theme else {
            return;
        };
        let theme = if theme == "light" { "dark" } else { "light" };
        if let Some(surface) = &self.surface {
            let script = super::page::set_page_theme_script(theme);
            surface.update(cx, |surface, _| surface.execute_app_owned_script(&script));
        }
        self.page_theme = Some(theme);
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
        self.hand_over_and_close(
            PendingActionKind::PageDismiss,
            "/api/answerSessionChatPrompt",
            json!({
                "kind": "questionRemove",
                "questionId": page_id,
                "dismissed": true,
                "projectId": project_id,
                "sessionId": session_id,
            }),
            cx,
        );
    }

    /// Queues what the menu asks the page's gxserver for and closes this window right away; the
    /// queue tries again on its own and says so in the sidebar when it really failed.
    fn hand_over_and_close(
        &mut self,
        kind: PendingActionKind,
        route: &str,
        body: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(page_id) = self.page_id.clone() else {
            return;
        };
        let machine_id = self.remote.as_ref().map(|remote| remote.machine_id.clone());
        crate::app::pending_actions::enqueue_page_menu_call(
            kind,
            &page_id,
            self.title.clone(),
            machine_id,
            route,
            &body,
            cx,
        );
        let own_window = self.window_handle;
        cx.spawn(async move |this, cx| {
            super::fade_out_and_close(this, own_window, cx).await;
        })
        .detach();
    }

    /// Stars the page in the chat of the session that published it, or takes its star off (every
    /// version of its file, server/src/session_chat_open_questions/starred_pages.rs `set_starred`). The menu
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
        // Saved first, so the page keeps what the reader picked for when it comes back.
        self.flush_draft(cx);
        self.hand_over_and_close(
            PendingActionKind::PageSnooze,
            "/api/answerSessionChatPrompt",
            request,
            cx,
        );
    }

    /// Take back answer, or Put answer back: the page is open again with everything the reader
    /// picked and wrote, or answered as it was, and shows that at once.
    fn change_answer(&mut self, put_back: bool, cx: &mut Context<Self>) {
        let (Some(page_id), Some(app)) = (
            self.page_id.clone(),
            crate::app::pending_actions::first_app(cx),
        ) else {
            return;
        };
        // What the reader changed is kept for when they take it back again.
        self.flush_draft(cx);
        let change = PageAnswerChange {
            page_id,
            machine: match &self.remote {
                Some(remote) => MachineId::Remote(remote.machine_id.clone()),
                None => MachineId::Local,
            },
            remote: self.remote.clone(),
            put_back,
            in_inbox: false,
            run_item: None,
        };
        let this = cx.weak_entity();
        let then = move |landed: bool, cx: &mut gpui::App| {
            if landed {
                let _ = this.update(cx, |this, cx| {
                    this.note_answer_state(
                        if put_back {
                            PageAnswer::Sent
                        } else {
                            PageAnswer::TakenBack
                        },
                        cx,
                    )
                });
            }
        };
        app.update(cx, |app, cx| app.change_page_answer(change, then, cx));
    }

    /// Import answers; this page then reloads to show them.
    fn import_answers(&mut self, cx: &mut Context<Self>) {
        let imported = import_page_answers(self.remote.clone(), cx);
        cx.spawn(async move |this, cx| {
            let Some(imported) = imported.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                (this.host)(
                    VisualPageModalCommand::Notice {
                        level: imported.level,
                        title: imported.title.to_string(),
                        message: imported.message,
                    },
                    cx,
                );
                if this.page_id.is_some() && imported.page_id == this.page_id {
                    this.reload_page(cx);
                }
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
            light,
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
            light,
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
