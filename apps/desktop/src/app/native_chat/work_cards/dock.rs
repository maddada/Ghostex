//! The Inbox above the chat box: which rows it shows, open or folded.

use std::rc::Rc;

use super::*;

impl NativeChatView {
    pub(super) fn work_cards(&self) -> &[Value] {
        self.snapshot["workCards"]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
    }

    /// The cards that sit under the reply `message_id`, indexed once per snapshot.
    pub(in crate::app::native_chat) fn work_cards_under(&self, message_id: &str) -> Vec<&Value> {
        let cards = self.work_cards();
        if cards.is_empty() {
            return Vec::new();
        }
        let mut cache = self.work_cards_by_anchor.borrow_mut();
        let current = std::sync::Arc::as_ptr(&self.snapshot);
        if cache
            .as_ref()
            .is_none_or(|(built_from, _)| built_from.as_ptr() != current)
        {
            let mut by_anchor: std::collections::HashMap<String, Vec<usize>> =
                std::collections::HashMap::new();
            for (index, card) in cards.iter().enumerate() {
                if let Some(anchor) = card["anchorId"].as_str() {
                    by_anchor.entry(anchor.to_owned()).or_default().push(index);
                }
            }
            *cache = Some((std::sync::Arc::downgrade(&self.snapshot), by_anchor));
        }
        let Some((_, by_anchor)) = cache.as_ref() else {
            return Vec::new();
        };
        let Some(indices) = by_anchor.get(message_id) else {
            return Vec::new();
        };
        indices.iter().filter_map(|&idx| cards.get(idx)).collect()
    }

    /// A fold inside the dock drawn `open`: the frame to clip its body to while it moves, and how
    /// far its chevron has turned (0 shut to 1 open). Every fold in the dock eases its height and
    /// fades its rows as the dock's own fold does (disclosure_motion.rs: its 200ms timing, its
    /// curve and the reduced motion setting); the composer asks for the next frame only while one
    /// moves (composer.rs).
    ///
    /// CDXC:Coordinators 2026-12-04 DECISION:
    /// User, of the Needs you dock (its header, Snoozed and Recent): "pls animate
    /// expanding/collapsing things here". Every fold in the dock opens and shuts with the motion
    /// instead of snapping: Snoozed, Recent, "Show N more", a row's
    /// "N sources", an approval's "Show N more lines" and a to-do's command output.
    pub(in crate::app::native_chat) fn dock_fold(
        &self,
        key: &str,
        open: bool,
        cx: &gpui::App,
    ) -> (Option<super::disclosure_motion::FoldFrame>, f32) {
        let motion = self.disclosure_frame(key, open, cx);
        let turn = motion.map_or(if open { 1.0 } else { 0.0 }, |frame| {
            frame.log.clamp(0.0, 1.0)
        });
        (motion, turn)
    }

    /// The dock directly on the chat box (gx-chat-core work_cards/dock.rs `dock`, which holds the user's
    /// decisions): a header, then one surface of compact rows, what needs him first, then blocked
    /// work and what the newest turn finished; at most `limit` rows, then "N more need you". A row
    /// shows its answer buttons (the recommended one starred); a click on it expands it in place to
    /// its full text, its links and its actions (Reply, Open, Mention, Show in chat, Dismiss,
    /// Snooze), and a click again folds it.
    ///
    /// The header carries the counts (need you, blocked, in progress, as their marks and numbers),
    /// the button that opens the work items list, and the chevron; a click anywhere on it collapses
    /// the dock to that one bar or opens it again. With no rows (work still in progress, nothing to
    /// answer) the bar stays as one quiet line with no chevron. Nothing while a long message is
    /// typed. While the Work panel is docked beside the chat the Inbox is in that panel, and only
    /// the bar stays here (panel_inbox.rs, with the user's decision).
    ///
    /// CDXC:Coordinators 2026-11-10 DECISION:
    /// User, picking on the dock header page: layout "A. Header on the dock, pills row stays
    /// below" (collapsed, the dock is only its header, in the same place); "C. Marks and numbers
    /// only" for the summary, each mark's tooltip saying what it counts; "B. Icon only" for the
    /// list button, its name in its tooltip; "A. The bar stays, one quiet line" when nothing needs
    /// him; and a collapsed dock "opens by itself" when something new needs him. The round x that
    /// hid the dock is gone, replaced by the chevron. The Work pill and the red Blocked pill leave
    /// the desktop's pills row (pills_strip.rs). The phone keeps its own dock and pills.
    /// Which card the approval row in the dock stands for (`"notice"` or `"prompt"`, gx-chat-core
    /// `approvalInDock`), or "" when the card itself is drawn: also while the chat box is
    /// maximized, which draws no dock, so an approval is never waiting without being drawn, and
    /// while the Inbox is in the docked Work panel, whose list may be scrolled or folded over it.
    pub(in crate::app::native_chat) fn approval_in_dock(&self) -> String {
        if self.maximized_window.is_some() || self.inbox_in_panel() {
            String::new()
        } else {
            text(&self.snapshot, "approvalInDock")
        }
    }

