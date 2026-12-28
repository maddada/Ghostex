//! The Inbox above the chat box: which rows it shows, open or folded.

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
    /// typed. While the Work panel is docked beside the chat only what it never lists stays here.
    ///
    /// CDXC:Coordinators 2026-12-09 DECISION:
    /// User, on "Docked Work panel: it hides Inbox-only sections like Snoozed, Recent and Catch up.
    /// Show the Inbox alongside it?": "Do it". Docked beside the chat, the Work panel no longer
    /// hides the whole Inbox: Catch up, the to-dos, forms and pages under Pings, Statuses, the
    /// coming Live pages, Snoozed and Recent stay on the chat box, while the work items' asks and
    /// blocked rows (gx-chat-core `work_panel::lists_inbox_row`), the running tasks, finished work items
    /// and the bar's counts (the panel's Needs you, Blocked, In progress and Finished today) are
    /// left to the panel so nothing shows twice. An approval the agent waits on still brings the
    /// whole Inbox back. With nothing of its own left the Inbox goes.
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
    /// maximized, which draws no dock, so an approval is never waiting without being drawn.
    pub(in crate::app::native_chat) fn approval_in_dock(&self) -> String {
        if self.maximized_window.is_some() {
            String::new()
        } else {
            text(&self.snapshot, "approvalInDock")
        }
    }

    pub(in crate::app::native_chat) fn render_work_dock(
        &mut self,
        p: &ChatAppearance,
        window_height: f32,
        error_shown: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.board.dock_top.set(None);
        let dock = &self.snapshot["workDock"];
        let board = &self.snapshot["coordinatorBoard"];
        let rows: Vec<Value> = dock["rows"].as_array().cloned().unwrap_or_default();
        self.board.approval_seen.borrow_mut().retain(|key, _| {
            rows.iter()
                .any(|row| row["key"].as_str() == Some(key.as_str()))
        });
        // An approval the agent waits on (or one just answered) keeps the whole dock up: it is
        // drawn nowhere else (gx-chat-core extras/dock_approvals.rs).
        let stays = rows.iter().any(|row| row["stays"] == true);
        // CDXC:Coordinators 2026-12-22 DECISION:
        // User: "i don't like inbox disappearing when i write a lot of text in the chat box we need to fix this", then on the options page the Inbox "folds to its bar past three lines", its bar and count staying, and opens again when the message is sent. Replaces hiding the whole dock past 280 characters. SEE-ALSO: `INBOX_FOLDS_PAST_LINES` in gx-chat-core composer/layout.rs; the phone's PillsStrip.tsx.
        let folded_for_room = error_shown || (!stays && self.composer_wants_inbox_room());
        if !folded_for_room {
            self.board.dock_peeked = false;
        }
        self.board.dock_folded_for_room = folded_for_room;
        let beside_panel = self.inbox_beside_work_panel();
        // Beside the docked Work panel the work items' asks and blocked rows are its Needs you and
        // Blocked groups, so only what the Work panel never lists is drawn here (`beside_panel`).
        let rows: Vec<Value> = if beside_panel {
            rows.into_iter()
                .filter(|row| !ghostex_gx_chat_core::extras::work_panel::lists_inbox_row(row))
                .collect()
        } else {
            rows
        };
        // The snoozed asks, forms, pages and to-dos, folded under one Snoozed row (`work_dock_snoozed`).
        let snoozed: Vec<Value> = dock["snoozed"].as_array().cloned().unwrap_or_default();
        // Combined Recent drawer (recently handled asks/approvals/to-dos + finished work items),
        // falling back to answered + done for older chat cores.
        let mut recent: Vec<Value> = if let Some(list) = dock["recent"].as_array() {
            list.clone()
        } else {
            let mut merged = dock["answered"].as_array().cloned().unwrap_or_default();
            merged.extend(dock["done"].as_array().cloned().unwrap_or_default());
            merged
        };
        // Finished work items are the docked Work panel's Finished today.
        if beside_panel {
            recent.retain(|row| row["kind"] != "finished");
        }
        // The Live pages the user is waiting for (gx-chat-core `being_built`), `null` for none or
        // from a core before it.
        let mut being_built = dock["beingBuilt"].clone();
        // Its running tasks are the docked Work panel's In progress: only the coming Live pages
        // stay, and with none the section goes.
        if beside_panel && being_built.is_object() {
            let pages: Vec<Value> = being_built["panel"]["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|entry| entry["kind"] != "work")
                .cloned()
                .collect();
            if pages.is_empty() {
                being_built = Value::Null;
            } else {
                let count = pages.len();
                being_built["count"] = json!(count);
                being_built["countLabel"] = json!(format!(
                    "{count} {} in progress",
                    if count == 1 { "page" } else { "pages" }
                ));
                being_built["panel"]["entries"] = Value::Array(pages);
            }
        }
        // The pages that ask nothing, in their own section under the asks (inbox_statuses.rs),
        // `null` for none or from a core before it.
        let statuses = dock["statuses"].clone();
        let has_dock_content = !rows.is_empty()
            || statuses.is_object()
            || !snoozed.is_empty()
            || !recent.is_empty()
            || being_built.is_object()
            || dock["catchUp"].is_object();
        // Beside the docked Work panel a dock with nothing of its own left goes away: its bar's
        // counts are the panel's.
        if !has_dock_content && (!board.is_object() || beside_panel) {
            self.board.inbox_hold = None;
            return None;
        }
        // An ordinary session's bar stays away until it has an item (the user's "Nothing in
        // progress" bar is a coordinator's).
        if !has_dock_content && board["own"] == true && board["empty"] == true {
            self.board.inbox_hold = None;
            return None;
        }
        let s = p.scale;
        // The core's `hidden` (hideWorkDock) is the collapsed bar here; it opens by itself when a
        // row that was not there when it collapsed arrives. While an error banner sits above the
        // dock or a long text sits under it, fold to the header row until that is over or the user
        // expands it manually.
        let collapsible = has_dock_content;
        let hidden_in_core = self.effective_dock_hidden();
        let open = collapsible && !hidden_in_core && (!folded_for_room || self.board.dock_peeked);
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
            &rows,
            collapsible,
            open,
            hidden_in_core,
            folded_for_room,
            turned,
            beside_panel,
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
            .when_some(self.board.inbox_focus_handle.as_ref(), |surface, handle| {
                surface.track_focus(handle)
            })
            .child(header);
        if !open && motion.is_none() {
            // No list under the pointer: nothing to hold (inbox_hold.rs).
            self.board.inbox_hold = None;
        }
        if open || motion.is_some() {
            // While the pointer is over the list its rows hold their places, and the ones that
            // arrive wait behind the "N new" pill (inbox_hold.rs).
            // Beside the docked Work panel these leave out the rows it lists (inbox_hold.rs).
            let (rows, waiting_rows) = self.inbox_rows_shown();
            let (statuses, waiting_statuses) = self.inbox_statuses_shown(&statuses);
            let limit = dock_limit(dock);
            let hidden = rows.len().saturating_sub(limit);
            let all = hidden > 0 && self.expanded.contains(DOCK_ALL_ROWS);
            let most = (DOCK_MAX_HEIGHT * s).min(window_height * DOCK_WINDOW_SHARE);
            let queued = self.inbox_queue_growth();
            let kept = self.kept_inbox_height();
            // Another row fills the place of the one that was queued, so the list would stay as
            // tall and the taller queue would push it up: then what is kept is also the most.
            let list_height = match kept {
                Some(height) if queued > 0.0 => height.min(most - queued),
                _ => most - queued,
            };
            let list_frame = div()
                .id("work-dock-rows")
                .w_full()
                .min_w_0()
                .min_h_0()
                .max_h(px(list_height))
                .overflow_y_scroll()
                .track_scroll(&self.board.dock_scroll)
                .on_scroll({
                    let opened = self.board.dock_opened.clone();
                    move |_, _, _| opened.scrolled_by_hand()
                })
                .flex()
                .flex_col()
                .p(px(DOCK_LIST_PAD * s));
            let mut list = div().w_full().min_w_0().flex_shrink_0().flex().flex_col();
            // The Pings header over the asks (inbox_pings.rs), `null` from a core before it or
            // with no ping: then the rows sit straight under the Inbox bar, as before.
            let mut pings = if rows.is_empty() && beside_panel {
                Value::Null
            } else {
                dock["pings"].clone()
            };
            // Its bulk actions reach only the pings drawn here; Snooze all
            // and Dismiss all, which name none, go.
            if beside_panel && pings.is_object() {
                pings["snoozeAll"] = Value::Null;
                pings["dismissAll"] = Value::Null;
                let unread: Vec<Value> = rows
                    .iter()
                    .filter(|row| row["unread"] == true)
                    .map(|row| row["key"].clone())
                    .collect();
                if unread.is_empty() || !pings["markAllRead"].is_object() {
                    pings["markAllRead"] = Value::Null;
                } else {
                    pings["markAllRead"]["command"]["keys"] = Value::Array(unread);
                }
            }
            let pings_open = self.effective_dock_section_open("pings", pings["folded"] != true);
            let (pings_motion, pings_turn) = if pings.is_object() {
                self.dock_fold(super::inbox_pings::PINGS_MOTION, pings_open, cx)
            } else {
                (None, 0.0)
            };
            let pings_header = pings
                .is_object()
                .then(|| self.work_dock_pings_header(&pings, pings_open, pings_turn, p, cx));
            let pings_shown = !pings.is_object() || pings_open || pings_motion.is_some();
            let mut pings_body = div().w_full().min_w_0().flex().flex_col();
            // Folded and still, the rows are not built at all.
            let drawn = if pings_shown { limit } else { 0 };
            for (idx, row) in rows.iter().enumerate().take(drawn) {
                let focused = self.board.inbox_focus == Some(idx);
                pings_body = pings_body.child(self.dock_row_at(row, focused, p, cx));
            }
            // The rows past the first `limit` open and shut under "Show N more" (`dock_fold`).
            let (all_motion, _) = if hidden > 0 {
                self.dock_fold(DOCK_ALL_MOTION, all, cx)
            } else {
                (None, 0.0)
            };
            if pings_shown && hidden > 0 && (all || all_motion.is_some()) {
                let mut more = div().w_full().min_w_0().flex().flex_col();
                for (idx, row) in rows.iter().enumerate().skip(limit) {
                    let focused = self.board.inbox_focus == Some(idx);
                    more = more.child(self.dock_row_at(row, focused, p, cx));
                }
                pings_body = pings_body.child(self.disclosure_body_motion(
                    DOCK_ALL_MOTION,
                    all_motion,
                    0.0,
                    more.into_any_element(),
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
                                    ghostex_gx_chat_core::extras::work_cards::dock_more_label(
                                        &rows[limit.min(rows.len())..],
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.free_inbox_height();
                                    if !this.expanded.remove(DOCK_ALL_ROWS) {
                                        this.expanded.insert(DOCK_ALL_ROWS.to_string());
                                    }
                                    this.notify_composer(cx);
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
                    list = list.child(self.dock_sticky(parts, p));
                }
                (None, body) => list = list.children(body),
            }
            // Nothing left to answer or read: one All caught up line where the pings were
            // (gx-chat-core `inbox_fold::caught_up`, Q1941 A).
            let caught_up =
                rows.is_empty() && !statuses.is_object() && dock["caughtUp"].is_object();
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
            if statuses.is_object() {
                for parts in
                    self.work_dock_status_sections(&statuses, rows_above, &mut open_above, p, cx)
                {
                    list = list.child(self.dock_sticky(parts, p));
                }
            }
            let rows_above = rows_above || statuses.is_object();
            if being_built.is_object() {
                let parts =
                    self.work_dock_being_built(&being_built, rows_above, &mut open_above, p, cx);
                list = list.child(self.dock_sticky(parts, p));
            }
            let shown_above = rows_above || being_built.is_object();
            if !snoozed.is_empty() {
                let parts = self.work_dock_snoozed(&snoozed, shown_above, &mut open_above, p, cx);
                list = list.child(self.dock_sticky(parts, p));
            }
            if !recent.is_empty() {
                let above = shown_above || !snoozed.is_empty();
                let parts = self.work_dock_recent(&recent, above, &mut open_above, p, cx);
                list = list.child(self.dock_sticky(parts, p));
            }
            list = list.child(self.board.dock_opened.content_end(&self.board.dock_scroll));
            // What is kept is the height of what the list holds, so a low pane still cuts it.
            let kept = kept.map(|height| height.min(list_height) - 2.0 * DOCK_LIST_PAD * s);
            let list = list_frame
                .child(list.when_some(kept, |list, height| list.min_h(px(height.max(0.0)))));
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
                    this.hold_inbox(*hovered, cx);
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
                .children(self.inbox_new_pill(waiting_rows + waiting_statuses, p, cx));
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

    /// An Inbox section (its header first, then its rows) whose header sticks to the top of the
    /// Inbox's list while its rows scroll (sticky_section.rs), with no band fill of its own.
    fn dock_sticky(&self, mut parts: Vec<AnyElement>, p: &ChatAppearance) -> AnyElement {
        if parts.is_empty() {
            return div().into_any_element();
        }
        let s = p.scale;
        // CDXC:Coordinators 2026-12-10 DECISION: User: "make them like the items below them even
        // when expanded / we need to diffrentiate the headers anotehr way i think by just adding
        // the circle with the number of how many they have". A section header has no band fill of
        // its own (supersedes the blurred-art band of earlier today); its count badge sets it apart.
        let header = div()
            .relative()
            .min_w_0()
            .mx(px(-DOCK_LIST_PAD * s))
            .px(px(DOCK_LIST_PAD * s))
            .child(parts.remove(0))
            .into_any_element();
        super::sticky_section::sticky_section(
            header,
            parts,
            self.board.dock_scroll.clone(),
            px(DOCK_LIST_PAD * s),
        )
        .into_any_element()
    }

    /// The dock's Snoozed row under the others (Q4686 A): "Snoozed" and its count badge with a
    /// moon icon and chevron, folded until clicked; open, snoozed asks, forms, pages and to-dos
    /// follow with dimmer titles. With rows `above` it, the group's hairline runs along its top
    /// edge while the group is open or moving.
    fn work_dock_snoozed(
        &self,
        snoozed: &[Value],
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
            .rounded(px(8.0 * s))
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
                this.free_inbox_height();
                if !this.expanded.remove(DOCK_SNOOZED_ROWS) {
                    this.expanded.insert(DOCK_SNOOZED_ROWS.to_string());
                }
                this.notify_composer(cx);
            }));
        let mut out = vec![line.into_any_element()];
        if open || motion.is_some() {
            let mut body = div().w_full().min_w_0().flex().flex_col();
            for row in snoozed {
                body = body.child(self.dock_group_row(row, p, cx));
            }
            out.push(self.disclosure_body_motion(
                DOCK_SNOOZED_MOTION,
                motion,
                0.0,
                body.into_any_element(),
            ));
        }
        out
    }
}

/// How many pings show before "N more": the core's `limit`.
pub(in crate::app::native_chat) fn dock_limit(dock: &Value) -> usize {
    dock["limit"].as_u64().unwrap_or(4) as usize
}
