//! The Quick Access row shapes: Commands, Projects, Sessions, Saved Prompts, Files, and what the
//! search found.
//!
//! Every row is the same 40px line: a glyph, the title, a muted subtitle beside it, and
//! right-aligned accessories (keycaps, counts, chips, time, the lifecycle dot). A chat a search
//! found by a message adds a second line with that message's words, and so does a Live page found by
//! its words, whose row starts with its small picture. Rows carry no
//! buttons of their own; what a row can do lives in its actions menu (right-click, or the footer's
//! Actions panel), which the controller builds (packages/gx-core/src/quick_access/).
use super::super::native_modal_kit::{COMPUTER_ICON_MIN, MODAL_MONO_FONT, lettered_computer};
use super::chrome::{asset_icon_path, quick_access_icon, quick_access_tooltip};
use super::model::{
    QuickAccessChatMatch, QuickAccessIcon, QuickAccessPicture, QuickAccessPromptChip,
    QuickAccessRow,
};
use super::palette::{
    QUICK_ACCESS_META_FONT_SIZE, QUICK_ACCESS_RADIUS_MENU_ITEM, QUICK_ACCESS_ROW_FONT_SIZE,
    QUICK_ACCESS_ROW_HEIGHT, QUICK_ACCESS_ROW_PADDING_X, QUICK_ACCESS_ROW_RADIUS,
    QuickAccessPalette, hsla, parse_css_color,
};
use crate::app::native_sidebar::project_tile::{glass_tile, project_picture};
use crate::app::page_pictures::{self, PictureSize};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, MouseButton, MouseDownEvent, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, StyledText, Window, div, px,
    svg,
};
use gpui_component::h_flex;

pub(crate) struct RowCallbacks<V: 'static> {
    pub(crate) on_activate: std::rc::Rc<dyn Fn(&mut V, String, &mut Window, &mut Context<V>)>,
    pub(crate) on_hover: std::rc::Rc<dyn Fn(&mut V, String, &mut Window, &mut Context<V>)>,
    pub(crate) on_secondary: std::rc::Rc<
        dyn Fn(&mut V, String, gpui::Point<gpui::Pixels>, &mut Window, &mut Context<V>),
    >,
}

impl<V: 'static> Clone for RowCallbacks<V> {
    fn clone(&self) -> Self {
        Self {
            on_activate: self.on_activate.clone(),
            on_hover: self.on_hover.clone(),
            on_secondary: self.on_secondary.clone(),
        }
    }
}

