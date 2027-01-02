//! The preview under General's App font and in its Text group: a few lines of chat at the fonts picked and
//! the Text strength set.
//!
//! CDXC:SessionChat 2026-10-31 DECISION:
//! User: "move all these to the interface page in settings and put the font next to them so we can preview the font there" and "make the preview show a few lines of chat like user message and reply by agent and thinking by agent". Its colours, sizes and fonts come from `native_chat/chat_text_look.rs`, the file the transcript itself draws from, so it cannot drift from the chat. It shows a font waiting for Apply through an exact family, which skips the substitution the rest of the app still draws with.
#[allow(dead_code)]
#[path = "../../../../native_chat/chat_text_look.rs"]
mod chat_text_look;

use super::super::super::super::native_modal_kit::hsla;
use super::super::super::palette::SettingsPalette;
use super::super::super::store::SettingsValues;
use super::colours::{Rgb, preview_colours};
use crate::ui_fonts::{exact_family, monospace_default_face, monospace_replacement, picked_family};
use chat_text_look::{
    CHAT_BODY_FONT, CHAT_MONO_FONT, ChatTextColors, ChatTextRoles, PROSE_LINE_HEIGHT, PROSE_SIZE,
    THINKING_GAP, USER_BUBBLE_PADDING, USER_BUBBLE_RADIUS, inline_code_fill,
    inline_code_font_scale, inline_code_padding_x, inline_code_radius, zoom_scale,
};
use ghostex_settings_catalog::theme_roles::roles_for;
use gpui::{
    AnyElement, App, FontWeight, Hsla, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div, px, relative,
};
use gpui_component::{h_flex, v_flex};

/// Registers the chat's body font, which otherwise waits for the first chat to open: Settings can
/// open before one has, and the preview would draw in the system's fallback instead.
pub(super) fn register_preview_fonts(cx: &App) {
    static REGISTERED: std::sync::Once = std::sync::Once::new();
    REGISTERED.call_once(|| {
        let faces = crate::assets::DM_SANS_UPRIGHT_FACES
            .iter()
            .map(|face| std::borrow::Cow::Borrowed(*face))
            .collect();
        if let Err(error) = cx.text_system().add_fonts(faces) {
            eprintln!("Could not register the chat preview's fonts: {error}");
        }
    });
}

/// The family the preview's prose draws in: the pick waiting for Apply, else what the app draws.
pub(super) fn preview_body_family(pending: Option<&str>) -> SharedString {
    match pending {
        None => CHAT_BODY_FONT.into(),
        Some(pick) => exact_family(picked_family(pick).unwrap_or(CHAT_BODY_FONT)),
    }
}

/// The family the preview's code draws in: the pick waiting for Apply, else what the app draws.
pub(super) fn preview_mono_family(pending: Option<&str>) -> SharedString {
    let installed = crate::ui_fonts::installed_families();
    match pending {
        None => CHAT_MONO_FONT.into(),
        Some(pick) => {
            monospace_replacement(pick, installed.as_ref().map(|families| families.as_slice()))
                .map_or_else(monospace_default_face, |family| exact_family(&family))
        }
    }
}

fn hsla_of(color: Rgb) -> Hsla {
    gpui::Rgba {
        r: color.0[0] as f32 / 255.0,
        g: color.0[1] as f32 / 255.0,
        b: color.0[2] as f32 / 255.0,
        a: 1.0,
    }
    .into()
}

/// The user bubble's fill: the chat background a step toward white, or black in light mode.
fn bubble_fill(background: Rgb, light: bool) -> Hsla {
    // Your bubble's soft blue over the chat background, as the chat draws it
    // (`ChatAppearance::user_message`).
    let (blue, share) = chat_text_look::user_bubble_blue(light);
    let tint = [(blue >> 16) & 0xff, (blue >> 8) & 0xff, blue & 0xff].map(f64::from);
    let share = f64::from(share);
    let mut channels = background.0;
    for (channel, tint) in channels.iter_mut().zip(tint) {
        *channel = tint * share + *channel * (1.0 - share);
    }
    hsla_of(Rgb(channels))
}

/// The colour theme role `id` sets in one appearance (helpers/theme_roles.rs reads the applied
/// settings the same way), or `None` while it keeps the chat's own.
fn preview_role(values: &SettingsValues, id: &str, light: bool) -> Option<Hsla> {
    let base = ghostex_settings_catalog::theme_colours::work_area_background_for_variant(
        values.map(),
        light,
    );
    let [r, g, b, a] = roles_for(values.map(), light)
        .into_iter()
        .find(|(role, _)| *role == id)?
        .1
        .rgba_on_base(light, base);
    Some(gpui::Rgba { r, g, b, a }.into())
}

