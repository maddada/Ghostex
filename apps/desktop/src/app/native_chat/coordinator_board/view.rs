//! The state a chat keeps for its board, and which of the two views is open.

use super::*;

/// What the view keeps about its board between frames.
#[derive(Default)]
pub(crate) struct CoordinatorBoardView {
    /// The reader opened the docked board (it stays open across chats' frames until closed).
    pub(in crate::app::native_chat) open: bool,
    /// It is docked this frame.
    pub(in crate::app::native_chat) docked: bool,
    /// The docked column's slide in and out.
    pub(in crate::app::native_chat) motion: crate::app::panel_motion::PanelMotion,
    /// The pane had room to dock last frame; a change of it snaps instead of sliding.
    pub(super) fits: bool,
    /// `open` as last drawn: the column slides only when it is `open` that changed.
    pub(super) drawn_open: Option<bool>,
    /// The app has said how this chat's panel was left (`restore_work_panel`).
    pub(in crate::app::native_chat) restored: bool,
    /// How wide the docked column was last drawn, sliding included; 0 while it is not docked.
    pub(in crate::app::native_chat) dock_drawn_width: f32,
    pub(in crate::app::native_chat) scroll: ScrollHandle,
    /// The docked column's box at its last paint, which a row's Choices menu stays inside.
    pub(in crate::app::native_chat) panel_bounds:
        std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The docked column is being drawn: the Inbox's rows take its width and its scroll, not the
    /// chat box's (work_cards/panel_inbox.rs).
    pub(in crate::app::native_chat) drawing_panel: std::cell::Cell<bool>,
    /// The docked column's width this frame (unscaled), and a drag of its edge (width.rs).
    pub(super) width: f32,
    pub(super) width_drag: Option<WidthDrag>,
    /// The view the switch last picked here: it applies at once, before the settings file comes
    /// back with it, and on the web page, which cannot save settings, for as long as the page is open.
    view_override: Option<&'static str>,
    /// The row whose × was clicked once and waits for the second click (`REMOVE_ARMED_FOR`).
    pub(super) armed: Option<String>,
    /// The floating card's list.
    pub(super) menu_scroll: ScrollHandle,
    /// Each column's rows in the columns view, by group id.
    pub(super) column_scrolls: std::cell::RefCell<std::collections::HashMap<String, ScrollHandle>>,
    /// The columns view's row, which scrolls sideways when the open columns do not fit.
    pub(super) columns_scroll: ScrollHandle,
    /// The columns collapsed here, ahead of the settings file (and on the web page, which cannot
    /// save settings, for as long as the page is open).
    pub(super) collapsed_override: Option<Vec<String>>,
    /// A drag on the row's background that scrolls it: where the pointer went down and the row's
    /// offset then.
    pub(super) pan: Option<(gpui::Pixels, gpui::Pixels)>,
    /// A card took this mouse press, so the row under it does not start a pan.
    pub(super) card_pressed: bool,
    /// The card a board pill in the chat asked to see (`focus` in the core's board), ringed for a
    /// moment once its list has scrolled to it.
    pub(super) focus: Option<BoardFocus>,
    /// The card whose menu is open (a right-click, or its ⋯), and where.
    pub(super) menu: Option<BoardCardMenu>,
    /// Where a count on the dock's status line was clicked: the next focus opens the panel as its
    /// floating card there, over the chat, even where it could dock (work_cards/).
    pub(in crate::app::native_chat) float_at: Option<gpui::Bounds<gpui::Pixels>>,
    /// The dock's top edge at its last paint, `None` while it is not drawn: the work items list
    /// its header's button opens sits above the dock instead of over it (work_cards/).
    pub(in crate::app::native_chat) dock_top: std::rc::Rc<std::cell::Cell<Option<gpui::Pixels>>>,
    /// The dock's rows' width at its last paint (unscaled), 0 before the first: what decides
    /// whether a row's answers fit beside its question (work_cards/ `dock_row`).
    pub(in crate::app::native_chat) dock_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// The dock's box at its last paint, which a row's Choices menu stays inside (answers_menu.rs).
    pub(in crate::app::native_chat) dock_bounds:
        std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The ask whose Choices menu opened last, so a second press on its button shuts it.
    pub(in crate::app::native_chat) answers_open: String,
    /// The dock's rows' scroll position.
    pub(in crate::app::native_chat) dock_scroll: gpui::ScrollHandle,
    /// Scrolls the dock's rows, and Catch up's list, to what was opened in them.
    pub(in crate::app::native_chat) dock_opened: crate::opened_into_view::OpenedIntoView,
    pub(in crate::app::native_chat) catch_up_list_opened: crate::opened_into_view::OpenedIntoView,
    /// When each approval row was first drawn, by row key: its answers take no click for
    /// `APPROVAL_ARM_MS` after it appears (work_actions.rs `approval_armed`).
    pub(in crate::app::native_chat) approval_seen:
        std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, web_time::Instant>>>,
    /// The threads' approvals whose answers are drawn here (relayed_answers.rs).
    pub(in crate::app::native_chat) relayed_seen: super::super::relayed_answers::RelayedSeen,
    /// Where the window header's Work button was painted (the app's, set every frame): the
    /// floating card opens under it (work_topic.rs).
    pub(in crate::app::native_chat) header_anchor:
        Option<std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>>,
    /// What the header's Work button last showed for this chat (`note_work_button`).
    pub(in crate::app::native_chat) work_button_shown: Option<(bool, bool, usize)>,
    /// The Topic line being rewritten in place, and what hears its Enter and Escape
    /// (work_topic.rs).
    pub(in crate::app::native_chat) topic_edit: Option<(
        gpui::Entity<gpui_component::input::TextareaState>,
        Vec<gpui::Subscription>,
    )>,
    /// The dock row whose ask is shown in its floating panel, by key (dock_ask_modal.rs).
    pub(in crate::app::native_chat) dock_modal: Option<String>,
    /// The history window's search field and what hears it (recent_panel.rs), made in the
    /// panel's window and dropped when the panel closes.
    pub(in crate::app::native_chat) recent_search: Option<(
        gpui::Entity<gpui_component::input::InputState>,
        Vec<gpui::Subscription>,
    )>,
    /// The read-only answer in the panel was opened from the history window, so its band offers
    /// the way back (recent_panel.rs).
    pub(in crate::app::native_chat) recent_back: bool,
    /// What the row said it was replied to when the panel showed it: a change means a Reply from
    /// the panel was taken, which closes it.
    pub(in crate::app::native_chat) dock_modal_replied: String,
    /// The notice that panel shows, when it is one (notice_card.rs).
    pub(in crate::app::native_chat) notice: super::super::notice_card::OpenNotice,
    /// The keyboard's place in the panel's window.
    pub(in crate::app::native_chat) dock_modal_focus: Option<gpui::FocusHandle>,
    /// Whether the open panel shows its text for agents (`detailsBody`, dock_row_card.rs).
    pub(in crate::app::native_chat) dock_modal_for_agents: bool,
    /// Queue it moved the open card on to the next suggestion: the card no longer shrinks, so the
    /// button stays under the pointer (suggestion_queue.rs).
    pub(in crate::app::native_chat) dock_modal_moved_on: bool,
    /// The suggestion card whose "Came up 3 times" is folded open (suggestion_reports.rs).
    pub(in crate::app::native_chat) suggestion_reports_open: Option<String>,
    /// The panel's window once open, and while it opens.
    pub(in crate::app::native_chat) dock_modal_window: Option<gpui::AnyWindowHandle>,
    pub(in crate::app::native_chat) dock_modal_opening: bool,
    /// Scroll handle of the open floating Inbox card's body (`dock_ask_modal.rs`).
    pub(in crate::app::native_chat) dock_modal_scroll: gpui::ScrollHandle,
    /// One-shot vertical scroll position (pixels from top) to restore on the floating Inbox card
    /// after a restart once layout computes its scrollable height.
    pub(in crate::app::native_chat) dock_modal_restore_scroll_y:
        std::rc::Rc<std::cell::Cell<Option<f32>>>,
    /// Read message was pressed on this Being built page, at this time: its panel opens once the
    /// core says the message is open (being_built_panel.rs), since on the web the core answers later.
    pub(in crate::app::native_chat) being_built_asked: Option<(String, web_time::Instant)>,
    /// Pending open of an ask's details panel (the named one, else the first open one) after a
    /// notification or an Inbox row for this session was clicked (dock_ask_modal.rs
    /// `request_open_ask_details`).
    pub(in crate::app::native_chat) pending_open_ask_details:
        Option<(web_time::Instant, Option<String>)>,
    /// Whether the panel's last left press began on one of its controls that close it
    /// (dock_ask_modal.rs `closes_panel`): a drag that only ends on one selected text, and
    /// leaves the panel open.
    pub(in crate::app::native_chat) dock_modal_press: std::rc::Rc<std::cell::Cell<bool>>,
    /// The Catch up ask last opened full size (inbox_catch_up.rs `sync_inbox_catch_up`), so each
    /// ask opens once.
    pub(in crate::app::native_chat) catch_up_seq: Option<String>,
    /// The list beside the card of Catch up.
    pub(in crate::app::native_chat) catch_up_list: super::super::steady_list::SteadyList,
    pub(in crate::app::native_chat) catch_up_list_scroll: gpui::ScrollHandle,
    /// The done row under the pointer, in that list or in Recent, which shows its Restore.
    pub(in crate::app::native_chat) done_hovered: Option<String>,
    /// The open run knows that this chat tells it when a page is sent (`hearsPages`).
    pub(in crate::app::native_chat) catch_up_told: bool,
    /// Catch up's end card has its close after `closeAfterMs` on the way.
    pub(in crate::app::native_chat) catch_up_closing: Option<gpui::Task<()>>,
    /// The Catch up ask whose Snooze lengths show in the card's bar (inbox_catch_up.rs).
    pub(in crate::app::native_chat) catch_up_snooze: Option<String>,
    /// The Live page Catch up's centered card shows (catch_up_page.rs, one copy per host).
    pub(in crate::app::native_chat) catch_up_page: super::catch_up_page::CatchUpPage,
    /// Its background, and how its cards come, grow and leave (inbox_catch_up/look.rs).
    pub(in crate::app::native_chat) catch_up_look: super::inbox_catch_up::CatchUpLook,
    /// Who has the keyboard while it is open (inbox_catch_up/keys.rs).
    pub(in crate::app::native_chat) catch_up_keys: super::inbox_catch_up::CatchUpKeys,
    /// Catch up's Keep open pin is on: a click on the dimmed window around its card leaves it
    /// open (inbox_catch_up.rs `catch_up_controls`). Kept across runs while the chat lives.
    pub(in crate::app::native_chat) catch_up_keep_open: bool,
    /// The Catch up card (by its row key) whose Details fold is open.
    pub(in crate::app::native_chat) catch_up_for_agents: Option<String>,
    /// Where Catch up's ⋯ button was last drawn, which its menu lines up with.
    pub(in crate::app::native_chat) catch_up_more:
        std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// Clears the panel when its window is closed from outside (the main window going away).
    pub(in crate::app::native_chat) dock_modal_closed: Option<gpui::Subscription>,
    /// When each page row last asked its gxserver for its counts (work_cards/
    /// `refresh_page_counts`), by page id.
    pub(in crate::app::native_chat) page_counts_asked:
        std::cell::RefCell<std::collections::HashMap<String, web_time::Instant>>,
    /// The dock row whose ⋯ menu was opened last, and that menu: the row's ⋯ stays shown over its
    /// age while that menu is open, the pointer being on the menu and off the row (work_cards/
    /// `row_age_menu`).
    pub(in crate::app::native_chat) dock_menu_row: Option<(String, gpui::EntityId)>,
    /// Each opened card's answers line width at its last paint (unscaled), by card key: what
    /// decides whether its answers fold into one dropdown (`board_card_buttons`).
    pub(super) answer_rooms:
        std::rc::Rc<std::cell::RefCell<std::collections::HashMap<String, f32>>>,
    /// The answers ticked so far in a pick-several ask's Choices menu, by the ask's key
    /// (`work-ask:W5:Q12`), in the order the menu shows them: nothing is sent until its Send
    /// (work_actions.rs `pick_menu_rows`).
    pub(in crate::app::native_chat) ask_picks: std::collections::HashMap<String, Vec<String>>,
    /// Keyboard-focused row index in the Session Inbox (`focusSessionInbox`, arrows/Enter/E/S/Esc).
    pub(in crate::app::native_chat) inbox_focus: Option<usize>,
    /// Scroll attempts left for that row (`scroll_into_view`).
    pub(in crate::app::native_chat) inbox_focus_tries: std::rc::Rc<std::cell::Cell<u8>>,
    /// Focus handle for the Session Inbox keyboard triage mode.
    pub(in crate::app::native_chat) inbox_focus_handle: Option<gpui::FocusHandle>,
    /// The quoted picture whose card shows, whether above its pill, and the wait before it does (request_words.rs).
    pub(in crate::app::native_chat) picture_preview: Option<(String, bool)>,
    pub(in crate::app::native_chat) picture_preview_task: Option<(String, gpui::Task<()>)>,
    /// The Inbox rows held in place while the pointer is over its list (inbox_hold.rs).
    pub(in crate::app::native_chat) inbox_hold: Option<super::inbox_hold::InboxHold>,
    /// The search in the Inbox's header, while open (inbox_search.rs).
    pub(in crate::app::native_chat) inbox_search: Option<super::inbox_search::InboxSearch>,
    /// What the Inbox lists (work_cards/dock_lists.rs).
    pub(in crate::app::native_chat) dock_lists: super::super::work_cards::KeptLists,
    /// The height the Inbox's list was last drawn at, for `keep_inbox_height`.
    pub(in crate::app::native_chat) inbox_list_height: std::rc::Rc<std::cell::Cell<f32>>,
    /// Which Inbox header count chip the pointer is currently over, so hovering a chip never lights
    /// up the collapse bar behind it (Q4680).
    pub(in crate::app::native_chat) dock_count_hovered: Option<&'static str>,
    /// Whether the Inbox dock is folded to its header for now: an error banner stands above it, or
    /// the chat box holds a long message (`composer_wants_inbox_room`).
    pub(in crate::app::native_chat) dock_folded_for_room: bool,
    /// The user opened the Inbox dock while it was folded for room; resets when the room is back,
    /// so the dock returns to the state it had before.
    pub(in crate::app::native_chat) dock_peeked: bool,
    /// Optimistic Inbox header collapse/expand override (`hideWorkDock` / `showWorkDock`), so
    /// clicking the Inbox header responds on the next frame instead of waiting behind the chat
    /// host thread's queue.
    pub(in crate::app::native_chat) dock_hidden_override: Option<OptimisticDockHidden>,
    /// Optimistic Inbox section fold overrides (`pings`, `statuses`, `beingBuilt`, `queued`).
    pub(in crate::app::native_chat) dock_section_overrides:
        std::collections::HashMap<&'static str, OptimisticToggle>,
    /// The Inbox's sections that were open when all were folded (work_cards/fold_all.rs).
    pub(in crate::app::native_chat) dock_open_before: Vec<String>,
    /// Optimistic Work Items section open/collapsed overrides (`toggleCoordinatorBoardGroup`).
    pub(in crate::app::native_chat) board_group_open_overrides:
        std::collections::HashMap<String, OptimisticToggle>,
    /// Optimistic Work Items section "N more" / "Show fewer" overrides (`coordinatorBoardMore`).
    pub(in crate::app::native_chat) board_group_expanded_overrides:
        std::collections::HashMap<String, OptimisticToggle>,
}