/// The shared row line: hover selects, click activates, right-click opens the row's actions.
fn row_shell<V: 'static>(
    p: &QuickAccessPalette,
    id: (&'static str, usize),
    key: &str,
    active: bool,
    can_activate: bool,
    callbacks: &RowCallbacks<V>,
    cx: &mut Context<V>,
) -> Stateful<gpui::Div> {
    let p = *p;
    let activate = callbacks.on_activate.clone();
    let hover = callbacks.on_hover.clone();
    let secondary = callbacks.on_secondary.clone();
    let hover_key = key.to_string();
    let secondary_key = key.to_string();
    let activate_key = key.to_string();
    h_flex()
        .id(format!("{}-{key}", id.0))
        .w_full()
        .flex_shrink_0()
        .h(px(QUICK_ACCESS_ROW_HEIGHT))
        .min_h(px(QUICK_ACCESS_ROW_HEIGHT))
        .px(px(QUICK_ACCESS_ROW_PADDING_X))
        .gap(px(11.0))
        .items_center()
        .rounded(px(QUICK_ACCESS_ROW_RADIUS))
        .cursor_default()
        .when(active, |this| this.bg(hsla(p.row_selected)))
        .on_mouse_move(cx.listener(move |this, _, window, cx| {
            hover(this, hover_key.clone(), window, cx);
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                secondary(this, secondary_key.clone(), event.position, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            if can_activate {
                activate(this, activate_key.clone(), window, cx);
            }
        }))
}

/// A 22px tile behind a line glyph, so icon rows and image rows share one left edge.
fn glyph_tile(p: &QuickAccessPalette, icon: &QuickAccessIcon) -> AnyElement {
    match icon {
        QuickAccessIcon::Image { .. } => div()
            .flex_shrink_0()
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .child(quick_access_icon(icon, 20.0, p.item))
            .into_any_element(),
        _ => div()
            .flex_shrink_0()
            .size(px(22.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .bg(hsla(p.keycap))
            .child(quick_access_icon(icon, 14.0, p.item))
            .into_any_element(),
    }
}

/// A project's glyph: its picture as the sidebar draws it (project_tile.rs), else as every row's.
fn project_glyph(p: &QuickAccessPalette, icon: &QuickAccessIcon) -> AnyElement {
    let picture = match icon {
        QuickAccessIcon::Image { url } => crate::app::native_sidebar::images::sidebar_image(url),
        QuickAccessIcon::Tile { tile } => return glass_tile(Some(tile), "", p.light, 22.0),
        _ => None,
    };
    match picture {
        Some(picture) => project_picture(picture, p.light, 22.0),
        None => glyph_tile(p, icon),
    }
}

/// Title and muted subtitle on one baseline. The subtitle gives way first.
fn row_text(p: &QuickAccessPalette, title: &str, subtitle: &str) -> gpui::Div {
    row_text_marked(p, title, subtitle, &QuickAccessIcon::None, "", &[], false)
}

/// An armed row's "Are you sure?" (gx-core confirm_in_place.rs): in the destructive red, bold,
/// as an armed menu row draws (CDXC:ContextMenus 2026-10-10 in app/context_menu.rs).
fn armed_row_text(p: &QuickAccessPalette, title: &str) -> gpui::Div {
    h_flex().flex_1().min_w_0().child(
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(QUICK_ACCESS_ROW_FONT_SIZE))
            .line_height(px(20.0))
            .font_weight(FontWeight::BOLD)
            .text_color(hsla(p.destructive))
            .child(SharedString::from(title.to_string())),
    )
}

/// The search words' style: the hit fill, `color`, semibold.
pub(super) fn hit_style(p: &QuickAccessPalette, color: gpui::Rgba) -> HighlightStyle {
    HighlightStyle {
        color: Some(hsla(color)),
        background_color: Some(hsla(p.search_hit())),
        font_weight: Some(FontWeight::SEMIBOLD),
        ..Default::default()
    }
}

/// `ranges` (byte ranges from gx-core) that are whole characters of `text`, with `style`.
pub(super) fn styled_ranges(
    text: &str,
    ranges: &[[usize; 2]],
    shift: usize,
    style: HighlightStyle,
) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    ranges
        .iter()
        .map(|[start, end]| (start + shift, end + shift))
        .filter(|(start, end)| {
            start < end
                && *end <= text.len()
                && text.is_char_boundary(*start)
                && text.is_char_boundary(*end)
        })
        .map(|(start, end)| (start..end, style))
        .collect()
}

/// `text` with the search words (`ranges`) marked.
fn highlighted(
    p: &QuickAccessPalette,
    text: &str,
    ranges: &[[usize; 2]],
    color: gpui::Rgba,
) -> StyledText {
    // Broadcast mode masks session titles and paths; a title the mask changed loses its match
    // marks, whose places no longer line up (CDXC:ScreenshotMode 2026-12-16 in
    // app/screenshot_mode.rs).
    if let std::borrow::Cow::Owned(masked) = crate::app::screenshot_mode::mask_for_screen(text) {
        return StyledText::new(masked);
    }
    StyledText::new(text.to_string()).with_highlights(styled_ranges(
        text,
        ranges,
        0,
        hit_style(p, color),
    ))
}

/// The second line of a chat a search found by a message: `You:` or the agent's
/// name, then the words from near the match, cut with an ellipsis at the row's end.
fn chat_match_line(p: &QuickAccessPalette, found: &QuickAccessChatMatch) -> gpui::Div {
    let prefix = if found.who.is_empty() {
        String::new()
    } else {
        format!("{}: ", found.who)
    };
    let text = format!("{prefix}{}", found.text);
    // As the row's title: Broadcast mode masks the words, whose marks would be off then.
    let masked = match crate::app::screenshot_mode::mask_for_screen(&text) {
        std::borrow::Cow::Owned(masked) => Some(masked),
        std::borrow::Cow::Borrowed(_) => None,
    };
    let mut highlights = Vec::new();
    if !prefix.is_empty() {
        highlights.push((
            0..prefix.len() - 1,
            HighlightStyle {
                color: Some(hsla(p.item)),
                font_weight: Some(FontWeight::SEMIBOLD),
                ..Default::default()
            },
        ));
    }
    highlights.extend(styled_ranges(
        &text,
        &found.highlights,
        prefix.len(),
        hit_style(p, p.foreground),
    ));
    div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .text_size(px(QUICK_ACCESS_META_FONT_SIZE))
        .line_height(px(17.0))
        .text_color(hsla(p.muted))
        .child(match masked {
            Some(masked) => StyledText::new(masked),
            None => StyledText::new(text).with_highlights(highlights),
        })
}

/// [`row_text`] with a glyph before the subtitle: a session row's computer while History lists a
/// project on several computers (gx-core quick_access/sessions.rs).
fn row_text_marked(
    p: &QuickAccessPalette,
    title: &str,
    subtitle: &str,
    subtitle_icon: &QuickAccessIcon,
    subtitle_letters: &str,
    title_highlights: &[[usize; 2]],
    keep_subtitle: bool,
) -> gpui::Div {
    let marked = !matches!(subtitle_icon, QuickAccessIcon::None);
    h_flex()
        .flex_1()
        .min_w_0()
        .gap(px(9.0))
        .items_baseline()
        .child(
            div()
                .flex_shrink(1.0)
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(QUICK_ACCESS_ROW_FONT_SIZE))
                .line_height(px(20.0))
                .text_color(hsla(p.foreground))
                .child(highlighted(p, title, title_highlights, p.foreground)),
        )
        .children((!subtitle.is_empty()).then(|| {
            let text = div()
                .map(|this| {
                    if keep_subtitle {
                        this.flex_shrink_0().max_w(gpui::relative(0.45))
                    } else {
                        this.flex_shrink(8.0).min_w_0()
                    }
                })
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(QUICK_ACCESS_META_FONT_SIZE))
                .line_height(px(20.0))
                .text_color(hsla(p.muted))
                .child(SharedString::from(
                    crate::app::screenshot_mode::masked_string(subtitle),
                ));
            if !marked {
                return text;
            }
            h_flex()
                .flex_shrink(8.0)
                .min_w_0()
                .gap(px(4.0))
                .items_center()
                .self_center()
                .child({
                    // A computer's icon, as large with letters as without, in a 12px line.
                    let icon = quick_access_icon(subtitle_icon, COMPUTER_ICON_MIN, p.muted);
                    div()
                        .flex_shrink_0()
                        .my(px((12.0 - COMPUTER_ICON_MIN) / 2.0))
                        .child(if subtitle_letters.is_empty() {
                            icon
                        } else {
                            lettered_computer(
                                icon,
                                subtitle_letters.to_string(),
                                hsla(p.muted),
                                MODAL_MONO_FONT,
                                COMPUTER_ICON_MIN,
                                1.0,
                            )
                            .into_any_element()
                        })
                })
                .child(text)
        }))
}

