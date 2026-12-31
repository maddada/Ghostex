//! The one row over an item: the Inbox's name and counts over its list, then what is open beside
//! it, with everything that goes for that item.
//!
//! CDXC:Inbox 2026-12-28 DECISION:
//! User, of a Live page in Catch up: "maximise the height of the embedded live pages ... they're squished now from top/bottom i dont like this maybe we don't need the app titlebar and bar up to", then on the page "Catch up: more height for the page" picked "One row for everything" (Q3482). So the Inbox's title row carries the item's head too, on every item, and no card has a head of its own.

use ghostex_gx_core::{InboxRun, InboxRunStep};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Pixels, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{ElementExt as _, Placement, h_flex};

use super::kind_label;
use super::parts::{Look, RunButton, key_of};
use crate::app::native_chat::card_deck::CardDeck as _;
use crate::app::native_chat::fonts::label_width;
use crate::app::native_chat::zoom::chat_scale;
use crate::app::native_inbox::menus::{MenuPlace, item_menu};
use crate::app::native_inbox::page::InboxPage;
use crate::app::native_inbox::parts::{
    ROW_TEXT, age, at, icon_at, icon_button_saying, icon_button_with_tip,
};
use crate::app::native_sidebar::menus::{press_position, record_menu_owner};
use crate::app::native_sidebar::status::{APPROVAL_COLOR, QUESTION_COLOR};
use crate::app::screenshot_mode::masked_string;
use crate::app::window::native_modal_kit::{ModalPalette, hsla};

const EDGE: f32 = 16.0;
const GAP: f32 = 8.0;
/// What a project's name keeps of its room when the row is tight.
const NAME_LEAST: f32 = 72.0;
/// What a button of the row has around its words.
const AROUND_LABEL: f32 = 22.0;
const ICON_BUTTON: f32 = 26.0;
const TILE: f32 = 22.0;
/// "Inbox" with its icon, before the counts.
const TITLE: f32 = 66.0;
/// A page without a list that is wide enough to say how much needs the reader.
const COUNTS_FROM: f32 = 560.0;
/// What the last thing done has at most beside the item, with its Undo and with that alone.
const NOTICE: (f32, f32) = (260.0, 80.0);
/// The last step of [`InboxPage::top_fold`].
const LAST_FOLD: u8 = 7;

/// The words of the row's right part, each as wide as it is drawn.
struct Widths {
    name: f32,
    computer: f32,
    what: f32,
    waits: (f32, f32),
    count: f32,
    skip: (f32, f32),
    skip_key: f32,
    stop: f32,
    /// What keeps its room at every step.
    fixed: f32,
    notice: bool,
}

impl Widths {
    /// What the row needs at a step.
    fn at(&self, fold: u8) -> f32 {
        let beside = |width: f32| if width > 0.0 { width + GAP } else { 0.0 };
        let waits = if fold >= 1 {
            self.waits.1
        } else {
            self.waits.0
        };
        let skip = match fold {
            _ if self.skip.0 == 0.0 => 0.0,
            0 | 1 => self.skip.0 + self.skip_key,
            2 => self.skip.0,
            _ => self.skip.1,
        };
        let notice = match (self.notice, fold >= 5) {
            (false, _) => 0.0,
            (true, false) => NOTICE.0,
            (true, true) => NOTICE.1,
        };
        self.fixed
            + self.name.min(NAME_LEAST)
            + beside(waits)
            + beside(skip)
            + beside(if fold >= 4 { 0.0 } else { self.computer })
            + beside(notice)
            + beside(if fold >= 6 { 0.0 } else { self.count })
            + beside(if fold >= 7 { 0.0 } else { self.what })
            + self.stop
    }

    /// The first step that fits `room`, or the last one.
    fn fold(&self, room: f32) -> u8 {
        (0..LAST_FOLD)
            .find(|fold| self.at(*fold) <= room)
            .unwrap_or(LAST_FOLD)
    }
}

