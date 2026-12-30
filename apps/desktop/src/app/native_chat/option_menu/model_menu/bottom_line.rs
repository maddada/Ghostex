//! The one line under the models: the effort slider, then Context, Mode and Fast as small buttons
//! and the ⓘ that says what the icons and the keys do.
//!
//! CDXC:ModelPicker 2026-12-30 DECISION:
//! User, on the slider with its own rows under it: "this stuff is too bulky ... we can do something about the bottom there". Of five slimmer bottoms they picked "All on one line", with "do an i icon for the hotkeys tooltip ... say there what other icons do" and "remove the infinity icon next to the word high". So Mode and Fast are icons here, the key reminder lives in the ⓘ, and Ultracode is the slider's last stop. Supersedes the Mode row (2026-12-23), the labeled Reasoning and Fast halves (2026-12-15) and the key line along the card's edge. Account and an agent's own settings keep their labeled buttons on a second line.

use super::super::super::mode_section;
use super::super::window::ChatOptionMenuPanel;
use super::mode_row::MODE_FLYOUT;
use super::style::{ITEM_RADIUS, MODE_NOTE_HEIGHT, Palette, TRAIT_ROW_HEIGHT};
use crate::app::native_chat::appearance::ChatAppearance;
use crate::app::window::native_modal_kit::{EffortLook, EffortStep, effort_slider};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, Hsla, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Svg,
    Window, div, px, svg,
};
use gpui_component::ElementExt as _;
use serde_json::Value;
use std::rc::Rc;

/// The line's height with its hairline and padding.
pub(super) const LINE_HEIGHT: f32 = 40.0;
const BUTTON: f32 = 26.0;
const HELP_WIDTH: f32 = 272.0;

/// Whether a footer setting stands on the slider's line; the others get a line of their own.
pub(super) fn on_the_line(setting: &Value) -> bool {
    matches!(setting["id"].as_str(), Some("context" | "fastMode"))
}

/// A button on the line; its caller adds what it shows and does.
fn line_button(
    id: impl Into<gpui::ElementId>,
    lit: bool,
    disabled: bool,
    scale: f32,
    palette: &Palette,
) -> Stateful<Div> {
    let hover = palette.ink(0.08);
    div()
        .id(id)
        .role(gpui::Role::MenuItem)
        .flex_shrink_0()
        .min_w(px(BUTTON * scale))
        .h(px(BUTTON * scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ITEM_RADIUS * scale))
        .when(lit, |button| button.bg(palette.ink(0.11)))
        .when(disabled, |button| button.opacity(0.42).cursor_default())
        .when(!disabled, |button| {
            button
                .cursor_pointer()
                .when(!lit, |button| button.hover(move |style| style.bg(hover)))
        })
}

/// A button's tooltip: its words, wrapped, and its key.
fn button_tooltip(
    text: String,
    letter: Option<&'static str>,
    scale: f32,
) -> impl Fn(&mut Window, &mut gpui::App) -> gpui::AnyView + 'static {
    move |window, cx| {
        let text = text.clone();
        gpui_component::tooltip::Tooltip::element(move |_, _| {
            div()
                .max_w(px(220.0 * scale))
                .whitespace_normal()
                .line_clamp(gpui_component::tooltip::TOOLTIP_MAX_LINES)
                .text_ellipsis()
                .child(text.clone())
        })
        .keys(letter.unwrap_or_default())
        .build(window, cx)
    }
}

impl ChatOptionMenuPanel {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_bottom_line(
        &self,
        view: &Value,
        active: usize,
        shake: f32,
        appearance: &ChatAppearance,
        palette: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let state = self.model_menu.as_ref()?;
        let scale = appearance.scale;
        // With a search field letters search, so none is named (`BUTTON_LETTERS`).
        let letters = view["searchEnabled"] != true;
        let locked = view["disabled"] == true;
        let footer = state.footer_start();

        let effort = state.display_effort(self.menu.read(cx).model_effort.as_deref());
        let steps = EffortStep::from_choices(&effort["choices"]);
        let current = effort["choices"]
            .as_array()
            .and_then(|choices| choices.iter().position(|choice| choice["selected"] == true));
        let none = effort["valueLabel"]
            .as_str()
            .unwrap_or("Default")
            .to_owned();
        let values: Vec<String> = steps.iter().map(|step| step.value.clone()).collect();
        let panel = cx.weak_entity();
        let slider = effort_slider(
            "model-menu-effort",
            steps,
            current,
            none,
            &state.effort_drag,
            EffortLook {
                text: palette.text,
                muted: palette.muted,
                ink: palette.ink(1.0),
                scale,
                disabled: locked || effort["disabled"] == true,
                takes_focus: false,
            },
            Rc::new(move |index, secondary, _, cx| {
                let Some(value) = values.get(index).cloned() else {
                    return;
                };
                let _ = panel.update(cx, |panel, cx| panel.set_model_effort(value, secondary, cx));
            }),
            window,
            cx,
        );

        let mut line = div()
            .h(px(TRAIT_ROW_HEIGHT * scale))
            .pl(px(8.0 * scale))
            .pr(px(2.0 * scale))
            .flex()
            .items_center()
            .gap(px(3.0 * scale))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .left(px(shake * scale))
                    .child(slider),
            );

