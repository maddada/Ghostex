//! The details panel as Gx Air shows it: whose chat this is, what stands as pills above the chat box
//! in Gx Max, and the chat's Live pages. The app says who it is (gx_air/details.rs); the rest is this
//! chat's own, and each row opens the pill's own menu.
//!
//! CDXC:GxAir 2026-12-26 DECISION:
//! User: "main thing is the pills bar above the chat box we'll need to move the stuff there to be in the sidebar instead you know (like u showed in 2.5)".

use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::native_chat::chat_pills::{
    CONTROL_PANEL, QUALITY_PILL, inline_dots, opens_row_menu, pill_dot_color, pill_icon,
};
use crate::app::native_chat::cursor::ChatCursor as _;
use crate::app::native_chat::questions_list::QUESTIONS_MENU;
use crate::app::native_chat::state::NativeChatView;
use crate::app::native_chat::transcript::text;
use crate::app::screenshot_mode::masked_string;
use ghostex_gx_chat_core::composer::suggestions::agent_display_name;
use ghostex_gx_chat_core::extras::chat_extensions::EXTENSIONS_PILL;
use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    px, svg,
};
use serde_json::{Value, json};
use std::cell::Cell;
use std::rc::Rc;

/// Pages the list shows; the rest are in the list of everything made here.
const PAGES_SHOWN: usize = 6;
const FACE: f32 = 72.0;
/// The panel as it was drawn, narrower than Gx Max's, and the least the chat keeps beside it.
pub(super) const WIDTH: f32 = 316.0;
pub(super) const CHAT_MIN_WIDTH: f32 = 420.0;
const ROW_HEIGHT: f32 = 40.0;

/// Whose chat it is.
#[derive(Clone)]
pub(crate) struct AirHead {
    pub(crate) name: String,
    /// The project whose name and face can be changed: its main coordinator stands for it.
    pub(crate) project: Option<String>,
    /// The face, on a background and at a size.
    pub(crate) face: Option<Rc<dyn Fn(gpui::Hsla, bool, f32) -> AnyElement>>,
    /// What the face is drawn from, so that a change of it draws the panel again.
    pub(crate) face_of: String,
    /// The ghost's color.
    pub(crate) color: Option<u32>,
}

impl PartialEq for AirHead {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, &self.project, &self.face_of, self.color)
            == (&other.name, &other.project, &other.face_of, other.color)
    }
}

/// One row: what it says at its end, and what it opens.
struct Row {
    id: String,
    icon: &'static str,
    label: String,
    detail: String,
    dots: Vec<(gpui::Hsla, String)>,
    /// The row's frame, which its menu opens against.
    bounds: Rc<Cell<Bounds<Pixels>>>,
}

type Open =
    Rc<dyn Fn(&mut NativeChatView, Bounds<Pixels>, &mut Window, &mut Context<NativeChatView>)>;

