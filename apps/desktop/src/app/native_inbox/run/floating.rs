//! An item opened from its row in the list: its whole card, floating over the page. It is the card a
//! row of a chat's Inbox opens (native_chat/floating_card.rs has the frame and the user's words),
//! drawn inside the page since the list has no window of its own to give it. Escape and the × close
//! it without an answer; its answer closes it (gx_store/inbox/run.rs `let_go_of_answered_notice`),
//! and another row opens in its place.

use super::bar::{run_dismiss, run_item_answers, run_seen};
use super::deck::deck_colors;
use super::item::{answer_key, answer_words, from_line, run_title, small};
use super::parts::key_of;
use super::*;
use crate::app::native_chat::floating_card::{
    CARD_BUTTON_ROOM, CARD_CONTROL_RADIUS, CARD_MARGIN, CARD_MAX_SHARE, CARD_PAD_X, CARD_RADIUS,
    CARD_TITLE_LINE, CARD_TITLE_SIZE, CARD_TITLE_WEIGHT, CARD_WIDTH, CardFrame, card_band,
    card_button, card_divider, card_icon_button, card_line, card_rim, card_well, foot_wraps,
};
use crate::app::native_chat::{answers_explained, queue_answer_icon, short_label};
use crate::app::native_inbox::menus::{MenuPlace, item_menu};
use crate::app::native_inbox::parts::age;
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::page_controls::{ControlGlass, control_button};
use ghostex_gx_core::InboxRunStep;
use gpui::FontWeight;
use gpui_component::ElementExt as _;

impl InboxPage {
    /// Whether what is open is one item that floats over the list.
    pub(in crate::app::native_inbox) fn run_floats(&self, cx: &gpui::App) -> bool {
        (self.app.upgrade()).is_some_and(|app| app.read(cx).inbox_run_floats())
    }

    /// The card asks something else than before, also when its row stayed the same (a thread's next
    /// approval): it takes no answer again until it has been up for a moment, and a press still
    /// held down answers nothing.
    fn note_card_asks(&mut self, row: &Value) {
        let asks = ["id", "title", "offer", "allows"]
            .map(|part| row[part].to_string())
            .join("\n");
        if self.run_view.asks.as_ref() == Some(&asks) {
            return;
        }
        let other = self.run_view.asks.replace(asks).is_some();
        self.run_view.pressed_early.set(other);
        self.run_view.came = Some(Instant::now());
        if other {
            self.run_view.ticks.clear();
        }
    }

    /// Whether a press on one of the card's answers counts.
    pub(super) fn press_counts(&self) -> bool {
        !self.too_soon() && !self.run_view.pressed_early.get()
    }