impl NativeChatView {
    /// The panel's name from the core: "Work" over the coordinator's work items, "Board" from a
    /// gxserver that sends only the board.
    pub(super) fn board_title(&self) -> String {
        match self.snapshot["coordinatorBoard"]["title"].as_str() {
            Some(title) if !title.is_empty() => title.to_string(),
            _ => "Board".to_string(),
        }
    }

    pub(super) fn board_value(&self) -> Option<&Value> {
        Some(&self.snapshot["coordinatorBoard"]).filter(|board| board.is_object())
    }

    /// The pane has room for the docked board beside the chat. A docked Session details doesn't
    /// count: the board takes its spot (`work_panel_takes_the_spot`).
    pub(in crate::app::native_chat) fn board_fits(&self, p: &ChatAppearance) -> bool {
        let pane = self.session_details_pane_bounds().get().size.width.as_f32();
        side_panel_fits(pane, p.scale)
    }

    /// The view the Board pill opens: the switch's pick here, else the setting, else the list.
    pub(in crate::app::native_chat) fn board_view(&self) -> &'static str {
        if let Some(view) = self.board.view_override {
            return view;
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        match settings.object().get(VIEW_SETTING).and_then(Value::as_str) {
            Some(COLUMNS_VIEW) => COLUMNS_VIEW,
            _ => LIST_VIEW,
        }
    }

