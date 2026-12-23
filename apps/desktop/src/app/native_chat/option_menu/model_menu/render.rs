use super::super::window::ChatOptionMenuPanel;
use super::footer::{BUTTON_PADDING, ICON_SIZE, VALUE_GAP, compact_buttons};
use super::style::{
    BAR_HEIGHT, BUTTON_GAP, CARD_WIDTH, ERROR_HEIGHT, HINTS_HEIGHT, ITEM_RADIUS, MIN_LIST_HEIGHT,
    Palette, ROW_GAP, SEARCH_HEIGHT, TRAIT_ROW_HEIGHT, button_lines,
};
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::native_chat::appearance::ChatAppearance;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px, svg, uniform_list,
};
use gpui_component::ElementExt as _;
use gpui_component::input::Input;
use serde_json::{Value, json};

/// A long tooltip (a model's description, a footer button's note from the core, a "Not applied"
/// reason) wraps at this width; a shorter one sizes to its text. It is a constant, never read from
/// the window: with glass on the bubble is drawn again in the frosted tooltip window, which is only
/// as wide as the bubble itself, so a cap taken from that width came out short of the text and
/// wrapped it. The overlay still narrows the bubble to the picker's own room.
const HINT_TOOLTIP_WIDTH: f32 = 220.0;

/// An agent's logo in its brand tone; a white mark turns dark on the light surface.
fn agent_logo(icon: &str, appearance: &ChatAppearance) -> gpui::Svg {
    let color = crate::app::helpers::workspace_tab_agent_icon_accent_color(icon);
    let color = if appearance.light && matches!(color, 0xffffff | 0xedecec) {
        0x27272a
    } else {
        color
    };
    svg()
        .path(format!("agent-icons/{icon}.svg"))
        .flex_shrink_0()
        .text_color(gpui::rgb(color))
}