        let open = state
            .flyout
            .filter(|_| self.menu.read(cx).windows.len() > self.depth + 1);
        state
            .button_tops
            .borrow_mut()
            .resize(state.traits().len(), gpui::Pixels::default());
        let (mut context, mut fast) = (None, None);
        for (index, setting) in state.traits().iter().enumerate() {
            if !on_the_line(setting) {
                continue;
            }
            let button = self.render_line_setting(
                index,
                setting,
                open == Some(index) || active == footer + index,
                locked || setting["disabled"] == true,
                letters,
                scale,
                palette,
                cx,
            );
            if setting["id"] == "fastMode" {
                fast = Some(button);
            } else {
                context = Some(button);
            }
        }
        // Mode, Context, Fast, ⓘ: the order Left and Right walk them in.
        let mode = &view["mode"];
        let note = mode["note"].as_str().map(str::to_owned);
        if let Some(stop) = state.mode_stop() {
            let value = mode["value"].as_str().unwrap_or_default();
            let label = mode["label"]
                .as_str()
                .filter(|label| !label.is_empty())
                .unwrap_or("Choose…");
            let words = format!("Mode: {label}");
            let top = state.mode_top.clone();
            let is_open = open == Some(MODE_FLYOUT);
            line = line.child(
                line_button(
                    "model-menu-mode",
                    is_open || active == stop,
                    false,
                    scale,
                    palette,
                )
                .on_prepaint(move |bounds, _, _| top.set(bounds.top()))
                .aria_label(words.clone())
                .aria_expanded(is_open)
                .tooltip(button_tooltip(
                    words,
                    super::keys::button_letter("mode").filter(|_| letters),
                    scale,
                ))
                .on_click(
                    cx.listener(|panel, _, window, cx| panel.open_model_mode_list(window, cx)),
                )
                .child(mode_icon(value, appearance.light, scale)),
            );
        }
        line = line.children(context).children(fast).child(render_help(
            view,
            &effort,
            scale,
            appearance.light,
            palette,
        ));

        Some(
            div()
                .flex_shrink_0()
                .border_t_1()
                .border_color(palette.ink(0.08))
                .px(px(4.0 * scale))
                .pt(px(4.0 * scale))
                .pb(px(5.0 * scale))
                .text_size(px(12.0 * scale))
                .child(line)
                .when_some(note, |area, note| {
                    area.child(
                        div()
                            .h(px(MODE_NOTE_HEIGHT * scale))
                            .px(px(8.0 * scale))
                            .text_size(px(11.0 * scale))
                            .line_height(px(14.0 * scale))
                            .text_color(palette.muted)
                            .truncate()
                            .child(note),
                    )
                })
                .children(self.render_model_traits(view, active, appearance, palette, window, cx))
                .into_any_element(),
        )
    }

    /// Context (its value) or Fast (the bolt).
    #[allow(clippy::too_many_arguments)]
    fn render_line_setting(
        &self,
        index: usize,
        setting: &Value,
        lit: bool,
        disabled: bool,
        letters: bool,
        scale: f32,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label = setting["label"].as_str().unwrap_or_default();
        let value = setting["valueLabel"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let fast = setting["id"] == "fastMode";
        let on = fast && value == "On";
        let spoken = format!("{label}: {value}");
        let mut words = match (fast, on) {
            (true, true) => "Fast is on".to_owned(),
            (true, false) if setting["disabled"] == true => "Fast can't be used here".to_owned(),
            (true, false) => "Fast is off".to_owned(),
            (false, _) => label.to_owned(),
        };
        // The core's note: Codex keeps Fast for new sessions too.
        if let Some(hint) = setting["hint"].as_str() {
            words.push('\n');
            words.push_str(hint);
        }
        let letter = setting["icon"]
            .as_str()
            .and_then(super::keys::button_letter)
            .filter(|_| letters);
        let tops = self
            .model_menu
            .as_ref()
            .map(|state| state.button_tops.clone())
            .unwrap_or_default();
        line_button(("model-menu-setting", index), lit, disabled, scale, palette)
            .on_prepaint(move |bounds, _, _| {
                if let Some(top) = tops.borrow_mut().get_mut(index) {
                    *top = bounds.top();
                }
            })
            .aria_label(spoken)
            .tooltip(button_tooltip(words, letter, scale))
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.activate_model_button(index, false, window, cx)
            }))
            // Right-click takes the other scope from a click's, where the agent can.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |panel, _, window, cx| {
                    panel.activate_model_button(index, true, window, cx)
                }),
            )
            .map(|button| {
                if fast {
                    // On is filled and yellow, like a favorite's star: the pill marker's tone is
                    // nearly the outline's gray in Flow, so on and off looked the same.
                    let (path, color) = if on {
                        ("modals/space-editor/bolt-filled.svg", palette.star)
                    } else {
                        ("titlebar/bolt.svg", palette.muted)
                    };
                    button.child(icon(path, color, scale))
                } else {
                    button
                        .px(px(5.0 * scale))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(value)
                }
            })
            .into_any_element()
    }
}

