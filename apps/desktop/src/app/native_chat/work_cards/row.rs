//! One Inbox row.

use super::*;

impl NativeChatView {
    /// One dock row: its mark, its question on one line, its answers and Reply beside it (folded
    /// into one Choose an answer dropdown when they do not all fit), and its age with the ⋯ over it
    /// under the pointer. A click on it shows the whole ask in its modal (dock_ask_modal.rs); a
    /// Ghostex page's row opens the page.
    ///
    /// CDXC:Coordinators 2026-11-14 DECISION:
    /// User: "i want when i click on a thing like this one to open modal instead of expanding like
    /// accordion because accordion is annoying pls fix". A row never opens in place any more: its
    /// title, description, answers and actions are a modal over the chat. Supersedes the opened
    /// row card (2026-11-11 and 2026-11-12 decisions, now on the modal in dock_ask_modal.rs) and
    /// its scrolling into view past the dock's height cap.
    ///
    /// A row under the Snoozed or Recent header: a ping's row with a dimmer title
    /// (`DockRowLook::quiet`).
    pub(super) fn dock_group_row(
        &self,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.dock_row_in(row, false, true, p, cx)
    }

    pub(super) fn dock_row_at(
        &self,
        row: &Value,
        focused: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.dock_row_in(row, focused, false, p, cx)
    }

    fn dock_row_in(
        &self,
        row: &Value,
        focused: bool,
        quiet: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if text(row, "kind") == "computer" {
            return self.computer_row(row, focused, p, cx);
        }
        // Every notice is one plain line that opens its card over the app (`plain_notice`).
        let plain = Self::plain_notice(row);
        let row = plain.as_ref().unwrap_or(row);
        self.dock_row_look(
            row,
            DockRowLook {
                focused,
                quiet,
                ..DockRowLook::default()
            },
            p,
            cx,
        )
    }

    /// A notice's row (a secret request, an approval, a pairing, a held message) as the Inbox draws
    /// it: what is asked, and nothing to answer it with. `None` for every other row.
    ///
    /// CDXC:Inbox 2026-12-26 DECISION:
    /// User: "this kind of notice and ALL kinds of notices should NEVER appear INSIDE the inbox / they should appear as a item in the inbox top of pings / and if i click u show me this floating basically". A click, Enter, the blocked chip and the bell's notice open the floating card (gx-chat-core extras/inbox_catch_up/solo.rs), which has every answer. Supersedes an approval's command and buttons on its row (2026-11-20), a waiting thread's (2026-12-05, Q479) and the secret request's card on top of the pings (2026-12-25).
    /// SEE-ALSO: packages/gx-chat-core/src/extras/notice_rows.rs.
    pub(in crate::app::native_chat) fn plain_notice(row: &Value) -> Option<Value> {
        let title = row["notice"]["title"].as_str()?;
        let mut plain = row.clone();
        plain["title"] = json!(title);
        plain["details"] = json!(true);
        plain["needs"] = json!(true);
        for field in [
            "titleDisplay",
            "titleRuns",
            "open",
            "note",
            "path",
            "command",
            "commandLines",
            "autopilot",
            "reply",
            "error",
            "preview",
        ] {
            plain[field] = Value::Null;
        }
        plain["buttons"] = json!([]);
        Some(plain)
    }

