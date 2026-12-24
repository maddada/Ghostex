use super::disclosure_anchor::DisclosureScope;
use super::disclosure_body::{DisclosureRail, disclosure_body};
use super::row_details::RowRef;
use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use ghostex_gx_chat_core::TranscriptItem;
use gpui::StatefulInteractiveElement;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    Window, div, px, relative,
};
use serde_json::Value;

/// The space between the parts of one message row (its text, tools, cards and actions).
pub(super) const MESSAGE_PART_GAP: f32 = 8.0;

pub(crate) fn text(value: &Value, key: &str) -> String {
    value[key].as_str().unwrap_or_default().to_string()
}

/// `value[key]` as a slice, empty when it is not an array.
fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

impl NativeChatView {
    pub(super) fn is_expanded(&self, id: &str, default: bool) -> bool {
        self.expanded.contains(id) || default && !self.collapsed.contains(id)
    }

    /// Flip a row whose default comes from verbose mode, where closing it has to be recorded
    /// against that default. The chevron in the marker column, the heading beside it and the rail
    /// down the open body all land here, so whichever of them the reader pressed leaves the row in
    /// the same state.
    pub(super) fn toggle_marker_disclosure(
        &mut self,
        id: String,
        expanded: bool,
        row: Option<RowRef>,
        cx: &mut Context<Self>,
    ) {
        self.closing_rail.clear_key(&id);
        self.anchor_disclosure_toggle(&id, !expanded, row.map(DisclosureScope::Row));
        if expanded {
            self.expanded.remove(&id);
            self.collapsed.insert(id);
        } else {
            self.close_folds_inside(&id);
            self.collapsed.remove(&id);
            self.expanded.insert(id);
        }
        cx.notify();
    }

    /// Flip a row that defaults to closed, and remeasure the list its height changed.
    pub(super) fn toggle_disclosure(
        &mut self,
        id: &str,
        row: Option<RowRef>,
        cx: &mut Context<Self>,
    ) {
        self.anchor_disclosure_toggle(
            id,
            !self.expanded.contains(id),
            row.map(DisclosureScope::Row),
        );
        if self.expanded.contains(id) {
            self.expanded.remove(id);
        } else {
            self.close_folds_inside(id);
            self.expanded.insert(id.to_string());
        }
        cx.notify();
    }

    /// Fold `key` opens again: every fold drawn inside it while it was last open starts closed,
    /// with no motion of its own (gx-chat-core `transcript/fold_nesting.rs`, where the user's
    /// decision is). Done on opening rather than closing, so the closing body keeps its look while
    /// it eases shut.
    pub(super) fn close_folds_inside(&mut self, key: &str) {
        let inside = self.disclosure_motion.borrow_mut().nesting.close(key);
        for inner in inside {
            self.disclosure_motion.borrow_mut().forget_key(&inner);
            self.expanded.remove(&inner);
            self.collapsed.insert(inner);
        }
    }
    pub(crate) fn transcript_row(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // After the transcript's own rows: the messages just sent that the core has not drawn
        // yet (send_watch.rs).
        if index >= self.items.len() {
            return self.sent_row(index, index - self.items.len(), window, cx);
        }
        let items = self.items.clone();
        // Folds in one row do not hold the next row's (a Quiet View line's parts say so for theirs).
        self.disclosure_motion.borrow_mut().nesting.start_pass();
        // The running tool calls in the row draw their motion over it (row_motion.rs).
        self.row_motion.start_row(index);
        let row = self.transcript_item_row(&items, index, true, window, cx);
        self.disclosure_motion.borrow_mut().nesting.end_pass();
        self.row_motion.end_row();
        row
    }

    /// The column every transcript row sits in: the transcript's width (768px, or the Transcript
    /// width percentage), held while a panel slides (render.rs), ending with the row gap.
    pub(super) fn transcript_row_column(&self, p: &ChatAppearance) -> gpui::Div {
        let s = p.scale;
        let column = div()
            .w_full()
            .max_w(px(768.0 * s))
            .px(px(16.0 * s))
            .pb(px(p.row_gap() * s));
        self.with_transcript_width(column, p)
    }

    /// The transcript column's width on `column`: at most the Transcript width percentage of the
    /// window, and while a panel slides the text width the rows hold (render.rs). The rows, the
    /// lone ↓ pill (working_card.rs), the skeleton (transcript_reveal.rs) and, with Chat box
    /// matches transcript width, the chat box (composer.rs) all take it, so they line up.
    pub(super) fn with_transcript_width(&self, column: gpui::Div, p: &ChatAppearance) -> gpui::Div {
        column
            .when(p.transcript_width.is_some(), |this| {
                this.max_w(px(self.transcript_column_cap(p)))
            })
            .when_some(self.held_text_width, |this, width| {
                // Wider than the pane still is, it keeps its left edge in view instead of its
                // middle: this margin takes back what centring puts outside.
                let over = (width - self.bounds.get().size.width.as_f32()).max(0.0);
                this.flex_shrink_0()
                    .w(px(width))
                    .max_w(px(width))
                    .ml(px(over))
            })
    }

    /// The widest the transcript column gets: 768px, or the Transcript width percentage of the
    /// window. The column fills the pane up to it, so a side panel that opens takes the empty
    /// margins first and the text only narrows once none is left.
    ///
    /// CDXC:SessionChat 2026-11-09 DECISION:
    /// User: opening a sidebar shrank the chat's content while empty margins stayed on both sides. The percentage was a share of the chat pane, so every panel beside it narrowed the text; it is now a share of the window and only a maximum, like Auto's 768px, so the chosen width no longer changes when a panel opens. Approved by the maintainer on 2026-11-09.
    pub(super) fn transcript_column_cap(&self, p: &ChatAppearance) -> f32 {
        match p.transcript_width {
            Some(ratio) => self.window_width * ratio,
            None => 768.0 * p.scale,
        }
    }

    /// The transcript list's own width: the pane less the minimap's column and its mirror
    /// (minimap.rs).
    fn transcript_list_width(&self, pane: f32, p: &ChatAppearance) -> f32 {
        let gutter = self.minimap_gutter_in(px(pane), p);
        pane - 2.0 * gutter.map_or(0.0, |gutter| gutter.as_f32())
    }