/// Whether the chat draws in its light look: its own Chat theme, else the app's.
fn chat_is_light(p: &SettingsPalette, values: &SettingsValues) -> bool {
    match values.string("sessionChatTheme").as_str() {
        "light" => true,
        "dark" => false,
        _ => p.light,
    }
}

pub(super) fn chat_preview(
    p: &SettingsPalette,
    values: &SettingsValues,
    body_family: SharedString,
    mono_family: SharedString,
) -> AnyElement {
    let light = chat_is_light(p, values);
    // The Theme colours roles the chat takes, from the values on this page so an edit shows at once.
    let roles = ChatTextRoles::read(|id| preview_role(values, id, light));
    let colors = ChatTextColors::for_variant(light).with_roles(roles);
    let strength = ghostex_gx_chat_core::transcript::text_strength::text_strength(
        values.f64("sessionChatTextStrengthPercent"),
    )
    .unwrap_or(0);
    let muted_thinking = values.bool("sessionChatMutedThinking");
    // The chat's size under Interface scale, as every chat draws it.
    let scale = zoom_scale(
        ghostex_settings_catalog::interface_scale::scaled_area_value(
            values.map(),
            "sessionChatZoomPercent",
        )
        .unwrap_or(100.0) as f32,
    );
    let (_, background, _) = preview_colours(values, !light);
    let reply = colors.reply_prose(strength);
    let line = move |color: Hsla| {
        div()
            .min_w_0()
            .text_size(px(PROSE_SIZE * scale))
            .line_height(px(PROSE_LINE_HEIGHT * scale))
            .text_color(color)
    };
    let user = h_flex().w_full().justify_end().child(
        div()
            .max_w(relative(0.8))
            .rounded(px(USER_BUBBLE_RADIUS * scale))
            .p(px(USER_BUBBLE_PADDING * scale))
            .bg(roles
                .user_message
                .unwrap_or_else(|| bubble_fill(background, light)))
            .child(line(colors.user_prose(strength)).child(ghostex_i18n::tr(
                "Can you give this function a clearer name?",
            ))),
    );
    let thinking = line(colors.thinking(muted_thinking)).child(ghostex_i18n::tr(
        "Checking where it's called before renaming it.",
    ));
    let code = div()
        .flex_shrink_0()
        .px(px(inline_code_padding_x() * scale))
        .rounded(px(inline_code_radius() * scale))
        .bg(inline_code_fill(light))
        .font_family(mono_family)
        .font_weight(FontWeight::NORMAL)
        .text_size(px(PROSE_SIZE * inline_code_font_scale() * scale))
        // Text strength leaves code at the reply's own colour.
        .text_color(colors.reply_base())
        .child("greet_user(name)");
    let answer = h_flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.0 * scale))
        .child(line(reply).child(ghostex_i18n::tr("Done. It's now")))
        .child(code)
        .child(line(reply).child(ghostex_i18n::tr("and both callers use it.")));
    v_flex()
        .mt(px(8.0))
        .p(px(14.0))
        .gap(px(THINKING_GAP * scale))
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla_of(background))
        .font_family(body_family)
        .child(user)
        .child(thinking)
        .child(answer)
        .into_any_element()
}

/// Lifts `background` toward white in dark mode or black in light mode by `amount`, as the chat
/// lifts its fills off the transcript (`ChatAppearance::derive`).
fn lifted(background: Rgb, light: bool, amount: f64) -> Hsla {
    let target = if light { 0.0 } else { 255.0 };
    hsla_of(Rgb(background
        .0
        .map(|channel| channel + (target - channel) * amount)))
}