impl ChatOptionMenuPanel {
    fn render_model_tabs(
        &mut self,
        view: &Value,
        appearance: &ChatAppearance,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let bar = div()
            .flex_shrink_0()
            .h(px(BAR_HEIGHT * scale))
            .px(px(4.0 * scale))
            .border_b_1()
            .border_color(palette.ink(0.08))
            .flex()
            .items_center()
            .gap(px(ROW_GAP * scale));
        // CDXC:Drafts 2026-11-30 DECISION: User: "If too many agents to fit the we need to make the list of agents scrollable". The tabs scroll sideways (the wheel too) while the "+" stays at the right end, and the open tab is brought into view when it changes (Tab and Shift+Tab walk past the edge). The tabs and their order come from the core (`picker::agent_tabs`).
        let tabs = view["tabs"].as_array().cloned().unwrap_or_default();
        let open_tab = tabs
            .iter()
            .position(|tab| tab["active"] == true)
            // Its place too, so a reorder in Settings > Agents brings it into view again.
            .map(|index| {
                (
                    index,
                    format!("{index}:{}", tabs[index]["id"].as_str().unwrap_or_default()),
                )
            });
        // Every tab is 32px with a 2px gap, so the offset that shows the open tab is worked out
        // here, on the first frame too: `ScrollHandle::scroll_to_item` waits for a frame that has
        // laid the tabs out, which a re-placed card does not draw again by itself.
        let refresh_in_bar = refresh_in_tab_row(view);
        let strip_width = (CARD_WIDTH
            - 2.0
            - 8.0
            - if view["addAgent"] == true {
                32.0 + ROW_GAP
            } else {
                0.0
            }
            - if refresh_in_bar { 32.0 + ROW_GAP } else { 0.0 })
            * scale;
        let tab_scroll = match self.model_menu.as_mut() {
            Some(state) => {
                if let Some((index, id)) = open_tab
                    && state.tab_in_view.as_deref() != Some(id.as_str())
                {
                    let left = index as f32 * (32.0 + ROW_GAP) * scale;
                    let right = left + 32.0 * scale;
                    let shown = -state.tab_scroll.offset().x.as_f32();
                    let start = if left < shown {
                        left
                    } else if right > shown + strip_width {
                        right - strip_width
                    } else {
                        shown
                    };
                    state
                        .tab_scroll
                        .set_offset(gpui::point(px(-start.max(0.0)), px(0.0)));
                    state.tab_in_view = Some(id);
                }
                state.tab_scroll.clone()
            }
            None => gpui::ScrollHandle::new(),
        };
        let mut strip = div()
            .id("model-menu-tab-strip")
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(ROW_GAP * scale))
            .overflow_x_scroll()
            .track_scroll(&tab_scroll);
        for (index, tab) in tabs.iter().enumerate() {
            let active = tab["active"] == true;
            let id = tab["id"].clone();
            let name = tab["name"].as_str().unwrap_or_default().to_owned();
            // CDXC:SessionChat 2026-09-24 DECISION:
            // User: show a handoff icon where switching to another agent means another agent CLI, but "don't show the icon for handover so much, just show it on the agent icons up top": another agent's tab carries a small badge and the model rows carry none. A draft switches agents without a handoff, so it shows none.
            let handoff = tab["handoff"] == true;
            let tooltip = if handoff {
                format!("{name}: picking a model hands off to {name}")
            } else {
                name.clone()
            };
            let hover = palette.ink(0.06);
            let icon = match tab["icon"].as_str() {
                Some(icon) => agent_logo(icon, appearance).size(px(16.0 * scale)),
                None => svg()
                    .path("titlebar/star-filled.svg")
                    .size(px(15.0 * scale))
                    .text_color(if active { palette.text } else { palette.muted }),
            };
            strip = strip.child(
                div()
                    .id(("model-menu-tab", index))
                    .flex_shrink_0()
                    .role(gpui::Role::Tab)
                    .aria_label(name)
                    .relative()
                    .size(px(32.0 * scale))
                    .rounded(px(ITEM_RADIUS * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!active, |tab| tab.hover(move |style| style.bg(hover)))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tooltip.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |panel, _, _, cx| {
                        panel.model_menu_send(
                            json!({"type":"modelMenuView","tab":id,"query":""}),
                            cx,
                        );
                    }))
                    .child(icon.opacity(if active { 1.0 } else { 0.72 }))
                    .when(handoff, |tab| {
                        tab.child(
                            div()
                                .absolute()
                                .right(px(3.0 * scale))
                                .bottom(px(3.0 * scale))
                                .size(px(12.0 * scale))
                                .rounded_full()
                                .bg(palette.surface)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    svg()
                                        .path("titlebar/switch-horizontal.svg")
                                        .size(px(9.0 * scale))
                                        .text_color(palette.muted),
                                ),
                        )
                    })
                    // The 32px tab sits centred in the 40px bar, so 4px below it is the bar's own hairline.
                    .when(active, |tab| {
                        tab.child(
                            div()
                                .absolute()
                                .bottom(px(-4.0 * scale))
                                .left(px(6.0 * scale))
                                .right(px(6.0 * scale))
                                .h(px(2.0 * scale))
                                .rounded(px(1.0 * scale))
                                .bg(palette.accent),
                        )
                    }),
            );
        }
        // The "+" at the row's right end: Settings > Agents, where more agents are installed or
        // turned on (CDXC:AgentLauncher 2026-11-21 in gx-chat-core menus/picker/projection.rs).
        let mut bar = bar.child(strip);
        if refresh_in_bar {
            if let Some(button) = self.render_model_refresh(view, scale, false, palette, cx) {
                bar = bar.child(button);
            }
        }
        if view["addAgent"] == true {
            let hover = palette.ink(0.06);
            bar = bar.child(
                div()
                    .id("model-menu-add-agent")
                    .role(gpui::Role::Button)
                    .aria_label("Add agents")
                    .flex_shrink_0()
                    .size(px(32.0 * scale))
                    .rounded(px(ITEM_RADIUS * scale))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Add agents in Settings > Agents")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|panel, _, _, cx| {
                        panel.model_menu_send(json!({"type":"openAgentSettings"}), cx);
                        panel.menu.update(cx, |menu, cx| menu.close(None, cx));
                    }))
                    .child(
                        svg()
                            .path("titlebar/plus.svg")
                            .size(px(15.0 * scale))
                            .text_color(palette.muted),
                    ),
            );
        }
        bar.into_any_element()
    }

    fn render_model_row(
        &self,
        index: usize,
        row: &Value,
        active: bool,
        appearance: &ChatAppearance,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if row["sideList"].is_object() {
            return self.render_model_side_list_row(index, row, active, appearance, palette, cx);
        }
        let scale = appearance.scale;
        let label = row["label"].as_str().unwrap_or_default().to_owned();
        let description = row["description"]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        let selected = row["selected"] == true;
        let favorite = row["favorite"] == true;
        // A "Start with <agent>" row starts an agent on its own model, so it has nothing to star.
        let starrable = row["start"] != true;
        let key = row["key"].clone();
        let name = div()
            .flex_shrink_0()
            .max_w_full()
            .truncate()
            .text_size(px(12.5 * scale))
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(label.clone());
        // Favorites mix agents, so each row leads with its agent's logo on the model's one line.
        let body = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(8.0 * scale))
            .when(row["showAgent"] == true, |body| {
                body.child(
                    agent_logo(row["icon"].as_str().unwrap_or_default(), appearance)
                        .size(px(14.0 * scale)),
                )
            })
            .child(name);
        // CDXC:SessionChat 2026-09-24 DECISION:
        // User: a model's description is not written next to it in the picker; an info-circle icon that appears when the row is hovered shows it on hover instead (replaces the eye of 2026-09-22).
        let about = description.map(|description| {
            let about_hover = palette.ink(0.08);
            div()
                .id(("model-menu-about", index))
                .role(gpui::Role::Button)
                .aria_label(format!("About {label}"))
                .flex_shrink_0()
                .size(px(22.0 * scale))
                .rounded(px(ITEM_RADIUS * scale))
                .flex()
                .items_center()
                .justify_center()
                .opacity(if active { 1.0 } else { 0.0 })
                .hover(move |style| style.bg(about_hover))
                .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                // The picker is its own small window and a tooltip cannot draw past it, so the text wraps
                // at a width that fits inside that window instead of running off its edge on one line.
                .tooltip_stays_on_press()
                .tooltip(move |window, cx| {
                    let description = description.clone();
                    gpui_component::tooltip::Tooltip::element(move |_, _| {
                        div()
                            .max_w(px(HINT_TOOLTIP_WIDTH * scale))
                            .whitespace_normal()
                            .child(description.clone())
                    })
                    .build(window, cx)
                })
                .child(
                    svg()
                        .path("titlebar/info-circle.svg")
                        .size(px(13.0 * scale))
                        .text_color(palette.muted),
                )
        });
        let star_hover = palette.ink(0.08);
        let item = div()
            .id(("model-menu-row", index))
            .role(gpui::Role::MenuItemRadio)
            .aria_label(label)
            .px(px(8.0 * scale))
            .py(px(4.0 * scale))
            .rounded(px(ITEM_RADIUS * scale))
            .flex()
            .items_center()
            .gap(px(10.0 * scale))
            // The selected row's ring is a border every row reserves, so rows keep one height.
            .border_1()
            .border_color(if selected {
                palette.ink(0.09)
            } else {
                gpui::transparent_black()
            })
            .when(selected, |item| item.bg(palette.ink(0.11)))
            .when(active && !selected, |item| item.bg(palette.ink(0.05)))
            // Hover moves the keyboard cursor instead of painting its own wash, so two rows never look lit.
            .on_mouse_move(cx.listener(move |panel, _, _, cx| {
                if let Some(state) = panel.model_menu.as_mut()
                    && state.active != index
                {
                    state.active = index;
                    cx.notify();
                }
            }))
            // A click keeps its old meaning; it carries a level only when the keyboard or the Reasoning list moved one.
            // CDXC:SessionChat 2026-10-17 WHY: a pick by mouse closes the pop-up as Enter does and as the phone's sheet does; it used to leave the pop-up open over the composer until the model pill was clicked again.
            .on_click(cx.listener(move |panel, _, _, cx| {
                let effort = panel.model_menu_browsed_effort(index, cx);
                if panel.model_menu_pick(index, false, effort, cx) {
                    panel.menu.update(cx, |menu, cx| menu.close(None, cx));
                }
            }))
            // Right-click takes the other scope from a click's (Settings > Chat > Picking a model), where the agent can.
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |panel, _, _, cx| {
                    let effort = panel.model_menu_browsed_effort(index, cx);
                    if panel.model_menu_pick(index, true, effort, cx) {
                        panel.menu.update(cx, |menu, cx| menu.close(None, cx));
                    }
                }),
            )
            .child(body)
            .children(about)
            .when_some(row["shortcut"].as_u64(), |item, slot| {
                item.child(
                    div()
                        .flex_shrink_0()
                        .px(px(5.0 * scale))
                        .py(px(1.0 * scale))
                        .rounded(px(5.0 * scale))
                        .bg(palette.ink(0.05))
                        .font_family(crate::app::native_chat::fonts::CHAT_MONO)
                        .text_size(px(11.0 * scale))
                        .text_color(palette.muted)
                        .child(if crate::app::native_chat::keyboard::chat_mac_keys() {
                            format!("⌥{slot}")
                        } else {
                            format!("Alt+{slot}")
                        }),
                )
            })
            .when(starrable, |item| {
                item.child(
                    div()
                        .id(("model-menu-star", index))
                        .role(gpui::Role::Button)
                        .aria_label(if favorite { "Remove star" } else { "Star" })
                        .flex_shrink_0()
                        .size(px(22.0 * scale))
                        .rounded(px(ITEM_RADIUS * scale))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(move |style| style.bg(star_hover))
                        .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            cx.stop_propagation();
                            panel
                                .model_menu_send(json!({"type":"modelMenuFavorite","key":key}), cx);
                        }))
                        .child(
                            svg()
                                .path(if favorite {
                                    "titlebar/star-filled.svg"
                                } else {
                                    "titlebar/star.svg"
                                })
                                .size(px(13.0 * scale))
                                .text_color(if favorite {
                                    palette.star
                                } else {
                                    palette.muted
                                }),
                        ),
                )
            });
        // The list measures one item for all of them, so the gap between rows is each item's own padding.
        div().pb(px(ROW_GAP * scale)).child(item).into_any_element()
    }

    fn render_model_traits(
        &self,
        view: &Value,
        traits: &[Value],
        active: usize,
        shake: f32,
        appearance: &ChatAppearance,
        palette: &Palette,
        window: &gpui::Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scale = appearance.scale;
        if traits.is_empty() {
            return None;
        }
        let rows = super::state::footer_start(view);
        let open = self
            .model_menu
            .as_ref()
            .and_then(|state| state.flyout)
            .filter(|_| self.menu.read(cx).windows.len() > self.depth + 1);
        let side_list_chevron = self.menu.read(cx).side_list_place.chevron();
        let mut tray = div()
            .flex_shrink_0()
            .border_t_1()
            .border_color(palette.ink(0.08))
            .p(px(4.0 * scale))
            .flex()
            .flex_col()
            .gap(px(BUTTON_GAP * scale));
        let tops = &self.model_menu.as_ref()?.button_tops;
        tops.borrow_mut()
            .resize(traits.len(), gpui::Pixels::default());
        let per_line = button_lines(traits.len()).1.max(1);
        for (line, settings) in traits.chunks(per_line).enumerate() {
            // CDXC:ModelPicker 2026-12-15 DECISION:
            // User (Q1634, Q1635, Q1647) picked Option A ("Adaptive labeled row") for the bottom
            // reasoning/controls tray: 1 control draws as a full-width labeled menu row, 2 controls
            // draw as two flat labeled halves separated by a short vertical divider line (no boxed
            // frames), and 3+ controls keep the compact centered icon + value bar. Tooltips never
            // repeat a visible label.
            let is_single = settings.len() == 1;
            let is_dual = settings.len() == 2;
            let labeled = is_single || is_dual;
            let compact = if labeled {
                vec![false; settings.len()]
            } else {
                compact_buttons(settings, appearance, window)
            };
            let mut buttons = div().flex().items_center().gap(px(BUTTON_GAP * scale));
            for (offset, setting) in settings.iter().enumerate() {
                if is_dual && offset == 1 {
                    buttons = buttons.child(
                        div()
                            .flex_shrink_0()
                            .w(px(1.0))
                            .h(px(14.0 * scale))
                            .bg(palette.ink(0.12)),
                    );
                }
                let index = line * per_line + offset;
                let icon_only = compact[offset];
                let disabled = setting["disabled"] == true || view["disabled"] == true;
                let label = setting["label"].as_str().unwrap_or_default().to_owned();
                let short_label = match setting["icon"].as_str() {
                    Some("reasoning") => "Reasoning".to_string(),
                    Some("context") => "Context".to_string(),
                    Some("fast") => "Fast".to_string(),
                    Some("plan") => "Plan".to_string(),
                    Some("account") => "Account".to_string(),
                    _ => label.clone(),
                };
                let value = setting["valueLabel"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                let icon = match setting["icon"].as_str() {
                    Some("reasoning") => Some("titlebar/brain.svg"),
                    Some("context") => Some("titlebar/chart-bar.svg"),
                    Some("fast") => Some("titlebar/bolt.svg"),
                    Some("plan") => Some("titlebar/map.svg"),
                    Some("account") => Some("titlebar/user.svg"),
                    _ => None,
                };
                let letter = setting["icon"]
                    .as_str()
                    .and_then(super::keys::button_letter);
                let shaking = setting["id"] == "effort" && shake != 0.0;
                let switch = matches!(setting["icon"].as_str(), Some("fast" | "plan"));
                let opens_flyout = !switch
                    && setting["toggle"].is_null()
                    && setting["choices"]
                        .as_array()
                        .is_some_and(|choices| !choices.is_empty());
                let on = switch
                    && setting["choices"].as_array().is_some_and(|choices| {
                        choices
                            .iter()
                            .any(|choice| choice["selected"] == true && choice["label"] == "On")
                    });
                let tone = if on {
                    palette.on
                } else if switch {
                    palette.muted
                } else {
                    palette.text
                };
                let lit = open == Some(index) || active == rows + index;
                // The value stays in the accessible name; tooltips never repeat a visible label.
                let spoken = match (value.is_empty(), letter) {
                    (true, _) => label.clone(),
                    (false, Some(letter)) => format!("{label}: {value}, shortcut {letter}"),
                    (false, None) => format!("{label}: {value}"),
                };
                // The core's note (Codex keeps Fast for new sessions) is a corner ⓘ on the icon and
                // a line in the tooltip, so the row gets no wider.
                let hint = setting["hint"].as_str().map(str::to_owned);
                let tooltip_text = if labeled {
                    hint.clone().unwrap_or_default()
                } else {
                    let base = if value.is_empty() || (letter.is_some() && !icon_only) {
                        label.clone()
                    } else {
                        format!("{label}: {value}")
                    };
                    match &hint {
                        Some(hint) => format!("{base}\n{hint}"),
                        None => base,
                    }
                };
                let show_tooltip = !tooltip_text.is_empty() || letter.is_some();
                let wraps = hint.is_some();
                // CDXC:SessionChat 2026-09-24 DECISION:
                // Keep these values whole. The compact version uses the icon alone.
                let keeps_width = matches!(
                    setting["icon"].as_str(),
                    Some("reasoning" | "context" | "fast" | "plan")
                );
                let button_tops = tops.clone();
                let icon_size = if is_dual { 13.0 } else { ICON_SIZE } * scale;
                let render_icon = || {
                    icon.map(|path| {
                        div()
                            .relative()
                            .flex_shrink_0()
                            .child(
                                svg()
                                    .path(path)
                                    .size(px(icon_size))
                                    .text_color(if on { palette.on } else { palette.muted })
                                    .when(switch && !on, |icon| icon.opacity(0.6)),
                            )
                            .when(on && icon_only, |icon| {
                                icon.child(
                                    svg()
                                        .absolute()
                                        .right(px(-5.0 * scale))
                                        .bottom(px(-5.0 * scale))
                                        .path("titlebar/check.svg")
                                        .size(px(9.0 * scale))
                                        .text_color(palette.on),
                                )
                            })
                            // CDXC:SessionChat 2026-12-12 DECISION: User (W406, on the R / C / F circles): "don't show the R letter on the button itself please just show it in the tooltip when hovering. and remove empty space between icon and text". The buttons draw no hotkey letter and keep only the usual gap between icon and value; the letter is named in the button's tooltip only.
                            .when(hint.is_some(), |icon| {
                                icon.child(
                                    svg()
                                        .absolute()
                                        .right(px(-6.0 * scale))
                                        .top(px(-5.0 * scale))
                                        .path("titlebar/info-circle.svg")
                                        .size(px(9.0 * scale))
                                        .text_color(palette.muted),
                                )
                            })
                    })
                };
                let base = div()
                    .id(("model-menu-setting", index))
                    .on_prepaint(move |bounds, _, _| {
                        button_tops.borrow_mut()[index] = bounds.top();
                    })
                    .role(gpui::Role::MenuItem)
                    .aria_label(spoken)
                    .aria_expanded(open == Some(index))
                    .h(px(TRAIT_ROW_HEIGHT * scale))
                    .flex()
                    .items_center()
                    .rounded(px(ITEM_RADIUS * scale))
                    .opacity(if disabled { 0.42 } else { 1.0 })
                    .when(is_dual, |button| {
                        button
                            .flex_1()
                            .min_w_0()
                            .px(px(8.0 * scale))
                            .justify_between()
                            .gap(px(4.0 * scale))
                            .text_size(px(11.5 * scale))
                            .when(on, |button| button.bg(palette.on.opacity(0.14)))
                            .when(lit, |button| button.bg(palette.ink(0.11)))
                    })
                    .when(is_single, |button| {
                        button
                            .flex_1()
                            .min_w_0()
                            .px(px(8.0 * scale))
                            .justify_between()
                            .gap(px(8.0 * scale))
                            .text_size(px(12.0 * scale))
                            .when(on, |button| button.bg(palette.on.opacity(0.14)))
                            .when(lit, |button| button.bg(palette.ink(0.11)))
                    })
                    .when(!labeled, |button| {
                        button
                            .flex_auto()
                            .map(|button| {
                                if keeps_width {
                                    button.flex_shrink_0()
                                } else {
                                    button.min_w_0()
                                }
                            })
                            .px(px(if icon_only { 2.5 } else { BUTTON_PADDING } * scale))
                            .justify_center()
                            .gap(px(VALUE_GAP * scale))
                            .text_size(px(12.0 * scale))
                            .when(on, |button| button.bg(palette.on.opacity(0.14)))
                            .when(lit, |button| button.bg(palette.ink(0.11)))
                    })
                    .when(shaking, |button| button.relative().left(px(shake * scale)))
                    // CDXC:SessionChat 2026-12-12 DECISION: User (W406, Q1466) picked "Key cap after the label" for the Reasoning, Context and Fast tooltips, noting "remove the word \": High\"": the tooltip names the button ("Reasoning") with its hotkey as the app's key cap on the right, and no value, which the button already shows. When the label is already visible (1-2 controls), only the hotkey cap or hint shows.
                    .when(show_tooltip, |button| {
                        let tooltip = tooltip_text.clone();
                        button.tooltip(move |window, cx| {
                            let keys = letter.unwrap_or_default();
                            if wraps {
                                // The picker is its own small window, so a long note wraps inside it.
                                let tooltip = tooltip.clone();
                                gpui_component::tooltip::Tooltip::element(move |_, _| {
                                    div()
                                        .max_w(px(HINT_TOOLTIP_WIDTH * scale))
                                        .whitespace_normal()
                                        .child(tooltip.clone())
                                })
                                .keys(keys)
                                .build(window, cx)
                            } else {
                                crate::app::screenshot_mode::tooltip(tooltip.clone())
                                    .keys(keys)
                                    .build(window, cx)
                            }
                        })
                    })
                    .on_mouse_move(cx.listener(move |panel, _, _, cx| {
                        if let Some(state) = panel.model_menu.as_mut()
                            && state.active != rows + index
                        {
                            state.active = rows + index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |panel, _, window, cx| {
                        panel.activate_model_button(index, false, window, cx)
                    }))
                    // Right-click takes the other scope from a click's, where the agent can.
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |panel, _, window, cx| {
                            panel.activate_model_button(index, true, window, cx)
                        }),
                    );
                let button = if is_single {
                    let mut left = div().min_w_0().flex().items_center().gap(px(6.0 * scale));
                    if let Some(icon_el) = render_icon() {
                        left = left.child(icon_el);
                    }
                    left = left.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .text_color(if on { palette.on } else { palette.muted })
                            .child(label.clone()),
                    );
                    let mut right = div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(4.0 * scale));
                    if !value.is_empty() {
                        right = right.child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(tone)
                                .child(value),
                        );
                    }
                    if opens_flyout && !disabled {
                        right = right.child(
                            svg()
                                .path(side_list_chevron)
                                .size(px(12.0 * scale))
                                .flex_shrink_0()
                                .text_color(palette.muted),
                        );
                    }
                    base.child(left).child(right)
                } else if is_dual {
                    let mut left = div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(5.0 * scale));
                    if let Some(icon_el) = render_icon() {
                        left = left.child(icon_el);
                    }
                    left = left.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(if on { palette.on } else { palette.muted })
                            .child(short_label),
                    );
                    base.child(left).when(!value.is_empty(), |button| {
                        button.child(
                            div()
                                .flex_shrink_0()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(tone)
                                .child(value),
                        )
                    })
                } else {
                    base.map(|button| match render_icon() {
                        Some(icon_el) => button.child(icon_el),
                        None => button.child(
                            div()
                                .flex_shrink_0()
                                .text_color(palette.muted)
                                .child(label.clone()),
                        ),
                    })
                    .when(!icon_only && !value.is_empty(), |button| {
                        button.child(div().min_w_0().truncate().text_color(tone).child(value))
                    })
                };
                buttons = buttons.child(button);
            }
            tray = tray.child(buttons);
        }
        Some(tray.into_any_element())
    }

    /// A backend's row (fx): its name, lit while it holds the session's model, and a chevron; a
    /// click, Enter, Left or Right opens its models beside the card.
    fn render_model_side_list_row(
        &self,
        index: usize,
        row: &Value,
        active: bool,
        appearance: &ChatAppearance,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let label = row["label"].as_str().unwrap_or_default().to_owned();
        let selected = row["selected"] == true;
        // CDXC:SessionChat 2026-11-30 DECISION: User: "Make each agent family have the full row always, and the chevron to the right should be on the rightmost side, right-aligned." A backend's row, its hover and its highlight span the list's width like a model row, with the chevron at the right edge.
        let item = div()
            .id(("model-menu-side-list", index))
            .role(gpui::Role::MenuItem)
            .aria_label(label.clone())
            .w_full()
            .px(px(8.0 * scale))
            .py(px(4.0 * scale))
            .rounded(px(ITEM_RADIUS * scale))
            .flex()
            .items_center()
            .gap(px(10.0 * scale))
            .border_1()
            .border_color(if selected {
                palette.ink(0.09)
            } else {
                gpui::transparent_black()
            })
            .when(selected, |item| item.bg(palette.ink(0.11)))
            .when(active && !selected, |item| item.bg(palette.ink(0.05)))
            .on_mouse_move(cx.listener(move |panel, _, _, cx| {
                if let Some(state) = panel.model_menu.as_mut()
                    && state.active != index
                {
                    state.active = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |panel, _, window, cx| {
                panel.open_model_side_list(index, window, cx)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.5 * scale))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(label),
            )
            .child(
                svg()
                    .path(self.menu.read(cx).side_list_place.chevron())
                    .flex_shrink_0()
                    .size(px(12.0 * scale))
                    .text_color(palette.muted),
            );
        // Wrapped like a model row (`render_model_row`), so it fills the list's width and keeps
        // the rows' gap.
        div()
            .w_full()
            .pb(px(ROW_GAP * scale))
            .child(item)
            .into_any_element()
    }

    /// The tab's Legacy models toggle: pinned under the list while it is shut, and drawn in the
    /// list right after the current models, its models under it, while it is open. It is one stop
    /// of the keyboard cursor (`index`, `lit` when the cursor is on it), so Up and Down reach it and
    /// Enter or Right opens it.
    #[allow(clippy::too_many_arguments)]
    fn render_model_legacy_toggle(
        &self,
        legacy: &serde_json::Map<String, Value>,
        index: usize,
        lit: bool,
        appearance: &ChatAppearance,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let open = legacy.get("open") == Some(&Value::Bool(true));
        let title = legacy
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let count = legacy.get("count").and_then(Value::as_u64).unwrap_or(0);
        let aria = format!("{title}, {count}");
        let hover = palette.ink(0.06);
        div()
            .id("model-menu-legacy")
            .role(gpui::Role::Button)
            .aria_label(aria)
            .flex_shrink_0()
            // Shut, it sits under the list and lines up with its rows; open, it is a row of the
            // list (which pads its rows itself) and fills a model row's height.
            .when(!open, |row| {
                row.mx(px(4.0 * scale))
                    .mt(px(2.0 * scale))
                    .h(px(26.0 * scale))
            })
            .when(open, |row| row.w_full().h_full())
            .px(px(8.0 * scale))
            .rounded(px(ITEM_RADIUS * scale))
            .flex()
            .items_center()
            .gap(px(6.0 * scale))
            .text_size(px(12.0 * scale))
            .text_color(palette.muted)
            .when(lit, |row| row.bg(hover))
            .hover(move |style| style.bg(hover))
            // Hover moves the keyboard cursor here, as it does over a model.
            .on_mouse_move(cx.listener(move |panel, _, _, cx| {
                if let Some(state) = panel.model_menu.as_mut()
                    && state.active != index
                {
                    state.active = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.model_menu_send(json!({"type":"modelMenuView","legacyOpen":!open}), cx);
            }))
            .child(
                svg()
                    .path(if open {
                        "titlebar/chevron-down.svg"
                    } else {
                        "titlebar/chevron-right.svg"
                    })
                    .size(px(12.0 * scale))
                    .text_color(palette.muted),
            )
            .child(title)
            .child(crate::app::element::count_badge(
                count.to_string(),
                palette.text,
                scale,
            ))
            .into_any_element()
    }

    /// Fetch latest models, at the right end of the search row, or of the tab row when the tab lists
    /// too few models for a search row (`refresh_in_tab_row`), as big as its "+": the core's
    /// `refresh` says whether the open tab's agent can be read again, whether it is being read, and
    /// the tooltip (packages/gx-chat-core/src/menus/picker/refresh.rs). The search text, the open
    /// tab and the highlighted row stay as they are while the new list arrives.
    fn render_model_refresh(
        &self,
        view: &Value,
        scale: f32,
        in_search_row: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let refresh = view["refresh"].as_object()?;
        let available = refresh.get("available") == Some(&Value::Bool(true));
        let busy = refresh.get("busy") == Some(&Value::Bool(true));
        let tooltip = refresh
            .get("tooltip")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let tab = view["tab"].clone();
        let hover = palette.ink(0.08);
        let icon = svg().size(px(14.0 * scale)).text_color(if available {
            palette.muted
        } else {
            palette.muted.opacity(0.4)
        });
        let icon = if busy {
            icon.path("titlebar/loader2.svg")
                .with_throttled_animation(
                    "model-menu-refresh-spinner",
                    std::time::Duration::from_millis(900),
                    |svg, delta| {
                        svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                            delta * std::f32::consts::TAU,
                        )))
                    },
                )
                .into_any_element()
        } else {
            icon.path("titlebar/refresh.svg").into_any_element()
        };
        let label = tooltip.clone();
        Some(
            div()
                .id("model-menu-refresh")
                .role(gpui::Role::Button)
                .aria_label(label)
                .flex_shrink_0()
                .size(px(if in_search_row {
                    SEARCH_HEIGHT - 8.0
                } else {
                    32.0
                } * scale))
                .when(in_search_row, |button| button.mr(px(-4.0 * scale)))
                .rounded(px(ITEM_RADIUS * scale))
                .flex()
                .items_center()
                .justify_center()
                .when(available && !busy, |button| {
                    button
                        .cursor_pointer()
                        .hover(move |style| style.bg(hover))
                        .on_click(cx.listener(move |panel, _, _, cx| {
                            cx.stop_propagation();
                            panel.model_menu_send(
                                json!({"type":"modelMenuRefresh","tab":tab.clone()}),
                                cx,
                            );
                        }))
                })
                .tooltip(move |window, cx| {
                    let tooltip = tooltip.clone();
                    // CDXC:Tooltips 2026-11-21 DECISION:
                    // User: the "Fetch latest models" tooltip wrapped onto two lines; it must stay on one. A short tooltip sizes to its text and only the long reason of a fixed-list agent wraps, at `HINT_TOOLTIP_WIDTH`. The cap is a constant here, not `hint_tooltip_width`: with glass on the bubble is drawn again in the frosted tooltip window, which is only as wide as the bubble itself, so a cap read from that window's width came out 8px short of the text and wrapped it. The overlay still narrows the bubble to the picker's own room.
                    gpui_component::tooltip::Tooltip::element(move |_, _| {
                        div()
                            .max_w(px(HINT_TOOLTIP_WIDTH * scale))
                            .whitespace_normal()
                            .child(tooltip.clone())
                    })
                    .build(window, cx)
                })
                .child(icon)
                .into_any_element(),
        )
    }

    pub(in crate::app::native_chat::option_menu) fn render_model_menu(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let appearance = self.menu.read(cx).appearance.clone();
        let scale = appearance.scale;
        let palette = Palette::new(&appearance);
        let Some(state) = self.model_menu.as_ref() else {
            return div().into_any_element();
        };
        let view = state.view.clone();
        let active = state.active;
        let traits = state.display_traits(self.menu.read(cx).model_effort.as_deref());
        let effort_keys = state.browsed_row().is_some_and(super::state::has_efforts);
        let degraded_note = state.degraded_note(self.menu.read(cx).model_effort.as_deref());
        let shake = state
            .shake_at
            .map_or(0.0, |at| shake_offset(at.elapsed().as_secs_f32()));
        if shake != 0.0 {
            window.request_animation_frame();
        }
        let scroll = state.scroll.clone();
        let search = state.search.clone();
        let count = state.rows().len();
        let fold = state.fold_stop();
        let split = state.fold_split();
        let pinned_fold = state.has_fold() && split.is_none();
        let list = if count == 0 {
            div()
                .px(px(8.0 * scale))
                .py(px(6.0 * scale))
                .text_size(px(12.0 * scale))
                .text_color(palette.muted)
                .text_center()
                .child(view["emptyText"].as_str().unwrap_or_default().to_owned())
                .into_any_element()
        } else {
            // CDXC:AgentModelCatalog 2026-11-12 DECISION:
            // User: the open Legacy models list drew Fable 5.1 above its Legacy models row, after the current models, with an empty gap before the row; its models belong under it. While it is open the row is an item of the list itself, right after the current models and right above its own models, so no gap opens between them and they scroll together.
            uniform_list(
                "model-menu-rows",
                count + usize::from(split.is_some()),
                cx.processor(move |panel, range: std::ops::Range<usize>, _, cx| {
                    let appearance = panel.menu.read(cx).appearance.clone();
                    let palette = Palette::new(&appearance);
                    let Some(state) = panel.model_menu.as_ref() else {
                        return Vec::new();
                    };
                    let active = state.active;
                    let split = state.fold_split();
                    let fold = state.fold_stop();
                    let legacy = state.view["legacy"].as_object().cloned();
                    // The list's items are the rows, with the open Legacy models row before the
                    // first of its models.
                    enum Item {
                        Row(usize, Value),
                        Fold(usize, serde_json::Map<String, Value>),
                    }
                    let items: Vec<Item> = range
                        .filter_map(|item| match split {
                            Some(split) if item == split => {
                                Some(Item::Fold(fold?, legacy.clone()?))
                            }
                            Some(split) if item > split => {
                                Some(Item::Row(item - 1, state.rows().get(item - 1)?.clone()))
                            }
                            _ => Some(Item::Row(item, state.rows().get(item)?.clone())),
                        })
                        .collect();
                    items
                        .iter()
                        .map(|item| match item {
                            Item::Row(index, row) => panel.render_model_row(
                                *index,
                                row,
                                *index == active,
                                &appearance,
                                &palette,
                                cx,
                            ),
                            Item::Fold(index, legacy) => panel.render_model_legacy_toggle(
                                legacy,
                                *index,
                                *index == active,
                                &appearance,
                                &palette,
                                cx,
                            ),
                        })
                        .collect()
                }),
            )
            .with_sizing_behavior(gpui::ListSizingBehavior::Auto)
            .size_full()
            .px(px(4.0 * scale))
            .track_scroll(&scroll)
            .into_any_element()
        };
        let tab_bar = self.render_model_tabs(&view, &appearance, &palette, cx);
        div()
            .id("chat-model-menu")
            .key_context(super::keys::KEY_CONTEXT)
            .track_focus(&self.focus)
            .role(gpui::Role::Menu)
            .capture_action(cx.listener(Self::model_menu_key_action))
            .size_full()
            .flex()
            .flex_col()
            .rounded(self.card_radius)
            .border_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .overflow_hidden()
            // Only scroll the card itself if even one model and the fixed controls cannot fit.
            .overflow_y_scroll()
            .font_family(appearance.font.clone())
            .text_color(palette.text)
            .text_size(px(13.0 * scale))
            .child(tab_bar)
            .when(view["searchEnabled"] == true, |card| {
                card.child(
                    div()
                        .flex_shrink_0()
                        .h(px(SEARCH_HEIGHT * scale))
                        .px(px(10.0 * scale))
                        .flex()
                        .items_center()
                        .gap(px(6.0 * scale))
                        .border_b_1()
                        .border_color(palette.ink(0.08))
                        .child(
                            svg()
                                .path("titlebar/search.svg")
                                .size(px(13.0 * scale))
                                .text_color(palette.muted),
                        )
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&search)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .w_full()
                                    .p_0()
                                    .text_size(px(13.0 * scale))
                                    .text_color(palette.text)
                                    .placeholder_color(palette.muted.opacity(0.6)),
                            ),
                        )
                        .when_some(
                            self.render_model_refresh(&view, scale, true, &palette, cx),
                            |row, button| row.child(button),
                        ),
                )
            })
            .when_some(view["error"].as_str(), |card, error| {
                // A choice the agent's own list could not offer is said here, where it was made.
                // The card keeps its height (the menu and its flyout are placed from it), so a long
                // reason ends its second line in an ellipsis and hovering it shows all of it.
                let reason = error.to_owned();
                card.child(
                    div()
                        .flex_shrink_0()
                        .h(px(ERROR_HEIGHT * scale))
                        .px(px(12.0 * scale))
                        .py(px(8.0 * scale))
                        .border_b_1()
                        .border_color(palette.ink(0.08))
                        .overflow_hidden()
                        .text_size(px(11.0 * scale))
                        .text_color(palette.muted)
                        .child("Not applied")
                        .child(
                            div()
                                .id("model-menu-error-reason")
                                .mt(px(2.0 * scale))
                                .text_size(px(12.0 * scale))
                                .line_height(px(16.0 * scale))
                                // GPUI only clamps when the row also asks for an ellipsis.
                                .line_clamp(2)
                                .text_ellipsis()
                                .text_color(palette.text)
                                .tooltip(move |window, cx| {
                                    let reason = reason.clone();
                                    gpui_component::tooltip::Tooltip::element(move |_, _| {
                                        div()
                                            .max_w(px(HINT_TOOLTIP_WIDTH * scale))
                                            .whitespace_normal()
                                            .child(reason.clone())
                                    })
                                    .build(window, cx)
                                })
                                .child(error.to_owned()),
                        ),
                )
            })
            .child(
                div()
                    // The popup may be shorter than requested. Keep the footer in view by
                    // giving the scrolling models only the room left by the other rows.
                    .flex_1()
                    .min_h(px(MIN_LIST_HEIGHT * scale))
                    .py(px(4.0 * scale))
                    .bg(palette.ink(0.02))
                    // Picks wait while the agent cannot take one; the rows say so by dimming.
                    .opacity(if view["disabled"] == true { 0.5 } else { 1.0 })
                    .flex()
                    .flex_col()
                    // CDXC:AgentModelCatalog 2026-11-12 DECISION:
                    // User: "please align legacy models item to the bottom of the picker always". The shut Legacy models row is pinned to the bottom of the list's room, right above the footer buttons, however short the list; the models scroll above it. Opened, it stays the last thing after the current models and its models are listed under it (the list draws it then, above).
                    .child(div().flex_1().min_h_0().overflow_hidden().child(list))
                    .when(pinned_fold, |area| {
                        let legacy = view["legacy"].as_object().cloned().unwrap_or_default();
                        let index = fold.unwrap_or(count);
                        area.child(self.render_model_legacy_toggle(
                            &legacy,
                            index,
                            active == index,
                            &appearance,
                            &palette,
                            cx,
                        ))
                    }),
            )
            .children(self.render_model_mode_row(active, &appearance, &palette, cx))
            .children(self.render_model_traits(
                &view,
                &traits,
                active,
                shake,
                &appearance,
                &palette,
                window,
                cx,
            ))
            .child(match degraded_note {
                Some(note) => render_degraded_note(note, &appearance, &palette),
                None => render_key_hints(
                    effort_keys,
                    window.viewport_size().width < px(CARD_WIDTH * scale),
                    &appearance,
                    &palette,
                ),
            })
            .into_any_element()
    }
}

