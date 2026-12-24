//! What the Chat Box and Chat Transcript pages share: a preview across the top that stays in view
//! and the page's rows under it, which scroll (`PinnedPreview`, page.rs). Each row saves at once, and the
//! preview moves with it (`motion.rs`); pointing at a row outlines what it changes. Rows that are
//! Power User Flags fold at the bottom of the page as on every page, and the preview still shows
//! them.
use super::super::super::super::super::native_modal_kit::*;
use super::super::super::super::fields::settings_section;
use super::super::super::super::page::{PageBlock, PinnedPreview};
use super::super::super::super::palette::SettingsPalette;
use super::super::{GeneralCx, GeneralTab};
use super::motion::{Part, parts};
use super::preview::PreviewState;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

/// A row that outlines its parts in the preview while the pointer is on it.
pub(super) fn lit_row(
    key: &'static str,
    row: AnyElement,
    cx: &mut Context<GeneralTab>,
) -> AnyElement {
    div()
        .id(SharedString::from(format!("chat-look-row-{key}")))
        .w_full()
        .on_hover(
            cx.listener(move |page: &mut GeneralTab, hovered: &bool, _, cx| {
                if *hovered {
                    page.chat_look.lit = Some(key);
                    cx.notify();
                } else if page.chat_look.lit == Some(key) {
                    page.chat_look.lit = None;
                    cx.notify();
                }
            }),
        )
        .child(row)
        .into_any_element()
}

/// A small label naming a change the preview just showed: `+` for a part that now shows, `−` for
/// one that went away.
fn change_chip(p: &SettingsPalette, part: Part, shown: bool) -> AnyElement {
    let text = format!(
        "{} {}",
        if shown { "+" } else { "−" },
        crate::hotkey_label::text_with_key_icons(ghostex_i18n::tr(part.label()))
    );
    div()
        .flex_shrink_0()
        .h(px(20.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .rounded(px(6.0))
        .text_size(px(11.5))
        .whitespace_nowrap()
        .when_else(
            shown,
            |this| {
                this.bg(hsla(p.foreground_alpha(0.08)))
                    .text_color(hsla(p.foreground))
            },
            |this| {
                this.border_1()
                    .border_color(hsla(p.hairline))
                    .text_color(hsla(p.muted))
                    .line_through()
            },
        )
        .child(text)
        .into_any_element()
}

/// The page: in a Power User Flags fold the rows alone (the preview above shows them too),
/// otherwise the rows, with the preview and the line under it pinned above them. `draw` draws the preview.
pub(super) fn page_sections(
    page: &mut GeneralTab,
    g: &GeneralCx,
    window: &mut Window,
    cx: &mut Context<GeneralTab>,
    section: &'static str,
    title: &'static str,
    rows: Vec<AnyElement>,
    draw: impl FnOnce(&SettingsPalette, &PreviewState) -> AnyElement,
) -> Vec<PageBlock> {
    if g.search.is_fold_pass() {
        return settings_section(&g.p, g.section_title(section, title), None, None, rows)
            .map(|block| vec![PageBlock::section(section, block)])
            .unwrap_or_default();
    }
    let status_line = !g.search.hidden_keys.contains(&"chatStatusLineFontSize");
    let shown = parts(&g.values, status_line);
    page.chat_look.observe(&shown, !cx.reduce_motion());
    if page.chat_look.animating() {
        window.request_animation_frame();
    }
    let motion = &page.chat_look;
    let state = PreviewState {
        shown: &shown,
        motion,
    };
    let recent = motion.recent();
    let caption: AnyElement = if recent.is_empty() {
        div()
            .text_size(px(12.5))
            .line_height(px(17.0))
            .text_color(hsla(g.p.muted))
            .child(ghostex_i18n::tr(
                "Point at a setting to outline what it changes here.",
            ))
            .into_any_element()
    } else {
        h_flex()
            .flex_wrap()
            .gap(px(4.0))
            .children(
                recent
                    .into_iter()
                    .take(3)
                    .map(|(part, shown)| change_chip(&g.p, part, shown)),
            )
            .into_any_element()
    };
    let preview = v_flex()
        .w_full()
        .gap(px(10.0))
        .child(draw(&g.p, &state))
        .child(div().px(px(4.0)).child(caption))
        .into_any_element();
    // The preview stays on top while only the rows and their fold scroll (page.rs).
    page.pinned = Some(PinnedPreview::Top(preview));
    settings_section(&g.p, "", None, None, rows)
        .map(|block| vec![PageBlock::section(section, block)])
        .unwrap_or_default()
}
