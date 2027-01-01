//! One card: its tags, chips, buttons and the drag to another group.

use super::*;

/// A card being dragged to another group, and the picture that follows the pointer.
#[derive(Clone)]
pub(crate) struct BoardCardDrag {
    pub(super) title: String,
    /// The core's `moveTo`, which the drop completes with the group.
    pub(super) move_to: Value,
    /// The group it is dragged from; dropping it back there does nothing.
    pub(super) from: String,
    pub(super) scale: f32,
}

impl gpui::Render for BoardCardDrag {
    /// The sidebar's dragged session row (`drag_ghost`), a default-width sidebar wide.
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let s = self.scale;
        crate::app::helpers::drag_ghost(
            self.title.clone(),
            None,
            Some(px(crate::app::consts::DEFAULT_SIDEBAR_WIDTH * s)),
            s,
        )
    }
}

/// How long a row's first × click waits for the second, as the links list's ×
/// (native_sidebar/links_list.rs) does.
pub(super) const REMOVE_ARMED_FOR: std::time::Duration = std::time::Duration::from_secs(3);

/// The rows or groups `value` holds under `list`.
pub(super) fn board_rows<'a>(value: &'a Value, list: &str) -> &'a [Value] {
    value[list].as_array().map_or(&[], Vec::as_slice)
}

/// One row of the board, by its place in the snapshot the view drew from.
///
/// CDXC:Coordinators 2026-12-28 WHY: the board, its groups and every row were copied for each picture of a scroll, which with 190 cards took far longer than drawing them.
pub(super) struct BoardRow {
    snapshot: std::sync::Arc<Value>,
    group: String,
    list: &'static str,
    at: usize,
}

impl BoardRow {
    pub(super) fn new(
        snapshot: &std::sync::Arc<Value>,
        group: &str,
        list: &'static str,
        at: usize,
    ) -> Self {
        Self {
            snapshot: snapshot.clone(),
            group: group.to_string(),
            list,
            at,
        }
    }

    fn row(&self) -> &Value {
        board_rows(&self.snapshot["coordinatorBoard"], "groups")
            .iter()
            .find(|group| group["id"] == self.group.as_str())
            .map_or(&Value::Null, |group| &group[self.list][self.at])
    }
}

impl NativeChatView {
    /// `board_card`, made only while it is in view when its height is known: a closed card.
    pub(super) fn board_card_in_view(
        &self,
        at: BoardRow,
        inner_width: f32,
        scroll: &ScrollHandle,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = at.row();
        // The card a pill asked for finds its own place, so it is made wherever it is.
        let asked_for = (self.board.focus.as_ref())
            .is_some_and(|focus| focus.group.is_none() && focus.key == text(row, "key"));
        if row["dock"].is_object() || row["expanded"] == true || asked_for {
            return self.board_card(row, inner_width, scroll, &at.group, p, cx);
        }
        let (view, scroll, p) = (cx.entity(), scroll.clone(), p.clone());
        crate::app::element::on_screen(px(CARD_HEIGHT * p.scale), move |_, cx| {
            view.update(cx, |view, cx| {
                view.board_card(at.row(), inner_width, &scroll, &at.group, &p, cx)
            })
        })
        .into_any_element()
    }