    pub(in crate::app::native_inbox) fn render_floating_notice(
        &mut self,
        run: &Rc<InboxRun>,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.note_run_step(run, window, cx);
        let Some(step) = run.step() else {
            return div().into_any_element();
        };
        self.note_card_asks(&step.entry.row);
        // The web build has no picture of its own window to put behind the card.
        #[cfg(not(ghostex_web))]
        if p.glass && self.run_view.card_glass.is_none() {
            self.run_view.card_glass =
                crate::app::ghostex_capture::own_window::freeze_shown_window(window);
        }
        let entry = step.entry;
        let row = &entry.row;
        let colors = deck_colors(p).on_window_glass(p.glass).on_floating_card();
        // The card's text boxes.
        let boxes = &ModalPalette {
            raised: card_well(p.light).into(),
            hairline: card_line(p.light).into(),
            ..*p
        };
        let page = self
            .page_bounds
            .get()
            .map_or(window.viewport_size(), |bounds| bounds.size);
        let margin = px(CARD_MARGIN);
        let width = at(CARD_WIDTH).min(page.width - margin * 2.0).max(px(0.0));

        let writes =
            self.run_reply_row(boxes, CARD_CONTROL_RADIUS * chat_scale(), false, window, cx);
        let mut body = Vec::new();
        let from = text(row, "from");
        if !from.is_empty() {
            body.push(from_line(row, &entry.key, from, p).into_any_element());
        }
        body.extend(self.run_text(run, entry, p, cx));
        let mut lead = Vec::new();
        let mut buttons = Vec::new();
        let mut wraps = false;
        if let Some(writes) = writes {
            // The box has the foot's room while it is open.
            if row["secret"].is_object() {
                body.extend(self.run_secret_field(row, boxes, CARD_CONTROL_RADIUS, window, cx));
            }
            buttons.push(writes.into_any_element());
            wraps = true;
        } else if row["busy"] == true {
            lead.push(small("Sending\u{2026}".to_string(), p).into_any_element());
        } else {
            let mut widths = Vec::new();
            if row["secret"].is_object() {
                body.extend(self.run_secret_field(row, boxes, CARD_CONTROL_RADIUS, window, cx));
                buttons.extend(self.run_secret_buttons(&colors, cx));
                // Decline and Save privately.
                widths.extend([78.0, 142.0]);
            } else {
                body.extend(self.card_ticks(run, entry, p, cx));
                if row["choices"].as_array().is_none_or(Vec::is_empty) && row["multiple"] != true {
                    body.extend(
                        answers_explained(&run_item_answers(row), &colors).map(|lines| {
                            div()
                                .w_full()
                                .text_size(at(14.0))
                                .line_height(at(21.0))
                                .child(lines)
                                .into_any_element()
                        }),
                    );
                }
                body.extend(self.run_refused(row, false, p));
                (buttons, widths) = self.card_answers(run, entry, &colors, cx);
            }
            if super::secret::takes_reply(row) {
                let on = step.id.clone();
                widths.push(40.0);
                let reply = card_icon_button(
                    "inbox-run-reply",
                    "titlebar/arrow-back-up.svg",
                    "Reply",
                    key_of("catchUpReply"),
                    &colors,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_run_reply(&on, InboxWrite::Reply, window, cx)
                }))
                .into_any_element();
                if text(row, "kind") == "suggestion" {
                    // First, as on its card in the chat: Queue it keeps the right end.
                    buttons.insert(0, reply);
                } else {
                    if !buttons.is_empty() {
                        buttons.push(card_divider(&colors));
                    }
                    buttons.push(reply);
                }
            }
            wraps = buttons.len() > 5 || foot_wraps(&widths, 0.0, f32::from(width) / chat_scale());
        }

        let head = div()
            .flex_shrink_0()
            .px(at(CARD_PAD_X))
            .pb(at(6.0))
            .text_size(at(CARD_TITLE_SIZE))
            .line_height(at(CARD_TITLE_LINE))
            .font_weight(CARD_TITLE_WEIGHT)
            .text_color(colors.strengthened(colors.prose))
            .child(masked_string(run_title(row)));
        let mut frame = CardFrame::new(
            "inbox-notice",
            run_title(row).to_string(),
            self.card_top(run, &step, &colors, cx),
            head,
        )
        .track_scroll(self.run_view.card_scroll.clone())
        .foot(lead, buttons, wraps)
        .foot_is_box(self.run_view.reply.is_some());
        if !body.is_empty() {
            frame = frame.body(v_flex().w_full().min_w_0().gap(at(10.0)).children(body));
        }
        let restore_scroll = {
            let handle = self.run_view.card_scroll.clone();
            let pending = self.run_view.restore_card_scroll_y.clone();
            let page = cx.weak_entity();
            gpui::canvas(
                move |_, _, cx| {
                    if let Some(target) = pending.get() {
                        let max_y = f32::from(handle.max_offset().y);
                        if max_y > 0.5 {
                            pending.set(None);
                            let current_y = (-f32::from(handle.offset().y)).max(0.0);
                            if current_y < 1.0 {
                                let y = target.min(max_y).max(0.0);
                                handle.set_offset(gpui::point(px(0.0), px(-y)));
                                let page = page.clone();
                                cx.defer(move |cx| {
                                    let _ = page.update(cx, |_, cx| cx.notify());
                                });
                            }
                        }
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0()
        };
        let glass = if p.glass {
            crate::app::helpers::card_glass(
                self.run_view.card_glass.as_ref(),
                hsla(p.solid_surface),
                px(CARD_RADIUS),
                p.light,
                crate::app::helpers::CardPlace::InWindow,
            )
        } else {
            crate::app::helpers::CardGlass {
                fill: hsla(p.solid_surface),
                radius: px(CARD_RADIUS),
                backdrop: None,
            }
        };
        let card = v_flex()
            .relative()
            .w(width)
            .max_h((page.height * CARD_MAX_SHARE).max(px(0.0)))
            .rounded(glass.radius)
            .overflow_hidden()
            .bg(glass.fill)
            .children(glass.backdrop)
            .shadow_lg()
            .occlude()
            .capture_any_mouse_down(cx.listener(|this, _, _, _| {
                this.run_view.pressed_early.set(this.too_soon());
            }))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(crate::app::element::page_cover())
            .child(frame.draw(None, &colors))
            .child(restore_scroll)
            .child(card_rim(glass.radius, p.light));
        // Nothing dims the list and nothing covers it: its rows can be pressed beside the card.
        gpui::deferred(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(card),
        )
        .with_priority(2)
        .into_any_element()
    }

    /// The band: what the item is and whose, how old it is, ⋯ and ×.
    fn card_top(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        p: &crate::app::native_chat::appearance::ChatAppearance,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let entry = step.entry;
        let (icon, color) = crate::app::native_chat::dock_row_mark(&entry.row, p);
        let project = run.project(&entry.project).map(|project| {
            let name = masked_string(project.name.clone());
            match project.computer.clone() {
                Some(computer) => format!("{name} \u{b7} {}", masked_string(computer)),
                None => name,
            }
        });
        let mark = h_flex()
            .min_w_0()
            .gap(at(8.0))
            .child(
                gpui::svg()
                    .path(icon)
                    .flex_shrink_0()
                    .size(at(14.0))
                    .text_color(color),
            )
            .children(project.map(|project| {
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(at(14.0))
                    .text_color(p.muted)
                    .child(project)
            }))
            .into_any_element();
        let glass = ControlGlass::for_theme(p.light);
        let menu = run.session(entry).map(|session| {
            let agents_shown = self.run_shows_for_agents(&entry.key, cx);
            item_menu(
                &session,
                &entry.row,
                &entry.key,
                MenuPlace::Card,
                false,
                agents_shown,
                self.live_page_finds(),
            )
        });
        let more = menu.filter(|items| !items.is_empty()).map(|items| {
            control_button("inbox-run-more", "titlebar/dots.svg", "More actions", glass)
                .on_prepaint(record_menu_owner(&self.run_view.more_button))
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        let Some(bounds) = this.run_view.more_button.get() else {
                            return;
                        };
                        this.show_menu(
                            "inbox-run-more".to_string(),
                            items.clone(),
                            bounds,
                            press_position(event),
                            window,
                            cx,
                        );
                    }),
                )
                .into_any_element()
        });
        let close = control_button("inbox-notice-close", "titlebar/x.svg", "Close", glass)
            .on_click(cx.listener(|this, _, _, cx| {
                this.leave_past_preview(cx, |this, cx| this.stop_run(cx))
            }))
            .into_any_element();
        let old = age(entry.row["at"].as_i64());
        card_band(Some(mark), old, more, close, false, p)
    }

    /// The boxes of a question several answers can be picked for.
    fn card_ticks(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let choices = entry.row["choices"].as_array().cloned().unwrap_or_default();
        let Some((on, row)) = self.run_item(run) else {
            return Vec::new();
        };
        (choices.iter().enumerate())
            .map(|(place, choice)| {
                let (label, more) = answer_words(choice);
                let (on, row) = (on.clone(), row.clone());
                self.run_answer_line(
                    place,
                    answer_key(place),
                    Some(self.run_view.ticks.contains(&place)),
                    label,
                    more,
                    choice["recommended"] == true && choices.len() > 1,
                    false,
                    p,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.pick_run_answer(on.clone(), &row, place, window, cx);
                }))
                .into_any_element()
            })
            .collect()
    }

    /// The foot's buttons and how wide each is: the answers, or what an item without any has.
    fn card_answers(
        &self,
        run: &InboxRun,
        entry: &InboxRunEntry,
        p: &crate::app::native_chat::appearance::ChatAppearance,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<f32>) {
        let Some((on, row)) = self.run_item(run) else {
            return Default::default();
        };
        let mut buttons = Vec::new();
        let mut widths = Vec::new();
        let mut add = |button: gpui::Stateful<gpui::Div>, label: &str, more: f32| {
            let words = crate::app::native_chat::fonts::label_width(
                label,
                &p.font,
                FontWeight::NORMAL,
                14.0 * p.scale,
                cx,
            );
            widths.push(words / p.scale + CARD_BUTTON_ROOM + more);
            buttons.push(button);
        };
        let several = (row["choices"].as_array()).is_some_and(|list| !list.is_empty());
        type Press = Box<dyn Fn(&mut InboxPage, &mut Window, &mut Context<InboxPage>)>;
        let mut presses: Vec<Press> = Vec::new();
        if several {
            let ready = !self.run_view.ticks.is_empty();
            let key = "\u{21b5}".to_string();
            add(
                card_button("inbox-run-send-ticks", "Send", None, key, false, !ready, p),
                "Send",
                0.0,
            );
            presses.push(Box::new(|this, _, cx| this.run_send_reply(cx)));
        } else if row["multiple"] != true {
            for (place, answer) in run_item_answers(&row).iter().enumerate() {
                let label = short_label(&answer_words(answer).0);
                let recommended = answer["recommended"] == true;
                let icon = queue_answer_icon(answer);
                let id = ("inbox-run-answer", place);
                let key = answer_key(place);
                let extra = if recommended || icon.is_some() {
                    22.0
                } else {
                    0.0
                };
                add(
                    card_button(id, &label, icon, key, recommended, false, p),
                    &label,
                    extra,
                );
                let (on, row) = (on.clone(), row.clone());
                presses.push(Box::new(move |this, window, cx| {
                    this.pick_run_answer(on.clone(), &row, place, window, cx);
                }));
            }
        }
        // A form of several questions, or one with nothing to press here: its chat has it.
        if presses.is_empty()
            && row["kind"] != "savedAnswer"
            && row["finished"] != true
            && let Some(session) = run.session(entry)
        {
            let label = "Open chat";
            let id = "inbox-run-open-chat";
            add(
                card_button(id, label, None, String::new(), false, false, p),
                label,
                0.0,
            );
            let ask = text(&row, "id").to_string();
            presses.push(Box::new(move |this, _, cx| {
                this.open_chat(session.clone(), Some(ask.clone()), cx)
            }));
        }
        let link = text(&row["link"], "url").to_string();
        if !link.is_empty() {
            let label = "Open";
            let key = key_of("catchUpOpenLink");
            let tip = "inbox-run-fourth";
            add(
                card_button(tip, label, None, key, false, false, p),
                label,
                0.0,
            );
            presses.push(Box::new(move |_, _, cx| cx.open_url(&link)));
        }
        // Beside answers it is in the ⋯, as on a chat's card.
        if presses.is_empty()
            && let Some(command) = run_dismiss(&row)
        {
            let label = "Dismiss";
            let id = "inbox-run-dismiss";
            add(
                card_button(id, label, None, String::new(), false, false, p),
                label,
                0.0,
            );
            let on = on.clone();
            presses.push(Box::new(move |this, _, cx| {
                let (mark, said) = (InboxMark::NotNeeded, "Dismissed".to_string());
                this.run_answer(on.clone(), mark, said, command.clone(), cx)
            }));
        }
        if run_seen(&row).is_some() {
            let label = "Seen";
            let key = key_of("catchUpRead");
            add(
                card_button("inbox-run-next", label, None, key, false, false, p),
                label,
                0.0,
            );
            presses.push(Box::new(|this, _, cx| {
                if let Some(run) = this.run(cx) {
                    this.run_next(&run, cx);
                }
            }));
        }
        let buttons = (buttons.into_iter().zip(presses))
            .map(|(button, press)| {
                button
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.press_counts() {
                            press(this, window, cx)
                        }
                    }))
                    .into_any_element()
            })
            .collect();
        (buttons, widths)
    }
}