fn accessories() -> gpui::Div {
    h_flex().flex_shrink_0().gap(px(10.0)).items_center()
}

fn meta(p: &QuickAccessPalette, text: &str) -> gpui::Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(QUICK_ACCESS_META_FONT_SIZE))
        .line_height(px(20.0))
        .text_color(hsla(p.muted))
        .child(SharedString::from(text.to_string()))
}

fn status_dot(p: &QuickAccessPalette, lit: bool) -> gpui::Div {
    div()
        .flex_shrink_0()
        .size(px(6.0))
        .rounded_full()
        .bg(hsla(if lit { p.status_dot_open } else { p.status_dot }))
}

/// A row's hotkey, as plain key icons (CDXC:Hotkeys 2026-12-24 in settings-catalog key_icons.rs).
pub(crate) fn hotkey_keycaps(p: &QuickAccessPalette, label: &str) -> AnyElement {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(hsla(p.muted))
        .child(SharedString::from(label.to_string()))
        .into_any_element()
}

/// `/Users/me/dev/app` as `~/dev/app`, the way the row's subtitle reads best.
fn home_relative(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_string(),
    }
}

pub(crate) fn quick_access_row<V: 'static>(
    p: &QuickAccessPalette,
    row: &QuickAccessRow,
    index: usize,
    selected: bool,
    hovered: bool,
    callbacks: &RowCallbacks<V>,
    cx: &mut Context<V>,
) -> AnyElement {
    let active = selected || hovered;
    match row {
        QuickAccessRow::Command {
            key,
            title,
            icon,
            hotkey,
            armed,
        } => row_shell(
            p,
            ("quick-access-command", index),
            key,
            active,
            true,
            callbacks,
            cx,
        )
        .child(glyph_tile(p, icon))
        .child(if *armed {
            armed_row_text(p, title)
        } else {
            row_text(p, title, "")
        })
        .children((!hotkey.is_empty()).then(|| hotkey_keycaps(p, hotkey)))
        .into_any_element(),
        QuickAccessRow::Project {
            key,
            title,
            icon,
            tooltip,
            session_count,
            is_open,
            is_hidden,
        } => {
            let sessions = match session_count {
                0 => String::new(),
                1 => "1 session".to_string(),
                count => format!("{count} sessions"),
            };
            row_shell(
                p,
                ("quick-access-project", index),
                key,
                active,
                true,
                callbacks,
                cx,
            )
            .tooltip({
                let tooltip = tooltip.clone();
                move |window, cx| quick_access_tooltip(tooltip.clone(), window, cx)
            })
            .child(project_glyph(p, icon))
            .child(row_text(p, title, &home_relative(tooltip)))
            .child(
                accessories()
                    .children(is_hidden.then(|| {
                        svg()
                            .path(asset_icon_path("eye-off"))
                            .size(px(14.0))
                            .flex_shrink_0()
                            .text_color(hsla(p.muted))
                    }))
                    .children((!sessions.is_empty()).then(|| meta(p, &sessions)))
                    .child(status_dot(p, *is_open)),
            )
            .into_any_element()
        }
        QuickAccessRow::Session {
            key,
            title,
            icon,
            project_label,
            computer_icon,
            computer_letters,
            file_size,
            file_size_loading,
            time,
            in_sidebar,
            sleeping,
            can_activate,
            ..
        } => row_shell(
            p,
            ("quick-access-session", index),
            key,
            active,
            *can_activate,
            callbacks,
            cx,
        )
        .child(glyph_tile(p, icon))
        .child(row_text_marked(
            p,
            title,
            project_label,
            computer_icon,
            computer_letters,
            &[],
            false,
        ))
        .child(
            accessories()
                .children((!file_size.is_empty()).then(|| {
                    meta(p, file_size).when(*file_size_loading, |this| this.opacity(0.35))
                }))
                .child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(28.0))
                        .flex()
                        .justify_end()
                        .child(meta(p, time)),
                )
                .child(status_dot(p, *in_sidebar && !*sleeping)),
        )
        .into_any_element(),
        QuickAccessRow::Prompt {
            key,
            title,
            tooltip,
            project_name,
            project_icon,
            session_title,
            tags,
            time,
            is_favorite,
        } => {
            let glyph = if matches!(project_icon, QuickAccessIcon::None) {
                QuickAccessIcon::Asset {
                    name: "note".to_string(),
                    color: None,
                }
            } else {
                project_icon.clone()
            };
            row_shell(
                p,
                ("quick-access-prompt", index),
                key,
                active,
                true,
                callbacks,
                cx,
            )
            .tooltip({
                let tooltip = tooltip.clone();
                move |window, cx| quick_access_tooltip(tooltip.clone(), window, cx)
            })
            .child(project_glyph(p, &glyph))
            .child(row_text(p, title, project_name))
            .child(
                accessories()
                    .gap(px(7.0))
                    .children(is_favorite.then(|| {
                        svg()
                            .path(asset_icon_path("star-filled"))
                            .size(px(13.0))
                            .flex_shrink_0()
                            .text_color(hsla(p.favorite))
                    }))
                    .children((!session_title.is_empty()).then(|| neutral_chip(p, session_title)))
                    .children(tags.iter().take(2).map(|tag| tag_chip(p, tag)))
                    .child(meta(p, time)),
            )
            .into_any_element()
        }
        QuickAccessRow::File {
            key,
            title,
            folder,
            icon,
            tooltip,
        } => row_shell(
            p,
            ("quick-access-file", index),
            key,
            active,
            true,
            callbacks,
            cx,
        )
        .tooltip({
            let tooltip = tooltip.clone();
            move |window, cx| quick_access_tooltip(tooltip.clone(), window, cx)
        })
        .child(glyph_tile(p, icon))
        .child(row_text(p, title, folder))
        .into_any_element(),
        QuickAccessRow::Found {
            key,
            title,
            title_highlights,
            detail,
            icon,
            trailing,
            trailing_is_key,
            armed,
            can_activate,
            chat_match,
            picture,
        } => {
            let line = if *armed {
                armed_row_text(p, title)
            } else {
                row_text_marked(
                    p,
                    title,
                    &home_relative(detail),
                    &QuickAccessIcon::None,
                    "",
                    title_highlights,
                    true,
                )
            };
            row_shell(
                p,
                ("quick-access-found", index),
                key,
                active,
                *can_activate,
                callbacks,
                cx,
            )
            // The message's words are a second line and a page has its picture, so the row grows to
            // fit them.
            .when(chat_match.is_some() || picture.is_some(), |this| {
                this.h_auto().py(px(6.0))
            })
            .child(match picture {
                Some(picture) => page_picture(p, picture, icon, cx),
                None => glyph_tile(p, icon),
            })
            .child(match chat_match {
                Some(found) => gpui_component::v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(line.w_full())
                    .child(chat_match_line(p, found)),
                None => line,
            })
            .children((!trailing.is_empty()).then(|| {
                if *trailing_is_key {
                    hotkey_keycaps(p, trailing)
                } else {
                    meta(p, trailing).into_any_element()
                }
            }))
            .into_any_element()
        }
    }
}