    /// One line of work as a card, the same docked and floating. Closed, it is two lines:
    /// its title (with the agent button that opens its thread, and Restore under Removed), then the
    /// work's chips (the user's tag first, then PR, issue, Linear ticket, branch, release) and how
    /// long ago it moved, which gives way to a ⋯ menu button while the card is hovered. Open, it
    /// shows the whole title, its latest line, every chip, and its Open and Mention buttons.
    ///
    /// CDXC:Coordinators 2026-11-05 DECISION:
    /// User, of the first board list: "so crowded man. no need to show first line or the name of the
    /// thread ... make this more focused on the branch/pr/issue/linear so i can click on those ... the
    /// sub thread from ghostex itself shouldnt appear when i click on these ones basically except if
    /// we add a button that shows agent icon then clicking just that should do it. i also wants cards
    /// around each one, and we must have same number of lines for all please ... font size needs to be
    /// same font size as chat too". Supersedes the rows with an id chip, tags and the report's first
    /// line, and the click that opened the thread.
    ///
    /// CDXC:Coordinators 2026-11-06 DECISION:
    /// User, on the card-actions page: a plain click opens the card in place, one at a time ("clicking
    /// on another one should open that one instead ok?"; the core's `toggle`); ⌥-click, the open
    /// card's Mention button and the menu's Mention in chat put it in the chat box (Q1451); the menu
    /// opens on a right-click and from the ⋯ that takes the age's place on hover (Q1454); a card
    /// changes group only by a drag ("we should move with drag drop not picking option in 'move'
    /// menu"), the same docked and floating (Q1457). Every closed card keeps its two lines;
    /// only the open one grows. Supersedes the 2026-11-05 click that put the card in the chat box.
    pub(super) fn board_card(
        &self,
        row: &Value,
        inner_width: f32,
        scroll: &ScrollHandle,
        group: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if row["dock"].is_object() {
            return self.board_dock_card(row, inner_width, scroll, group, p, cx);
        }
        let s = p.scale;
        let key = text(row, "key");
        let focus = self
            .board
            .focus
            .as_ref()
            .filter(|focus| focus.group.is_none() && focus.key == key);
        let expanded = row["expanded"] == true;
        let title = text(row, "title");
        let command = row["command"].clone();
        let toggle = row["toggle"].clone();
        let reference = text(row, "reference");
        let clickable = command.is_object() || toggle.is_object();
        let has_menu = !board_menu_entries(row).is_empty();
        let hover_group = gpui::SharedString::from(format!("chat-board-card-hover:{key}"));
        let age = text(row, "age");
        let age_width = age.chars().count() as f32 * CHIP_CHAR * 0.95 + 4.0;
        let tags = row["tags"].as_array().cloned().unwrap_or_default();
        let answers = row["answers"].as_array().cloned().unwrap_or_default();
        // A thread waiting on a relayed approval shows that card's buttons in place of its chips
        // (relayed_approval.rs; the user's Q1297).
        let relayed = Some(text(&row["openThread"], "sessionId"))
            .filter(|session| !session.is_empty())
            .or_else(|| {
                Some(text(&row["dock"]["open"], "sessionId")).filter(|session| !session.is_empty())
            })
            .and_then(|session| self.relayed_card_for_thread(&session));
        // Line 2 closed, or the chip block open: every chip when open (they wrap), else the chips
        // that fit and a "+N" for the rest.
        //
        // CDXC:Coordinators 2026-11-05 DECISION:
        // User: "make the time bottom right in the card (right aligned on 2nd line)".
        let (fitted, hidden) = if !answers.is_empty() || relayed.is_some() {
            (Vec::new(), 0)
        } else if expanded {
            (
                tags.iter()
                    .map(|tag| (tag.clone(), chip_width(tag).min(inner_width)))
                    .collect(),
                0,
            )
        } else {
            fit_chips(&tags, inner_width - age_width - CHIP_GAP)
        };
        let mut chips = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(CHIP_GAP * s))
            .when(expanded, |chips| chips.flex_wrap())
            .when(!expanded, |chips| chips.overflow_hidden());
        for (tag, width) in &fitted {
            chips = chips.child(self.board_tag(tag, *width, p, cx));
        }
        if hidden > 0 {
            let rest = tags[tags.len() - hidden..]
                .iter()
                .map(|tag| text(tag, "label"))
                .collect::<Vec<_>>()
                .join(", ");
            chips = chips.child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "chat-board-more-chips:{key}"
                    )))
                    .flex_shrink_0()
                    .h(px(22.0 * s))
                    .px(px(7.0 * s))
                    .flex()
                    .items_center()
                    .rounded(px(11.0 * s))
                    .border(px(s))
                    .border_color(p.foreground.opacity(0.1))
                    .text_size(px(CHIP_SIZE * s))
                    .text_color(p.card_muted)
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(rest.clone()).build(window, cx)
                    })
                    .child(format!("+{hidden}")),
            );
        }
        // An item that asks something shows its answers in place of links; a card with neither
        // shows the coordinator's note for it, and only a card with nothing at all says so (an open
        // card shows its line of work below the title instead).
        let note = text(row, "note");
        let landed_label = text(row, "landedLabel");
        let awaiting_rebuild = row["awaitingRebuild"] == true;
        if let Some(relayed) = &relayed {
            chips = chips.child(match self.notice_of_thread(&text(relayed, "sessionId")) {
                Some(notice) => self.board_notice_button(&key, notice, p, cx),
                None => self.board_relay_buttons(relayed, CHIP_SIZE, false, p, cx),
            });
        } else if !answers.is_empty() && !expanded {
            // A Work panel ask names the work it belongs to before its answers (gx-chat-core
            // work_panel.rs). Opened, its answers are the dock's buttons below (work_actions.rs).
            // Only where the answers keep their room: a narrow column shows them alone.
            let lead = text(row, "lead");
            if !lead.is_empty() && inner_width >= 260.0 {
                chips = chips.child(
                    // It gives way before the answers do.
                    div()
                        .flex_shrink(8.0)
                        .min_w(px(40.0 * s))
                        .truncate()
                        .text_size(px(CHIP_SIZE * s))
                        .text_color(p.card_muted)
                        .child(lead.clone()),
                );
            }
            // Beside a lead the answers keep their width; alone on a narrow card they give way.
            // Their room: the card's line less its age, and the lead's narrowest beside them.
            let room = inner_width
                - age_width
                - CHIP_GAP
                - if !lead.is_empty() && inner_width >= 260.0 {
                    40.0 + CHIP_GAP
                } else {
                    0.0
                };
            let answers_pill = self.board_answers(&key, &with_reply(row, &answers), room, p, cx);
            chips = if !lead.is_empty() && inner_width >= 260.0 {
                chips.child(div().flex_shrink_0().child(answers_pill))
            } else {
                chips.child(answers_pill)
            };
        } else if !landed_label.is_empty() && !expanded {
            // Q635 Option A: plain quiet landed line right under the title on finished cards
            // (e.g. "In your app after the next rebuild", "In your app · PR #1250").
            chips = div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .overflow_hidden()
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("chat-board-landed:{key}")))
                        .min_w_0()
                        .truncate()
                        .text_size(px(CHIP_SIZE * s))
                        .text_color(if awaiting_rebuild {
                            p.foreground.opacity(0.84)
                        } else {
                            p.card_muted
                        })
                        .child(landed_label.clone()),
                );
        } else if tags.is_empty() && !expanded {
            chips = chips.child(
                div()
                    .id(gpui::SharedString::from(format!("chat-board-note:{key}")))
                    .min_w_0()
                    .truncate()
                    .text_size(px(CHIP_SIZE * s))
                    .text_color(if note.is_empty() {
                        p.muted
                    } else {
                        p.card_muted
                    })
                    .child(if note.is_empty() {
                        "No links yet".to_string()
                    } else {
                        note.clone()
                    }),
            );
        }
        let open_thread = row["openThread"].clone();
        let agent_icon = text(row, "agentIcon");
        let agent_button = open_thread.is_object().then(|| {
            let open_thread = open_thread.clone();
            div()
                .id(gpui::SharedString::from(format!("chat-board-open:{key}")))
                .role(gpui::Role::Button)
                .aria_label(format!("Open the thread {title}"))
                .flex_shrink_0()
                .size(px(24.0 * s))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0 * s))
                .border(px(s))
                .border_color(p.foreground.opacity(0.1))
                .chat_cursor_pointer()
                .hover(|style| style.bg(p.foreground.opacity(0.08)))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("Open the thread").build(window, cx)
                })
                .child(
                    svg()
                        .path(format!("agent-icons/{agent_icon}.svg"))
                        .size(px(14.0 * s))
                        .text_color(p.foreground),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.invoke_board_jump(open_thread.clone(), cx);
                }))
                .into_any_element()
        });
        let age_slot = self.board_age_slot(row, &hover_group, p, cx);
        let mut card = div()
            .id(gpui::SharedString::from(format!("chat-board-card:{key}")))
            .group(hover_group.clone())
            .relative()
            .role(gpui::Role::Group)
            .aria_label(title.clone())
            .aria_expanded(expanded)
            .w_full()
            .flex_shrink_0()
            .when(!expanded, |card| {
                card.h(px(CARD_HEIGHT * s)).justify_center()
            })
            .when(expanded, |card| {
                card.min_h(px(CARD_HEIGHT * s)).py(px(10.0 * s))
            })
            .flex()
            .flex_col()
            .gap(px(6.0 * s))
            .px(px(CARD_PAD * s))
            .rounded(px(10.0 * s))
            .border(px(s))
            .border_color(p.foreground.opacity(if expanded { 0.14 } else { 0.08 }))
            .bg(p.foreground.opacity(if expanded { 0.055 } else { 0.035 }))
            .when(clickable, |this| this.chat_cursor_pointer())
            // Closed, the whole card lights up under the pointer; opened, only its title line,
            // the part that shuts it (work_cards/row.rs `dock_row_press`, CDXC:Coordinators 2026-11-12).
            .when(clickable && !expanded, |this| {
                this.hover(|style| style.bg(p.foreground.opacity(0.06)))
            })
            // The card a board pill asked to see: ringed, and its list scrolls to it.
            .when_some(focus, |this, focus| {
                this.border_color(p.accent)
                    .bg(p.accent.opacity(0.08))
                    .child(scroll_into_view(
                        scroll.clone(),
                        focus.tries.clone(),
                        0.0,
                        s,
                    ))
            })
            .child(
                div()
                    .id(gpui::SharedString::from(format!(
                        "chat-board-title-line:{key}"
                    )))
                    .min_h(px(24.0 * s))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * s))
                    .min_w_0()
                    // Opened, the title line reaches a little past the text, rounded inside the
                    // card, and lights up under the pointer.
                    .when(expanded && clickable, |line| {
                        line.mx(px(-6.0 * s))
                            .px(px(6.0 * s))
                            .my(px(-2.0 * s))
                            .py(px(2.0 * s))
                            .rounded(px(7.0 * s))
                            .hover(|style| style.bg(p.foreground.opacity(0.06)))
                    })
                    .child(
                        div()
                            .id(gpui::SharedString::from(format!("chat-board-title:{key}")))
                            .flex_1()
                            .min_w_0()
                            .when(!expanded, |title| title.truncate())
                            .text_size(px(TITLE_SIZE * s))
                            .text_color(p.foreground)
                            // No tooltip repeats the card's title and line: a click opens the
                            // card to its whole text.
                            //
                            // CDXC:Coordinators 2026-11-11 DECISION:
                            // User, of the large tooltip over a Work panel card: "dont show this
                            // tooltip since clicking expands it". The chips', buttons' and marks'
                            // own small tooltips stay.
                            // A work ask's title links its references (`#562`) as the dock does.
                            .map(|element| {
                                if row["titleRuns"].is_array() {
                                    element.child(self.ask_title(
                                        &key,
                                        &title,
                                        &row["titleRuns"],
                                        !expanded,
                                        p.foreground,
                                        TITLE_SIZE,
                                        TITLE_SIZE * 1.45,
                                        p,
                                        cx,
                                    ))
                                } else if !text(row, "count").is_empty()
                                    || !text(row, "answeredBy").is_empty()
                                {
                                    // Its count follows the page's draft while the card is drawn.
                                    if let Some(page_id) = key.strip_prefix("question:") {
                                        self.refresh_page_counts(page_id, cx);
                                    }
                                    let count_text = text(row, "count");
                                    let answered_by = text(row, "answeredBy");
                                    let open_page = row["open"].clone();
                                    let chip_key = key.clone();
                                    let answered_by_chip = (!answered_by.is_empty()).then(|| {
                                        let green: gpui::Hsla =
                                            gpui::rgb(if p.light { 0x168049 } else { 0x34d399 })
                                                .into();
                                        let has_open = open_page.is_object();
                                        div()
                                            .id(gpui::SharedString::from(format!(
                                                "board-row-answered-by:{chip_key}"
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
                                            .text_size(px(TITLE_SIZE * 0.84 * s))
                                            .line_height(px(16.0 * s))
                                            .font_weight(gpui::FontWeight::MEDIUM)
                                            .text_color(green)
                                            .whitespace_nowrap()
                                            .when(has_open, |chip| {
                                                chip.role(gpui::Role::Button)
                                                    .chat_cursor_pointer()
                                                    .hover(move |style| {
                                                        style
                                                            .bg(green.opacity(if p.light {
                                                                0.20
                                                            } else {
                                                                0.26
                                                            }))
                                                            .border_color(green.opacity(0.55))
                                                    })
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            cx.stop_propagation();
                                                            this.open_work_target(
                                                                open_page.clone(),
                                                                window,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .child(
                                                svg()
                                                    .path("titlebar/user.svg")
                                                    .size(px(11.0 * s))
                                                    .text_color(green),
                                            )
                                            .child(answered_by)
                                    });
                                    // A page's name, then how much it still asks (work_cards/
                                    // `page_count`); the name gives way first.
                                    element.child(
                                        div()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(6.0 * s))
                                            .child(div().min_w_0().truncate().child(title.clone()))
                                            .when(!count_text.is_empty(), |row_el| {
                                                row_el.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .whitespace_nowrap()
                                                        .text_color(p.card_muted)
                                                        .child(count_text),
                                                )
                                            })
                                            .children(answered_by_chip),
                                    )
                                } else {
                                    element.child(title.clone())
                                }
                            }),
                    )
                    .children(agent_button)
                    .children(self.board_restore_button(row, p, cx)),
            );
        if expanded {
            // Opened, only the title line opens and shuts the card (and drags it): a press under
            // it stops here, so the text takes it, a drag selects and Cmd+C copies (work_cards/
            // `dock_row`, CDXC:Coordinators 2026-11-12). A plain click there opens what the card
            // points to (gx-chat-core `go`, CDXC:Coordinators 2026-11-18); its buttons, links and
            // answers stop their own clicks.
            let go = row["go"].clone();
            let mut inner = div()
                .id(gpui::SharedString::from(format!(
                    "chat-board-card-body:{key}"
                )))
                .when(go.is_object(), |inner| {
                    inner.chat_cursor_pointer().on_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
                            if !super::row_click::acts_on_row(event, window, cx) {
                                return;
                            }
                            this.close_board_card_menu(cx);
                            this.open_work_target(go.clone(), window, cx);
                        },
                    ))
                })
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(6.0 * s))
                // The question card's space from the title to the text, and from the text to the
                // answers (work_cards/sizes.rs `OPENED_ROW_GAP`, with the card's own 6).
                .mt(px((super::work_cards::OPENED_ROW_GAP - 6.0) * s))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
            // Q635 Option A: show where a finished item landed right under its title when open.
            if !landed_label.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(12.5 * s))
                        .line_height(px(18.0 * s))
                        .font_weight(if awaiting_rebuild {
                            gpui::FontWeight::MEDIUM
                        } else {
                            gpui::FontWeight::NORMAL
                        })
                        .text_color(if awaiting_rebuild {
                            p.foreground.opacity(0.88)
                        } else {
                            p.card_muted
                        })
                        .child(landed_label.clone()),
                );
            }
            // A work ask's longer explanation under its short title, in the quieter colour, whole
            // (work_cards/row_parts.rs `ask_markdown`).
            let body = text(row, "body");
            if !body.is_empty() {
                inner = inner.child(self.ask_markdown(
                    &key,
                    &body,
                    row["realBody"].as_str(),
                    p.card_muted,
                    13.0,
                    19.0,
                    p,
                    cx,
                ));
            }
            // Its latest line (a thread's report or what it is on, an item's note), whole.
            // With item pills on its answers row, the line keeps only what they don't say.
            let line = if row["itemPills"]
                .as_array()
                .is_some_and(|pills| !pills.is_empty())
            {
                text(row, "openLine")
            } else {
                Some(text(row, "detail"))
                    .filter(|line| !line.is_empty())
                    .unwrap_or_else(|| note.clone())
            };
            if !line.is_empty() {
                inner = inner.child(
                    div()
                        .text_size(px(13.0 * s))
                        .line_height(px(19.0 * s))
                        .text_color(p.card_muted)
                        .child(line),
                );
            }
            // Q636 Option A: expanded compact card shows the user's quoted request and per-ask
            // checklist rows (`line_through` scoped to the label text span, never the checkbox).
            if let Some(req_rows) = row["requests"]["rows"]
                .as_array()
                .filter(|rows| !rows.is_empty())
            {
                let first_text = text(&req_rows[0], "text");
                if !first_text.is_empty() {
                    let req_age = text(&req_rows[0], "at");
                    let meta = if req_age.len() >= 10 {
                        format!("You asked \u{b7} {}", &req_age[..10])
                    } else {
                        "You asked".to_string()
                    };
                    inner = inner.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .px(px(10.0 * s))
                            .py(px(7.0 * s))
                            .rounded_r(px(6.0 * s))
                            .border_l(px(2.0 * s))
                            .border_color(p.foreground.opacity(0.18))
                            .bg(p.foreground.opacity(0.03))
                            .flex()
                            .flex_col()
                            .gap(px(2.0 * s))
                            .child(
                                div()
                                    .text_size(px(11.0 * s))
                                    .text_color(p.muted)
                                    .child(meta),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5 * s))
                                    .line_height(px(17.5 * s))
                                    .text_color(p.foreground.opacity(0.88))
                                    .child(if req_rows[0]["pieces"].is_array() {
                                        self.request_words(
                                            &format!("{key}-asked"),
                                            &quoted(&req_rows[0]["pieces"]),
                                            12.5,
                                            false,
                                            p,
                                            cx,
                                        )
                                    } else {
                                        format!("\"{first_text}\"").into_any_element()
                                    }),
                            ),
                    );
                }
                let mut checklist = div().w_full().min_w_0().flex().flex_col().gap(px(4.0 * s));
                for (index, req) in req_rows.iter().enumerate() {
                    let done = req["done"] == true;
                    let label = text(req, "text");
                    checklist = checklist.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_start()
                            .gap(px(7.0 * s))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .mt(px(2.0 * s))
                                    .size(px(13.0 * s))
                                    .rounded(px(3.5 * s))
                                    .border(px(s))
                                    .border_color(p.foreground.opacity(if done {
                                        0.28
                                    } else {
                                        0.2
                                    }))
                                    .bg(p.foreground.opacity(if done { 0.1 } else { 0.0 }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0 * s))
                                    .text_color(p.foreground.opacity(0.85))
                                    .child(if done { "\u{2713}" } else { "" }),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.0 * s))
                                    .line_height(px(17.0 * s))
                                    .text_color(if done {
                                        p.muted
                                    } else {
                                        p.foreground.opacity(0.88)
                                    })
                                    .map(|el| {
                                        if req["pieces"].is_array() {
                                            el.child(self.request_words(
                                                &format!("{key}-ask-{index}"),
                                                &req["pieces"],
                                                12.0,
                                                done,
                                                p,
                                                cx,
                                            ))
                                        } else {
                                            el.when(done, |el| el.line_through()).child(label)
                                        }
                                    }),
                            ),
                    );
                }
                inner = inner.child(checklist);
            }
            // Q638 Option A: expanded parent item lists direct child items indented under a thin
            // vertical rule, each with its own status dot and short status/landed label.
            if let Some(child_rows) = row["children"]["rows"]
                .as_array()
                .filter(|rows| !rows.is_empty())
            {
                let mut children_el = div()
                    .w_full()
                    .min_w_0()
                    .ml(px(5.0 * s))
                    .pl(px(10.0 * s))
                    .py(px(2.0 * s))
                    .border_l(px(s))
                    .border_color(p.foreground.opacity(0.14))
                    .flex()
                    .flex_col()
                    .gap(px(5.0 * s));
                for child in child_rows {
                    let child_status = text(child, "status");
                    let group_id = match child_status.as_str() {
                        "needs" => "needs",
                        "blocked" => "blocked",
                        "moving" => "moving",
                        "idle" => "idle",
                        "waiting" => "hold",
                        "finished" => "done",
                        _ => "later",
                    };
                    let (_, dot_rgb) = group_look(group_id);
                    let dot_color: gpui::Hsla = dot_rgb.map_or(p.muted, |color| rgb(color).into());
                    children_el = children_el.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(7.0 * s))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .size(px(6.0 * s))
                                    .rounded_full()
                                    .bg(dot_color),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.0 * s))
                                    .text_color(p.foreground.opacity(0.9))
                                    .child(text(child, "title")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(11.0 * s))
                                    .text_color(p.card_muted)
                                    .child(text(child, "statusLabel")),
                            ),
                    );
                }
                inner = inner.child(children_el);
            }
            inner = inner.child(div().flex().min_w_0().child(chips));
            inner = inner.child(
                div()
                    .mt(px((super::work_cards::OPENED_ROW_GAP - 6.0) * s))
                    .child(self.board_card_buttons(row, age_slot, p, cx)),
            );
            card = card.child(inner);
        } else {
            card = card.child(
                div()
                    .h(px(22.0 * s))
                    .flex()
                    .items_center()
                    .gap(px(CHIP_GAP * s))
                    .min_w_0()
                    .child(chips)
                    .child(age_slot),
            );
        }
        let move_to = row["moveTo"].clone();
        let menu_key = key.clone();
        card.children(self.board_remove_badge(row, &hover_group, p, cx))
            .children(self.board_card_menu(row, p, cx))
            .when(clickable, |this| {
                let key = key.clone();
                this.on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    this.close_board_card_menu(cx);
                    if event.modifiers().alt && !reference.is_empty() {
                        this.insert_board_reference(&reference, cx);
                    } else if toggle.is_object() {
                        this.board.focus = this.board.focus.take().filter(|focus| focus.key != key);
                        this.invoke(toggle.clone(), cx);
                    } else {
                        this.invoke_board_jump(command.clone(), cx);
                    }
                }))
            })
            .when(has_menu, |this| {
                this.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_board_card_menu(&menu_key, event.position, window, cx);
                    }),
                )
            })
            .when(move_to.is_object(), |this| {
                let drag = BoardCardDrag {
                    title: title.clone(),
                    move_to,
                    from: group.to_string(),
                    scale: s,
                };
                this.on_drag(drag, |drag, _, _, cx| {
                    gpui::AppContext::new(cx, |_| drag.clone())
                })
            })
            .into_any_element()
    }

    /// A card's age, and over it while the card (`hover_group`) is hovered, the ⋯ that opens the
    /// card's menu.
    fn board_age_slot(
        &self,
        row: &Value,
        hover_group: &gpui::SharedString,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let s = p.scale;
        let key = text(row, "key");
        let has_menu = !board_menu_entries(row).is_empty();
        div()
            .relative()
            .flex_shrink_0()
            .min_w(px(24.0 * s))
            .h(px(22.0 * s))
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .text_size(px(CHIP_SIZE * s))
                    .text_color(p.muted)
                    .when(has_menu, |age| {
                        age.group_hover(hover_group.clone(), |style| style.opacity(0.0))
                    })
                    .child(text(row, "age")),
            )
            .when(has_menu, |slot| {
                slot.child(
                    self.board_menu_button(&key, p, cx)
                        .absolute()
                        .top_0()
                        .right(px(-2.0 * s))
                        .opacity(0.0)
                        .group_hover(hover_group.clone(), |style| style.opacity(1.0)),
                )
            })
    }

    /// A Needs you card: its dock row (`BoardRow::dock`, gx-chat-core), drawn by the dock row's
    /// own code wrapped over as many lines as it needs (work_cards/row.rs `dock_row_look`), in the
    /// card's glass. A click opens what it points to (`go`); the card keeps its age with the ⋯
    /// menu, its right-click menu, its drag and its × badge. A thread waiting on a relayed
    /// approval shows that approval's buttons in the answers' place.
    ///
    /// CDXC:Coordinators 2026-11-19 DECISION:
    /// User, of three ways to mark a Needs you card's type (Q4174): "more similar to the ones in
    /// the dock pls but multi line, what ur showing is too different". Supersedes, for Needs you,
    /// the two-line card that opened in place (2026-11-06) and its opened body's click
    /// (2026-11-18): the dock's rows open their target on a click too.
    /// Enriches a board row's dock payload with any relayed approval card's command block and
    /// reason note, shared by both `board_dock_card` rendering and `coordinator_board_menu_height`.
    pub(super) fn enrich_board_dock(&self, row: &Value) -> (Value, Option<Value>) {
        let relayed = Some(text(&row["openThread"], "sessionId"))
            .filter(|session| !session.is_empty())
            .or_else(|| {
                Some(text(&row["dock"]["open"], "sessionId")).filter(|session| !session.is_empty())
            })
            .and_then(|session| self.relayed_card_for_thread(&session));
        // What the thread waits on is one plain line here too, answered on its floating card
        // (CDXC:Inbox 2026-12-26 on `plain_notice`). What follows is for a row without a notice.
        if let Some(notice) = self.notice_of_card(row) {
            let mut dock = row["dock"].clone();
            dock["notice"] = notice;
            let mut dock = Self::plain_notice(&dock).unwrap_or(dock);
            // The card has an Answer button, so no Details one.
            dock["details"] = json!(false);
            return (dock, None);
        }
        // A thread's approval is decided from what it would run: its whole command shows on the
        // card as the chat's own approval row draws it (work_cards/command.rs `dock_command_block`: its
        // first lines, "Show N more lines", a click copies it), with the agent's warning under the
        // title, not only in its buttons' tooltip (gx-chat-core `work_cards::details_fields`'
        // decision; the security review's finding 2 on the dock approval rows).
        let mut dock = row["dock"].clone();
        if let Some(relayed) = &relayed {
            // In plain words, the command and the path stand in that block.
            let folds = crate::app::native_chat::plain_step::folds(&relayed["step"]);
            if relayed["step"].is_object() {
                dock["step"] = relayed["step"].clone();
            }
            let code = text(relayed, "code");
            let code = code.trim_end().trim_start_matches('\n');
            if !code.trim().is_empty() && !folds {
                let more = relayed["codeMoreRows"].as_u64().unwrap_or(0);
                dock["command"] = json!(code);
                dock["commandLines"] = json!(true);
                dock["commandDisplay"] = relayed["codeDisplay"].clone();
                dock["commandPreview"] = json!(if more > 0 {
                    text(relayed, "codePreview")
                } else {
                    code.to_string()
                });
                dock["commandMore"] = json!(more);
                dock["commandCut"] = relayed["codeCut"].clone();
            }
            if !text(relayed, "path").trim().is_empty() && !folds {
                dock["path"] = relayed["path"].clone();
                dock["pathDisplay"] = relayed["pathDisplay"].clone();
                dock["commandLines"] = json!(true);
            }
            if relayed["reason"]["text"]
                .as_str()
                .is_some_and(|note| !note.trim().is_empty())
            {
                let mut note = relayed["reason"].clone();
                if relayed["reasonDisplay"].is_object() {
                    note["display"] = relayed["reasonDisplay"].clone();
                }
                dock["note"] = note;
            }
        }
        (dock, relayed)
    }

    /// The Inbox notice of what a Needs you card's thread waits on (`title`, `open`).
    fn notice_of_card(&self, row: &Value) -> Option<Value> {
        let session = [&row["openThread"], &row["dock"]["open"]]
            .into_iter()
            .map(|target| text(target, "sessionId"))
            .find(|session| !session.is_empty())?;
        let key = self.notice_of_thread(&session)?;
        self.snapshot["workDock"]["rows"]
            .as_array()?
            .iter()
            .find(|row| text(row, "key") == key)
            .map(|row| row["notice"].clone())
    }

    /// The Inbox row of the approval the thread `session` waits on, by its key.
    fn notice_of_thread(&self, session: &str) -> Option<String> {
        self.snapshot["workDock"]["rows"]
            .as_array()?
            .iter()
            .find(|row| {
                row["notice"]["open"].is_object()
                    && row["open"]["sessionId"].as_str() == Some(session)
            })
            .map(|row| text(row, "key"))
    }

    /// A card whose thread waits on an approval says so with one button: what is asked and its
    /// answers are on the floating card, as from the Inbox (CDXC:Inbox 2026-12-26 on
    /// `plain_notice`).
    fn board_notice_button(
        &self,
        key: &str,
        notice: String,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.dock_tone_button(
            gpui::SharedString::from(format!("chat-board-notice:{key}")),
            "Answer",
            None,
            super::super::tone_card::ToneButton::Secondary,
            None,
            false,
            p,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            cx.stop_propagation();
            this.open_dock_ask_modal_cx(&notice, cx);
        }))
        .into_any_element()
    }

    fn board_dock_card(
        &self,
        row: &Value,
        inner_width: f32,
        scroll: &ScrollHandle,
        group: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(row, "key");
        let title = text(row, "title");
        let focus = self
            .board
            .focus
            .as_ref()
            .filter(|focus| focus.group.is_none() && focus.key == key);
        let has_menu = !board_menu_entries(row).is_empty();
        let hover_group = gpui::SharedString::from(format!("chat-board-card-hover:{key}"));
        let (dock, relayed) = self.enrich_board_dock(row);
        let notice = self
            .notice_of_card(row)
            .map(|notice| notice["open"].clone());
        let go = notice
            .clone()
            .or_else(|| Some(row["go"].clone()))
            .filter(Value::is_object);
        // A page's count follows its draft while the card is drawn, as the dock's row's
        // does (work_cards/ `dock_row`).
        if row["dock"]["page"] == true {
            if let Some(page_id) = row["dock"]["pageId"].as_str() {
                self.refresh_page_counts(page_id, cx);
            }
        }
        let look = super::work_cards::DockRowLook {
            // The card's width less its border.
            width: Some(inner_width + 2.0 * CARD_PAD),
            wrap: true,
            scope: "board:",
            age: Some(
                self.board_age_slot(row, &hover_group, p, cx)
                    .into_any_element(),
            ),
            click: go,
            buttons: match &notice {
                Some(open) => Some(self.board_notice_button(&key, text(open, "key"), p, cx)),
                None => relayed
                    .as_ref()
                    .map(|relayed| self.board_relay_buttons(relayed, CHIP_SIZE, true, p, cx)),
            },
            reference: text(row, "reference"),
            focused: false,
            quiet: false,
        };
        let move_to = row["moveTo"].clone();
        let menu_key = key.clone();
        div()
            .id(gpui::SharedString::from(format!("chat-board-card:{key}")))
            .group(hover_group.clone())
            .relative()
            .role(gpui::Role::Group)
            .aria_label(title.clone())
            .w_full()
            .flex_shrink_0()
            .p(px(2.0 * s))
            .rounded(px(10.0 * s))
            .border(px(s))
            .border_color(p.foreground.opacity(0.08))
            .bg(p.foreground.opacity(0.035))
            .when_some(focus, |this, focus| {
                this.border_color(p.accent)
                    .bg(p.accent.opacity(0.08))
                    .child(scroll_into_view(
                        scroll.clone(),
                        focus.tries.clone(),
                        0.0,
                        s,
                    ))
            })
            .child(self.dock_row_look(&dock, look, p, cx))
            .children(self.board_remove_badge(row, &hover_group, p, cx))
            .children(self.board_card_menu(row, p, cx))
            .when(has_menu, |this| {
                this.on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                        cx.stop_propagation();
                        this.open_board_card_menu(&menu_key, event.position, window, cx);
                    }),
                )
            })
            .when(move_to.is_object(), |this| {
                let drag = BoardCardDrag {
                    title: title.clone(),
                    move_to,
                    from: group.to_string(),
                    scale: s,
                };
                this.on_drag(drag, |drag, _, _, cx| {
                    gpui::AppContext::new(cx, |_| drag.clone())
                })
            })
            .into_any_element()
    }

    /// The ⋯ that opens a card's menu where it was clicked.
    fn board_menu_button(
        &self,
        key: &str,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        let key = key.to_string();
        let anchor =
            std::rc::Rc::new(std::cell::Cell::new(gpui::Bounds::<gpui::Pixels>::default()));
        div()
            .id(gpui::SharedString::from(format!(
                "chat-board-menu-button:{key}"
            )))
            .role(gpui::Role::Button)
            .aria_label("More actions")
            .flex_shrink_0()
            .w(px(26.0 * s))
            .h(px(22.0 * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0 * s))
            .border(px(s))
            .border_color(p.foreground.opacity(0.1))
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.foreground.opacity(0.08)))
            .child(
                svg()
                    .path("titlebar/dots.svg")
                    .size(px(13.0 * s))
                    .text_color(p.card_muted),
            )
            .on_mouse_down(gpui::MouseButton::Left, {
                let key = key.clone();
                cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_board_card_menu(&key, event.position, window, cx);
                })
            })
            // A press from accessibility (VoiceOver, cua-driver), which `on_mouse_down` alone
            // never offers: the menu opens under the button.
            .on_a11y_action(gpui::AccessibleAction::Click, {
                let view = cx.entity().downgrade();
                let anchor = anchor.clone();
                move |_, window, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.toggle_board_card_menu(&key, anchor.get().bottom_left(), window, cx)
                    });
                }
            })
            .on_prepaint(move |bounds, _, _| anchor.set(bounds))
    }

    /// An open card's last line: Mention, then its age and ⋯. It has no Open button: the card's link
    /// chip already opens its link and its agent button its thread.
    ///
    /// CDXC:Coordinators 2026-11-06 DECISION:
    /// User, of an opened card showing the "#433" chip and an "Open issue #433" button under it: "I
    /// don't like the #433 pill AND the open issue 433 both being shown when card in board is
    /// expanded. pls make this better, we shouldn't show same button/info twice like this". Each
    /// thing shows once (ai/ui-rules.md "Show each thing once"): the chip is the link's open button and
    /// the agent button the thread's, so the opened card adds only Mention. Open stays in the card's
    /// menu, a surface of its own. Same on the phone. Supersedes the open card's Open button.
    fn board_card_buttons(
        &self,
        row: &Value,
        age_slot: gpui::Div,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let key = text(row, "key");
        let reference = text(row, "reference");
        // An opened card offers what the dock's opened row does, drawn by the same code
        // (work_actions.rs): its answers as the dock's filled buttons, then the actions every item
        // repeats as icon buttons (Reply, Open, Show in chat, Dismiss, Snooze, Mention).
        let answers: Vec<Value> = row["answers"].as_array().cloned().unwrap_or_default();
        let answers = with_reply(row, &answers);
        // Reply is a button among the answers when it shows there, not an icon below them.
        let mut actions = row["actions"].clone();
        if answers.iter().any(|answer| answer["reply"].is_object()) {
            actions["reply"] = Value::Null;
        }
        let icons = self.work_action_icons(&key, &actions, &reference, true, p, cx);
        let mut column = div().w_full().min_w_0().flex().flex_col().gap(px(6.0 * s));
        if !answers.is_empty() {
            // One line, never wrapped: past the card's width the answers fold into one dropdown
            // beside Reply, as on the dock's rows (work_cards/ `dock_row`), measured against
            // the line's width at its last paint.
            let (choices, replies): (Vec<Value>, Vec<Value>) = answers
                .iter()
                .cloned()
                .partition(|answer| !answer["reply"].is_object());
            let widths: Vec<f32> = choices
                .iter()
                .map(|answer| {
                    // A picked answer is its check alone (`work_actions::picked_tooltip`).
                    if super::work_actions::check_only(answer) {
                        return Self::tone_button_height();
                    }
                    super::work_cards::dock_button_width(
                        &text(answer, "label"),
                        false,
                        answer["recommended"] == true,
                        p,
                        cx,
                    ) + super::work_actions::answer_info_width(answer)
                })
                .collect();
            let reply_width: f32 = replies
                .iter()
                .map(|answer| {
                    super::work_cards::dock_button_width(&text(answer, "label"), true, false, p, cx)
                        + 6.0
                })
                .sum();
            let need = super::work_cards::buttons_width(&widths) + reply_width;
            let picked = answers.iter().any(|answer| answer["picked"] == true);
            // The item pills lead the answers, as on the dock's opened rows (work_cards/
            // `item_pill_elements`): the answers fold first, then the pills drop their ids, then
            // they become one "+N" pill.
            let pills: Vec<Value> = row["itemPills"].as_array().cloned().unwrap_or_default();
            let pill_room = super::work_cards::pill_widths(&pills, p, cx);
            let room = self.board.answer_rooms.borrow().get(&key).copied();
            let fold = !choices.is_empty()
                && !picked
                && room.is_some_and(|room| need + pill_room.0 > room);
            let choose_width = super::work_cards::dock_button_width(
                super::work_actions::CHOOSE_ANSWER,
                true,
                false,
                p,
                cx,
            );
            let used = if fold {
                choose_width + reply_width
            } else {
                need
            };
            let pill_fit = room.map_or(super::work_cards::PillFit::Full, |room| {
                super::work_cards::pill_fit(pill_room, room - used)
            });
            // The item pills at the left, the answers and Reply at the right edge (work_cards/
            // `dock_row`, CDXC:Coordinators 2026-11-12).
            let mut buttons = self.item_pill_elements(&key, &pills, pill_fit, p, cx);
            buttons.push(div().flex_1().min_w_0().into_any_element());
            if fold {
                buttons.push(self.answers_dropdown(&key, &choices, false, p, cx));
                buttons.extend(self.work_answer_buttons(
                    &format!("{key}:reply"),
                    &replies,
                    false,
                    p,
                    cx,
                ));
            } else {
                buttons.extend(self.work_answer_buttons(&key, &answers, false, p, cx));
            }
            let rooms = self.board.answer_rooms.clone();
            let room_key = key.clone();
            let chat = cx.weak_entity();
            column = column.child(
                div()
                    .relative()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .children(buttons)
                    .child(
                        gpui::canvas(
                            move |bounds, _, cx| {
                                let room = bounds.size.width.as_f32() / s;
                                let changed = rooms
                                    .borrow()
                                    .get(&room_key)
                                    .is_none_or(|was| (was - room).abs() > 0.5);
                                if changed {
                                    rooms.borrow_mut().insert(room_key.clone(), room);
                                    // The chat's render is cached: lay the card out again.
                                    let chat = chat.clone();
                                    cx.defer(move |cx| {
                                        let _ = chat.update(cx, |chat, cx| {
                                            chat.notify_board_dock(cx);
                                        });
                                    });
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            );
        }
        column
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0 * s))
                    .min_w_0()
                    .children(icons)
                    .child(div().flex_1())
                    .child(age_slot),
            )
            .into_any_element()
    }
}
