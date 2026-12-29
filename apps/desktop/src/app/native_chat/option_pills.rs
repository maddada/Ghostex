use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, canvas, div, px, svg,
};
use serde_json::Value;
use std::{cell::Cell, rc::Rc};

// The model and its suffix shrink separately. Measure their own text boxes after layout so
// a narrow composer still reveals the full name, even when the pill is below its width cap.
fn measure_pill_text(text: String, scale: f32, fits: Rc<Cell<bool>>) -> impl IntoElement {
    canvas(
        move |bounds, window, _| {
            let run = window.text_style().to_run(text.len());
            let line = window
                .text_system()
                .shape_line(text.into(), px(13.0 * scale), &[run], None);
            fits.set(line.width <= bounds.size.width);
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset(px(0.0))
}

fn pill(
    kind: &'static str,
    label: &str,
    values: &Value,
    open: bool,
    appearance: &ChatAppearance,
    cx: &mut Context<NativeChatView>,
    // The model pill's frame is also kept on the view, where Option+P opens the pop-up against it.
    store: Option<Rc<Cell<gpui::Bounds<gpui::Pixels>>>>,
) -> AnyElement {
    let bounds = store.unwrap_or_else(|| Rc::new(Cell::new(gpui::Bounds::default())));
    let measured = bounds.clone();
    let scale = appearance.scale;
    // The merged pill: the picker's own label, then its reasoning and context window, muted.
    // Resolve `display` before `loading` so a concrete `modelMenu.pill.label` renders immediately
    // instead of drawing the gray skeleton while `optionLabels.model` is still catching up
    // (matching `option_pills_width` below).
    let merged = kind == "model" && values["modelMenu"].is_object();
    let display = values["modelMenu"]["pill"]["label"]
        .as_str()
        .filter(|value| merged && !value.is_empty())
        .unwrap_or(label);
    let loading = display.is_empty();
    let title = if loading {
        format!("Reading {}…", kind)
    } else {
        format!(
            "{}: {display}",
            match kind {
                "model" => "Model",
                _ => "Options",
            }
        )
    };
    // The pill cuts a long provider/model to its width, so its tooltip names all of it, plus the
    // effort the pill shows.
    let full_name = if kind == "model" {
        values["modelMenu"]["pill"]["tooltip"]
            .as_str()
            .filter(|_| merged_menu(values))
            .unwrap_or(display)
    } else {
        display
    };
    let tooltip = if !loading {
        let shortcut = crate::app::hotkeys::gpui_configured_hotkey_label("openModelPicker");
        if kind == "model" {
            match shortcut.filter(|_| merged_menu(values)) {
                Some(shortcut) => format!("{full_name} ({shortcut})"),
                None => full_name.to_owned(),
            }
        } else {
            let tooltip = values["optionsTooltip"].as_str().unwrap_or("Options");
            match shortcut {
                Some(shortcut) => tooltip.replace("{shortcut}", &shortcut),
                None => tooltip.replace(" ({shortcut})", ""),
            }
        }
    } else {
        title.clone()
    };
    // CDXC:SessionChat 2026-10-18 WHY: The pill shows the full model name and lets its width cap
    // cut it, instead of the core's 20-character `modelDisplay`, which cut names short with the
    // row half empty.
    let suffix = values["modelMenu"]["pill"]["suffix"]
        .as_str()
        .filter(|_| merged && !loading)
        .map(str::to_owned);
    let sign_in_note = values["accountSignInNote"]
        .as_str()
        .filter(|_| kind == "model" && !loading)
        .map(str::to_owned);
    let signed_out = sign_in_note.is_some();
    let name_fits = Rc::new(Cell::new(false));
    let suffix_fits = Rc::new(Cell::new(false));
    let name_box = name_fits.clone();
    let suffix_box = suffix_fits.clone();
    let shown = display.to_owned();
    let extra = suffix.clone().unwrap_or_default();
    let mut item = div()
        .id(format!("chat-{kind}-picker"))
        .group(format!("chat-{kind}-picker"))
        .relative()
        .role(gpui::Role::Button)
        .aria_label(title.clone())
        .chat_cursor_pointer()
        .min_w_0()
        .max_w(px(pill_max_width(kind) * scale))
        .h(px(24.0 * scale))
        .px(px(PILL_PADDING * scale))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.0 * scale))
        .rounded_full()
        // React's ghost Button carried `aria-expanded:bg-muted`, so an open menu keeps its pill lit.
        .when(open, |item| item.bg(appearance.border))
        .hover(|style| style.bg(appearance.border))
        .tooltip(move |window, cx| {
            use crate::app::window::native_modal_kit::{button_detail, button_tooltip};
            let visible = if name_fits.get() { shown.as_str() } else { "" };
            let visible = if suffix_fits.get() && !visible.is_empty() {
                format!("{visible} · {extra}")
            } else {
                visible.to_owned()
            };
            if let Some(note) = &sign_in_note {
                let detail = button_detail(&visible, &tooltip);
                let message = if detail.is_empty() {
                    note.clone()
                } else {
                    format!("{detail}\n{note}")
                };
                return crate::app::native_sidebar::tooltips::compact_card_tooltip(
                    message, 260.0, window, cx,
                );
            }
            match button_tooltip(&visible, &tooltip, "") {
                Some(tip) => tip(window, cx),
                None => cx.new(|_| gpui::Empty).into(),
            }
        });
    if kind == "model"
        && let Some(icon) = values["agentIcon"].as_str()
    {
        let color = agent_accent(icon, appearance);
        let indicator = values["accountIndicator"]
            .as_str()
            .filter(|value| !value.is_empty());
        let logo = svg()
            .path(format!("agent-icons/{icon}.svg"))
            .text_color(gpui::rgb(color));
        // CDXC:AgentProviders 2026-12-24 DECISION:
        // User: "we moved the number/letters outside of the icon and it's not nice. same in the bottom of sidebar".
        // Once the session is bound to an account, its letters sit on the pill's logo: the logo
        // grows to 19.2px and dims to 0.3, the letters are centred on it in the account monospace,
        // semibold, muted except on Codex. A session without a bound account keeps the plain 14px
        // logo. Supersedes the letters beside the logo of 2026-12-23 (Q2389 A). The phone's
        // OptionPills.tsx draws the same.
        // CDXC:AgentProviders 2026-11-21 DECISION:
        // User: an account with an issue gets "a small dot top right of the account's icon" instead of
        // its name turning yellow. It stays here after the calmer accounts list took it off the
        // sidebar's tiles (2026-12-23): here it means sending won't work. A session bound to an account that needs signing in on its
        // computer (Q4198 A; the tooltip says where) keeps the letters' usual colour and the mark
        // wears the Space tile's 4pt dot (native_sidebar/status.rs `corner_dot`) in Settings >
        // Accounts' Needs sign-in amber.
        let issue_dot = || {
            signed_out.then(|| {
                crate::app::native_sidebar::status::corner_dot(
                    gpui::Hsla::from(gpui::rgb(if appearance.light {
                        0xb45309
                    } else {
                        0xfcd34d
                    })),
                    scale,
                    appearance.composer_background,
                    Some((
                        appearance.composer_background.blend(appearance.border),
                        format!("chat-{kind}-picker").into(),
                    )),
                )
            })
        };
        item = item.child(match indicator {
            Some(indicator) => crate::app::window::native_modal_kit::lettered_mark(
                logo.size_full(),
                indicator.to_owned(),
                if icon == "codex" {
                    gpui::Hsla::from(gpui::rgb(if appearance.light {
                        0x285b8c
                    } else {
                        0x7db8fb
                    }))
                } else {
                    appearance.muted
                },
                crate::app::native_chat::fonts::CHAT_MONO,
                scale,
            )
            .mr(px(2.0 * scale))
            .children(issue_dot()),
            None => div()
                .relative()
                .flex_shrink_0()
                .mr(px(2.0 * scale))
                .child(logo.size(px(14.0 * scale)))
                .children(issue_dot()),
        });
    }
    item = item
        .when(!loading, |item| {
            item.child(
                div()
                    .relative()
                    .min_w_0()
                    // CDXC:SessionChat 2026-12-23 WHY: In a pane too narrow for both, the name is cut first and the effort stays whole ("we have to keep effort shown please always", CDXC:Experience 2026-11-15); the tooltip has the whole name.
                    .flex_shrink(1000.0)
                    .text_ellipsis()
                    .child(display.to_owned())
                    .child(measure_pill_text(display.to_owned(), scale, name_box)),
            )
        })
        .when_some(suffix, |item, suffix| {
            item.child(
                div()
                    .min_w_0()
                    .text_ellipsis()
                    .text_color(appearance.muted.opacity(0.8))
                    .relative()
                    .child(measure_pill_text(suffix.clone(), scale, suffix_box))
                    .child(suffix),
            )
        })
        .when(loading, |item| {
            item.child(
                div()
                    .w(px(if kind == "model" { 52.0 } else { 36.0 } * scale))
                    .h(px(10.0 * scale))
                    .rounded_full()
                    .bg(appearance.primary.opacity(0.24)),
            )
        });
    if (kind == "options" || merged) && !loading {
        for (key, icon) in [("fast", "bolt"), ("plan", "map")] {
            if values[key] == true {
                item = item.child(
                    svg()
                        .path(format!("titlebar/{icon}.svg"))
                        .size(px(12.0 * scale))
                        .text_color(appearance.primary),
                );
            }
        }
    }
    item = item.child(
        svg()
            .path("titlebar/chevron-down.svg")
            .size(px(12.0 * scale))
            .flex_shrink_0()
            .text_color(appearance.primary),
    );
    item.on_click(
        cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
            chat.menu_from_pill = !event.is_keyboard();
            if merged {
                chat.show_model_menu(bounds.get(), window, cx);
            } else if kind != "options" || !loading {
                chat.show_option_menu(kind, bounds.get(), window, cx);
            }
            chat.menu_from_pill = false;
        }),
    )
    // The pill's own box, which its menu lines up with (4px away, right edges equal). Pinned with
    // insets rather than `size_full`: an absolute child without insets sits at the content start,
    // which equals the pill's edge here only because the pill centres its content; the working
    // row's pills measured 7px off that way (chat_pills.rs).
    .child(
        canvas(
            move |bounds, _, _| {
                measured.set(bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset(px(0.0)),
    )
    .into_any_element()
}

impl NativeChatView {
    /// `optionLabels`, plus the picker's pill label when this agent has the merged model picker.
    fn option_pill_values(&self) -> Value {
        let mut values = self.snapshot["optionLabels"].clone();
        if self.snapshot["modelMenu"].is_object() && values.is_object() {
            values["modelMenu"] = serde_json::json!({"pill": self.snapshot["modelMenu"]["pill"]});
        }
        values
    }

    /// The pills' width with nothing cut.
    pub(super) fn option_pills_width(
        &self,
        appearance: &ChatAppearance,
        window: &gpui::Window,
    ) -> f32 {
        let values = &self.option_pill_values();
        let merged = values["modelMenu"].is_object();
        let scale = appearance.scale;
        let mut style = window.text_style();
        style.font_family = appearance.font.clone().into();
        let text_width = |label: &str| {
            window
                .text_system()
                .shape_line(
                    label.to_owned().into(),
                    px(13.0 * scale),
                    &[style.to_run(label.len())],
                    None,
                )
                .width
                .as_f32()
        };
        let measure = |kind: &str| {
            let label = values[if kind == "model" { "model" } else { "options" }]
                .as_str()
                .unwrap_or_default();
            let pill = &values["modelMenu"]["pill"];
            let label = pill["label"]
                .as_str()
                .filter(|_| kind == "model")
                .unwrap_or(label);
            // The merged pill's muted suffix, with the 4px gap that sets it off from the name.
            let suffix = pill["suffix"]
                .as_str()
                .filter(|_| kind == "model" && !label.is_empty())
                .map_or(0.0, |suffix| text_width(suffix) + 4.0 * scale);
            let text_width = if label.is_empty() {
                (if kind == "model" { 52.0 } else { 36.0 }) * scale
            } else {
                text_width(label) + suffix
            };
            let agent = if kind == "model" && values["agentIcon"].is_string() {
                if values["accountIndicator"]
                    .as_str()
                    .is_some_and(|v| !v.is_empty())
                {
                    26.0
                } else {
                    20.0
                }
            } else {
                0.0
            };
            let badges = if (kind == "options" || merged) && !label.is_empty() {
                ["fast", "plan"]
                    .iter()
                    .filter(|key| values[**key] == true)
                    .count() as f32
                    * 16.0
            } else {
                0.0
            };
            (text_width + (36.0 + agent + badges) * scale).min(pill_max_width(kind) * scale)
        };
        if values["showModel"] != true {
            return 0.0;
        }
        let mut width = measure("model");
        if let Some(name) = values["agentChip"]["name"].as_str() {
            width += text_width(name)
                + (AGENT_CHIP_PADDING * 2.0 + AGENT_TILE + AGENT_CHIP_GAP + 2.0) * scale;
        }
        if values["showOptions"] == true && !merged {
            width += measure("options") + 2.0 * scale;
        }
        if super::mode_section::has_button(&self.snapshot) {
            let note = values["modeNote"]
                .as_str()
                .map_or(0.0, |note| text_width(note) + 4.0 * scale);
            width += super::mode_button::WIDTH * scale + note + 2.0 * scale;
        }
        width - self.option_pills_lead_in(values) * scale
    }

    /// CDXC:SessionChat 2026-12-23 WHY: The first pill's icon sits right under the first letter of the text (`PAD` + `TEXT_INSET`, 14px from the border). The pill carries its own padding (its hover background) before the icon, so the row is pulled left by what that padding has over `TEXT_INSET`. Replaces the 2026-11-14 rule, which lined the icon up with a square Send button the box no longer has.
    fn option_pills_lead_in(&self, values: &Value) -> f32 {
        (self.first_pill_padding(values) - super::composer_rows::TEXT_INSET).max(0.0)
    }

    fn first_pill_padding(&self, values: &Value) -> f32 {
        if values["agentChip"]["name"].as_str().is_some() {
            AGENT_CHIP_PADDING
        } else if values["showModel"] == true {
            PILL_PADDING
        } else if values["showOptions"] == true
            && !values["modelMenu"].is_object()
            && self.snapshot["composerOverflow"]["optionsOverflowed"] != true
        {
            PILL_PADDING
        } else {
            0.0
        }
    }

    pub(super) fn render_option_pills(
        &self,
        model: &str,
        options: &str,
        appearance: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let values = &self.option_pill_values();
        let merged = values["modelMenu"].is_object();
        let open =
            |kind: &str| self.chat_menu_is_open(super::menu_toggle::option_pill_trigger_id(kind));
        div()
            .flex()
            .min_w_0()
            .ml(px(-self.option_pills_lead_in(values) * appearance.scale))
            .overflow_hidden()
            .items_center()
            .gap(px(2.0 * appearance.scale))
            .text_size(px(13.0 * appearance.scale))
            .text_color(appearance.primary)
            .when_some(values["agentChip"]["name"].as_str(), |item, name| {
                item.child(agent_chip(
                    name,
                    values["agentChip"]["icon"].as_str(),
                    appearance,
                ))
            })
            .when(values["showModel"] == true, |item| {
                item.child(pill(
                    "model",
                    model,
                    values,
                    open("model"),
                    appearance,
                    cx,
                    Some(self.model_pill_bounds.clone()),
                ))
            })
            .when(super::mode_section::has_button(&self.snapshot), |item| {
                item.child(super::mode_button::mode_button(
                    values,
                    open("mode"),
                    appearance,
                    cx,
                ))
            })
            .when(
                values["showOptions"] == true
                    && !merged
                    && self.snapshot["composerOverflow"]["optionsOverflowed"] != true,
                |item| {
                    item.child(pill(
                        "options",
                        options,
                        values,
                        open("options"),
                        appearance,
                        cx,
                        None,
                    ))
                },
            )
            .into_any_element()
    }
}

/// The widest a pill grows before its text is cut: the model name gets the room, since it is the
/// longest label (provider/model), the options pill stays compact.
fn pill_max_width(kind: &str) -> f32 {
    match kind {
        "model" => 320.0,
        _ => 160.0,
    }
}

/// The agent's accent, with the white and near-white ones turned to ink on a light theme.
pub(super) fn agent_accent(icon: &str, appearance: &ChatAppearance) -> u32 {
    let color = crate::app::helpers::workspace_tab_agent_icon_accent_color(icon);
    if appearance.light && matches!(color, 0xffffff | 0xedecec) {
        0x27272a
    } else {
        color
    }
}

const AGENT_CHIP_PADDING: f32 = 8.0;
/// A pill's inner padding either side of its label.
const PILL_PADDING: f32 = 10.0;
const AGENT_TILE: f32 = 14.0;
const AGENT_CHIP_GAP: f32 = 4.0;

/// Who the chat talks to (`optionLabels.agentChip`), before the model pill: the name's initial on
/// a tile in the agent's colour, then the name. It is a label, not a control.
fn agent_chip(name: &str, icon: Option<&str>, appearance: &ChatAppearance) -> AnyElement {
    let scale = appearance.scale;
    div()
        .flex_shrink_0()
        .h(px(24.0 * scale))
        .px(px(AGENT_CHIP_PADDING * scale))
        .flex()
        .items_center()
        .gap(px(AGENT_CHIP_GAP * scale))
        .child(
            div()
                .size(px(AGENT_TILE * scale))
                .flex_shrink_0()
                .rounded(px(3.0 * scale))
                .bg(icon.map_or(appearance.muted, |icon| {
                    gpui::rgb(agent_accent(icon, appearance)).into()
                }))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.0 * scale))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(gpui::rgb(0x111111))
                .child(name.chars().take(1).collect::<String>()),
        )
        .child(
            div()
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(name.to_owned()),
        )
        .into_any_element()
}

/// Whether the model pill opens the model pop-up, which Option+P opens too.
fn merged_menu(values: &Value) -> bool {
    values["modelMenu"].is_object()
}