impl InboxPage {
    /// The top row while an item is open; `shown` as [`InboxPage::render_top`] has it.
    pub(in crate::app::native_inbox) fn render_run_top(
        &self,
        run: &InboxRun,
        summary: &str,
        shown: f32,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let step = run.step()?;
        let frame = self.top_frame();
        let lights = frame.map_or(0.0, |flow| flow.past_lights);
        let caption = frame.map_or(0.0, |flow| flow.caption);
        let has_list = self.has_run_list() && !self.look().is_bare();
        let list = at(self.run_list_width());
        let left = h_flex()
            .flex_shrink_0()
            .h_full()
            .pl(at(EDGE) + px(lights))
            .gap(at(9.0))
            .child(icon_at("titlebar/inbox.svg", 16.0, p.muted))
            .when(has_list, |left| {
                left.w(list).pr(at(GAP)).overflow_hidden().child(
                    div()
                        .flex_shrink_0()
                        .text_size(at(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(hsla(p.foreground))
                        .child("Inbox"),
                )
            });
        let wide = |words: &str, size: f32| {
            let size = size * chat_scale();
            label_width(
                words,
                crate::ui_fonts::UI_FONT,
                FontWeight::NORMAL,
                size,
                cx,
            )
        };
        // The counts are whole or they are not there at all (`SUMMARY_FROM` in render.rs).
        let first = summary.split(", ").next().unwrap_or_default();
        let (counts, counts_width) = if has_list {
            let room = list - at(EDGE + TITLE + GAP + ICON_BUTTON + GAP) - px(lights);
            let fits = |words: &&str| px(wide(words, 13.0)) <= room;
            ([summary, first].into_iter().find(fits), px(0.0))
        } else {
            let words = (self.page_width() >= COUNTS_FROM).then_some(first);
            let width = words.map_or(px(0.0), |words| px(wide(words, 13.0)) + at(9.0));
            (words, width)
        };
        let left = left
            .children(counts.map(|words| {
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(at(13.0))
                    .text_color(hsla(p.muted))
                    .child(words.to_string())
            }))
            .when(has_list, |left| {
                left.child(div().flex_1())
                    .child(self.run_fold_all_button(run, p, cx))
            });
        let whole = at(self.page_width()) - at(EDGE) - px(caption);
        let room = if has_list {
            whole - list - at(GAP)
        } else {
            whole - at(EDGE + 16.0 + 12.0) - px(lights) - counts_width
        };
        Some(
            h_flex()
                .id("inbox-run-top-bar")
                .flex_shrink_0()
                .w_full()
                .h(self.top_height())
                .pr(at(EDGE) + px(caption))
                .border_b_1()
                .border_color(hsla(p.hairline))
                .when(self.in_flow.is_some(), |bar| {
                    crate::app::render::window_drag_region::window_drag_region(bar)
                })
                .child(left)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl(at(if has_list { GAP } else { 12.0 }))
                        .opacity(shown)
                        .child(self.run_item_head(run, &step, room, p, cx)),
                )
                .into_any_element(),
        )
    }

    /// The project, what the item is and how old, what its page says of itself, and what goes for
    /// the item and for the whole Catch up. In `room` it gives way step by step (`Widths`).
    fn run_item_head(
        &self,
        run: &InboxRun,
        step: &InboxRunStep<'_>,
        room: Pixels,
        p: &ModalPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let first = step.entry;
        let Some(project) = run.project(&first.project) else {
            return div().into_any_element();
        };
        let gone = self.run_note(run, step, cx).is_some();
        let old = age(first.row["at"].as_i64());
        let what = if old.is_empty() {
            kind_label(&first.row).to_string()
        } else {
            format!("{} \u{b7} {old}", kind_label(&first.row))
        };
        let name = masked_string(project.name.clone());
        let computer = project.computer.clone().map(masked_string);
        let waits = first.urgent && !gone && first.row["nobodyWaits"] != true;
        let waits_words = ("An agent waits for this", "Urgent");
        let has_page = first.row["page"].is_object();
        let count = has_page.then(|| self.page_count(p, cx)).flatten();
        let skip = run.can_skip().map(|project| {
            let name = masked_string(project.name.clone());
            (project.key.clone(), format!("Skip {name}"))
        });
        let skip_key = crate::hotkey_label::terminal_overlay_hotkey_chord_label("shift+right");
        let clear = self.run_clear(run, p, cx);
        let menu = run.session(first).map(|session| {
            let agents_shown = self.run_shows_for_agents(&first.key, cx);
            item_menu(
                &session,
                &first.row,
                &first.key,
                MenuPlace::CatchUp,
                gone,
                agents_shown,
                self.live_page_finds(),
            )
        });

        let fold = {
            let wide = |words: &str, weight: FontWeight| {
                let (font, size) = (crate::ui_fonts::UI_FONT, ROW_TEXT * chat_scale());
                label_width(words, font, weight, size, cx) / chat_scale()
            };
            let plain = |words: &str| wide(words, FontWeight::NORMAL);
            let button = |words: &str| wide(words, FontWeight::MEDIUM) + AROUND_LABEL;
            let (long, short) = waits_words;
            Widths {
                name: wide(&name, FontWeight::SEMIBOLD),
                computer: computer.as_ref().map_or(0.0, |name| plain(name) + 17.0),
                what: plain(&what),
                waits: match waits {
                    true => (plain(long), plain(short)),
                    false => (0.0, 0.0),
                },
                count: (count.as_ref()).map_or(0.0, |(_, width)| f32::from(*width) / chat_scale()),
                skip: match &skip {
                    Some((_, words)) => (button(words), button("Skip")),
                    None => (0.0, 0.0),
                },
                skip_key: plain(&skip_key) + 14.0,
                stop: button("Stop") + 36.0 + GAP,
                fixed: TILE
                    + GAP
                    + if menu.is_some() {
                        ICON_BUTTON + GAP
                    } else {
                        0.0
                    }
                    + if has_page { ICON_BUTTON + GAP } else { 0.0 }
                    + if clear.is_some() {
                        ICON_BUTTON + GAP
                    } else {
                        0.0
                    },
                notice: self.has_low_notice(run),
            }
            .fold(f32::from(room) / chat_scale())
        };

        let more = self.run_view.more_button.clone();
        let muted = |words: String| {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_color(hsla(p.muted))
                .child(words)
        };
        h_flex()
            .w_full()
            .min_w_0()
            .gap(at(GAP))
            .text_size(at(ROW_TEXT))
            .child(self.run_tile(project, p, cx))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(name),
            )
            .when_some(computer.filter(|_| fold < 4), |line, computer| {
                let machine =
                    (project.machine.remote_id()).unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
                line.child(
                    h_flex()
                        .flex_shrink_0()
                        .gap(at(4.0))
                        .text_color(hsla(p.muted))
                        .child(
                            crate::app::gx_chat::session_directory::machine_icon(machine).element(
                                13.0 * chat_scale(),
                                chat_scale(),
                                hsla(p.muted),
                            ),
                        )
                        .child(computer),
                )
            })
            .when(fold < 7, |line| line.child(muted(what)))
            .when(waits, |line| {
                let (long, short) = waits_words;
                let color = match first.row["kind"] == "approval" {
                    true => APPROVAL_COLOR,
                    false => QUESTION_COLOR,
                };
                line.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(hsla(gpui::rgb(color)))
                        .child(if fold >= 1 { short } else { long }),
                )
            })
            .child(div().flex_1())
            .children(self.run_low_notice(run, fold < 5, p, cx))
            .children(count.filter(|_| fold < 6).map(|(pill, _)| pill))
            .when_some(skip, |line, (key, words)| {
                let words = if fold >= 3 { "Skip".to_string() } else { words };
                line.child(
                    RunButton::new(words)
                        .key(if fold >= 2 { String::new() } else { skip_key })
                        .look(Look::Quiet)
                        .tip("Leave this project out. It stays in your Inbox")
                        .draw("inbox-run-skip", p)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let key = key.clone();
                            this.with_app(cx, move |app, cx| app.inbox_run_skip(&key, cx));
                        })),
                )
            })
            .when_some(menu, |line, items| {
                line.child(
                    icon_button_with_tip(
                        "inbox-run-more",
                        "titlebar/dots.svg",
                        "More",
                        Placement::Left,
                        p,
                    )
                    .on_prepaint(record_menu_owner(&more))
                    .on_click(cx.listener(
                        move |this, event: &gpui::ClickEvent, window, cx| {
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
                        },
                    )),
                )
            })
            .when(has_page, |line| line.child(self.full_page_button(p, cx)))
            .children(clear)
            .child(self.run_stop(p, cx))
            .into_any_element()
    }

    /// ⤢: the page alone in the window, and back.
    fn full_page_button(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let (icon, tip) = match self.look().is_bare() {
            true => ("titlebar/arrows-diagonal-minimize-2.svg", "Leave full page"),
            false => ("titlebar/arrows-diagonal.svg", "Full page"),
        };
        let says = (tip, key_of("catchUpFullPage"));
        icon_button_saying("inbox-run-full", icon, tip, says, Placement::Left, p)
            .on_click(cx.listener(|this, _, window: &mut Window, cx| {
                this.toggle_full_page(cx);
                this.take_keyboard(window, cx);
            }))
            .into_any_element()
    }
}