/// The ⓘ: what each icon on this card does, then the keys. Icons the card doesn't show are left out.
fn render_help(
    view: &Value,
    effort: &Value,
    scale: f32,
    light: bool,
    palette: &Palette,
) -> AnyElement {
    // What a higher level costs, in the core's words (Claude).
    let intro = effort["intro"]
        .as_str()
        .or_else(|| view["effort"]["intro"].as_str())
        .map(str::to_owned);
    let muted = palette.muted;
    let mut icons: Vec<(&'static str, Hsla, &'static str)> = Vec::new();
    let mode = view["mode"].is_object().then(|| {
        view["mode"]["value"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    });
    if let Some(mode) = &mode {
        icons.push((
            mode_section::mode_icon(mode),
            mode_section::mode_color(mode, light).into(),
            "Mode: what it may do without asking",
        ));
    }
    icons.push((
        "titlebar/bolt.svg",
        muted,
        "Fast: quicker answers, on or off",
    ));
    icons.push((
        "titlebar/star.svg",
        muted,
        "Favorite: keeps it under the star tab",
    ));
    if view["refresh"].is_object() {
        icons.push(("titlebar/refresh.svg", muted, "Fetch latest models"));
    }
    if view["addAgent"] == true {
        icons.push(("titlebar/plus.svg", muted, "Add agents"));
    }
    // Enter picks the way Settings > Chat > Picking a model says, Alt+Enter the other way.
    let (here, everywhere) = ("Use only in this chat", "Use here and in new chats");
    let mut keys = vec![("↑↓", "Model"), ("←→", "Effort"), ("Tab", "Agent")];
    match (
        view["sessionScope"] == true,
        view["pickSessionOnly"] == true,
    ) {
        (true, false) => keys.extend([("Enter", everywhere), ("Alt+Enter", here)]),
        (true, true) => keys.extend([("Enter", here), ("Alt+Enter", everywhere)]),
        (false, _) => keys.push(("Enter", "Use it")),
    }
    let spoken: SharedString = icons
        .iter()
        .map(|(_, _, words)| (*words).to_owned())
        .chain(keys.iter().map(|(key, does)| format!("{key}: {does}")))
        .collect::<Vec<_>>()
        .join(". ")
        .into();
    let line = palette.ink(0.1);
    line_button("model-menu-help", false, false, scale, palette)
        .cursor_default()
        .aria_label(spoken)
        .tooltip(move |window, cx| {
            let (icons, keys, intro) = (icons.clone(), keys.clone(), intro.clone());
            gpui_component::tooltip::Tooltip::element(move |_, _| {
                let row = || {
                    div()
                        .h(px(18.0 * scale))
                        .flex()
                        .items_center()
                        .gap(px(8.0 * scale))
                };
                div()
                    .w(px(HELP_WIDTH * scale))
                    .py(px(2.0 * scale))
                    .flex()
                    .flex_col()
                    .text_size(px(12.0 * scale))
                    .when_some(intro.clone(), |help, intro| {
                        help.child(
                            div()
                                .pb(px(4.0 * scale))
                                .whitespace_normal()
                                .line_height(px(16.0 * scale))
                                .text_color(muted)
                                .child(intro),
                        )
                    })
                    .children(icons.iter().map(|&(path, color, words)| {
                        row()
                            .child(icon(path, color, scale))
                            .child(div().min_w_0().truncate().child(words))
                    }))
                    .child(div().my(px(5.0 * scale)).h(px(1.0)).bg(line))
                    .children(keys.iter().map(|(key, does)| {
                        row()
                            .child(
                                div()
                                    .w(px(74.0 * scale))
                                    .flex_shrink_0()
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(crate::hotkey_label::key_cap_label(key)),
                            )
                            .child(div().min_w_0().truncate().text_color(muted).child(*does))
                    }))
            })
            .build(window, cx)
        })
        .child(icon("titlebar/info-circle.svg", muted, scale))
        .into_any_element()
}

fn icon(path: &'static str, color: Hsla, scale: f32) -> Svg {
    svg()
        .path(path)
        .size(px(14.0 * scale))
        .flex_shrink_0()
        .text_color(color)
}

fn mode_icon(value: &str, light: bool, scale: f32) -> Svg {
    svg()
        .path(mode_section::mode_icon(value))
        .w(px(15.0 * scale))
        .h(px(13.0 * scale))
        .flex_shrink_0()
        .text_color(mode_section::mode_color(value, light))
}