    pub(in crate::app::native_chat) fn render_work_dock(
        &mut self,
        p: &ChatAppearance,
        error_shown: bool,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let window_height = window.viewport_size().height.as_f32();
        self.board.dock_top.set(None);
        let snapshot = self.snapshot.clone();
        let dock = &snapshot["workDock"];
        let board = &snapshot["coordinatorBoard"];
        let rows = dock["rows"].as_array().map_or(&[][..], Vec::as_slice);
        self.board.approval_seen.borrow_mut().retain(|key, _| {
            rows.iter()
                .any(|row| row["key"].as_str() == Some(key.as_str()))
        });
        let lists = self.dock_lists();
        // An approval the agent waits on (or one just answered) keeps the whole dock up: it is
        // drawn nowhere else (gx-chat-core extras/dock_approvals.rs).
        let stays = lists.stays;
        // CDXC:Coordinators 2026-12-22 DECISION:
        // User: "i don't like inbox disappearing when i write a lot of text in the chat box we need to fix this", then on the options page the Inbox "folds to its bar past three lines", its bar and count staying, and opens again when the message is sent. Replaces hiding the whole dock past 280 characters. SEE-ALSO: `INBOX_FOLDS_PAST_LINES` in gx-chat-core composer/layout.rs; the phone's PillsStrip.tsx.
        let folded_for_room = error_shown || (!stays && self.composer_wants_inbox_room());
        if !folded_for_room {
            self.board.dock_peeked = false;
        }
        self.board.dock_folded_for_room = folded_for_room;
        let in_panel = self.inbox_in_panel();
        if in_panel || self.effective_dock_hidden() || (folded_for_room && !self.board.dock_peeked)
        {
            // The search's field and what it found are in the open Inbox.
            self.drop_inbox_search(window, cx);
        }
        let has_dock_content =
            lists.any() || dock["catchUp"].is_object() || self.board.inbox_search.is_some();
        // The usage warning's mark needs the bar, also over an empty Inbox (usage_mark.rs).
        let marked = self.usage_mark().is_object();
        if !has_dock_content && !board.is_object() && !marked {
            self.board.inbox_hold = None;
            return None;
        }
        // An ordinary session's bar stays away until it has an item (the user's "Nothing in
        // progress" bar is a coordinator's).
        if !has_dock_content && !marked && board["own"] == true && board["empty"] == true {
            self.board.inbox_hold = None;
            return None;
        }
        let s = p.scale;
        // The core's `hidden` (hideWorkDock) is the collapsed bar here; it opens by itself when a
        // row that was not there when it collapsed arrives. While an error banner sits above the
        // dock or a long text sits under it, fold to the header row until that is over or the user
        // expands it manually.
        // While the docked Work panel has it, the bar stays shut, and its click brings it back here.
        let collapsible = has_dock_content || in_panel;
        let hidden_in_core = self.effective_dock_hidden();
        let open = collapsible
            && !in_panel
            && !hidden_in_core
            && (!folded_for_room || self.board.dock_peeked);
        self.board.dock_open_drawn = open;
        // Collapsing or opening, the rows ease their height and fade as the chat's other folds do
        // (disclosure_motion.rs, its timing and the reduced motion setting), the chevron turning
        // with them; the bar and the chat box under the dock follow its height.
        //
        // CDXC:Coordinators 2026-11-10 DECISION:
        // User, of the dock header's collapse: "please make this animate when expanded /
        // collapsed".
        let motion = self.disclosure_frame(DOCK_MOTION_KEY, open, cx);
        let turned = motion.map_or(if open { 1.0 } else { 0.0 }, |frame| frame.log);
        let header = self.work_dock_header(
            &lists,
            collapsible,
            open,
            hidden_in_core,
            folded_for_room,
            turned,
            p,
            cx,
        );
        // CDXC:Inbox 2026-12-28 DECISION:
        // User, of the open Inbox in a low Flow pane, whose bar had gone up under the pane's title so it could not be folded: "we should have it match the height of the Inbox, like not go higher than the height of the actual pane". The Inbox gives way to its pane down to its bar, which always stays, and only its list scrolls (low_pane.rs).
        let mut surface = div()
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .flex_shrink(crate::app::native_chat::low_pane::INBOX_GIVES_WAY)
            .min_h(px(DOCK_BAR_HEIGHT * s + if open { 3.0 } else { 2.0 }))
            .rounded(px(12.0 * s))
            .border_1()
            .border_color(p.composer_border)
            // CDXC:SessionChat 2026-11-25 DECISION: User, of the Inbox card over the chat box: "the
            // bg here vs here look diff to me ... i want both like chat's bg if there's actually a
            // diff. same for the bg of the top bar for each one". The card takes the chat box's
            // own fill (a theme's Chat box colour, not its Cards colour, which the default theme
            // sets 2% lighter), and its header bar the pills bar's tint over it (`STRIP_TINT`).
            // Its outline and the open header's divider take the box's outline and the pills
            // bar's hairline (`composer_border`), not the inputs' border.
            .bg(p.composer_background)
            .text_size(px(PROSE_SIZE * s))
            .line_height(px(PROSE_LINE_HEIGHT * s))
            .when_some(
                (self.board.inbox_focus_handle.as_ref()).filter(|_| !in_panel),
                |surface, handle| surface.track_focus(handle),
            )
            .child(header);
        if !open && motion.is_none() && !in_panel {
            // No list under the pointer: nothing to hold (inbox_hold.rs).
            self.board.inbox_hold = None;
        }
        if open || motion.is_some() {
            // While the pointer is over the list its rows hold their places, and the ones that
            // arrive wait behind the "N new" pill (inbox_hold.rs).
            let limit = dock_limit(dock);
            let most = (DOCK_MAX_HEIGHT * s).min(window_height * DOCK_WINDOW_SHARE);
            let queued = self.inbox_queue_growth();
            let kept = self.kept_inbox_height();
            // Another row fills the place of the one that was queued, so the list would stay as
            // tall and the taller queue would push it up: then what is kept is also the most.
            let list_height = match kept {
                Some(height) if queued > 0.0 => height.min(most - queued),
                _ => most - queued,
            };
            let searched = self.inbox_search_height(list_height, s);
            let list_frame = div()
                .id("work-dock-rows")
                .w_full()
                .min_w_0()
                .min_h_0()
                .max_h(px(list_height))
                .when_some(searched, |frame, height| frame.h(px(height)))
                .overflow_y_scroll()
                .track_scroll(&self.board.dock_scroll)
                .on_scroll({
                    let opened = self.board.dock_opened.clone();
                    move |_, _, _| opened.scrolled_by_hand()
                })
                .flex()
                .flex_col()
                // A hovered row ends at the card's rounded bottom corners, not past them.
                .overflow_x_hidden()
                .rounded_b(px(12.0 * s - 1.0));
            let mut list = self.inbox_sections(&lists, limit, p, cx);
            list = list
                .child(self.board.dock_opened.content_end(&self.board.dock_scroll))
                .child(self.board.dock_end.element(&self.board.dock_scroll, 0.0));
            // What is kept is the height of what the list holds, so a low pane still cuts it.
            let kept = kept.map(|height| height.min(list_height));
            // What the search found stands in the list's place, at the same height.
            let list = self
                .inbox_search_results(searched, p, cx)
                .unwrap_or_else(|| {
                    list_frame
                        .child(list.when_some(kept, |list, height| list.min_h(px(height.max(0.0)))))
                        .into_any_element()
                });
            let list_height = self.board.inbox_list_height.clone();
            let held = div()
                .id("work-dock-list-hold")
                .relative()
                .w_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                    // Sliding shut while the Work panel takes the Inbox, it never says the pointer
                    // left.
                    if !*hovered || !this.inbox_in_panel() {
                        this.hold_inbox(*hovered, cx);
                    }
                }))
                .child(list)
                .child(
                    gpui::canvas(
                        move |bounds, _, _| list_height.set(bounds.size.height.as_f32()),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .children(self.inbox_new_pill(lists.waiting, p, cx));
            let body = div()
                .w_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(held);
            surface = surface.child(self.disclosure_body_motion(
                DOCK_MOTION_KEY,
                motion,
                0.0,
                body.into_any_element(),
            ));
        }
        // Catch up's card or its ask strip, over the chat above the card, open or folded
        // (inbox_catch_up.rs).
        surface = surface.children(self.inbox_catch_up_overlay(window_height, p, cx));
        // Its top edge, which the work items list opens above (chat_pills.rs `toggle_pill_menu`),
        // so the list never covers the button that opened it.
        let top = self.board.dock_top.clone();
        // Its rows' width, which decides what fits beside a question (`dock_row`); a change draws
        // the rows again at the new width.
        let width = self.board.dock_width.clone();
        let painted = self.board.dock_bounds.clone();
        let chat = cx.weak_entity();
        Some(
            surface
                .child(
                    gpui::canvas(
                        move |bounds, _, cx| {
                            top.set(Some(bounds.top()));
                            painted.set(bounds);
                            let inner = (bounds.size.width.as_f32() - 2.0) / s;
                            if (width.get() - inner).abs() > 0.5 {
                                width.set(inner);
                                // The dock lives inside `ComposerHost`: notify only the composer
                                // so `TranscriptHost` stays cached.
                                let chat = chat.clone();
                                cx.defer(move |cx| {
                                    let _ = chat.update(cx, |chat, cx| chat.notify_composer(cx));
                                });
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset(px(-1.0)),
                )
                .into_any_element(),
        )
    }

    /// Every section of the open Inbox, from the pings to Recent, for the list that scrolls them:
    /// the one on the chat box, or the docked Work panel's (panel_inbox.rs). The pings past the
    /// first `limit` wait under "Show N more".
    pub(super) fn inbox_sections(
        &mut self,
        lists: &Rc<DockLists>,
        limit: usize,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut list = div().w_full().min_w_0().flex_shrink_0().flex().flex_col();
        let snapshot = self.snapshot.clone();
        let dock = &snapshot["workDock"];
        let s = p.scale;
        let rows = &lists.pings;
        let hidden = rows.len().saturating_sub(limit);
        let all = hidden > 0 && self.expanded.contains(DOCK_ALL_ROWS);
        let pings = &lists.pings_head;
        let pings_open = self.effective_dock_section_open("pings", pings["folded"] != true);
        let (pings_motion, pings_turn) = if pings.is_object() {
            self.dock_fold(super::inbox_pings::PINGS_MOTION, pings_open, cx)
        } else {
            (None, 0.0)
        };
        let pings_header = pings
            .is_object()
            .then(|| self.work_dock_pings_header(pings, pings_open, pings_turn, p, cx));
        let pings_shown = !pings.is_object() || pings_open || pings_motion.is_some();
        let mut pings_body = div().w_full().min_w_0().flex().flex_col();
        let ping = |chat: &Self, row: &Value, idx, p: &ChatAppearance, cx: &mut Context<Self>| {
            let keyed = chat.board.inbox_focus == Some(idx);
            let row = chat.dock_row_at(row, keyed, p, cx);
            if !keyed {
                return row;
            }
            // The section's header sticks to the list's top over it.
            div()
                .relative()
                .child(row)
                .child(super::coordinator_board::scroll_into_view(
                    chat.inbox_scroll_drawn(),
                    chat.board.inbox_focus_tries.clone(),
                    DOCK_BAR_HEIGHT,
                    p.scale,
                ))
                .into_any_element()
        };
        // Folded and still, the rows are not built at all.
        if pings_shown && !rows.is_empty() {
            let first = 0..limit.min(rows.len());
            pings_body = pings_body.child(self.dock_lines(rows, first, p, cx, ping));
        }
        // The rows past the first `limit` open and shut under "Show N more" (`dock_fold`).
        let (all_motion, _) = if hidden > 0 {
            self.dock_fold(DOCK_ALL_MOTION, all, cx)
        } else {
            (None, 0.0)
        };
        if pings_shown && hidden > 0 && (all || all_motion.is_some()) {
            let more = self.dock_lines(rows, limit..rows.len(), p, cx, ping);
            pings_body = pings_body.child(self.disclosure_body_motion(
                DOCK_ALL_MOTION,
                all_motion,
                0.0,
                more,
            ));
        }
        // Clear Inbox lives in the header's ⋯ menu (`work_dock_header_menu`), and its Undo, like
        // a row's Seen or Dismiss, is a toast (`sync_inbox_undo_toast`).
        if pings_shown && hidden > 0 {
            pings_body = pings_body.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .px(px(DOCK_ROW_PAD_X * s))
                    .pt(px(4.0 * s))
                    .pb(px(5.0 * s))
                    .child(
                        div()
                            .id("work-dock-more")
                            .role(gpui::Role::Button)
                            .pl(px(23.0 * s))
                            .text_color(p.muted)
                            .chat_cursor_pointer()
                            .hover(|style| style.text_color(p.foreground))
                            .aria_expanded(all)
                            .child(if all {
                                "Show fewer".to_string()
                            } else {
                                lists.more_label.clone()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.free_inbox_height();
                                if !this.expanded.remove(DOCK_ALL_ROWS) {
                                    this.expanded.insert(DOCK_ALL_ROWS.to_string());
                                }
                                this.notify_inbox(cx);
                            })),
                    ),
            );
        }
        // CDXC:Coordinators 2026-11-24 DECISION:
        // User: combine Handled and Done into one Recent drawer ordered after Snoozed,
        // newest first, with the same row left inset for all drawers. Since 2026-11-25 it has no
        // Archive all: it clears itself (gx-chat-core work_cards/dock.rs, Q4915).
        // CDXC:Coordinators 2026-11-25 DECISION: User, of the Snoozed and Recent groups: "i
        // wish there was a way to tell that the items under snoozed and recent are part of
        // that group? i wanna still keep the alignment between all tho". They picked Q4969 C
        // and D: a hairline across the drawer above each group header (when something sits
        // above it) with the header as a small label, and the group's rows a step
        // quieter (`DockRowLook::quiet`). Icons and titles keep the pings' columns.
        // Then, of the lines: "let's please not show the lines when it's collapsed, show only
        // when expanded". A group's line shows only while that group is open.
        // CDXC:Coordinators 2026-11-26 DECISION: User, of the space between the Snoozed and
        // Recent headers: "the gap here between snoozed recent is too big pls fix make it like
        // the gap between other items". The line takes no room (drawn over the header's top
        // edge, `dock_group_line`), and a header is as tall as a row, so the headers and rows
        // sit as close as the pings do and opening a group still never moves a header.
        // A group's line stays while its fold is still closing (`dock_fold`).
        // CDXC:Coordinators 2026-12-12 DECISION: User, pointing between an open Finished
        // list's "16 more" and the folded In progress header: "please show a line here". A
        // header also draws the line when the group just above it is open, closing that
        // group off; two folded headers in a row still have none.
        let pings_body = pings_shown.then(|| {
            if pings.is_object() {
                self.disclosure_body_motion(
                    super::inbox_pings::PINGS_MOTION,
                    pings_motion,
                    0.0,
                    pings_body.into_any_element(),
                )
            } else {
                pings_body.into_any_element()
            }
        });
        match (pings_header, pings_body) {
            (Some(header), body) => {
                let mut parts = vec![header.into_any_element()];
                parts.extend(body);
                let section = self.dock_sticky(parts);
                list = list.child(self.inbox_section_shown("pings", section, p));
            }
            (None, body) => list = list.children(body),
        }
        // Nothing left to answer or read: one All caught up line where the pings were
        // (gx-chat-core `inbox_fold::caught_up`, Q1941 A).
        let caught_up =
            rows.is_empty() && lists.statuses.is_empty() && dock["caughtUp"].is_object();
        if caught_up {
            list = list.child(self.work_dock_caught_up(&dock["caughtUp"], p));
        }
        // The Pings header sits above the sections under it even while folded.
        let rows_above = caught_up
            || pings.is_object()
            || rows.len().min(if all { rows.len() } else { limit }) > 0;
        // Statuses sit right under the asks (Q645 B), then Being built (Q609 A).
        // Whether the group just above is open (or folding), so the next header draws the
        // hairline that closes it off (`dock_group_line`).
        let mut open_above = false;
        let mut above = rows_above;
        for section in &lists.statuses {
            let parts = self.work_dock_statuses(section, above, &mut open_above, p, cx);
            list = list.child(self.dock_sticky(parts));
            above = true;
        }
        if lists.being_built.is_object() {
            let parts = self.work_dock_being_built(lists, above, &mut open_above, p, cx);
            let section = self.dock_sticky(parts);
            list = list.child(self.inbox_section_shown("beingBuilt", section, p));
            above = true;
        }
        if !lists.snoozed.is_empty() {
            let parts = self.work_dock_snoozed(&lists.snoozed, above, &mut open_above, p, cx);
            list = list.child(self.dock_sticky(parts));
            above = true;
        }
        if !lists.recent.is_empty() {
            let parts = self.work_dock_recent(&lists.recent, above, &mut open_above, p, cx);
            list = list.child(self.dock_sticky(parts));
        }
        list
    }

    /// An Inbox section (its header first, then its rows) whose header sticks to the top of the
    /// Inbox's list while its rows scroll (sticky_section.rs), with no band fill of its own.
    fn dock_sticky(&self, mut parts: Vec<AnyElement>) -> AnyElement {
        if parts.is_empty() {
            return div().into_any_element();
        }
        // CDXC:Coordinators 2026-12-10 DECISION: User: "make them like the items below them even
        // when expanded / we need to diffrentiate the headers anotehr way i think by just adding
        // the circle with the number of how many they have". A section header has no band fill of
        // its own (supersedes the blurred-art band of earlier today); its count badge sets it apart.
        let header = parts.remove(0);
        let end = match self.board.drawing_panel.get() {
            true => self.board.panel_end.clone(),
            false => self.board.dock_end.clone(),
        };
        super::sticky_section::sticky_section(header, parts, self.inbox_scroll_drawn(), end)
            .into_any_element()
    }

    /// The dock's Snoozed row under the others (Q4686 A): "Snoozed" and its count badge with a
    /// moon icon and chevron, folded until clicked; open, snoozed asks, forms, pages and to-dos
    /// follow with dimmer titles. With rows `above` it, the group's hairline runs along its top
    /// edge while the group is open or moving.
    fn work_dock_snoozed(
        &self,
        snoozed: &Rc<DockRows>,
        above: bool,
        open_above: &mut bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let open = self.expanded.contains(DOCK_SNOOZED_ROWS);
        let (motion, turn) = self.dock_fold(DOCK_SNOOZED_MOTION, open, cx);
        let line_above = above && (open || motion.is_some() || *open_above);
        *open_above = open || motion.is_some();
        let line = div()
            .id("work-dock-snoozed")
            .role(gpui::Role::Button)
            .aria_label(format!("Snoozed, {}", snoozed.len()))
            .aria_expanded(open)
            .relative()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(DOCK_GAP * s))
            .pl(px(DOCK_ROW_PAD_X * s))
            .pr(px(super::work_cards::DOCK_HEADER_PAD_R * s))
            .py(px(6.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| {
                style
                    .bg(p.foreground.opacity(0.04))
                    .text_color(p.foreground)
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .child(dock_group_label("Snoozed", p))
                    .child(crate::app::element::count_badge(
                        snoozed.len().to_string(),
                        p.foreground,
                        s,
                    )),
            )
            .child(super::work_cards::dock_header_end(Vec::new(), turn, p))
            .when(line_above, |header| header.child(dock_group_line(p)))
            .child(self.board.dock_opened.row())
            .on_click(cx.listener(|this, _, _, cx| {
                let open = this.expanded.contains(DOCK_SNOOZED_ROWS);
                this.press_dock_section(DOCK_SNOOZED_ROWS, open, cx);
            }));
        let mut out = vec![line.into_any_element()];
        if open || motion.is_some() {
            let body = self.dock_lines(snoozed, 0..snoozed.len(), p, cx, |chat, row, _, p, cx| {
                chat.dock_group_row(row, p, cx)
            });
            out.push(self.disclosure_body_motion(DOCK_SNOOZED_MOTION, motion, 0.0, body));
        }
        out
    }
}

/// How many pings show before "N more": the core's `limit`.
pub(in crate::app::native_chat) fn dock_limit(dock: &Value) -> usize {
    dock["limit"].as_u64().unwrap_or(4) as usize
}