    /// The width the rows' column takes when nothing holds it (render.rs): the list, capped at
    /// `transcript_column_cap`.
    pub(super) fn transcript_text_width(&self, pane: f32, p: &ChatAppearance) -> f32 {
        self.transcript_list_width(pane, p)
            .min(self.transcript_column_cap(p))
    }

    /// One row of a projected transcript. The subagent viewer renders its own item list
    /// through the same renderers; `main` is this session's own transcript, which is the
    /// only one the search tints and the only one a rewind may act on.
    pub(crate) fn transcript_item_row(
        &mut self,
        items: &[TranscriptItem],
        index: usize,
        main: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.in_subagent = !main;
        // The main list's length (`transcript_list_rows`).
        let rows = if main {
            self.transcript_list_rows()
        } else {
            items.len()
        };
        self.detail_rows.borrow_mut().start_row(main, index, rows);
        let item = &items[index];
        let mut p = if main {
            self.transcript_appearance.clone().unwrap_or_else(|| {
                ChatAppearance::current_with_glass(
                    &self.snapshot,
                    crate::app::helpers::window_glass_active_for(self.main_window),
                )
            })
        } else {
            ChatAppearance::current_with_glass(
                &self.snapshot,
                crate::app::helpers::window_glass_active_for(self.main_window),
            )
        };
        // CDXC:SessionChat 2026-09-09 DECISION:
        // User: subagent transcripts default to the same normal display as main chat, with verbose
        // and summarized modes off. React reached that by mounting its own list inside the dialog;
        // GPUI shares one renderer, so the child's rows drop both modes here.
        if !main {
            p.simple = false;
            p.work_open = false;
            p.collapse_page_cards = false;
        }
        let p = p;
        let s = p.scale;
        self.begin_row_find(index, main, &p);
        // Quiet View: the line, the rows under it and what stays in view after it (quiet_view.rs).
        let content = match main.then(|| self.quiet_row(index)).flatten() {
            Some(place) => match self.quiet_row_content(items, index, place, &p, window, cx) {
                Some(content) => content,
                None => {
                    self.detail_rows.borrow_mut().end_row();
                    self.row_find = None;
                    self.row_label_find = None;
                    return div().w_full().into_any_element();
                }
            },
            None => self.item_content(item, items.get(index + 1), main, &p, window, cx),
        };
        let bottom = main.then(|| self.quiet_row_bottom(index, &p)).flatten();
        self.detail_rows.borrow_mut().end_row();
        self.row_find = None;
        self.row_label_find = None;
        if self.disclosure_motion.borrow().running() {
            window.request_animation_frame();
        }
        let question_marker = main.then(|| self.question_row_marker(index)).flatten();
        div()
            .w_full()
            .flex()
            .justify_center()
            .children(question_marker)
            // The header is window chrome and does not zoom with the chat, so its height is unscaled.
            .when(index == 0, |this| {
                let header = if main && self.under_workarea_header {
                    crate::app::consts::WORKAREA_HEADER_HEIGHT
                } else {
                    0.0
                };
                this.pt(px(32.0 * s + header))
            })
            // A row on an opened quiet line's rail keeps the rail through the gap below it, and a
            // shut line sits close to its reply (quiet_view.rs).
            .child(match bottom {
                Some(bottom) => self.transcript_row_column(&p).pb(px(bottom)).child(content),
                None => self.transcript_row_column(&p).child(content),
            })
            .into_any_element()
    }