    /// A dock row drawn as `look` says: in the dock (one line), or as a Work panel Needs you card
    /// (coordinator_board/card.rs `board_dock_card`): the same mark, title, answers and Open, with the
    /// title wrapping over as many lines as it needs and the answers on the line under it.
    pub(in crate::app::native_chat) fn dock_row_look(
        &self,
        row: &Value,
        look: DockRowLook,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(row, "key");
        let wrap = look.wrap;
        let in_dock = look.age.is_none();
        let (pad_l, pad_r) = dock_row_pads(in_dock);
        // A Ghostex page's row never opens to a second line: a click opens the page, and its other
        // actions are the ⋯ menu that takes the age's place under the pointer (`row_menu`).
        //
        // CDXC:Coordinators 2026-11-11 DECISION:
        // User: "for pages that need me, lets show 3 dots on hover (appears in place of the time
        // basically) where i can click to see show in chat/dismiss/snooze. don't make it expand
        // on click since it's useless when it expands".
        // A form's or thread-wait row opens its target at once, as a page's opens the page: no
        // empty intermediate modal (gx-chat-core `details_fields`, Q4477). The Inbox bar's
        // blocked chip opens a row the same way (inbox_blocked.rs).
        let opens_directly = super::inbox_blocked::dock_row_opens_directly(row);
        let (icon, color) = dock_row_mark(row, p);
        // An answered approval's row says so quietly for its few seconds (gx-chat-core
        // extras/dock_approvals.rs).
        let settled = row["settled"] == true;
        let body = if settled {
            p.card_muted
        } else {
            p.strengthened(p.prose)
        };
        let busy = row["busy"] == true;
        // CDXC:ScreenshotMode 2026-12-16 WHY: Inbox and Needs you rows show agent-written titles;
        // Broadcast mode masks them, and a title the mask changed is drawn plain, without its
        // marked runs, whose places no longer line up (in app/screenshot_mode.rs).
        let raw_title = text(row, "title");
        let shown_title = crate::app::screenshot_mode::mask_for_screen(&raw_title);
        let title_masked = matches!(shown_title, std::borrow::Cow::Owned(_));
        let title: &str = &shown_title;
        let age = text(row, "age");
        // The answers, the look every place shares (work_actions.rs); a row with none shows what
        // it asks for in their place (Open or Reply).
        let answers: Vec<Value> = row["buttons"].as_array().cloned().unwrap_or_default();
        // CDXC:Coordinators 2026-11-24 DECISION (ask-details-page, Layout C + "Details"):
        // Show a quiet neutral "Details" button beside the answer buttons to open the full floating panel. Live pages and forms (`row["open"]`)
        // still use their direct icon action when they have no inline answers.
        //
        // CDXC:Coordinators 2026-11-25 DECISION:
        // User's "please only show the title line for all these work items in inbox" removed the
        // Inbox row's second line, which was the only place a short detail (`details` false,
        // gx-chat-core `details_fields`) showed. So an Inbox row (`look.age` is `None`) with any
        // detail (`hasDetail`) gets Details too, its answers staying beside it. A Work panel
        // Needs you card still draws that short detail as its preview line, so it keeps its
        // buttons.
        let has_details_button = (row["details"] == true
            || (look.age.is_none() && row["hasDetail"] == true))
            && !row["open"].is_object()
            && !settled
            && look.buttons.is_none();
        let action = if answers.is_empty() && row["needs"] == true && !has_details_button {
            dock_row_action(row)
        } else {
            None
        };
        // An ask with answers has Reply as its last answer (work_actions.rs `reply_answer`), and a
        // form or page has it after its Open: the words go to the agent tagged with the questions
        // it still asks (gx-chat-core `questionsReply`).
        //
        // CDXC:Coordinators 2026-11-12 DECISION:
        // User, of a form's row with only Open: "i can't reply to this or mention it :> pls fix".
        let reply_answer = ((!answers.is_empty()
            || has_details_button
            || matches!(action, Some("Open" | "Answer" | "Details")))
            && row["reply"].is_object())
        .then(|| Self::reply_answer(&row["reply"], &text(row, "replied"), busy));
        // What fits: the answers may take the first line while the question keeps half the row.
        let row_width = match look.width {
            Some(width) => width,
            None => dock_rows_width(self),
        } - pad_l
            - pad_r;
        // The age's slot, which the ⋯ takes under the pointer (`row_age_menu`): never narrower
        // than the ⋯, so the two swap without anything moving.
        let age_width = dock_text_width(&age, PROSE_SIZE, p, cx).max(dock_trail_slot()) + DOCK_GAP;
        // Wrapped, the answers have their own line under the title.
        let beside_room = if wrap {
            row_width - DOCK_LEAD
        } else {
            row_width - DOCK_LEAD - age_width - row_width / 2.0
        };
        // Open and Reply are icon buttons, as wide as they are tall.
        let icon_width = Self::tone_button_height();
        let widths: Vec<f32> = match &action {
            Some(_) => vec![icon_width],
            None => answers
                .iter()
                .map(|answer| {
                    // A picked answer is its check alone (`work_actions::picked_tooltip`).
                    if super::work_actions::check_only(answer) {
                        return icon_width;
                    }
                    dock_button_width(
                        &text(answer, "label"),
                        false,
                        answer["recommended"] == true,
                        p,
                        cx,
                    ) + super::work_actions::answer_info_width(answer)
                })
                .collect(),
        };
        // Reply always shows: it is the one answer that takes anything, so a row keeps it one
        // click away.
        let reply_width = reply_answer.as_ref().map_or(0.0, |_| icon_width + 6.0);
        // Details icon button beside the answers when the question has longer details.
        let details_width = if has_details_button {
            icon_width + 6.0
        } else {
            0.0
        };
        let reply_width = reply_width + details_width;
        let all_width = buttons_width(&widths) + reply_width;
        // The answers and Reply are one line, never wrapped: when they do not all fit beside the
        // title, the answers fold into one Choose an answer dropdown in their place. Measured, with
        // the dock's width at its last paint, so a resize decides again. Answers no wider than the
        // dropdown stay as they are: folding them would gain nothing.
        //
        // CDXC:Coordinators 2026-11-11 DECISION:
        // User, of an opened row whose Reply wrapped under four answers: "i dont like the choices
        // wrapping, please make them never wrap… should just show a dropdown". Supersedes the
        // closed row's "+N" chip.
        let choose_width =
            dock_button_width(super::work_actions::CHOOSE_ANSWER, true, false, p, cx);
        // An approval's answers never fold into a dropdown: they wrap onto more lines, each in the
        // agent's own words (gx-chat-core extras/dock_approvals.rs).
        let approval = row["commandLines"] == true;
        let fold = action.is_none()
            && !approval
            && !answers.is_empty()
            && buttons_width(&widths) > choose_width
            && all_width > beside_room;
        // Its buttons show while the pointer or the keyboard is on it, or its menu is open; at rest
        // its time stands in their place (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs).
        let rest_name = format!("dock:{}{key}", look.scope);
        let at_rest = in_dock
            && !look.focused
            && !busy
            && !settled
            && !self.row_pointed_at(&rest_name)
            && !self.row_menu_open(&key);
        let mut buttons: Vec<AnyElement> = Vec::new();
        buttons.extend(match &action {
            _ if look.buttons.is_some() => look.buttons.into_iter().collect::<Vec<_>>(),
            Some(_) => self
                .dock_row_icon_action(&key, row, p, cx)
                .into_iter()
                .collect(),
            None if fold => vec![self.answers_dropdown(&key, &answers, busy, p, cx)],
            None => self.work_answer_buttons(&key, &answers, busy, p, cx),
        });
        if has_details_button {
            buttons.push(self.dock_details_button(&key, p, cx));
        }
        // Reply is always the rightmost button, whatever stands before it (answers, Details),
        // so it never shifts between rows.
        //
        // CDXC:Coordinators 2026-11-20 DECISION:
        // User, of a thread to-do whose Jump to context sat right of Reply: "switch it so Reply is
        // always on the most right instead of shifting around".
        if let Some(answer) = &reply_answer {
            buttons.push(self.dock_reply_icon(&format!("{key}:reply"), answer, busy, p, cx));
        }
        // A page or form's answered/total ("0/1"), quiet, at the row's right end just before
        // its buttons and age.
        //
        // CDXC:Coordinators 2026-11-20 DECISION:
        // User, of "Title 0/1" in a dock row: the count goes on the right side of the row, not
        // after the title. Supersedes the 2026-11-11 placement after the page's name.
        if at_rest {
            buttons.clear();
        }
        let count = text(row, "count");
        let mut count = (opens_directly && !at_rest && !count.is_empty()).then(|| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(PROSE_SIZE * s))
                .line_height(px(PROSE_LINE_HEIGHT * s))
                .text_color(p.card_muted)
                .child(count.to_string())
        });
        let unread = in_dock && row["unread"] == true;
        let duplicates: Vec<Value> = if in_dock {
            row["duplicates"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let dupes_key = format!("dock-dupes:{key}");
        let dupes_open = !duplicates.is_empty() && self.expanded.contains(&dupes_key);
        let dupes_motion = format!("work-dock:dupes:{key}");
        let (dupes_frame, dupes_turn) = if duplicates.is_empty() {
            (None, 0.0)
        } else {
            self.dock_fold(&dupes_motion, dupes_open, cx)
        };
        let sources_chip = (!duplicates.is_empty()).then(|| {
            let sources_count = row["sourcesCount"]
                .as_u64()
                .unwrap_or((duplicates.len() + 1) as u64);
            let (toggle_key, own_key) = (dupes_key.clone(), key.clone());
            div()
                .id(gpui::SharedString::from(format!("dock-row-sources:{key}")))
                .role(gpui::Role::Button)
                .aria_expanded(dupes_open)
                .flex_shrink_0()
                .px(px(6.0 * s))
                .py(px(1.0 * s))
                .rounded_full()
                .border_1()
                .border_color(p.foreground.opacity(0.10))
                .bg(p.foreground.opacity(0.05))
                .flex()
                .items_center()
                .gap(px(3.0 * s))
                .text_size(px(PROSE_SIZE * 0.84 * s))
                .line_height(px(16.0 * s))
                .text_color(p.card_muted)
                .chat_cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.10))
                        .text_color(p.foreground)
                })
                .child(format!("{sources_count} sources"))
                .child(
                    super::disclosure_motion::turned_chevron(dupes_turn, false)
                        .size(px(10.0 * s))
                        .text_color(p.muted),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.note_dock_opening();
                    this.board.dock_lists.sources_opened.insert(own_key.clone());
                    if !this.expanded.remove(&toggle_key) {
                        this.expanded.insert(toggle_key.clone());
                    }
                    cx.notify();
                }))
        });
        let title_color = if look.quiet {
            p.card_muted.opacity(GROUP_ROW_TITLE_ALPHA)
        } else if settled {
            p.card_muted
        } else if in_dock {
            if unread { p.foreground } else { p.card_muted }
        } else {
            body
        };
        let answered_by = text(row, "answeredBy");
        let answered_by_chip = (!answered_by.is_empty()).then(|| {
            let green: gpui::Hsla = gpui::rgb(if p.light { 0x168049 } else { 0x34d399 }).into();
            let open_page = row["open"].clone();
            let has_open = open_page.is_object();
            div()
                .id(gpui::SharedString::from(format!(
                    "dock-row-answered-by:{key}"
                )))
                .flex_shrink_0()
                .px(px(7.0 * s))
                .py(px(1.5 * s))
                .rounded_full()
                .bg(green.opacity(if p.light { 0.12 } else { 0.16 }))
                .border_1()
                .border_color(green.opacity(0.32))
                .flex()
                .items_center()
                .gap(px(4.0 * s))
                .text_size(px(PROSE_SIZE * 0.84 * s))
                .line_height(px(16.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(green)
                .when(has_open, |chip| {
                    chip.role(gpui::Role::Button)
                        .chat_cursor_pointer()
                        .hover(move |style| {
                            style
                                .bg(green.opacity(if p.light { 0.20 } else { 0.26 }))
                                .border_color(green.opacity(0.55))
                        })
                        .tooltip(|window, cx| {
                            crate::app::screenshot_mode::tooltip(
                                "Open Live page to preview their answers",
                            )
                            .build(window, cx)
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.open_work_target(open_page.clone(), window, cx);
                        }))
                })
                .child(
                    svg()
                        .path("titlebar/user.svg")
                        .size(px(11.0 * s))
                        .text_color(green),
                )
                .child(answered_by)
        });
        let title_child = if !title_masked && super::approval_text::has_spans(&row["titleDisplay"])
        {
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(PROSE_SIZE * s))
                .line_height(px(PROSE_LINE_HEIGHT * s))
                .text_color(title_color)
                .when(!wrap, |row| row.truncate())
                .child(super::approval_text::render_inline(
                    &row["titleDisplay"],
                    &title,
                    p,
                ))
        } else {
            div().flex_1().min_w_0().child(self.ask_title_weighted(
                &key,
                &title,
                if title_masked {
                    &Value::Null
                } else {
                    &row["titleRuns"]
                },
                !wrap,
                FontWeight::NORMAL,
                title_color,
                PROSE_SIZE,
                PROSE_LINE_HEIGHT,
                p,
                cx,
            ))
        };
        let question = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(6.0 * s))
            .child(title_child)
            .children(answered_by_chip)
            .children(sources_chip)
            .into_any_element();
        let pink_dot: gpui::Hsla =
            gpui::rgb(crate::app::native_sidebar::status::QUESTION_COLOR).into();
        let mut head = div()
            .w_full()
            .min_w_0()
            .flex()
            .when(wrap, |head| head.items_start())
            .when(!wrap, |head| head.items_center())
            .gap(px(DOCK_GAP * s))
            .child(
                div()
                    .h(px(PROSE_LINE_HEIGHT * s))
                    .flex()
                    .items_center()
                    .flex_shrink_0()
                    .child(svg().path(icon).size(px(13.0 * s)).text_color(color)),
            )
            .child(question);
        // An approval Autopilot has a line on takes its buttons on that line's row, at the row's
        // bottom (`autopilot_card_line`), instead of beside its title or under its command.
        let autopilot_buttons = if look.click.is_none()
            && !opens_directly
            && !settled
            && Self::has_autopilot_line(&row["autopilot"])
        {
            std::mem::take(&mut buttons)
        } else {
            Vec::new()
        };
        // Wrapped, the answers and Open take the line under the title, after the mark's room.
        let mut under = None;
        let mut trail_buttons = None;
        if wrap && !buttons.is_empty() {
            under = Some(
                div()
                    .min_w_0()
                    .pl(px(DOCK_LEAD * s))
                    .pt(px(6.0 * s))
                    .flex()
                    .items_center()
                    .when(approval, |line| line.flex_wrap())
                    .gap(px(6.0 * s))
                    .children(buttons),
            );
        } else if !buttons.is_empty() || count.is_some() {
            trail_buttons = Some(
                div()
                    .flex_shrink_0()
                    // No taller than the title's line, so the row keeps its height.
                    .when(in_dock, |line| line.h(px(PROSE_LINE_HEIGHT * s)))
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .children(count.take().map(|count| count.mr(px(4.0 * s))))
                    .children(buttons),
            );
        }
        // Wrapped, the buttons are under the title: the count ends the title's line, before the age.
        if let Some(count) = count {
            head = head.child(count);
        }
        // The row's other actions (Show in chat, Dismiss, Snooze, Mention) are one ⋯ menu that
        // takes the age's place while the pointer is over the row.
        //
        // CDXC:Coordinators 2026-11-11 DECISION:
        // User, of the ⋯ at the right end of an opened row's answers: "please move this button to
        // be over the time in the card but only when i hover over the card (whether collapsed or
        // expanded)". The answers and Reply get its room.
        let hover = gpui::SharedString::from(format!("{}dock-row-hover:{key}", look.scope));
        let snoozed = row["unsnooze"].is_object();
        // A Work panel card keeps its own age, ⋯ and right-click menu (`look.age`).
        let age_menu = match look.age {
            Some(age) => age,
            None if at_rest => {
                let mark = crate::app::native_chat::rest_mark(row).filter(|_| !look.quiet);
                div()
                    .flex_shrink_0()
                    .h(px(PROSE_LINE_HEIGHT * s))
                    .flex()
                    .items_center()
                    .gap(px(DOCK_GAP * s))
                    .whitespace_nowrap()
                    .text_color(p.muted)
                    .children(mark.map(|words| {
                        let size = px(PROSE_SIZE * s);
                        crate::app::native_chat::mark_text(words, size, p.foreground)
                    }))
                    .child(
                        div()
                            .min_w(px(crate::app::native_chat::AGE_WIDTH * s))
                            .text_right()
                            .child(age.clone()),
                    )
                    .into_any_element()
            }
            None => self.row_age_menu(&key, &age, &hover, row, !snoozed, p, cx),
        };
        let right_row = row.clone();
        // CDXC:Snooze 2026-12-22 DECISION: User, of the Snoozed rows: "swap the placement of the
        // "back in xyz" text on the right with the buttons so the buttons are most right on the
        // item so they're always aligned with each other". A snoozed row (`unsnooze`) says when it
        // is back left of its buttons; other rows keep their age at the end.
        // SEE-ALSO: apps/mobile/app/src/chat/native/cards/WorkCards.tsx (the phone's rows).
        let line = if snoozed {
            // Its last button stands where the other rows' ⋯ does.
            head.child(age_menu)
                .children(trail_buttons.map(|buttons| buttons.mr(px(-dock_trail_out() * s))))
        } else {
            head.children(trail_buttons).child(age_menu)
        };
        // CDXC:Coordinators 2026-11-25 DECISION:
        // User, of Inbox rows above the composer drawing a second, dimmer preview line under the
        // title: "sir showing 2 lines here is NOT A THING. please only show the title line for all
        // these work items in inbox!!!!" Supersedes the 2026-11-20 and 2026-11-24 Inbox preview
        // line: Inbox rows (`in_dock`) show only the title line with their buttons and time, while
        // the full detail text stays reachable through Details / the row modal. Work panel Needs
        // you cards (`!in_dock`) keep their one-line preview under the title.
        let preview = text(row, "preview");
        let preview = (!in_dock && !preview.is_empty()).then(|| {
            div()
                .min_w_0()
                .pl(px(DOCK_LEAD * s))
                .truncate()
                .text_size(px(PROSE_SIZE * 0.93 * s))
                .text_color(p.card_muted)
                .child(crate::app::screenshot_mode::masked_string(preview))
        });
        // An approval's answers go under its command, so what they approve is read first.
        let after_command = if row["commandLines"] == true
            && (!text(row, "command").trim().is_empty() || !text(row, "path").trim().is_empty())
        {
            under.take()
        } else {
            None
        };
        // Why the agent flagged an approval ("Dangerous rm operation …"), on the row itself:
        // amber for a warning, quiet for a note (gx-chat-core extras/dock_approvals.rs).
        let note = text(&row["note"], "text");
        let note = (!note.is_empty()).then(|| {
            div()
                .min_w_0()
                .pl(px(DOCK_LEAD * s))
                .pt(px(2.0 * s))
                .whitespace_normal()
                .text_size(px(PROSE_SIZE * 0.93 * s))
                .text_color(if row["note"]["tone"] == "warning" {
                    gpui::Hsla::from(gpui::rgb(if p.light { 0xb45309 } else { 0xf5a524 }))
                } else {
                    p.card_muted
                })
                .child(super::approval_text::render_inline(
                    &row["note"]["display"],
                    &note,
                    p,
                ))
        });
        // Why an approval's answer did not land, under its title.
        let error = text(row, "error");
        let error = (!error.is_empty()).then(|| {
            div()
                .min_w_0()
                .pl(px(DOCK_LEAD * s))
                .pt(px(2.0 * s))
                .whitespace_normal()
                .text_size(px(PROSE_SIZE * 0.93 * s))
                .text_color(gpui::rgb(0xec5357))
                .child(error.to_string())
        });
        let line = if under.is_some() || preview.is_some() || error.is_some() || note.is_some() {
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .child(line)
                .children(preview)
                .children(note)
                .children(error)
                .children(under)
        } else {
            line
        };
        let press = Self::dock_row_press(&format!("{}{key}", look.scope), line, in_dock, p)
            // Named after its row, so accessibility clients (cua-driver, VoiceOver) can find it.
            .aria_label(text(row, "title"))
            .group(hover.clone())
            .when(look.focused, |press| {
                press
                    .bg(pink_dot.opacity(if p.light { 0.10 } else { 0.14 }))
                    .border_l_2()
                    .border_color(pink_dot)
                    // The line is part of the row, so its text stays where it is.
                    .pl(px(pad_l * s) - px(2.0))
            })
            .when(in_dock, |press| {
                press
                    .on_hover(Self::point_at_row(rest_name, cx))
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let rows = Self::row_menu(&right_row);
                            this.show_dock_row_menu(rows, event.position, window, cx);
                        }),
                    )
            });
        let dupe_subrows =
            ((dupes_open || dupes_frame.is_some()) && !duplicates.is_empty()).then(|| {
                let mut sub = div().w_full().pb(px(4.0 * s)).flex().flex_col();
                for (idx, dupe) in duplicates.iter().enumerate() {
                    let dupe_key = text(dupe, "key");
                    let (d_icon, d_color) = row_mark(dupe, p);
                    let source_label = text(dupe, "sourceLabel");
                    let label = if source_label.is_empty() {
                        text(dupe, "title")
                    } else {
                        source_label
                    };
                    let d_age = text(dupe, "age");
                    let d_open = dupe["open"].clone();
                    let d_modal = dupe_key.clone();
                    sub = sub.child(
                        div()
                            .id(gpui::SharedString::from(format!(
                                "dock-dupe-sub:{dupe_key}:{idx}"
                            )))
                            .role(gpui::Role::Button)
                            .w_full()
                            .min_w_0()
                            // The line down their left stands under the row's own mark.
                            .pl(px((pad_l + 14.0) * s))
                            .pr(px(pad_r * s))
                            .text_size(px(PROSE_SIZE * 0.92 * s))
                            .text_color(p.card_muted)
                            .chat_cursor_pointer()
                            .hover(|style| {
                                style
                                    .bg(p.foreground.opacity(0.04))
                                    .text_color(p.foreground)
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .pl(px(10.0 * s))
                                    .py(px(5.0 * s))
                                    .border_l_2()
                                    .border_color(p.foreground.opacity(0.10))
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0 * s))
                                    .child(
                                        svg()
                                            .path(d_icon)
                                            .flex_shrink_0()
                                            .size(px(12.0 * s))
                                            .text_color(d_color),
                                    )
                                    .child(div().flex_1().min_w_0().truncate().child(label))
                                    .when(!d_age.is_empty(), |el| {
                                        el.child(
                                            div().flex_shrink_0().text_color(p.muted).child(d_age),
                                        )
                                    }),
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if d_open.is_object() {
                                    this.open_work_target(d_open.clone(), window, cx);
                                } else if !d_modal.is_empty() {
                                    this.open_dock_ask_modal(&d_modal, window, cx);
                                }
                            })),
                    );
                }
                self.disclosure_body_motion(&dupes_motion, dupes_frame, 0.0, sub.into_any_element())
            });
        // A Work panel card opens what it points to (`BoardRow::go`); ⌥-click mentions it, as
        // every board card does. A drag of the card, or a drag that selects, opens nothing.
        if let Some(go) = look.click {
            let reference = look.reference.clone();
            return div()
                .w_full()
                .child(press.on_click(cx.listener(
                    move |this, event: &gpui::ClickEvent, window, cx| {
                        if !super::row_click::acts_on_row(event, window, cx) {
                            return;
                        }
                        this.close_board_card_menu(cx);
                        if event.modifiers().alt && !reference.is_empty() {
                            this.insert_board_reference(&reference, cx);
                        } else {
                            this.open_work_target(go.clone(), window, cx);
                        }
                    },
                )))
                .children(self.dock_row_command(&key, row, in_dock, p, cx))
                .children(after_command.map(|answers| {
                    answers
                        .pt_0()
                        .pl(px((pad_l + DOCK_LEAD) * s))
                        .pr(px(pad_r * s))
                        .pb(px(6.0 * s))
                }))
                .into_any_element();
        }
        if opens_directly {
            let page = row["open"].clone();
            if let Some(page_id) = row["pageId"].as_str() {
                self.refresh_page_counts(page_id, cx);
            }
            return div()
                .w_full()
                .child(press.on_click(cx.listener(move |this, _, window, cx| {
                    // Straight to the page (`open_work_target`, CDXC:Coordinators 2026-11-18).
                    this.open_work_target(page.clone(), window, cx);
                })))
                .children(dupe_subrows)
                .into_any_element();
        }
        if settled {
            return div()
                .w_full()
                .child(press)
                .children(dupe_subrows)
                .into_any_element();
        }
        let shown = key.clone();
        // Autopilot's line at the bottom of the approval it is looking at (`autopilot_cards.rs`).
        let autopilot = self
            .autopilot_card_line(&key, &row["autopilot"], autopilot_buttons, p, cx)
            .map(|line| {
                div()
                    .pl(px((pad_l + DOCK_LEAD) * s))
                    .pr(px(pad_r * s))
                    .pb(px(8.0 * s))
                    .child(line)
            });
        div()
            .w_full()
            .child(press.on_click(cx.listener(move |this, _, window, cx| {
                this.open_dock_ask_modal(&shown, window, cx);
            })))
            .children(self.dock_row_command(&key, row, in_dock, p, cx))
            .children(after_command.map(|answers| {
                answers
                    .pt_0()
                    .pl(px((pad_l + DOCK_LEAD) * s))
                    .pr(px(pad_r * s))
                    .pb(px(6.0 * s))
            }))
            .children(autopilot)
            .children(dupe_subrows)
            .into_any_element()
    }

    /// A dock row's clickable surface: its one line.
    pub(super) fn dock_row_press(
        key: &str,
        line: gpui::Div,
        in_dock: bool,
        p: &ChatAppearance,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        let (pad_l, pad_r) = dock_row_pads(in_dock);
        div()
            .id(gpui::SharedString::from(format!("dock-row-head:{key}")))
            .role(gpui::Role::Button)
            .w_full()
            .min_w_0()
            .pl(px(pad_l * s))
            .pr(px(pad_r * s))
            .py(px(6.0 * s))
            // A card's corners; the Inbox's rows fill it from side to side.
            .when(!in_dock, |press| press.rounded(px(8.0 * s)))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.04)))
            .child(line)
    }
}