/// A Live page's small picture, with a play sign when it has a video on it; without a picture, only
/// the play sign or its icon.
fn page_picture<V: 'static>(
    p: &QuickAccessPalette,
    page: &QuickAccessPicture,
    icon: &QuickAccessIcon,
    cx: &mut Context<V>,
) -> AnyElement {
    let picture = page_pictures::picture(
        &page.machine_id,
        &page.page_id,
        PictureSize::Row,
        p.light,
        cx,
    );
    div()
        .relative()
        .flex_shrink_0()
        .w(px(PAGE_PICTURE.0))
        .h(px(PAGE_PICTURE.1))
        .rounded(px(5.0))
        .overflow_hidden()
        .bg(hsla(p.keycap))
        .child(match picture {
            Some(picture) => gpui::img(picture)
                .size_full()
                .rounded(px(5.0))
                .object_fit(gpui::ObjectFit::Cover)
                .into_any_element(),
            None => h_flex()
                .size_full()
                .items_center()
                .justify_center()
                .children((!page.video).then(|| glyph_tile(p, icon)))
                .into_any_element(),
        })
        .children(page.video.then(|| page_pictures::play_sign(16.0)))
        .into_any_element()
}

/// The picture of a Live page's row.
const PAGE_PICTURE: (f32, f32) = (58.0, 36.0);