impl NativeChatView {
    /// Send's place while there is nothing to send: a call about this chat.
    pub(in crate::app::native_chat) fn air_talk_button(
        &self,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> AnyElement {
        let fill = match self
            .session_details
            .air
            .as_ref()
            .and_then(|head| head.color)
        {
            Some(color) => {
                let ghost = gpui::Hsla::from(gpui::rgb(color));
                ghost.alpha(1.0).blend(gpui::black().opacity(0.34))
            }
            None => gpui::rgb(0x3f3f46).into(),
        };
        div()
            .id("gx-air-talk")
            .tab_index(0)
            .role(gpui::Role::Button)
            .aria_label(tr("Talk"))
            .size(px(
                crate::app::native_chat::composer_rows::BUTTON_SIZE * p.scale
            ))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .border(px(p.scale))
            .border_color(gpui::transparent_black())
            .bg(fill)
            .chat_cursor_pointer()
            .focus_visible(|button| button.border_color(p.ring))
            .hover(move |button| button.bg(fill.blend(gpui::white().opacity(0.12))))
            .active(move |button| button.bg(fill.blend(gpui::black().opacity(0.15))))
            .tooltip(|window, cx| {
                crate::app::screenshot_mode::tooltip(tr("Talk")).build(window, cx)
            })
            .on_click(cx.listener(|chat, _, _, cx| {
                cx.stop_propagation();
                chat.host("talk", json!({}), cx);
            }))
            .child(
                svg()
                    .path("titlebar/voice-wave.svg")
                    .size(px(16.0 * p.scale))
                    .text_color(gpui::white()),
            )
            .into_any_element()
    }

    /// `None` in Gx Max.
    pub(crate) fn set_air_head(&mut self, head: Option<AirHead>, cx: &mut Context<Self>) {
        if self.session_details.air != head {
            self.session_details.air = head;
            cx.notify();
        }
    }

    fn air_row(
        &self,
        row: Row,
        open: Open,
        p: &ChatAppearance,
        cx: &Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let s = p.scale;
        let says = [row.label.clone(), row.detail.clone()].join(" ");
        let measured = row.bounds.clone();
        div()
            .id(format!("gx-air-details-{}", row.id))
            .tab_index(0)
            .role(gpui::Role::Button)
            .aria_label(says.trim().to_string())
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT * s))
            .px(px(10.0 * s))
            .flex()
            .items_center()
            .gap(px(12.0 * s))
            .rounded(px(9.0 * s))
            .border(px(s))
            .border_color(gpui::transparent_black())
            .text_size(px(14.0 * s))
            .text_color(p.foreground)
            .chat_cursor_pointer()
            .focus_visible(|row| row.border_color(p.ring))
            .hover(|row| row.bg(p.foreground.opacity(0.06)))
            .active(|row| row.bg(p.foreground.opacity(0.1)))
            .child(
                svg()
                    .path(row.icon)
                    .size(px(17.0 * s))
                    .flex_shrink_0()
                    .text_color(p.foreground.opacity(0.85)),
            )
            .child(div().flex_1().min_w_0().truncate().child(row.label))
            .when(!row.dots.is_empty(), |line| {
                line.child(inline_dots(&row.dots, p))
            })
            .when(!row.detail.is_empty(), |line| {
                line.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(13.0 * s))
                        .text_color(p.card_muted)
                        .child(row.detail),
                )
            })
            .on_click(cx.listener(move |chat, _, window, cx| {
                cx.stop_propagation();
                chat.open_air_row(open.clone(), row.bounds.get(), window, cx);
            }))
            .child(
                canvas(move |bounds, _, _| measured.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
    }

    /// In the docked panel a row's menu opens at the row. The floating card is a menu itself, one
    /// at a time and in a window of its own, so it closes first and the row's menu takes its place
    /// under the header.
    fn open_air_row(
        &mut self,
        open: Open,
        row: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let main = self.main_window.filter(|_| !self.session_details.docked);
        let Some(main) = main else {
            open(self, row, window, cx);
            return;
        };
        let anchor = self.session_details_anchor();
        self.close_pill_menu(cx);
        cx.spawn(async move |chat, cx| {
            let _ = main.update(cx, |_, window, cx| {
                chat.update(cx, |chat, cx| open(chat, anchor, window, cx))
            });
        })
        .detach();
    }

    /// A menu's trigger is a row of the docked panel, which stands right of the chat's own frame.
    pub(in crate::app::native_chat) fn air_row_menu(&self, trigger: Bounds<Pixels>) -> bool {
        self.session_details.air.is_some()
            && self.session_details.docked
            && trigger.left() >= self.bounds.get().right()
    }

    fn air_strip_pills(&self) -> Vec<&Value> {
        let listed = self.snapshot["chatPills"].as_array();
        self.strip_pill_ids()
            .into_iter()
            .filter(|id| *id != QUALITY_PILL && *id != QUESTIONS_MENU)
            .filter_map(|id| listed?.iter().find(|pill| pill["id"] == id))
            .collect()
    }

    /// The pills of Gx Max's strip as rows.
    fn air_pill_rows(&self, p: &ChatAppearance, cx: &Context<Self>) -> Vec<AnyElement> {
        let control = self.control_panel_pill();
        self.air_strip_pills()
            .into_iter()
            .chain(control.as_ref())
            .map(|pill| self.air_pill_row(pill, p, cx))
            .collect()
    }

    fn air_pill_row(&self, pill: &Value, p: &ChatAppearance, cx: &Context<Self>) -> AnyElement {
        let id = text(pill, "id");
        let dots: Vec<_> = pill["dots"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|dot| (pill_dot_color(&text(dot, "tone"), p), text(dot, "count")))
            .collect();
        let detail = match pill["switch"].as_bool() {
            Some(true) => tr("On").to_string(),
            Some(false) => tr("Off").to_string(),
            None if dots.is_empty() => text(pill, "count"),
            None => String::new(),
        };
        let label = match id.as_str() {
            "threads" => tr("Helpers").to_string(),
            CONTROL_PANEL => tr("Control panel").to_string(),
            // The pill says "Autopilot off"; the row says that at its end.
            "autopilot" => tr("Autopilot").to_string(),
            // A pill that is only a mark says its word to screen readers.
            _ => Some(text(pill, "label"))
                .filter(|label| !label.is_empty())
                .unwrap_or_else(|| text(pill, "ariaLabel")),
        };
        let row = Row {
            icon: pill_icon(&id),
            label,
            detail,
            dots,
            bounds: self.pill_bounds.cell(&id),
            id: id.clone(),
        };
        let row_menu = opens_row_menu(pill);
        let extensions = id == EXTENSIONS_PILL;
        let open: Open = Rc::new(move |chat, bounds, window, cx| {
            chat.activate_chat_pill(&id, row_menu, bounds, window, cx);
        });
        self.air_row(row, open, p, cx)
            .when(extensions, |row| {
                row.children(self.render_chat_extensions_menu(p, cx))
            })
            .into_any_element()
    }

    /// The strip's pills that are not in the core's list: Boost, the links and the messages sent.
    fn air_other_rows(&self, p: &ChatAppearance, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let mut add = |id: &str, icon, label: &str, detail: String, bounds, open: Open| {
            let row = Row {
                id: id.to_string(),
                icon,
                label: tr(label).to_string(),
                detail,
                dots: Vec::new(),
                bounds,
            };
            rows.push(self.air_row(row, open, p, cx).into_any_element());
        };
        if let Some(model) = self.air_model() {
            add(
                "model",
                "titlebar/cpu.svg",
                "Model",
                model,
                Rc::default(),
                Rc::new(|chat, bounds, window, cx| {
                    chat.toggle_model_menu(Some(bounds), window, cx);
                }),
            );
        }
        // The chat box is bare here, so the level a chat asks at is a row (mode_button.rs).
        if super::super::mode_section::has_button(&self.snapshot) {
            let labels = &self.snapshot["optionLabels"];
            add(
                "mode",
                super::super::mode_section::mode_icon(
                    labels["modeValue"].as_str().unwrap_or_default(),
                ),
                "When it asks you",
                text(labels, "mode"),
                Rc::default(),
                Rc::new(|chat, bounds, window, cx| {
                    chat.show_option_menu("mode", bounds, window, cx);
                }),
            );
        }
        if self.boosts().is_some() {
            add(
                "boost",
                "titlebar/sparkles.svg",
                "Boost",
                String::new(),
                self.boost_pill_bounds.clone(),
                Rc::new(|chat, bounds, window, cx| chat.open_boost_menu(bounds, window, cx)),
            );
        }
        if let Some(links) = &self.links_pill {
            let detail = match links.more > 0 {
                true => format!("{}+", links.label),
                false => links.label.clone(),
            };
            add(
                "links",
                "titlebar/link.svg",
                "Links",
                masked_string(detail),
                self.pill_bounds.links.clone(),
                Rc::new(|chat, bounds, _, cx| {
                    let anchor = json!({
                        "x": f32::from(bounds.left()),
                        "y": f32::from(bounds.bottom()) + 4.0,
                        "width": f32::from(bounds.size.width),
                        "height": 1.0,
                    });
                    chat.host("sessionLinks", json!({ "anchor": anchor }), cx);
                }),
            );
        }
        if self.snapshot["sentHistory"]["enabled"] == true {
            add(
                "history",
                "titlebar/history.svg",
                "Messages you sent",
                String::new(),
                self.sent_history_pill_bounds.clone(),
                Rc::new(|chat, _, window, cx| chat.toggle_sent_history(window, cx)),
            );
        }
        add(
            "more",
            "titlebar/dots.svg",
            "More actions",
            String::new(),
            Rc::default(),
            Rc::new(|chat, bounds, window, cx| {
                chat.composer_button_bounds.more_actions.set(bounds);
                chat.show_actions(bounds.origin, window, cx);
            }),
        );
        rows
    }

    /// The model and its effort, which Gx Max's message box says.
    fn air_model(&self) -> Option<String> {
        let pill = &self.snapshot["modelMenu"]["pill"];
        let name = text(pill, "label");
        (!name.is_empty()).then(|| {
            format!("{name} {}", text(pill, "suffix"))
                .trim()
                .to_string()
        })
    }

    /// The chat's newest Live pages, and the way to everything made in it.
    fn air_pages(&self, p: &ChatAppearance, cx: &Context<Self>) -> Option<AnyElement> {
        let list = &self.snapshot["openQuestions"];
        let mut pages: Vec<&Value> = list["sections"]
            .as_array()?
            .iter()
            .filter_map(|section| section["rows"].as_array())
            .flatten()
            .filter(|row| row["kind"] == "page")
            .collect();
        let total = list["total"].as_u64().unwrap_or(0);
        if total == 0 {
            return None;
        }
        pages.sort_by_key(|row| std::cmp::Reverse(row["atMs"].as_i64().unwrap_or(0)));
        let s = p.scale;
        let shown = pages.len().min(PAGES_SHOWN);
        let rows = pages[..shown].iter().map(|page| {
            let id = text(page, "id");
            let row = Row {
                id: format!("page-{id}"),
                icon: "titlebar/file-text.svg",
                label: masked_string(text(page, "title")),
                detail: text(page, "age"),
                dots: match page["status"].as_str() {
                    Some("waiting") => vec![(pill_dot_color("question", p), String::new())],
                    _ => Vec::new(),
                },
                bounds: Rc::default(),
            };
            let open: Open = Rc::new(move |chat, _, _, cx| {
                chat.invoke(json!({ "type": "jumpToQuestion", "id": id }), cx);
            });
            self.air_row(row, open, p, cx).into_any_element()
        });
        let all = (total > shown as u64).then(|| {
            let row = Row {
                id: "everything".into(),
                icon: pill_icon(QUESTIONS_MENU),
                label: tr("Everything made here").to_string(),
                detail: total.to_string(),
                dots: Vec::new(),
                bounds: self.pill_bounds.cell(QUESTIONS_MENU),
            };
            let open: Open = Rc::new(|chat, bounds, window, cx| {
                chat.activate_chat_pill(QUESTIONS_MENU, false, bounds, window, cx);
            });
            self.air_row(row, open, p, cx).into_any_element()
        });
        Some(
            div()
                .flex()
                .flex_col()
                .w_full()
                .pt(px(14.0 * s))
                .when(shown > 0, |column| {
                    column.child(
                        div()
                            .px(px(10.0 * s))
                            .pb(px(6.0 * s))
                            .text_size(px(12.0 * s))
                            .text_color(p.card_muted)
                            .child(tr("Live pages")),
                    )
                })
                .children(rows)
                .children(all)
                .into_any_element(),
        )
    }

    /// About how tall the panel is, for the floating card; what does not fit scrolls.
    pub(super) fn air_details_height(&self, head: &AirHead) -> f32 {
        let list = &self.snapshot["openQuestions"];
        let pages = list["total"]
            .as_u64()
            .unwrap_or(0)
            .min(PAGES_SHOWN as u64 + 1) as usize;
        let rows = 1
            + self.air_strip_pills().len()
            + usize::from(self.air_model().is_some())
            + usize::from(self.boosts().is_some())
            + usize::from(self.links_pill.is_some())
            + usize::from(self.snapshot["sentHistory"]["enabled"] == true)
            + usize::from(self.control_panel_pill().is_some())
            + usize::from(head.project.is_some())
            + pages;
        let face = if head.face.is_some() {
            FACE + 14.0
        } else {
            0.0
        };
        100.0 + face + rows as f32 * ROW_HEIGHT + if pages > 0 { 38.0 } else { 0.0 }
    }

    pub(super) fn render_air_details(
        &mut self,
        head: &AirHead,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let close = div()
            .id("gx-air-details-close")
            .tab_index(0)
            .role(gpui::Role::Button)
            .aria_label(tr("Close"))
            .absolute()
            .top_0()
            .right_0()
            .size(px(28.0 * s))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(8.0 * s))
            .border(px(s))
            .border_color(gpui::transparent_black())
            .chat_cursor_pointer()
            .focus_visible(|button| button.border_color(p.ring))
            .hover(|button| button.bg(p.foreground.opacity(0.08)))
            .active(|button| button.bg(p.foreground.opacity(0.14)))
            .child(
                svg()
                    .path("titlebar/x.svg")
                    .size(px(16.0 * s))
                    .text_color(p.card_muted),
            )
            .on_click(cx.listener(|chat, _, _, cx| {
                cx.stop_propagation();
                chat.close_session_details_from_x(cx);
            }));
        let face = head.face.as_ref().map(|face| {
            div()
                .h(px((FACE + 14.0) * s))
                .child(face(p.background, p.light, FACE * s))
        });
        let who = div()
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .w_full()
            .pt(px(10.0 * s))
            .pb(px(18.0 * s))
            .children(face)
            .child(
                div()
                    .max_w_full()
                    .pt(px(8.0 * s))
                    .truncate()
                    .text_size(px(18.0 * s))
                    .line_height(px(24.0 * s))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.foreground)
                    .child(masked_string(head.name.clone())),
            )
            .children(
                agent_display_name(self.snapshot["agent"].as_str()).map(|agent| {
                    div()
                        .text_size(px(13.0 * s))
                        .line_height(px(19.0 * s))
                        .text_color(p.card_muted)
                        .child(tr_args("Uses {agent}", &[("agent", &agent)]))
                }),
            )
            .child(close);
        let timers = self.armed_action_items(p, cx);
        let rename = head.project.clone().map(|project| {
            let row = Row {
                id: "name-and-face".into(),
                icon: "titlebar/pencil.svg",
                label: tr("Change name and face").to_string(),
                detail: String::new(),
                dots: Vec::new(),
                bounds: Rc::default(),
            };
            let open: Open = Rc::new(move |chat, _, _, cx| {
                chat.host("nameAndFace", json!({ "groupId": project }), cx);
            });
            self.air_row(row, open, p, cx).into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .pb(px(12.0 * s))
            .child(who)
            .when(!timers.is_empty(), |column| {
                column.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(6.0 * s))
                        .px(px(10.0 * s))
                        .pb(px(10.0 * s))
                        .children(timers),
                )
            })
            .children(self.air_pill_rows(p, cx))
            .children(self.air_other_rows(p, cx))
            .children(rename)
            .children(self.air_pages(p, cx))
            .into_any_element()
    }
}