    /// One row's content as the full view draws it.
    pub(super) fn item_content(
        &mut self,
        item: &TranscriptItem,
        next: Option<&TranscriptItem>,
        _main: bool,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = p.clone();
        let s = p.scale;
        match item {
            TranscriptItem::Summary {
                id,
                user,
                final_message,
                earlier_replies,
                active,
                work_open,
                work,
                outcome,
                latest_reply,
                cards,
                read_images,
                earlier_label,
                work_lines,
            } => {
                let reply = final_message.as_deref().filter(|reply| reply.is_object());
                // A running turn's "Active work" fold starts open and has a key of its own, so
                // closing it holds for that turn without closing the reply fold that replaces it
                // (gx-chat-core `summary_mode_turns`).
                let key = if reply.is_some() {
                    format!("summary:{id}")
                } else {
                    format!("active-work:{id}")
                };
                let expanded = self.is_expanded(&key, *latest_reply || *work_open);
                let motion = self.disclosure_frame(&key, expanded, cx);
                self.in_summary_turn = true;
                // The gap between the turn's parts shrinks at Message spacing Compact (message_spacing.rs).
                let part_gap = p.inner_gap(8.0) * s;
                let mut row = div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(part_gap))
                    .child(self.message_row(user, &p, window, cx));
                for output in outcome {
                    row = row.child(self.message_row(output, &p, window, cx));
                }
                // The turn's pages and charts, and the questions still waiting on the reader,
                // drawn in full and never folded; the folds below leave them out (gx-chat-core
                // `summary_cards`, where the user's decision lives).
                let content: Vec<&str> = cards
                    .iter()
                    .filter_map(|card| card["id"].as_str())
                    .collect();
                for card in cards {
                    row = row.child(self.message_row(card, &p, window, cx));
                }
                let folded = |message: &&std::sync::Arc<serde_json::Value>| {
                    !message["id"]
                        .as_str()
                        .is_some_and(|id| content.contains(&id))
                };
                let earlier: Vec<&std::sync::Arc<serde_json::Value>> =
                    earlier_replies.iter().filter(folded).collect();
                // The newest reply, or a running turn's work, keeps the turn's earlier replies and
                // the reports between them behind one closed line ("2 earlier replies · 1 report",
                // gx-chat-core `turns::earlier_label`).
                let earlier_key = format!("summary-earlier:{id}");
                let earlier_line =
                    (!earlier_label.is_empty() && !earlier.is_empty()).then(|| {
                        let open = self.is_expanded(&earlier_key, false);
                        let frame = self.disclosure_frame(&earlier_key, open, cx);
                        let mut part = div().flex().flex_col().w_full().gap(px(part_gap)).child(
                            self.disclosure(
                                earlier_key.clone(),
                                earlier_label.clone().into(),
                                open,
                                None,
                                &p,
                                cx,
                            ),
                        );
                        if open || frame.is_some() {
                            let mut body = div().flex().flex_col().w_full().gap(px(part_gap));
                            for message in &earlier {
                                body = body.child(self.message_row(message, &p, window, cx));
                            }
                            part = part.child(self.disclosure_body_motion(
                                &earlier_key,
                                frame,
                                part_gap,
                                body.into_any_element(),
                            ));
                        }
                        part.into_any_element()
                    });
                let (earlier_line, earlier_in_fold) = match (earlier_line, reply.is_some()) {
                    // Above a running turn's "Active work".
                    (Some(line), false) => (Some(line), None),
                    (line, _) => (None, line),
                };
                let fold_rows: Vec<&std::sync::Arc<serde_json::Value>> = match reply {
                    Some(_) if earlier_in_fold.is_some() => {
                        final_message.iter().filter(folded).collect()
                    }
                    Some(_) => earlier
                        .iter()
                        .copied()
                        .chain(final_message.iter().filter(folded))
                        .collect(),
                    None => work.iter().filter(folded).collect(),
                };
                if let Some(line) = earlier_line {
                    row = row.child(line);
                }
                if (reply.is_some() || *active)
                    && (!fold_rows.is_empty() || earlier_in_fold.is_some())
                {
                    row = row.child(
                        self.disclosure(
                            key.clone(),
                            if reply.is_some() {
                                "Agent reply"
                            } else {
                                "Active work"
                            }
                            .into(),
                            expanded,
                            None,
                            &p,
                            cx,
                        ),
                    );
                    // The closed fold keeps the pictures its rows read in view (gx-chat-core
                    // `read_images.rs`).
                    if !expanded && motion.is_none() {
                        let pictures = serde_json::Value::Array(read_images.clone());
                        if let Some(strip) = self.read_picture_strip(
                            &format!("{key}:read"),
                            &pictures,
                            4.0,
                            p.background,
                            &p,
                            cx,
                        ) {
                            row = row.child(strip);
                        }
                    }
                    if expanded || motion.is_some() {
                        let mut body = div().flex().flex_col().w_full().gap(px(part_gap));
                        if let Some(line) = earlier_in_fold {
                            body = body.child(line);
                        }
                        if reply.is_some() || work_lines.is_empty() {
                            for message in fold_rows {
                                body = body.child(self.message_row(message, &p, window, cx));
                            }
                        } else {
                            // The running work as Quiet View draws it (gx-chat-core
                            // `quiet_view::summary_work_lines`): what the reader reads in full,
                            // each run of the rest as one counted line.
                            let mut at = 0;
                            while at < work.len() {
                                match work_lines.iter().find(|line| line.start == at) {
                                    Some(line) => {
                                        let end = line.end.clamp(at + 1, work.len());
                                        let rows: Vec<&std::sync::Arc<serde_json::Value>> =
                                            work[at..end].iter().filter(folded).collect();
                                        body = body.child(
                                            self.summary_quiet_run(line, &rows, &p, window, cx),
                                        );
                                        at = end;
                                    }
                                    None => {
                                        if folded(&&work[at]) {
                                            body = body
                                                .child(self.message_row(&work[at], &p, window, cx));
                                        }
                                        at += 1;
                                    }
                                }
                            }
                        }
                        row = row.child(self.disclosure_body_motion(
                            &key,
                            motion,
                            part_gap,
                            body.into_any_element(),
                        ));
                    }
                }
                self.in_summary_turn = false;
                // Work item cards stay out of the Summary view (gx-chat-core `summary_cards`).
                row.into_any_element()
            }
            TranscriptItem::CompletedWork { .. } => self.completed_work_row(item, &p, window, cx),
            TranscriptItem::GroupedWork { .. } => self.grouped_work_row(item, &p, window, cx),
            TranscriptItem::Message { message } => {
                self.message_item_row(message, next, &p, window, cx)
            }
            // A kind this build does not know draws its `message`, as every unknown kind did.
            TranscriptItem::Unknown(row) => {
                let message = std::sync::Arc::new(row["message"].clone());
                self.message_item_row(&message, next, &p, window, cx)
            }
        }
    }

    /// A message row of the list, `next` the row below it.
    fn message_item_row(
        &mut self,
        message: &std::sync::Arc<Value>,
        next: Option<&TranscriptItem>,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A prompt drawn with its turn's rows still open below it; when the same turn comes
        // back folded, `disclosure_motion.rs` folds those rows away instead of swapping them.
        // Under Agent work Reduced or Quiet the finished turn is a `grouped-work` row that names
        // it among its turns, so the prompt is not live there either.
        if message["role"] == "user"
            && !next.is_some_and(|next| match next {
                TranscriptItem::CompletedWork { id, .. } => message["id"] == *id,
                TranscriptItem::GroupedWork { turns, .. } => {
                    turns.iter().any(|turn| message["id"] == turn.id)
                }
                _ => false,
            })
        {
            self.disclosure_motion
                .borrow_mut()
                .saw_live(&format!("work:{}", text(message, "id")));
        }
        self.message_row(message, p, window, cx)
    }

    /// The chevron a disclosure puts in the transcript's marker column, in place of the dot a plain
    /// row hangs its first line from. React drew the same glyph through `.ghostex-chat-marker-slot`
    /// inside its own button, so a heading made of the agent's own Markdown keeps its links and code
    /// controls clickable; the press stops here for the same reason the React button's did, because
    /// the heading around it is a trigger too and would toggle the row straight back.
    pub(super) fn disclosure_marker(
        &self,
        id: String,
        expanded: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .id(gpui::SharedString::from(id.clone()))
            .role(gpui::Role::Button)
            .aria_label(if expanded {
                "Hide tool calls for this message"
            } else {
                "Show tool calls for this message"
            })
            .w(px(16.0 * s))
            .ml(px(2.0 * s))
            .h(px(22.75 * s))
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0()
            .chat_cursor_pointer()
            .child(
                super::disclosure_motion::turned_chevron(self.fold_turn(&id, expanded, cx), true)
                    .size(px(14.0 * s))
                    .text_color(p.primary),
            )
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    this.toggle_marker_disclosure(id.clone(), expanded, row, cx);
                    cx.stop_propagation();
                })
            })
            .into_any_element()
    }

    pub(crate) fn disclosure(
        &self,
        id: String,
        label: String,
        expanded: bool,
        action: Option<Value>,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        div()
            .id(id.clone())
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .aria_expanded(expanded)
            .flex()
            .items_start()
            .w_full()
            .gap(px(6.0 * s))
            .rounded(px(4.0 * s))
            .text_color(p.primary)
            .chat_cursor_pointer()
            .hover(|style| style.bg(p.border.opacity(0.4)))
            .child(
                div()
                    .w(px(16.0 * s))
                    .ml(px(2.0 * s))
                    .h(px(22.75 * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink_0()
                    .child(
                        super::disclosure_motion::turned_chevron(
                            self.fold_turn(&id, expanded, cx),
                            true,
                        )
                        .size(px(14.0 * s))
                        .text_color(p.primary),
                    ),
            )
            .child(div().flex_1().min_w_0().child(self.find_label(&id, label)))
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    this.anchor_disclosure_toggle(&id, !expanded, row.map(DisclosureScope::Row));
                    if expanded {
                        this.expanded.remove(&id);
                        this.collapsed.insert(id.clone());
                    } else {
                        this.collapsed.remove(&id);
                        this.expanded.insert(id.clone());
                        if let Some(action) = &action {
                            this.invoke(action.clone(), cx);
                        }
                    }
                    cx.notify();
                })
            })
            .into_any_element()
    }

    /// A card's Markdown field (`rich_markdown_real`), with its real twin (`real<Field>`): Copy
    /// buttons copy the real text while Broadcast mode is on.
    pub(crate) fn markdown_real(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        self.rich_markdown_real(id, content, real, references, p, cx)
    }

    /// A message row; the agent's reply that just arrived fades in (reply_arrival.rs).
    pub(super) fn message_row(
        &mut self,
        message: &std::sync::Arc<Value>,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Under Quiet View an answers card is its own shut line, opening onto the card
        // (quiet_view.rs).
        if !self.in_subagent
            && let Some(card) = message["id"].as_str().and_then(|id| self.quiet_answers(id))
        {
            let open = self.is_expanded(&card.key, card.open);
            let frame = self.disclosure_frame(&card.key, open, cx);
            let line = self.quiet_answers_line(&card, open, p, cx);
            if !open && frame.is_none() {
                return line;
            }
            // Opens and shuts with the chat's fold motion (disclosure_motion.rs).
            let card_row = self.message_row_drawn(message, p, window, cx);
            let gap = 4.0 * p.scale;
            return div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(gap))
                .child(line)
                .child(self.disclosure_body_motion(&card.key, frame, gap, card_row))
                .into_any_element();
        }
        let row = self.message_row_drawn(message, p, window, cx);
        // Words selected inside a prompt of the user's own keep Save as Boost (selection_bar.rs);
        // another agent's message, answers to a form and a shell command's output are not theirs.
        let row = if message["role"] == "user"
            && !message["interAgentMessage"].is_object()
            && !message["pageAnswers"].is_object()
            && message["shellCommand"] != true
        {
            self.own_prompt_row(text(message, "id"), row, cx)
        } else {
            row
        };
        // A selection made inside this message maps back to its real text (selection_bar.rs).
        let row = self.selection_scope_row(message, row, cx);
        // A right press inside a prompt or a final reply opens its ⋯ menu (transcript_menu.rs);
        // the menu rows and quote text are computed lazily on right-click rather than per scroll frame.
        let row = if self.has_message_menu(message) {
            let id = text(message, "id");
            let message_ref = std::sync::Arc::clone(message);
            div()
                .w_full()
                .min_w_0()
                .on_mouse_down(
                    gpui::MouseButton::Right,
                    cx.listener(move |chat, event: &gpui::MouseDownEvent, window, cx| {
                        chat.message_secondary_press(&id, &message_ref, event, window, cx)
                    }),
                )
                .child(row)
                .into_any_element()
        } else {
            row
        };
        let row = match message["id"].as_str() {
            Some(id) if message["role"] == "assistant" => self.reply_arrival_row(id, row, window),
            _ => row,
        };
        // A coordinator's work item cards sit under the reply of the turn that changed them
        // (work_cards.rs); a summary-mode turn draws them under the whole turn instead.
        if self.in_summary_turn || self.in_subagent || message["role"] != "assistant" {
            return row;
        }
        let mut cards = self.work_cards_under(&text(message, "id"));
        // Under Quiet View the line after the reply holds its work item lines (quiet_view.rs).
        cards.retain(|card| !self.quiet_holds_card(card));
        match self.work_card_stack(&cards, None, p, cx) {
            Some(stack) => div()
                .flex()
                .flex_col()
                .w_full()
                .min_w_0()
                .gap(px(8.0 * p.scale))
                .child(row)
                .child(stack)
                .into_any_element(),
            None => row,
        }
    }

    fn message_row_drawn(
        &mut self,
        message: &std::sync::Arc<Value>,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = text(message, "id");
        let body = text(message, "text");
        let s = p.scale;
        let reply_focus = self.reply_focus(message, p.compact(), window, cx);
        let reply_focused = reply_focus.as_ref().is_some_and(|(_, focused)| *focused);
        // The whole text as the label: an assistive client or an e2e run reads a message in one node instead of walking its markdown blocks (native_sidebar and the terminal do the same).
        let a11y_label = format!("{} message: {}", text(message, "role"), a11y_excerpt(&body));
        let mut row = div()
            .id(format!("message:{id}"))
            .role(gpui::Role::Article)
            .aria_label(a11y_label)
            .group("native-chat-message")
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap(px(MESSAGE_PART_GAP * s))
            .when_some(reply_focus, |row, (focus, _)| {
                // Message spacing Compact: the reply or prompt is a tab stop, since its footer's
                // buttons exist only while they show (message_spacing.rs).
                if p.compact() {
                    super::message_spacing::focusable_reply(row.track_focus(&focus), p)
                } else {
                    row.track_focus(&focus).tab_stop(false)
                }
            });
        if message["role"] == "user" && message["interAgentMessage"].is_object() {
            return row
                .child(self.inter_agent_message_card(&id, message, p, cx))
                .into_any_element();
        }
        if message["role"] == "user" && message["pageAnswers"].is_object() {
            let extra = message["extraPageAnswers"].as_array();
            let has_extra = extra.is_some_and(|cards| !cards.is_empty());
            let under_quiet_answers = !self.in_subagent
                && message["id"]
                    .as_str()
                    .is_some_and(|id| self.quiet_answers(id).is_some());
            // Under Quiet View's own line a single card opens straight onto its rows
            // (`quiet_view.rs`); when one message holds several envelopes, keep each card's own
            // header visible and opened under Quiet View so the forms stay distinct.
            let body_only = under_quiet_answers && !has_extra;
            let default_open = under_quiet_answers && has_extra;
            let cards: Vec<&Value> = std::iter::once(&message["pageAnswers"])
                .chain(extra.into_iter().flatten())
                .filter(|card| card.is_object())
                .collect();
            let last = cards.len().saturating_sub(1);
            for (index, card) in cards.into_iter().enumerate() {
                let delivery = if index == last {
                    &message["startupDelivery"]
                } else {
                    &Value::Null
                };
                row = row.child(self.page_answers_card(
                    &id,
                    index,
                    card,
                    delivery,
                    body_only,
                    default_open,
                    p,
                    cx,
                ));
            }
            // The user's own words besides the answers follow as their ordinary message.
            if message["pageAnswers"]["withText"] != true {
                return row.into_any_element();
            }
        }
        if message["shellCommand"] == true {
            return row
                .child(self.shell_command_card(message, p, cx))
                .into_any_element();
        }
        if message["role"] == "user" && message["suppressed"].is_null() {
            // Show who sent each message: "You" above your message, on its side (sender_line.rs).
            row = row.children(self.you_sender_line(!p.left_aligned(), p));
            if p.left_aligned() {
                return self.left_user_message(row, message, body, reply_focused, p, cx);
            }
            // The prompt renders as markdown like the React bubble, which also makes it a selectable TextView; a plain string child cannot be selected.
            let mut bubble_appearance = p.clone();
            bubble_appearance.prose = p.strengthened(p.primary);
            bubble_appearance.code_text = p.primary;
            // The delivery indicator sits left of the bubble, level with its last line, so it never drifts away from a short prompt. It hangs off the bubble's own left edge (6px gap, the 1px border counted) because a flex row around the bubble measured a prompt with an inline picture at min-content, one word per line.
            // A message with pictures and no words draws only its pictures and icons (as the phone does).
            let secrets = self.secret_tiles(Some(message), p, cx);
            let page_change = self.page_change_chip(&id, message, p, cx);
            let has_body = secrets.is_some()
                || page_change.is_some()
                || !body.trim().is_empty()
                || self.attaching_pictures(&id) > 0;
            let indicator = self.delivery_indicator(message, p, cx);
            if !has_body {
                let failed_delivery = self.render_startup_delivery(message, false, p, cx);
                let thumbnails = self.user_image_thumbnails(message, p, cx);
                let actions = self.user_actions(message, reply_focused, p, cx);
                return row
                    .when_some(thumbnails, |this, images| this.child(images))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap(px(4.0 * s))
                            .children(indicator.map(|(icon, _)| icon))
                            .children(self.attaching_line(&id, true, p))
                            .children(self.held_notes_line(&id, message, true, p, cx))
                            .children(failed_delivery)
                            .children(actions),
                    )
                    .into_any_element();
            }
            let indicator = indicator.map(|(icon, slots)| {
                // Each 24px slot after the first adds its own width and the 2px gap between them.
                let offset = 31.0 + 26.0 * slots.saturating_sub(1) as f32;
                div()
                    .absolute()
                    .bottom(px(11.0 * s))
                    .left(px(-offset * s))
                    .child(icon)
            });
            let bubble = div()
                .relative()
                .max_w(relative(0.8))
                .min_w_0()
                .rounded(px(16.0 * s))
                .border(px(1.0 * s))
                .border_color(gpui::transparent_black())
                .p(px(12.0 * s))
                .bg(p.user_message)
                // A slash command reads as one, in the chat's monospace (gx-chat-core `is_slash_command_line`).
                .when(message["slashCommand"] == true, |bubble| {
                    bubble.font_family(super::fonts::CHAT_MONO)
                })
                .when_some(page_change, |bubble, chip| {
                    bubble.flex().flex_col().gap(px(5.0 * s)).child(chip)
                })
                .child(self.with_loading_pictures(
                    &id,
                    self.prompt_body(&id, message, body.clone(), &bubble_appearance, p, cx),
                    !body.trim().is_empty(),
                    p,
                ))
                .children(secrets)
                .children(indicator);
            let failed_delivery = self.render_startup_delivery(message, false, p, cx);
            // The prompt's own pictures sit above the bubble, where their author put them.
            let thumbnails = self.user_image_thumbnails(message, p, cx);
            let actions = self.user_actions(message, reply_focused, p, cx);
            // A send that did not go out says why under its own bubble, at the bubble's side and
            // within its width (`delivery_note`, startup_delivery.rs).
            return row
                .when_some(thumbnails, |this, images| this.child(images))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_end()
                        .gap(px(4.0 * s))
                        .child(bubble)
                        // "Image is being uploaded" while it waits for its picture.
                        .children(self.attaching_line(&id, true, p))
                        // "2 held notes went in with this message", which opens onto them.
                        .children(self.held_notes_line(&id, message, true, p, cx))
                        .children(failed_delivery)
                        .children(actions),
                )
                .into_any_element();
        }
        if message["sideQuestion"].is_object() {
            return row
                .child(self.side_question_row(&id, message, p, cx))
                .into_any_element();
        }
        if message["suppressed"].is_object() {
            return row
                .child(self.suppressed_row(&id, message, p, cx))
                .into_any_element();
        }
        if message["apiError"].is_object() {
            return row
                .child(self.api_error_row(&id, message, p, cx))
                .into_any_element();
        }
        if message["systemCard"].is_object() {
            return row
                .child(self.system_card(&id, message, p, cx))
                .into_any_element();
        }
        // A picture an agent shared renders as the picture, above the prose it came with.
        if let Some(images) = self.assistant_image_attachments(message, p, cx) {
            row = row.child(images);
        }
        // A reasoning headline owns the tools that followed it, so it renders them itself and the
        // run below must not render them a second time.
        let mut tools_rendered = false;
        // Whether the lead itself rendered as a one-line card (a running thought inside an opened
        // Quiet View Working line).
        let mut lead_is_card = false;
        let mut rail_thought = false;
        // Settings > Chat > Tool call cards: the calls and edits are one card after the text, which
        // owns none of them (`tool_card.rs`).
        let tool_card = message["toolCard"].is_object();
        if !body.is_empty() {
            let reasoning = message["role"] == "reasoning";
            // Inside a turn fold the text owns none of its calls: they follow it at the same
            // level (gx-chat-core `list_tools_in_work_fold`).
            let tools = message["toolsFlat"] != true
                && !tool_card
                && message["tools"]
                    .as_array()
                    .is_some_and(|tools| !tools.is_empty());
            // The running turn's thought is one closed line, and so is every thought in Simple
            // mode that owns no calls (gx-chat-core `transcript/thinking_card.rs`).
            let card = reasoning && (message["thinkingCard"].is_object() || (p.simple && !tools));
            if card {
                // A running thought folds the calls it made behind its line, as a reply's sentence
                // does (gx-chat-core `thinkingCard.calls`); any other card leaves them to the run
                // below. Inside an opened Working line it renders as a single-line card.
                lead_is_card =
                    ghostex_gx_chat_core::transcript::thinking_card::is_working_thought_card(
                        message,
                        self.quiet_working_here(),
                    );
                rail_thought = self.quiet_boxed_here();
                row = row.child(self.thinking_card(&id, message, body.clone(), p, cx));
                tools_rendered = message["thinkingCard"]["calls"].is_string();
            } else if reasoning && tools {
                let key = format!("reasoning:{id}");
                // A running summary turn's newest row opens its tools (gx-chat-core `summary_mode_turns`).
                let expanded = self.is_expanded(&key, p.work_open || message["toolsOpen"] == true);
                let motion = self.disclosure_frame(&key, expanded, cx);
                let thought = p.muted_thinking.then(|| p.thinking_lane());
                let thought = thought.as_ref().unwrap_or(p);
                row = row.child(self.disclosure(
                    key.clone(),
                    text(&message["reasoning"], "headline"),
                    expanded,
                    None,
                    thought,
                    cx,
                ));
                if expanded || motion.is_some() {
                    // React's ReasoningRow put the thought's tail and the tool run it owns in one
                    // expansion, so both hang off the rail the headline opened.
                    let mut detail_rows: Vec<AnyElement> = Vec::new();
                    let detail = text(&message["reasoning"], "body");
                    if !detail.is_empty() {
                        detail_rows.push(self.rich_markdown_real(
                            format!("reasoning-body:{id}"),
                            detail,
                            message["reasoning"]["realBody"].as_str(),
                            &message["markdownReferences"],
                            thought,
                            cx,
                        ));
                    }
                    detail_rows.extend(self.tool_rows(message, p, cx));
                    if !detail_rows.is_empty() {
                        let body = disclosure_body(
                            p,
                            DisclosureRail::Marker,
                            8.0,
                            key.clone(),
                            "Collapse thinking",
                            self.current_disclosure_row(),
                            detail_rows,
                            cx,
                        );
                        row = row.child(self.disclosure_body_motion(&key, motion, 8.0 * s, body));
                    }
                } else if let Some(pictures) = self.read_picture_strip(
                    &format!("{key}:read"),
                    &message["readImages"],
                    super::read_pictures::FOLDED_CALLS_INSET,
                    p.background,
                    p,
                    cx,
                ) {
                    // The closed headline keeps the pictures its calls read in view
                    // (gx-chat-core `read_images.rs`).
                    row = row.child(pictures);
                }
                tools_rendered = true;
            } else if reasoning {
                row = row.child(self.thinking_row(
                    &id,
                    body.clone(),
                    message["realText"].as_str(),
                    &message["markdownReferences"],
                    p,
                    cx,
                ));
            } else {
                // React's AgentToolsDisclosure: an agent's own words are the heading its tool calls
                // hang from, so the marker column carries a chevron instead of the reply dot and
                // the rows below sit on that disclosure's rail
                // (CDXC:SessionChat 2026-09-13 DECISION in React's rows.tsx, now in git history).
                let key = format!("tools:{id}");
                let expanded =
                    tools && self.is_expanded(&key, p.work_open || message["toolsOpen"] == true);
                let motion = self.disclosure_frame(&key, expanded, cx);
                let flush = self.is_flush_reply(message);
                let reply = p.reply_lane();
                let words = self.rich_markdown_projected(
                    format!("body:{id}"),
                    body.clone(),
                    message["realText"].as_str(),
                    &message["markdownReferences"],
                    reply.as_ref().unwrap_or(p),
                    cx,
                );
                // Agent replies in a bubble: a turn's final reply wears one (agent_reply_bubble.rs).
                let final_reply = message["role"] == "assistant" && self.is_final_reply(message);
                let words = if p.agent_bubble() && final_reply {
                    p.agent_reply_bubble(words)
                } else {
                    words
                };
                // Show who sent each message: the agent's name and model above a final reply,
                // bubble or not (sender_line.rs).
                let words = match final_reply.then(|| self.reply_sender_line(p)).flatten() {
                    Some(sender) => div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0 * s))
                        .min_w_0()
                        .child(sender)
                        .child(words)
                        .into_any_element(),
                    None => words,
                };
                let prose = div().min_w_0().flex_1().child(words);
                let heading = div()
                    .flex()
                    .items_start()
                    .gap(px(6.0 * s))
                    .when(!flush, |heading| {
                        heading.child(if tools {
                            self.disclosure_marker(key.clone(), expanded, p, cx)
                        } else {
                            self.reply_marker(p)
                        })
                    })
                    .child(prose);
                // The whole heading is the trigger, not just the chevron: React's
                // `.ghostex-chat-agent-tools-heading` carried the toggle and the hover fill, and a
                // one-line commentary with a chevron beside it is read as a line to click. The
                // controls the Markdown carries (links, file pills, fence and table actions,
                // pictures) stop the press themselves, and `acts_on_row` keeps a press that
                // selected text from counting as a click on the row.
                row = row.child(if tools {
                    let toggle_key = key.clone();
                    let disclosure_row = self.current_disclosure_row();
                    heading
                        .id(gpui::SharedString::from(format!("tools-heading:{id}")))
                        .rounded(px(4.0 * s))
                        .pr(px(5.0 * s))
                        .chat_cursor_pointer()
                        .hover(|style| style.bg(p.foreground.opacity(0.05)))
                        .on_click(cx.listener(move |this, event, window, cx| {
                            if super::row_click::acts_on_row(event, window, cx) {
                                this.toggle_marker_disclosure(
                                    toggle_key.clone(),
                                    expanded,
                                    disclosure_row,
                                    cx,
                                );
                            }
                        }))
                        .into_any_element()
                } else {
                    heading.into_any_element()
                });
                if tools {
                    if expanded || motion.is_some() {
                        let work = self.tool_rows(message, p, cx);
                        if !work.is_empty() {
                            let body = disclosure_body(
                                p,
                                DisclosureRail::Marker,
                                8.0,
                                key.clone(),
                                "Collapse tool calls",
                                self.current_disclosure_row(),
                                work,
                                cx,
                            );
                            row =
                                row.child(self.disclosure_body_motion(&key, motion, 8.0 * s, body));
                        }
                    } else if let Some(pictures) = self.read_picture_strip(
                        &format!("{key}:read"),
                        &message["readImages"],
                        super::read_pictures::FOLDED_CALLS_INSET,
                        p.background,
                        p,
                        cx,
                    ) {
                        // The sentence's closed calls keep the pictures they read in view
                        // (gx-chat-core `read_images.rs`).
                        row = row.child(pictures);
                    }
                    tools_rendered = true;
                }
            }
        }
        // Whether the part last added is a one-line card: two cards in a row are a row gap apart
        // (`SINGLE_LINE_CARD.gap_above`), whichever kinds they are.
        let mut card_above = lead_is_card;
        if p.quiet_style() && !tools_rendered && !tool_card {
            // Agent work Reduced or Quiet: the edit line comes right after the work line,
            // with no gap between them (quiet_work.rs). The quiet style's lines are never cards.
            let mut tools = self.tool_rows(message, p, cx);
            let after_line = !tools.is_empty();
            // Message spacing Compact: the first line sits closer to the text above it
            // (message_spacing.rs); an opened line's steps keep their rail's spacing.
            let lift = if body.is_empty() || self.quiet_steps {
                0.0
            } else {
                p.quiet_line_lift()
            };
            let lifted =
                |element: AnyElement| div().mt(px(-lift * s)).child(element).into_any_element();
            if lift > 0.0 && after_line {
                let first = tools.remove(0);
                tools.insert(0, lifted(first));
            }
            row = row.children(tools);
            for (index, card) in self
                .file_change_cards(message, p, cx)
                .into_iter()
                .enumerate()
            {
                row = row.child(if index == 0 && after_line {
                    div()
                        .mt(px(-MESSAGE_PART_GAP * s))
                        .child(card)
                        .into_any_element()
                } else if index == 0 && lift > 0.0 {
                    lifted(card)
                } else {
                    card
                });
            }
        } else {
            let mut cards: Vec<AnyElement> = Vec::new();
            if !tool_card {
                for card in self.file_change_cards(message, p, cx) {
                    cards.push(card);
                    card_above = true;
                }
            }
            if !tools_rendered {
                let tools = self.tool_rows(message, p, cx);
                if !tools.is_empty() {
                    // With Settings > Chat > Tool call cards on, the calls are one card
                    // (`tool_card.rs`); otherwise they are plain rows.
                    // Inside an opened Quiet View line the plain rows are a card too (tool_run.rs).
                    card_above = tool_card || self.quiet_boxed_here();
                }
                cards.extend(tools);
            }
            // On an opened Quiet View line the edited files card and the calls' card sit the
            // rail's gap apart (`card_stack_gap`), as every other card there, not the message's
            // part gap (the 2026-12-05 decision on `RAIL_ROW_GAP`).
            // Flat calls can share the Thought's message. Match the gap they get
            // as a separate row on this rail instead of adding the prose gap.
            if self.quiet_boxed_here() && (cards.len() > 1 || (rail_thought && !cards.is_empty())) {
                row = row.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .min_w_0()
                        .gap(px(self.card_stack_gap(p) * s))
                        .when(rail_thought, |stack| {
                            stack.mt(px((self.card_stack_gap(p) - MESSAGE_PART_GAP) * s))
                        })
                        .children(cards),
                );
            } else {
                row = row.children(cards);
            }
        }
        // The rows' own 8px part gap is already there; a card under a card adds the rest.
        // On an opened Quiet View line's rail that is the rail's gap (`card_stack_gap`).
        let stack_gap = self.card_stack_gap(p);
        let card_gap = |card_above: bool| {
            px((if card_above {
                stack_gap
            } else {
                MESSAGE_PART_GAP
            } - MESSAGE_PART_GAP)
                * s)
        };
        // Inside a turn's work fold the raw tool pairs stay plain rows and the cards are hoisted
        // onto the turn instead, so an answer is never rendered twice (the core's questions/hoisting.rs).
        if !self.in_work_fold
            && let Some(cards) = self.question_exchange_cards(
                &format!("message:{id}"),
                list(message, "questions"),
                p,
                cx,
            )
        {
            row = row.child(div().mt(card_gap(card_above)).child(cards));
            card_above = true;
        }
        if !self.in_work_fold
            && let Some(cards) = self.sent_agent_message_cards(list(message, "sentMessages"), p, cx)
        {
            row = row.child(div().mt(card_gap(card_above)).child(cards));
            card_above = true;
        }
        if !self.in_work_fold
            && let Some(cards) = self.gbot_cards(list(message, "gbotCards"), p, cx)
        {
            row = row.child(div().mt(card_gap(card_above)).child(cards));
            card_above = true;
        }
        if !self.in_work_fold
            && let Some(cards) = self.workflow_cards(list(message, "workflows"), p, cx)
        {
            row = row.child(div().mt(card_gap(card_above)).child(cards));
            card_above = true;
        }
        if !self.in_work_fold
            && let Some(cards) = self.plan_cards(list(message, "plans"), p, cx)
        {
            row = row.child(div().mt(card_gap(card_above)).child(cards));
        }
        if self.has_reply_actions(message) {
            // Agent work Quiet: the reply that carries the work button opens its steps right
            // under its hover row (hidden_work.rs).
            let work = self.take_hidden_work(&id);
            row = row.children(self.reply_actions(message, reply_focused, work.as_ref(), p, cx));
            if let Some(steps) = work.and_then(|work| work.steps) {
                row = row.child(steps);
            }
        }
        row.into_any_element()
    }

    /// A prompt's text in its bubble. A long one shows only its first lines (the core's
    /// `collapsedText`, `long_prompt.rs`) with Show more under them until the reader expands it,
    /// so the rest is never laid out unless it is read.
    pub(super) fn prompt_body(
        &self,
        id: &str,
        message: &Value,
        body: String,
        bubble: &ChatAppearance,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let collapsed = text(message, "collapsedText");
        if collapsed.is_empty() {
            return self.prompt_markdown_projected(
                format!("user:{id}"),
                body,
                message["realText"].as_str(),
                &message["markdownReferences"],
                bubble,
                cx,
            );
        }
        let key = format!("prompt:{id}");
        let expanded = self.expanded.contains(&key);
        let prose = if expanded {
            self.prompt_markdown_projected(
                format!("user:{id}"),
                body,
                message["realText"].as_str(),
                &message["markdownReferences"],
                bubble,
                cx,
            )
        } else {
            self.prompt_markdown_projected(
                format!("user-collapsed:{id}"),
                collapsed,
                message["realCollapsedText"].as_str(),
                &message["collapsedReferences"],
                bubble,
                cx,
            )
        };
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .gap(px(8.0 * p.scale))
            .child(prose)
            .child(self.show_more_toggle(format!("prompt-toggle:{id}"), key, expanded, p, cx))
            .into_any_element()
    }

    /// Quiet page chip inside a user bubble sent via Live page "Ask for changes…"
    /// (`pageChange`, gx-chat-core `transcript/page_change.rs`). Names the page quietly above the
    /// user's own words and opens the page on click.
    pub(super) fn page_change_chip(
        &self,
        id: &str,
        message: &Value,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let change = message.get("pageChange").filter(|v| v.is_object())?;
        let label = change["label"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| change["title"].as_str().filter(|s| !s.trim().is_empty()))?
            .to_string();
        let page_id = text(change, "pageId");
        let page = change["page"].clone();
        let page_url = text(&page, "url");
        let page_title = text(&page, "title");
        let page_file = page["file"].clone();
        let clickable = !page_url.is_empty() || !page_id.is_empty();
        let s = p.scale;
        let fill = p.foreground.opacity(if p.light { 0.05 } else { 0.08 });
        let hover_fill = p.foreground.opacity(if p.light { 0.09 } else { 0.14 });
        let chip = div()
            .id(format!("page-change-chip:{id}"))
            .flex()
            .items_center()
            .gap(px(5.0 * s))
            .max_w_full()
            .min_w_0()
            .self_start()
            .rounded(px(6.0 * s))
            .px(px(7.0 * s))
            .py(px(2.5 * s))
            .bg(fill)
            .text_size(px(12.0 * s))
            .line_height(px(16.0 * s))
            .text_color(p.muted)
            .when(clickable, |el| {
                el.role(gpui::Role::Button)
                    .chat_cursor_pointer()
                    .hover(move |style| style.bg(hover_fill).text_color(p.foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !page_url.is_empty() {
                            if super::visual_popup::FLOATING_PAGES {
                                cx.emit(super::state::NativeChatEvent::Host(serde_json::json!({
                                    "type": "open",
                                    "modal": "visualPage",
                                    "url": page_url,
                                    "title": page_title,
                                    "file": page_file,
                                })));
                            } else {
                                this.invoke(
                                    serde_json::json!({
                                        "type": "openMarkdownLink",
                                        "href": page_url,
                                        "external": false,
                                    }),
                                    cx,
                                );
                            }
                        } else if !page_id.is_empty() {
                            this.invoke(
                                serde_json::json!({ "type": "openResource", "id": page_id }),
                                cx,
                            );
                        }
                    }))
            })
            .child(
                gpui::svg()
                    .path("titlebar/file-text.svg")
                    .flex_shrink_0()
                    .size(px(12.0 * s))
                    .text_color(p.muted),
            )
            .child(div().min_w_0().truncate().child(label));
        Some(chip.into_any_element())
    }

    /// "2 held notes went in with this message" under a prompt that carried messages other
    /// sessions sent with `ghostex agents send --with-next` (the core's `heldNotes`, CDXC:SessionChat
    /// 2026-11-20 in gx-chat-core `session/appended_notes.rs`). It opens onto each note: who sent
    /// it and its words. `right`: the bubble sits at the right, so the line does too.
    pub(super) fn held_notes_line(
        &self,
        id: &str,
        message: &Value,
        right: bool,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let held = &message["heldNotes"];
        let label = held["label"].as_str()?.to_string();
        let notes = held["notes"].as_array()?;
        let s = p.scale;
        let key = format!("held-notes:{id}");
        let expanded = self.expanded.contains(&key);
        let toggle_key = key.clone();
        let head = div()
            .id(format!("held-notes-toggle:{id}"))
            .flex()
            .items_center()
            .gap(px(4.0 * s))
            .text_size(px(13.0 * s))
            .text_color(p.muted)
            .chat_cursor_pointer()
            .hover(|style| style.text_color(p.foreground))
            .child(
                super::disclosure_motion::turned_chevron(self.fold_turn(&key, expanded, cx), false)
                    .size(px(14.0 * s))
                    .text_color(p.muted),
            )
            .child(label)
            .on_click({
                let row = self.current_disclosure_row();
                cx.listener(move |this, _, _, cx| {
                    this.anchor_disclosure_toggle(
                        &toggle_key,
                        !expanded,
                        row.map(DisclosureScope::Row),
                    );
                    if expanded {
                        this.expanded.remove(&toggle_key);
                    } else {
                        this.expanded.insert(toggle_key.clone());
                    }
                    cx.notify();
                })
            });
        let column = div()
            .max_w(relative(0.8))
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0 * s))
            .when(right, |column| column.items_end())
            .child(head);
        if !expanded {
            return Some(column.into_any_element());
        }
        let bodies = notes.iter().enumerate().map(|(index, note)| {
            let from = note["from"].as_str().filter(|from| !from.trim().is_empty());
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0 * s))
                .children(from.map(|from| {
                    div()
                        .text_size(px(12.0 * s))
                        .text_color(p.muted)
                        .child(format!("From {from}"))
                }))
                .child(self.prompt_markdown(
                    format!("held-note:{id}:{index}"),
                    text(note, "body"),
                    note["realBody"].as_str(),
                    &Value::Null,
                    p,
                    cx,
                ))
        });
        Some(
            column
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(10.0 * s))
                        .border_l(px(2.0 * s))
                        .border_color(p.muted.opacity(0.42))
                        .pl(px(10.0 * s))
                        .children(bodies),
                )
                .into_any_element(),
        )
    }
}

/// The first part of a message for its accessibility label: long enough to identify and read the message, short enough that a frame's tree stays cheap to build and to send.
pub(super) fn a11y_excerpt(body: &str) -> String {
    const LIMIT: usize = 2000;
    match body.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}\u{2026}", &body[..end]),
        None => body.to_string(),
    }
}