    /// The dock header's work items button (work_cards/) was clicked: in the list view the
    /// docked column comes or goes where there is room, else the floating card opens or shuts; in
    /// the columns view the overlay does.
    pub(in crate::app::native_chat) fn toggle_coordinator_board(
        &mut self,
        pill: gpui::Bounds<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.board_view() == COLUMNS_VIEW {
            if !self.chat_menu_toggled_shut(BOARD_COLUMNS_TRIGGER, cx) {
                self.open_board_columns_after_dock(window, cx);
            }
            return;
        }
        let p = ChatAppearance::current(&self.snapshot);
        if self.board_fits(&p) {
            self.board.open = !self.board.open;
            if self.board.open {
                self.work_panel_takes_the_spot(cx);
            }
            cx.notify();
        } else {
            self.toggle_pill_menu(BOARD_MENU, pill, window, cx);
        }
    }

    /// The switch in a view's header: saves `view` as the setting and shows the board that way.
    ///
    /// CDXC:Coordinators 2026-11-05 WHY:
    /// The floating card and the columns are menu windows of their own, so a click on their switch
    /// arrives with that window, which the switch then closes. The next view was opened from it
    /// (its timer, deferral and frame belonged to the closing window), so nothing opened and the
    /// board just shut. The switch therefore always runs from the window the chat is drawn in.
    pub(super) fn switch_board_view(
        &mut self,
        view: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(main) = self.open_main_window(cx)
            && main != window.window_handle()
        {
            let chat = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = main.update(cx, |_, window, cx| {
                    chat.update(cx, |this, cx| this.switch_board_view(view, window, cx))
                });
            });
            return;
        }
        self.board.view_override = Some(view);
        self.host("setCoordinatorBoardView", json!({ "view": view }), cx);
        if view == COLUMNS_VIEW {
            self.open_board_columns_after_dock(window, cx);
        } else {
            let p = ChatAppearance::current(&self.snapshot);
            if self.board_fits(&p) {
                self.close_pill_menu(cx);
                self.board.open = true;
            } else {
                // The card replaces the columns as one menu replaces another. Closing the columns
                // first handed focus back to the chat, which shut the card that opened after it.
                let pill = self.pill_bounds.cell(BOARD_MENU).get();
                self.toggle_pill_menu(BOARD_MENU, pill, window, cx);
            }
        }
        cx.notify();
    }

    /// Closes the docked list, if it is open, and opens the columns once the chat has taken its
    /// width back: a chat that changes size closes any window over it (child_window.rs
    /// `pane_frame_changed`), so the dock snaps shut instead of sliding and the overlay opens after
    /// it. Always after the click that asked for it, which would otherwise count as a press outside
    /// the new window.
    pub(super) fn open_board_columns_after_dock(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let was_docked = self.board.docked;
        self.board.open = false;
        if was_docked {
            self.board.motion.reset();
        }
        let wait = std::time::Duration::from_millis(if was_docked { 150 } else { 16 });
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update_in(cx, |this, window, cx| this.open_board_columns(window, cx));
        })
        .detach();
        cx.notify();
    }

    /// Restore on a card under Removed, at the end of its title line.
    pub(super) fn board_restore_button(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = p.scale;
        let restore = row["restore"].clone();
        if !restore.is_object() {
            return None;
        }
        Some(
            div()
                .id(gpui::SharedString::from(format!(
                    "chat-board-restore:{}",
                    text(row, "key")
                )))
                .role(gpui::Role::Button)
                .aria_label("Restore to the board")
                .flex_shrink_0()
                .px(px(6.0 * s))
                .rounded(px(5.0 * s))
                .text_size(px(CHIP_SIZE * s))
                .text_color(p.card_muted)
                .chat_cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.08))
                        .text_color(p.foreground)
                })
                .child("Restore")
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke(restore.clone(), cx);
                }))
                .into_any_element(),
        )
    }

    /// The overlay's size (unscaled): the chat less a margin all round.
    pub(super) fn board_columns_size(&self) -> (f32, f32) {
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let pane = self.bounds.get().size;
        (
            (f32::from(pane.width) / scale - 2.0 * OVERLAY_MARGIN).max(480.0),
            (f32::from(pane.height) / scale - 2.0 * OVERLAY_MARGIN - 16.0).max(280.0),
        )
    }

    /// Opens the columns over the chat, a margin in from its edges: upward from a trigger as wide
    /// as the overlay along the chat's bottom (the variant that
    /// opens at a point fits its width to text rows, which a panel has none of).
    fn open_board_columns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.board_value().is_none() {
            return;
        }
        let scale = ChatAppearance::current(&self.snapshot).scale;
        let (width, height) = self.board_columns_size();
        let pane = self.bounds.get();
        let trigger = gpui::Bounds::new(
            gpui::point(
                pane.origin.x + px(OVERLAY_MARGIN * scale),
                pane.origin.y + pane.size.height - px(OVERLAY_MARGIN * scale),
            ),
            gpui::size(px(width * scale), px(0.0)),
        );
        self.menu_side = Some(super::option_menu::MenuSide::Right);
        // Owned by the columns trigger whichever way they open (the header's Work button, the
        // List/Columns switch, the dock's pill), so the Work button shows lit while they are up
        // and its next press shuts them (`work_panel_shown`, `chat_menu_toggled_shut`).
        //
        // CDXC:Coordinators 2026-11-25 WHY: opened from the switch or after the dock's delay, the
        // columns had no owner: the Work button stayed unlit, and its press, which dismissed
        // them as an outside click, found nothing of its own and opened them again. With the
        // panel's × gone (Q4867 B) that left only Escape or a click elsewhere.
        self.menu_toggle.arm(BOARD_COLUMNS_TRIGGER);
        self.show_chat_menu(
            vec![json!({"pillMenu": {"id": BOARD_COLUMNS_MENU, "height": height}})],
            trigger,
            width,
            window,
            cx,
        );
        if let Some(menu) = &self.option_menu {
            menu.update(cx, |menu, _| menu.set_pill(BOARD_COLUMNS_TRIGGER));
        }
    }

    /// The overlay's content height, or `None` once the board is gone.
    pub(in crate::app::native_chat) fn board_columns_height(&self) -> Option<f32> {
        self.board_value()?;
        Some(self.board_columns_size().1)
    }

    /// Opens what a card or row points to (gx-chat-core `go`, or its `open`): a page at once from
    /// the view, as the chat's page card's Open does (`open_page_card`), a work item ask's own
    /// panel (`openWorkAsk`), anything else through the core.
    pub(in crate::app::native_chat) fn open_work_target(
        &mut self,
        command: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let page = &command["page"];
        if let Some(url) = page["url"].as_str().filter(|url| !url.is_empty()) {
            // A page is a jump like any other (`invoke_board_jump`).
            self.close_board_over_chat(cx);
            self.open_page_card(
                url.to_string(),
                text(page, "title"),
                None,
                page["pageId"].as_str().map(str::to_string),
                cx,
            );
            return;
        }
        if command["type"] == "openWorkAsk" {
            self.open_dock_ask_modal(&text(&command, "key"), window, cx);
            return;
        }
        self.invoke_board_jump(command, cx);
    }

    /// Runs a board click. One that jumps into a chat (a question or page chip, a card's question
    /// or page, a thread row that opens its chat) first closes a board that lies over the chat (the
    /// floating card, the columns), so the chat is visible at the target. The docked panel covers
    /// nothing and stays.
    ///
    /// CDXC:Coordinators 2026-12-30 DECISION:
    /// User, of the Work panel beside the chat: "why does work collapse when i click on one of
    /// them? keep it open". Only its ×, the header's Work button, Session details and the chat's
    /// Inbox bar close the docked panel. Supersedes, for the docked panel, 2026-11-09's "when i click in the board to jump to a question please close the board", which still holds for the card and the columns.
    pub(super) fn invoke_board_jump(&mut self, action: Value, cx: &mut Context<Self>) {
        if board_action_jumps(&action) {
            self.close_board_over_chat(cx);
        }
        self.invoke(action, cx);
    }

    fn close_board_over_chat(&mut self, cx: &mut Context<Self>) {
        self.close_pill_menu(cx);
        cx.notify();
    }

    /// A card dropped on group `group`: it moves there (onto Done it is marked done, onto Removed
    /// it is removed: the core's `coordinatorBoardChange`).
    pub(super) fn drop_board_card(
        &mut self,
        drag: &BoardCardDrag,
        group: &str,
        cx: &mut Context<Self>,
    ) {
        if drag.from == group {
            return;
        }
        let mut command = drag.move_to.clone();
        command["group"] = json!(group);
        self.invoke(command, cx);
    }

    /// Puts a card's reference in the chat box at the caret (or over the selection) and gives the
    /// box the keyboard, so the user can comment on it; a floating board closes out of the way.
    pub(in crate::app::native_chat) fn insert_board_reference(
        &mut self,
        reference: &str,
        cx: &mut Context<Self>,
    ) {
        let selection = self
            .input
            .as_ref()
            .map(|input| input.read(cx).selected_range())
            .unwrap_or(self.draft.len()..self.draft.len());
        let start = super::byte_offset_to_utf16_clamped(&self.draft, selection.start);
        let end = super::byte_offset_to_utf16_clamped(&self.draft, selection.end);
        self.invoke(
            json!({"type": "insertBoardReference", "reference": reference, "text": self.draft, "start": start, "end": end}),
            cx,
        );
        self.close_pill_menu(cx);
        self.focus_requested = true;
        cx.notify();
    }

    /// A closed card's answers: the dock's filled answer buttons at the card's size
    /// (work_actions.rs `work_compact_answers`), so no outlined segmented pill is left anywhere.
    pub(super) fn board_answers(
        &self,
        key: &str,
        answers: &[Value],
        room: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.work_compact_answers(key, answers, room, p, cx)
    }
}

/// Separate view for the docked Work/Board column so wheel-scrolling its list or
/// toggling local dock state repaints only the board column and never invalidates
/// `NativeChatView` or re-renders `TranscriptHost`.
pub(crate) struct CoordinatorBoardDockHost {
    pub(super) chat: WeakEntity<NativeChatView>,
}

impl CoordinatorBoardDockHost {
    pub(crate) fn new(chat: WeakEntity<NativeChatView>) -> Self {
        Self { chat }
    }
}

impl Render for CoordinatorBoardDockHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(chat) = self.chat.upgrade() else {
            return div().into_any_element();
        };
        chat.update(cx, |chat, cx| {
            chat.board.drawing_panel.set(true);
            let body = chat.render_coordinator_board_dock_body(cx);
            chat.board.drawing_panel.set(false);
            // An Inbox fold in it moves on this view's frames.
            if chat.disclosure_motion.borrow().running() {
                window.request_animation_frame();
            }
            body
        })
    }
}
