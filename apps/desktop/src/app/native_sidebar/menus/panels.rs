//! Layout and painting of the panels inside a sidebar or rail menu.
use super::*;
use crate::app::native_sidebar::hover_actions::{SESSION_HOVER_BUTTON, SESSION_HOVER_ICON};
use crate::app::native_sidebar::menu_state::{
    QUICK_BUTTON_MIN_WIDTH, SIDEBAR_MENU_FOOT_PADDING, SIDEBAR_MENU_SEARCH_HEIGHT,
    SIDEBAR_MENU_SEPARATOR_HEIGHT, row_has_arrow, row_has_hover_pin, row_keeps_end_column,
};
use crate::app::window::native_modal_kit::modal_typed_filter_field;
use gpui::FontWeight;
use gpui::prelude::FluentBuilder;
use gpui_component::scroll::Scrollbar;
use gpui_component::{h_flex, v_flex};

/// The hover group of a menu row whose button shows while the pointer is on it.
const MENU_ROW_GROUP: &str = "native-menu-row";

impl GhostexGpuiApp {
    /// The menu's panels, positioned inside the box that holds them all (returned with it, in
    /// window coordinates). `frosted` draws them for a frosted host window, with the thinned fill
    /// over its blur; `only` draws just that panel, at the origin of its own window.
    pub(super) fn native_sidebar_menu_panels(
        &self,
        frosted: bool,
        only: Option<usize>,
        cx: &mut gpui::Context<Self>,
    ) -> Option<(gpui::Div, Bounds<Pixels>)> {
        let menu = self.native_sidebar.menu.as_ref()?;
        let sidebar = menu.region.unwrap_or(self.native_sidebar.bounds);
        let scale = menu.scale;
        let light = chrome_uses_light_appearance();
        let panels = menu.panels.clone();
        let background = titlebar_popup_menu_background();
        let foreground = titlebar_popup_menu_foreground();
        let hover = titlebar_popup_menu_hover_color();
        let panel_bounds: Vec<_> = panels
            .iter()
            .enumerate()
            .map(|(index, panel)| panel.bounds(sidebar, scale, index > 0))
            .collect();
        let left = panel_bounds
            .iter()
            .map(|bounds| bounds.left())
            .min()
            .unwrap_or(sidebar.left());
        let top = panel_bounds
            .iter()
            .map(|bounds| bounds.top())
            .min()
            .unwrap_or(sidebar.top());
        let right = panel_bounds
            .iter()
            .map(|bounds| bounds.right())
            .max()
            .unwrap_or(left);
        let bottom = panel_bounds
            .iter()
            .map(|bounds| bounds.bottom())
            .max()
            .unwrap_or(top);
        // A panel alone in its frosted host fills the host window where the window can come out
        // taller than the panel (`hosted_menu_fills_window`).
        let fill_window =
            only.is_some() && crate::app::window::frosted_host::hosted_menu_fills_window();
        let mut layers = div()
            .relative()
            .w(right - left)
            .h(bottom - top)
            .when(fill_window, |layers| layers.size_full());
        let view = cx.entity();
        for (panel_index, panel) in panels.iter().enumerate() {
            if only.is_some_and(|only| only != panel_index) {
                continue;
            }
            let bounds = panel.bounds(sidebar, scale, panel_index > 0);
            // A frosted host window starts at its panel's left edge; a pointer in it is measured
            // from there.
            let window_origin_x = if only.is_some() {
                bounds.left()
            } else {
                px(0.0)
            };
            let relative = if only.is_some() {
                Point::default()
            } else {
                bounds.origin - Point::new(left, top)
            };
            if panel.is_agent_launcher() {
                layers = layers.child(self.render_agent_launcher_menu_panel(
                    panel_index,
                    panel,
                    bounds,
                    relative,
                    scale,
                    view.clone(),
                    cx,
                ));
                continue;
            }
            let surface = if frosted {
                popup_menu_surface()
            } else {
                background
            };
            // Inside the window over an art theme the panel shows the blurred artwork under its
            // colour (helpers/floating_glass.rs).
            let backdrop = (!frosted)
                .then(|| {
                    crate::app::helpers::floating_glass_backdrop(
                        gpui::Corners::all(px(
                            crate::app::window::native_modal_kit::UI_RADIUS_PANEL * scale,
                        )),
                        surface,
                        light,
                    )
                })
                .flatten();
            let surface = if backdrop.is_some() {
                gpui::transparent_black()
            } else {
                surface
            };
            let head_height = panel.head_height();
            let searchable = panel.search.is_some();
            // Under a field or icon buttons, whose wrapper draws the panel's edge and fill.
            let under_head = head_height > 0.0;
            // Rows marked `foot` (New Space) stand below the scrolling ones.
            let mut foot = v_flex()
                .flex_shrink_0()
                .px(px(6.0 * scale))
                .pb(px(SIDEBAR_MENU_FOOT_PADDING * scale))
                .text_color(foreground)
                .text_size(px(13.0 * scale));
            let foot_height: f32 = (panel.items.iter())
                .filter(|item| item["foot"] == true)
                .map(|item| panel.item_height(item))
                .sum();
            let mut content = v_flex()
                .on_children_prepainted(measure_menu_panel(
                    view.clone(),
                    panel_index,
                    px((12.0 + head_height + foot_height + panel.foot_padding()) * scale + 2.0),
                ))
                .id(format!("native-sidebar-menu-panel-{panel_index}"))
                .map(|content| {
                    if under_head {
                        content.w_full().flex_1().min_h_0()
                    } else if fill_window {
                        content.w(bounds.size.width).h_full()
                    } else {
                        content.w(bounds.size.width).max_h(bounds.size.height)
                    }
                })
                .overflow_y_scroll()
                .track_scroll(&panel.scroll)
                .occlude()
                .p(px(6.0 * scale))
                .when(!under_head, |content| {
                    content
                        .rounded(px(
                            crate::app::window::native_modal_kit::UI_RADIUS_PANEL * scale
                        ))
                        .border_1()
                        .border_color(titlebar_popup_menu_border_color())
                        .bg(surface)
                })
                .text_color(foreground)
                .font_weight(FontWeight::NORMAL)
                .text_size(px(13.0 * scale))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
            let mut offset = 6.0 + head_height;
            content = content.children(panel.picker.clone());
            let rows = if panel.picker.is_some() {
                &[]
            } else {
                panel.items.as_slice()
            };
            let letters = panel.letters();
            // A menu with an arrow keeps its column in every row with a key, so the keys line up;
            // without one they end at the row's right edge.
            let end_column = rows.iter().any(row_keeps_end_column);
            for (item_index, item) in rows.iter().enumerate() {
                if item["tools"].is_array() {
                    // Drawn above the rows (tools.rs); its place keeps the rows' numbers.
                    content = content.child(div().flex_shrink_0());
                    continue;
                }
                if item["separator"] == true {
                    let line = div()
                        .h(px(13.0 * scale))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .h(px(1.0))
                                .w_full()
                                .bg(titlebar_popup_menu_border_color()),
                        );
                    if item["foot"] == true {
                        foot = foot.child(line);
                    } else {
                        content = content.child(line);
                    }
                    offset += SIDEBAR_MENU_SEPARATOR_HEIGHT;
                    continue;
                }
                // CDXC:ContextMenus 2026-11-20 SEE-ALSO: the one session menu's quick row
                // (packages/gx-core/src/sidebar_menu/layout.rs): its tiles side by side, an icon
                // over a small label of up to two lines, each running its own command. The chat
                // box ⋯ draws the same tiles (native_chat/option_menu/render.rs).
                if let Some(buttons) = item["quick"].as_array() {
                    let strip_height = panel.quick_row_height(buttons);
                    let mut strip = h_flex()
                        .w_full()
                        .h(px(strip_height * scale))
                        .flex_shrink_0()
                        .gap(px(4.0 * scale))
                        .pb(px(6.0 * scale));
                    for (button_index, button) in buttons.iter().enumerate() {
                        let label = menu_text(button["label"].as_str().unwrap_or_default());
                        let aria_label = button["ariaLabel"]
                            .as_str()
                            .map_or_else(|| label.clone(), str::to_owned);
                        let icon_path =
                            gpui_sidebar_command_icon_asset_path(button["icon"].as_str());
                        let disabled = button["disabled"] == true;
                        strip = strip.child(
                            v_flex()
                                .id(format!(
                                    "native-menu-quick-{panel_index}-{item_index}-{button_index}"
                                ))
                                .role(gpui::Role::Button)
                                .aria_label(aria_label)
                                .flex_1()
                                .min_w(px(QUICK_BUTTON_MIN_WIDTH * scale))
                                .h_full()
                                .items_center()
                                .justify_center()
                                .gap(px(4.0 * scale))
                                .rounded(px(6.0 * scale))
                                .bg(hover.opacity(0.5))
                                .when(!disabled, |button| button.hover(|button| button.bg(hover)))
                                .when(disabled, |button| button.opacity(0.42))
                                .child(
                                    gpui::svg()
                                        .path(icon_path)
                                        .text_color(foreground)
                                        .size(px(16.0 * scale))
                                        .flex_shrink_0(),
                                )
                                .child(
                                    // Up to two lines: a long name ("Files & Links") wraps
                                    // rather than being cut off (`quick_row_height`).
                                    div()
                                        .max_w_full()
                                        .px(px(4.0 * scale))
                                        .text_center()
                                        .line_clamp(2)
                                        .text_size(px(11.0 * scale))
                                        .line_height(px(14.0 * scale))
                                        .child(label),
                                )
                                .relative()
                                .children(
                                    letters
                                        .letter(item_index, Some(button_index))
                                        .map(|letter| menu_tile_letter(letter, foreground, scale)),
                                )
                                .on_click(cx.listener(move |app, _, window, cx| {
                                    cx.stop_propagation();
                                    app.activate_native_sidebar_menu_quick(
                                        panel_index,
                                        item_index,
                                        button_index,
                                        window,
                                        cx,
                                    );
                                })),
                        );
                    }
                    content = content.child(strip);
                    offset += strip_height;
                    continue;
                }
                // An armed row asks in its own place, its icon kept (gx-core confirm_in_place.rs).
                let letter = letters
                    .letter(item_index, None)
                    .filter(|_| !panel.row_confirm_is_armed(item));
                let label = menu_text(if panel.row_confirm_is_armed(item) {
                    ghostex_gx_core::confirm_in_place::question(item)
                } else {
                    item["label"].as_str().unwrap_or_default()
                });
                let icon = item["iconPath"].as_str().map(str::to_string).or_else(|| {
                    (item["icon"].as_str())
                        .map(|icon| gpui_sidebar_command_icon_asset_path(Some(icon)).to_string())
                });
                let icon_color = item["iconColor"]
                    .as_str()
                    .and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok())
                    .map(|color| {
                        if !light {
                            return color;
                        }
                        // The Active projects star's icon is spelled "starFilled" (gx-core).
                        if matches!(item["icon"].as_str(), Some("star-filled" | "starFilled")) {
                            return 0xf6c944;
                        }
                        let channel =
                            |shift| ((color >> shift & 255u32) as f32 * 0.42).round() as u32;
                        channel(16) << 16 | channel(8) << 8 | channel(0)
                    })
                    .map(gpui::rgb)
                    .map(gpui::Hsla::from)
                    .unwrap_or(foreground);
                let image = item["imageDataUrl"].as_str().and_then(|value| {
                    super::images::agent_image(value, item["agentIcon"].as_str(), light)
                });
                let color = item["color"]
                    .as_str()
                    .and_then(|color| u32::from_str_radix(color.trim_start_matches('#'), 16).ok())
                    .map(gpui::rgb);
                // A workspace row draws its icon on a disc of its colour (`badge`), not as a glyph.
                let badge = item["badge"] == true;
                let icon = icon.filter(|_| !badge);
                let disabled = item["disabled"] == true;
                let heading = item["heading"] == true;
                // A greyed out row whose `detail` says why (`saysWhy`) keeps that line readable:
                // only its icon and name dim.
                let says_why = disabled && item["saysWhy"] == true;
                let dim = if says_why {
                    0.42
                } else if item["away"] == true {
                    // An offline computer in a list of computers: it can still be picked.
                    0.5
                } else {
                    1.0
                };
                // A menu's main action (a computer tile's Open screen, machines.rs) is filled in
                // the menu's text colour with its words and icon in the menu's own colour.
                let primary = item["primary"] == true;
                let primary_ink = gpui::Hsla {
                    a: 1.0,
                    ..background
                };
                let icon_color = if primary { primary_ink } else { icon_color };
                let icon_color = icon_color.opacity(dim);
                let selected = panel.selected == Some(item_index);
                // CDXC:Spaces 2026-12-09 WHY: a `current` row (the Space you are in, space_row_fit.rs)
                // rests on the hover fill. The pointer and the keyboard cursor lay a second coat of
                // the same wash on it, so they still show on the tinted row.
                let current = item["current"] == true;
                let active_fill = if current {
                    gpui::Hsla {
                        a: 1.0 - (1.0 - hover.a) * (1.0 - hover.a),
                        ..hover
                    }
                } else {
                    hover
                };
                let confirm = item["secondary"]["confirm"] == true;
                let row_menu = item.get("rowMenu").is_some();
                let row_menu_open = menus_open_beside(&panels, panel_index, item_index);
                let row_height = panel.item_height(item);
                let row_bounds = Bounds {
                    origin: Point::new(bounds.left(), bounds.top() + px(offset * scale)),
                    size: gpui::size(bounds.size.width, px(row_height * scale)),
                };
                // Where the row is now, the list's scroll included, for a menu hung from it.
                let row_on_screen = Bounds {
                    origin: row_bounds.origin + Point::new(px(0.0), panel.scroll.offset().y),
                    size: row_bounds.size,
                };
                // CDXC:Accessibility 2026-11-19 WHY: a row without a role is left out of the
                // accessibility tree, so cua-driver (and VoiceOver) could press only the few rows
                // that had one; the release smoke test drives Move to New Group, Ungroup, Close
                // Group, Snooze, Park and Advanced from here. Headings stay out: they act on nothing.
                let order_value = super::menu_state::order_menu_command(item).is_some();
                let hotkey = item["keyLabel"]
                    .as_str()
                    .filter(|_| !panel.row_confirm_is_armed(item));
                let key_waits = hotkey_waits_for_pointer(hotkey);
                let lit = selected || menu.hovered == Some((panel_index, item_index));
                // An x (turn_off.rs) stands where the hotkey would show.
                let row_key = if key_waits && (!lit || item.get("turnOff").is_some()) {
                    None
                } else {
                    menu_row_key(letter, hotkey)
                };
                // A row without a key gives the arrow's column to its label.
                let has_key = row_key.is_some();
                let key_cell = row_key.map(|key| menu_key_cell(key, foreground, scale));
                // Its pin shows in the key's place, so the key is drawn with it, further down. A
                // hotkey that shows no sooner than the pin stands beside it.
                let hover_pin = row_has_hover_pin(item);
                let turn_off = item.get("turnOff").is_some();
                let pin_over_key = hover_pin && !turn_off;
                let (key_cell, key_under_pin, key_under_x) = match key_cell {
                    key if turn_off => (None, None, key),
                    key if hover_pin && !key_waits => (None, key, None),
                    key => (key, None, None),
                };
                let ticked = item["checked"] == true && item["secondary"]["confirm"] != true;
                let first_click_only = item["firstClickOnly"] == true;
                let tick_before_key = ticked && has_key && !end_column && !key_waits;
                let tick = || titlebar_svg_icon("titlebar/check.svg", 14.0 * scale, foreground);
                let lines = item["lines"].as_array().map(|lines| {
                    let count = |at: usize| lines.get(at).and_then(Value::as_u64).unwrap_or(0);
                    (count(0), count(1))
                });
                let accessible_label = (!heading).then(|| {
                    if let Some((added, removed)) = lines {
                        return format!("{label} +{added} \u{2212}{removed}");
                    }
                    let why = item["detail"].as_str().filter(|_| says_why);
                    match why
                        .or(item["suffix"].as_str())
                        .or(item["keyLabel"].as_str())
                    {
                        Some(suffix) => format!("{label} {}", menu_text(suffix)),
                        None => label.clone(),
                    }
                });
                let row = h_flex()
                        .id(format!("native-menu-item-{panel_index}-{item_index}"))
                        .when_some(accessible_label, |row, name| {
                            row.role(gpui::Role::MenuItem)
                                .aria_label(name)
                                .on_a11y_action(gpui::AccessibleAction::Click, {
                                    let app = cx.entity().downgrade();
                                    move |_, window, cx| {
                                        let _ = app.update(cx, |app, cx| {
                                            app.activate_native_sidebar_menu_item(
                                                panel_index,
                                                item_index,
                                                row_bounds,
                                                true,
                                                window,
                                                cx,
                                            )
                                        });
                                    }
                                })
                        })
                        .w_full()
                        .min_h(px(row_height * scale))
                        .flex_shrink_0()
                        .px(px(10.0 * scale))
                        .gap(px(8.0 * scale))
                        .rounded(px(6.0 * scale))
                        .when(current, |row| row.bg(hover))
                        .when(selected, |row| row.bg(active_fill))
                        .when(item["callout"] == true, |row| {
                            let amber = gpui::rgb(0xD2A024);
                            row.py(px(8.0 * scale))
                                .bg(gpui::Rgba { a: 0.14, ..amber })
                                .border_1()
                                .border_color(gpui::Rgba { a: 0.45, ..amber })
                        })
                        .when(!disabled && !heading && !primary, |row| row.hover(move |row| row.bg(active_fill)))
                        .when(disabled && !says_why, |row| row.opacity(0.42))
                        .when(item["dim"] == true, |row| {
                            row.opacity(crate::app::native_sidebar::muted::MUTED_OPACITY)
                        })
                        .when_some(item["fold"].as_bool(), |row, open| row.aria_expanded(open))
                        .when(item["picks"] == true, |row| row.aria_selected(ticked))
                        .when(heading, |row| row.text_size(px(11.0 * scale)).opacity(0.6))
                        .when(primary, |row| {
                            let fill = foreground;
                            row.bg(fill)
                                .text_color(primary_ink)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .when(selected || current, |row| row.opacity(0.9))
                                .when(!disabled, |row| row.hover(move |row| row.bg(gpui::Hsla { a: 0.88, ..fill })))
                        })
                        .when(item["danger"] == true, |row| {
                            row.text_color(chrome_color(0xff7b72, 0xd32f2f))
                        })
                        .when_some(icon, |row, icon| {
                            use crate::app::window::native_modal_kit::{
                                MODAL_MONO_FONT, is_computer_asset, lettered_computer,
                            };
                            // A computer's icon, with its letters if it has any.
                            if is_computer_asset(&icon) {
                                let mark = gpui::svg()
                                    .path(icon)
                                    .text_color(icon_color)
                                    .size(px(16.0 * scale))
                                    .flex_shrink_0();
                                return match item["iconLetters"]
                                    .as_str()
                                    .filter(|letters| !letters.is_empty())
                                {
                                    Some(letters) => row.child(
                                        lettered_computer(
                                            mark,
                                            letters.to_string(),
                                            icon_color,
                                            MODAL_MONO_FONT,
                                            16.0 * scale,
                                            scale,
                                        ),
                                    ),
                                    None => row.child(mark),
                                };
                            }
                            row.child(
                                gpui::svg()
                                    .path(icon)
                                    .text_color(icon_color)
                                    .size(px(16.0 * scale))
                                    .flex_shrink_0(),
                            )
                        })
                        // A computer in a list of computers, by its id.
                        .when_some(item["computerIcon"].as_str(), |row, machine| {
                            let icon = crate::app::gx_chat::session_directory::machine_icon(machine);
                            let here = machine == ghostex_gx_core::LOCAL_MACHINE_ID
                                && crate::app::gx_chat::session_directory::mark_this_computer();
                            row.child(super::super::computer_mark::computer_icon(
                                icon,
                                16.0 * scale,
                                scale,
                                icon_color.into(),
                                here,
                                icon_color.into(),
                            ))
                        })
                        .when_some(image, |row, image| {
                            row.child(
                                gpui::img(image)
                                    .size(px(16.0 * scale))
                                    .flex_shrink_0()
                                    .opacity(dim)
                                    // A Space logo keeps its tile's rounded corners (selectors.rs).
                                    .when(item["imageRounded"] == true, |image| {
                                        image.rounded(px(3.0 * scale))
                                    }),
                            )
                        })
                        .when_some(color, |row, color| {
                            if badge {
                                row.child(super::workspace_tile::workspace_badge(
                                    item["icon"].as_str().unwrap_or("home"),
                                    color.into(),
                                    16.0 * scale,
                                ))
                            } else {
                                row.child(div().size(px(14.0 * scale)).rounded_full().bg(color))
                            }
                        })
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    h_flex()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .opacity(dim)
                                        .when(order_value, |row| row.w_full().justify_between())
                                        .gap(px(4.0 * scale))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_ellipsis()
                                                // A long suffix (Link to's "@owner's untitled
                                                // project") gives way before the label does.
                                                .when(item["suffix"].is_string(), |label| {
                                                    label.flex_shrink_0()
                                                })
                                                .child(label),
                                        )
                                        // A row's small chip ("main" on a project's main folder), in the
                                        // onboarding New chip's look: neutral, never a colour.
                                        .when_some(item["tag"].as_str(), |row, tag| {
                                            let light = crate::app::helpers::chrome_palette::chrome_uses_light_appearance();
                                            row.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(5.0 * scale))
                                                    .py(px(1.0 * scale))
                                                    .rounded(px(4.0 * scale))
                                                    .border_1()
                                                    .border_color(gpui::rgba(if light {
                                                        0x00000024
                                                    } else {
                                                        0xffffff24
                                                    }))
                                                    .bg(gpui::rgba(if light {
                                                        0x0000000a
                                                    } else {
                                                        0xffffff0f
                                                    }))
                                                    .text_size(px(11.0 * scale))
                                                    .child(ghostex_i18n::tr(tag).to_owned()),
                                            )
                                        })
                                        // The computer of a project its name alone doesn't tell apart.
                                        .when_some(item["computer"].as_str(), |row, machine| {
                                            let icon = crate::app::gx_chat::session_directory::machine_icon(machine);
                                            row.child(icon.element(13.0 * scale, scale, icon_color.into()))
                                        })
                                        .when_some(item["suffix"].as_str(), |row, suffix| {
                                            row.child(
                                                div()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .text_ellipsis()
                                                    .opacity(if order_value { 0.8 } else { 0.6 })
                                                    .when(!order_value, |hint| hint.text_size(px(11.0 * scale)))
                                                    .child(menu_text(suffix)),
                                            )
                                        }),
                                )
                                .when_some(
                                    item["detail"].as_str().filter(|detail| !detail.is_empty()),
                                    |column, detail| {
                                        let callout = item["callout"] == true;
                                        column.child(
                                            div()
                                                .min_w_0()
                                                .overflow_hidden()
                                                .when(callout, |note| {
                                                    note.line_clamp(2)
                                                        .text_size(px(11.0 * scale))
                                                        .line_height(px(15.0 * scale))
                                                        .opacity(0.85)
                                                })
                                                .when(!callout, |note| {
                                                    note.whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_size(px(11.0 * scale))
                                                        .opacity(0.6)
                                                })
                                                .child(menu_text(detail)),
                                        )
                                    },
                                ),
                        )
                        // Commit's lines added and removed.
                        .children(lines.and_then(|(added, removed)| {
                            use crate::app::native_sidebar::project_status::{
                                commit_lines, compact_count,
                            };
                            commit_lines(added, removed, 12.0 * scale, compact_count)
                        }))
                        .when(tick_before_key, |row| row.child(tick()))
                        .children(key_cell)
                        // A row's (i) (Remove Active projects' way back): its note as a
                        // tooltip on the icon alone, never a second line under the label.
                        .when_some(
                            item["info"]
                                .as_str()
                                .map(menu_text),
                            |row, info| {
                                row.child(self.native_sidebar_menu_info_button(
                                    format!("native-menu-info-{panel_index}-{item_index}"),
                                    info,
                                    foreground.opacity(0.55),
                                    hover,
                                    scale,
                                    cx,
                                ))
                            },
                        )
                        .when(item["supportsChat"] == true, |row| {
                            row.child(
                                gpui::svg()
                                    .path("titlebar/message-circle.svg")
                                    .size(px(14.0 * scale))
                                    .text_color(foreground.opacity(0.5)),
                            )
                        })
                        // A row's start button (the Unified filter's project rows): shown on the
                        // hovered or keyboard row, it closes the menu and runs its command.
                        .when_some(item.get("rowAction").cloned(), |row, action| {
                            let revealed = selected || row_menu_open;
                            let icon_path =
                                gpui_sidebar_command_icon_asset_path(action["icon"].as_str());
                            row.group(MENU_ROW_GROUP).child(
                                div()
                                    .id(format!("native-menu-action-{panel_index}-{item_index}"))
                                    .role(gpui::Role::Button)
                                    .aria_label(
                                        action["ariaLabel"].as_str().unwrap_or_default().to_owned(),
                                    )
                                    .flex_shrink_0()
                                    .size(px(SESSION_HOVER_BUTTON * scale))
                                    .mr(px(-6.0 * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0 * scale))
                                    .hover(|button| button.bg(hover))
                                    .when(!revealed, |button| button.opacity(0.0))
                                    .group_hover(MENU_ROW_GROUP, |button| button.opacity(1.0))
                                    .child(
                                        gpui::svg()
                                            .path(icon_path)
                                            .size(px(SESSION_HOVER_ICON * scale))
                                            .text_color(foreground.opacity(0.55)),
                                    )
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        if let Some(command) = action.get("command").cloned() {
                                            app.dismiss_native_sidebar_menu(cx);
                                            app.dispatch_native_sidebar_ui(command, cx);
                                        }
                                    })),
                            )
                        })
                        .when(row_menu, |row| {
                            let revealed = selected || row_menu_open;
                            row.child(
                                div()
                                    .id(format!("native-menu-more-{panel_index}-{item_index}"))
                                    .role(gpui::Role::Button)
                                    .aria_label(format!(
                                        "More for {}",
                                        item["rowMenu"]["label"].as_str().unwrap_or_default()
                                    ))
                                    .flex_shrink_0()
                                    .size(px(SESSION_HOVER_BUTTON * scale))
                                    // Beside the X as a session row's hover buttons sit together.
                                    .mr(px(-6.0 * scale))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0 * scale))
                                    .when(row_menu_open, |button| button.bg(hover))
                                    .hover(|button| button.bg(hover))
                                    .when(!revealed, |button| button.opacity(0.0))
                                    .group_hover(MENU_ROW_GROUP, |button| button.opacity(1.0))
                                    .child(
                                        gpui::svg()
                                            .path("titlebar/dots.svg")
                                            .size(px(SESSION_HOVER_ICON * scale))
                                            .text_color(foreground.opacity(0.55)),
                                    )
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.open_native_sidebar_row_menu(
                                            panel_index,
                                            item_index,
                                            row_on_screen,
                                            None,
                                            cx,
                                        );
                                    })),
                            )
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |app, event: &gpui::MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    app.open_native_sidebar_row_menu(
                                        panel_index,
                                        item_index,
                                        row_on_screen,
                                        Some(event.position.x + window_origin_x),
                                        cx,
                                    );
                                }),
                            )
                        })
                        .when_some(item.get("secondary"), |row, secondary| {
                            let label = menu_text(secondary["label"].as_str().unwrap_or_default());
                            let icon_only = label.is_empty();
                            let icon_path =
                                gpui_sidebar_command_icon_asset_path(secondary["icon"].as_str());
                            let armed = panel.row_is_armed(item);
                            // A button only the row under the pointer or the keyboard shows (the
                            // rail's ⋯ menu pins an unpinned row with it, app/sidebar_rail/menu.rs).
                            let hover_only = hover_pin && !selected;
                            // Painted over its column rather than added and removed, so no row
                            // changes size as it appears.
                            let revealed = !confirm || armed || selected || row_menu_open;
                            let overlay = || {
                                div()
                                    .absolute()
                                    .size_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                            };
                            let button = h_flex()
                                .id(format!("native-menu-secondary-{panel_index}-{item_index}"))
                                .role(gpui::Role::Button)
                                .when_some(secondary["ariaLabel"].as_str(), |button, name| {
                                    button.aria_label(if armed {
                                        format!("Click again: {name}")
                                    } else {
                                        name.to_owned()
                                    })
                                })
                                .map(|button| {
                                    // Over the key it stands in for, its icon ending where the
                                    // key does.
                                    if pin_over_key {
                                        button.absolute().right_0()
                                    } else {
                                        button.relative()
                                    }
                                })
                                .flex_shrink_0()
                                .rounded(px(4.0 * scale))
                                .hover(move |button| {
                                    button.bg(if armed { gpui::rgb(0xdc2626).into() } else { hover })
                                })
                                .map(|button| {
                                    // A two-click button is a session row's hover button, its
                                    // icon centred on the tick's column: half the difference
                                    // between it and the 14px tick hangs past the row's padding.
                                    if confirm {
                                        button
                                            .size(px(SESSION_HOVER_BUTTON * scale))
                                            .justify_center()
                                            .mr(px((14.0 - SESSION_HOVER_BUTTON) / 2.0 * scale))
                                    } else {
                                        button.h(px(28.0 * scale))
                                    }
                                })
                                // An icon-only button (the workspace menu's new-window button)
                                // is a square whose icon centre lines up with the checkmark
                                // other rows show at the same right edge (14px wide, flush).
                                .when(icon_only && !confirm, |button| {
                                    button
                                        .w(px(22.0 * scale))
                                        .justify_center()
                                        .mr(px(-4.0 * scale))
                                })
                                .when(!icon_only, |button| {
                                    button.px(px(5.0 * scale)).gap(px(3.0 * scale))
                                })
                                .when(armed, |button| button.bg(gpui::rgb(0xdc2626)))
                                .map(|button| {
                                    let icon_size =
                                        if confirm { SESSION_HOVER_ICON } else { 14.0 };
                                    let icon =
                                        gpui::svg().path(icon_path).size(px(icon_size * scale));
                                    if confirm {
                                        button
                                            .when(item["checked"] == true, |button| {
                                                button.child(
                                                    overlay()
                                                        .when(revealed, |tick| {
                                                            tick.opacity(0.0)
                                                        })
                                                        .group_hover(MENU_ROW_GROUP, |tick| {
                                                            tick.opacity(0.0)
                                                        })
                                                        .child(titlebar_svg_icon(
                                                            "titlebar/check.svg",
                                                            14.0 * scale,
                                                            foreground,
                                                        )),
                                                )
                                            })
                                            .child(
                                                overlay()
                                                    .when(!revealed, |mark| mark.opacity(0.0))
                                                    .group_hover(MENU_ROW_GROUP, |mark| {
                                                        mark.opacity(1.0)
                                                    })
                                                    .child(icon.text_color(if armed {
                                                        gpui::white()
                                                    } else {
                                                        foreground.opacity(0.55)
                                                    })),
                                            )
                                    } else {
                                        button.child(icon.text_color(foreground))
                                    }
                                })
                                .when(!icon_only, |button| button.child(label))
                                .when(hover_only, |button| {
                                    button.opacity(0.0).group_hover(MENU_ROW_GROUP, |button| {
                                        button.opacity(1.0)
                                    })
                                })
                                .on_click(cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.activate_native_sidebar_menu_secondary(
                                        panel_index,
                                        item_index,
                                        cx,
                                    );
                                }));
                            if pin_over_key {
                                row.child(
                                    menu_key_under_pin(
                                        key_under_pin,
                                        14.0 * scale,
                                        selected,
                                        Some(MENU_ROW_GROUP),
                                    )
                                    .h(px(28.0 * scale))
                                    .child(button),
                                )
                            } else {
                                row.child(button)
                            }
                        })
                        // Its x (turn_off.rs) stands in the key's place, right of its pin.
                        .when(turn_off, |row| {
                            let lit = selected || row_menu_open;
                            row.group(MENU_ROW_GROUP)
                                .child(
                                    menu_key_under_pin(
                                        key_under_x,
                                        14.0 * scale,
                                        lit || panel.turn_off_is_armed(item),
                                        Some(MENU_ROW_GROUP),
                                    )
                                    .h(px(28.0 * scale))
                                    .child(self.native_sidebar_menu_turn_off_button(
                                        (panel_index, item_index),
                                        item,
                                        lit,
                                        panel.turn_off_is_armed(item),
                                        MENU_ROW_GROUP,
                                        foreground,
                                        hover,
                                        scale,
                                        cx,
                                    )),
                                )
                                .on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                                    if !*hovered {
                                        app.disarm_native_sidebar_menu_row(panel_index, None, cx);
                                    }
                                }))
                        })
                        // A button that takes two clicks stands down as the pointer leaves, and
                        // shows while the pointer is on its row.
                        .when(row_menu && !confirm, |row| row.group(MENU_ROW_GROUP))
                        // CDXC:Sidebar 2026-11-21 WHY:
                        // User: hovering a rail ⋯ row should show an outline pin at its right; the
                        // click target worked but the icon stayed invisible, because its row was no
                        // hover group (only rows with a row menu or a two-click button were), so
                        // the button's group hover never fired. A hover-only button's row is one.
                        .when(
                            item["secondary"]["hoverOnly"] == true && !row_menu && !confirm,
                            |row| row.group(MENU_ROW_GROUP),
                        )
                        .when(confirm, |row| {
                            row.group(MENU_ROW_GROUP).on_hover(cx.listener(
                                move |app, hovered: &bool, _, cx| {
                                    app.set_native_sidebar_menu_hovered_row(
                                        (panel_index, item_index),
                                        *hovered,
                                        cx,
                                    );
                                    if !*hovered {
                                        app.disarm_native_sidebar_menu_row(panel_index, None, cx);
                                    }
                                },
                            ))
                        })
                        // What a pick does, beside the menu while the pointer rests on the row.
                        .when_some(
                            item["tooltip"].as_str().filter(|_| !confirm).map(menu_text),
                            |row, hint| {
                                self.native_sidebar_menu_row_hint(
                                    row,
                                    (panel_index, item_index),
                                    hint,
                                    px(0.0),
                                    cx,
                                )
                            },
                        )
                        .when(
                            key_waits && !confirm && !turn_off && !item["tooltip"].is_string(),
                            |row| {
                                row.on_hover(cx.listener(move |app, hovered: &bool, _, cx| {
                                    app.set_native_sidebar_menu_hovered_row(
                                        (panel_index, item_index),
                                        *hovered,
                                        cx,
                                    );
                                }))
                            },
                        )
                        // A chat this row hides waits for the user.
                        .when_some(item["wait"].as_str(), |row, wait| {
                            row.child(super::super::computers_line::wait_dot(wait, scale))
                        })
                        .when_some(item.get("only"), |row, only| {
                            let button = self.native_sidebar_menu_only_button(
                                (panel_index, item_index),
                                only,
                                selected,
                                MENU_ROW_GROUP,
                                hover,
                                scale,
                                cx,
                            );
                            row.group(MENU_ROW_GROUP).children(button)
                        })
                        .when(ticked && !tick_before_key, |row| row.child(tick()))
                        // The room its tick takes, so its Only stands where every row's does.
                        .when(item["picks"] == true && !ticked, |row| {
                            row.child(div().flex_none().w(px(14.0 * scale)))
                        })
                        .when_some(item["fold"].as_bool(), |row, open| {
                            let chevron = if open {
                                "titlebar/chevron-down.svg"
                            } else {
                                "titlebar/chevron-right.svg"
                            };
                            row.child(titlebar_svg_icon(chevron, 14.0 * scale, foreground))
                        })
                        .when(row_has_arrow(item), |row| {
                            row.child(titlebar_svg_icon(
                                "titlebar/chevron-right.svg",
                                14.0 * scale,
                                foreground,
                            ))
                        })
                        .when(
                            end_column
                                && !heading
                                && !row_has_arrow(item)
                                && has_key
                                && !key_waits
                                && item["checked"] != true
                                && (hover_pin || item.get("secondary").is_none()),
                            |row| row.child(div().flex_none().w(px(14.0 * scale))),
                        )
                        .on_click(cx.listener(move |app, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            // Its first click puts another row under the pointer.
                            if first_click_only && event.click_count() > 1 {
                                return;
                            }
                            if first_click_only {
                                // Its hint goes with it.
                                let at = (panel_index, item_index);
                                app.leave_native_sidebar_menu_row_hint(at, window, cx);
                            }
                            app.activate_native_sidebar_menu_item(
                                panel_index,
                                item_index,
                                row_bounds,
                                true,
                                window,
                                cx,
                            );
                        }));
                if item["foot"] == true {
                    foot = foot.child(row);
                } else {
                    content = content.child(self.native_space_menu_row(
                        row,
                        panel_index,
                        panel,
                        item,
                        scale,
                        cx,
                    ));
                }
                offset += row_height;
            }
            if searchable {
                content = self.native_space_menu_list(content, panel_index, scale, cx);
            }
            let tools =
                self.native_sidebar_menu_tools(panel_index, panel, foreground, hover, scale, cx);
            let scrollbar = Scrollbar::vertical(&panel.scroll)
                .mode(panel.scrollbar_mode(bounds.size, scale))
                .thickness(px(crate::app::consts::TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH));
            layers = layers.child(
                div()
                    .absolute()
                    .left(relative.x)
                    .top(relative.y)
                    .when(fill_window, |panel| panel.size_full())
                    .map(|layer| match under_head {
                        true => layer.child(
                            v_flex()
                                .id(format!("native-sidebar-menu-search-{panel_index}"))
                                .w(bounds.size.width)
                                .map(|column| {
                                    if fill_window {
                                        column.h_full()
                                    } else {
                                        column.h(bounds.size.height)
                                    }
                                })
                                .occlude()
                                .relative()
                                .rounded(px(
                                    crate::app::window::native_modal_kit::UI_RADIUS_PANEL * scale
                                ))
                                .border_1()
                                .border_color(titlebar_popup_menu_border_color())
                                .bg(surface)
                                .overflow_hidden()
                                .children(backdrop)
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                                .children(panel.search.as_ref().map(|search| {
                                    h_flex()
                                        .h(px(SIDEBAR_MENU_SEARCH_HEIGHT * scale))
                                        .flex_shrink_0()
                                        .gap(px(4.0 * scale))
                                        .px(px(6.0 * scale))
                                        .pt(px(6.0 * scale))
                                        .pb(px(2.0 * scale))
                                        .children(panel.is_search_page().then(|| {
                                            self.native_sidebar_menu_page_back(
                                                panel_index,
                                                foreground,
                                                hover,
                                                scale,
                                                cx,
                                            )
                                        }))
                                        .child(
                                            modal_typed_filter_field(
                                                light,
                                                surface.into(),
                                                &search.query,
                                                &search.placeholder,
                                                foreground.into(),
                                                foreground.opacity(0.6).into(),
                                                14.0 * scale,
                                                16.0 * scale,
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(32.0 * scale))
                                            .text_size(px(13.0 * scale)),
                                        )
                                }))
                                .children(tools)
                                .child(
                                    div()
                                        .relative()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_h_0()
                                        .child(content)
                                        .child(scrollbar),
                                )
                                .when(foot_height > 0.0, |column| column.child(foot)),
                        ),
                        false => layer.children(backdrop).child(content).child(scrollbar),
                    }),
            );
        }
        Some((
            layers,
            Bounds::from_corners(Point::new(left, top), Point::new(right, bottom)),
        ))
    }
}