/// A coordinator picker's quiet note, in the key reminder's place along the card's bottom edge
/// while the highlighted pick may give a degraded
/// experience.
///
/// CDXC:Coordinators 2026-11-18 DECISION: GitHub #665, user: "let's just show a warning in the model picker if it's a low end model ... just say you might get degraded experience that's all". A small amber mark and muted words, never red and never a dialog. SEE-ALSO: gx-protocol `coordinator_model_may_degrade` (the rule).
fn render_degraded_note(
    note: String,
    appearance: &ChatAppearance,
    palette: &Palette,
) -> AnyElement {
    let scale = appearance.scale;
    div()
        .id("model-menu-degraded-note")
        .flex_shrink_0()
        .min_h(px(HINTS_HEIGHT * scale))
        .py(px(3.0 * scale))
        .px(px(10.0 * scale))
        .border_t_1()
        .border_color(palette.ink(0.08))
        .flex()
        .items_center()
        .gap(px(6.0 * scale))
        .text_size(px(11.0 * scale))
        .text_color(palette.muted)
        .child(
            svg()
                .path("titlebar/alert-triangle.svg")
                .size(px(11.0 * scale))
                .text_color(palette.star),
        )
        .child(note)
        .into_any_element()
}

/// The compact key reminder along the card's bottom edge. Left and Right are listed only while
/// the highlighted model has levels to move (CDXC:SessionChat 2026-11-25 in `reasoning_for`,
/// state.rs).
///
/// CDXC:SessionChat 2026-12-12 DECISION: User (W406): "remove \"default and session\" hotkeys from being mentioned here in the model picker please". Enter and Option+Enter are not listed; they still work (Enter picks the way Settings > Chat > Picking a model says, Option+Enter does the other), as do click and right-click.
fn render_key_hints(
    effort_keys: bool,
    narrow: bool,
    appearance: &ChatAppearance,
    palette: &Palette,
) -> AnyElement {
    // A narrow card can wrap the shortcuts. Let the list give up room for the extra line.
    let hints: [(&str, &str); 4] = [
        ("↑↓", "model"),
        ("←→", "effort"),
        ("⇥", "agent"),
        ("esc", "close"),
    ];
    let scale = appearance.scale;
    div()
        .flex_shrink_0()
        .min_h(px(HINTS_HEIGHT * scale))
        .py(px(3.0 * scale))
        .px(px(if narrow { 5.0 } else { 10.0 } * scale))
        .border_t_1()
        .border_color(palette.ink(0.08))
        .flex()
        .flex_wrap()
        .items_center()
        .content_center()
        .justify_center()
        .gap_x(px(if narrow { 8.0 } else { 12.0 } * scale))
        .gap_y(px(2.0 * scale))
        .text_size(px(11.0 * scale))
        .text_color(palette.muted)
        .children(
            hints
                .into_iter()
                .filter(|(keys, _)| effort_keys || *keys != "←→")
                .map(|(keys, label)| {
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0 * scale))
                        .child(div().text_color(palette.text).child(keys))
                        .child(label)
                }),
        )
        .into_any_element()
}