/// The Chat colours group's live preview (chat_colours.rs): your message, a reply with a link and
/// a code block on a card, and the box you type in, in the colours the page's theme roles set and
/// the chat's own otherwise, so a pick or a slider shows at once.
pub(super) fn chat_colours_preview(p: &SettingsPalette, values: &SettingsValues) -> AnyElement {
    let light = chat_is_light(p, values);
    let role = |id: &str| preview_role(values, id, light);
    let roles = ChatTextRoles::read(role);
    let colors = ChatTextColors::for_variant(light).with_roles(roles);
    let (_, background, _) = preview_colours(values, !light);
    let control = role("control").unwrap_or_else(|| {
        lifted(
            background,
            light,
            f64::from(if light {
                chat_text_look::INPUT_STEP_LIGHT
            } else {
                chat_text_look::INPUT_STEP_DARK
            }),
        )
    });
    // Links: the Links role, else the Accent, else the chat's own blue (reference-visual.json
    // `transcript.<mode>.url`, which markdown_links.rs reads).
    let link = role("link").or_else(|| role("accent")).unwrap_or_else(|| {
        hsla_of(if light {
            Rgb([0x14 as f64, 0x47 as f64, 0xe6 as f64])
        } else {
            Rgb([0x6c as f64, 0xb4 as f64, 0xff as f64])
        })
    });
    let border = role("border")
        .unwrap_or_else(|| lifted(background, light, if light { 0.095 } else { 0.062 }));
    let card = role("surface").unwrap_or_else(|| {
        if light {
            lifted(background, false, 0.6)
        } else {
            lifted(background, false, 0.035)
        }
    });
    let chat_box = role("chatBox").unwrap_or_else(|| {
        if light {
            lifted(background, false, 0.3)
        } else {
            lifted(background, false, 0.03)
        }
    });
    let code_fill = role("codeBlock").unwrap_or(control);
    let line = |color: Hsla| {
        div()
            .min_w_0()
            .text_size(px(PROSE_SIZE))
            .line_height(px(PROSE_LINE_HEIGHT))
            .text_color(color)
    };
    let user = h_flex().w_full().justify_end().child(
        div()
            .max_w(relative(0.8))
            .rounded(px(USER_BUBBLE_RADIUS))
            .p(px(USER_BUBBLE_PADDING))
            .bg(roles
                .user_message
                .unwrap_or_else(|| bubble_fill(background, light)))
            .child(
                line(colors.user_prose(0))
                    .child(ghostex_i18n::tr("Where do I change the bubble colour?")),
            ),
    );
    let reply = h_flex()
        .flex_wrap()
        .gap(px(4.0))
        .child(line(colors.reply_prose(0)).child(ghostex_i18n::tr("Under")))
        .child(
            line(link).child(crate::app::window::native_modal_kit::tr_text(
                "Settings \u{203a} Themes",
            )),
        )
        .child(line(colors.reply_prose(0)).child(ghostex_i18n::tr("in More theme colours:")));
    let code = div()
        .w_full()
        .rounded(px(12.0))
        .border_1()
        .border_color(border)
        .bg(code_fill)
        .px(px(12.0))
        .py(px(8.0))
        .font_family(preview_mono_family(None))
        .text_size(px(13.0))
        .text_color(colors.reply_base())
        .child("ghostex theme set userMessage=#33283a");
    let reply_card = v_flex()
        .gap(px(8.0))
        .p(px(10.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(border)
        .bg(card)
        .child(reply)
        .child(code);
    let composer = div()
        .w_full()
        .rounded(px(16.0))
        .border_1()
        .border_color(border)
        .bg(chat_box)
        .px(px(14.0))
        .py(px(10.0))
        .text_size(px(14.0))
        .text_color(colors.muted)
        .child(crate::app::window::native_modal_kit::tr_text(
            "Message the agent\u{2026}",
        ));
    v_flex()
        .w_full()
        .p(px(14.0))
        .gap(px(12.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(hsla(p.hairline))
        .bg(hsla_of(background))
        .font_family(CHAT_BODY_FONT)
        .child(user)
        .child(reply_card)
        .child(composer)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_waiting_draws_what_the_app_draws() {
        assert_eq!(
            preview_body_family(None),
            SharedString::from(CHAT_BODY_FONT)
        );
        assert_eq!(
            preview_mono_family(None),
            SharedString::from(CHAT_MONO_FONT)
        );
    }

    #[test]
    fn a_waiting_font_draws_exactly_that_font() {
        assert_eq!(
            preview_body_family(Some("Georgia")),
            exact_family("Georgia")
        );
        assert_eq!(preview_mono_family(Some("Menlo")), exact_family("Menlo"));
    }

    #[test]
    fn a_waiting_default_draws_the_default_even_with_a_font_applied() {
        assert_eq!(preview_body_family(Some("")), exact_family(CHAT_BODY_FONT));
        assert_eq!(
            preview_mono_family(Some("JetBrains Mono")),
            monospace_default_face()
        );
    }
}