/// A tag: a 20px chip with the tag's color as a dot.
fn tag_chip(p: &QuickAccessPalette, chip: &QuickAccessPromptChip) -> AnyElement {
    let color = chip
        .color
        .as_deref()
        .map(|color| parse_css_color(color, p.foreground))
        .unwrap_or(p.foreground);
    h_flex()
        .flex_shrink_0()
        .max_w(px(110.0))
        .h(px(20.0))
        .pl(px(6.0))
        .pr(px(7.0))
        .gap(px(5.0))
        .items_center()
        .rounded(px(QUICK_ACCESS_RADIUS_MENU_ITEM))
        .bg(hsla(p.chip_background(color)))
        .text_size(px(11.5))
        .line_height(px(14.0))
        .text_color(hsla(p.chip_text(color)))
        .child(
            div()
                .flex_shrink_0()
                .size(px(6.0))
                .rounded_full()
                .bg(hsla(color)),
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(chip.label.clone())),
        )
        .into_any_element()
}

/// The source session's title: the tag chip's geometry with no tag color, capped
/// so a long title cannot push the tags or the time off the row.
fn neutral_chip(p: &QuickAccessPalette, label: &str) -> AnyElement {
    h_flex()
        .flex_shrink_0()
        .max_w(px(120.0))
        .h(px(20.0))
        .px(px(7.0))
        .items_center()
        .rounded(px(QUICK_ACCESS_RADIUS_MENU_ITEM))
        .bg(hsla(p.keycap))
        .text_size(px(11.5))
        .line_height(px(14.0))
        .text_color(hsla(p.muted))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(SharedString::from(label.to_string())),
        )
        .into_any_element()
}