/// The Reasoning button's shake when Left or Right can go no further: 3px left, 3px right, back,
/// over 220ms (`ghostex-chat-model-menu-shake` in session-chat-model-menu.css). Zero once it is over.
fn shake_offset(seconds: f32) -> f32 {
    const DURATION: f32 = 0.22;
    if !(0.0..DURATION).contains(&seconds) {
        return 0.0;
    }
    let t = seconds / DURATION;
    let offset = if t < 0.3 {
        -3.0 * t / 0.3
    } else if t < 0.6 {
        -3.0 + 6.0 * (t - 0.3) / 0.3
    } else {
        3.0 * (1.0 - t) / 0.4
    };
    // Zero is "not shaking", so the last frames settle at a hair off it instead.
    if offset == 0.0 { 0.01 } else { offset }
}

/// Whether Fetch latest models sits in the tab row: a tab that lists too few models for the search
/// row (CDXC:SessionChat 2026-11-02 in gx-chat-core menus/picker/model_menu.rs) still gets it.
///
/// CDXC:AgentProviders 2026-12-22 DECISION:
/// User, about the model picker of a chat on a CLIProxyAPI hub: "for the model selector that we have for cliproxy shouldn't we add refresh button?" The button lived only in the search row, which a list of six models or fewer never shows, so Claude's tab (four models, hub or not) had none. Such a tab now shows the same button at the right end of its tab row, before the "+"; the search row's own rule is unchanged. SEE-ALSO: apps/mobile/app/src/chat/native/composer/ModelMenuSheet.tsx (the phone's sheet does the same).
fn refresh_in_tab_row(view: &Value) -> bool {
    view["searchEnabled"] != true && view["refresh"].is_object()
}
