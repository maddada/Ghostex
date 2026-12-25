//! Themes > the AI card at the top of the page: three artwork pictures, Design any theme with AI,
//! what it does and one Design a theme button, with a line saying who draws the artwork. The
//! button opens Ask Ghostex AI with the theme-design request gxserver writes for the agent this
//! computer has (server/src/chief/theme_design.rs) and closes Settings so the chat shows.
//!
//! CDXC:Theming 2026-12-06 DECISION:
//! User, on the Themes page redesign: "i want prominent card near the top saying that they can use ai to design any theme they want and share it with others easily", then picked the Picture card (Q692) with the note "codex or gemini account are fine and if he doesn't have either one then we can just design the theme with claude doing artwork using code also. doesn't have to use codex specifically." One card right under the page title, above Ghostex uses, replaces the two rows at the bottom of Themes: Design a theme with Ask Ghostex AI (which needed a Codex account) and Describe a look (the 2026-11-20 starter-prompt row, CDXC:Theming 2026-11-20 in prompt_gallery.rs). It is never disabled: without Codex or Gemini the artwork is drawn in code. Make it your own on a built-in theme's card stays.
//! SEE-ALSO: server/src/chief/theme_design.rs (the request and who draws), apps/desktop/src/app/native_sidebar/chief.rs (`open_chief_design_theme`), apps/mobile/app/src/screens/settings/ThemeAiCard.tsx (the phone's card).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{SizedButtonSize, SizedButtonVariant, settings_sized_button};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_gxserver_rpc};
use super::ThemeTab;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, IntoElement, ObjectFit, ParentElement as _, Styled as _, StyledImage as _,
    Window, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

const TITLE: &str = "Design any theme with AI";
const COPY: &str = "Tell Ghostex AI the mood, colours and artwork you want. It paints the artwork, sets the colours and applies them. Like it? Share it with everyone under Community themes.";
/// The three artworks fanned out on the card's left, back to front.
const PICTURES: [&str; 3] = ["ember-forge", "synthwave-84", "orchid-dusk"];
/// One picture's size and how far each one sits from the one behind it.
const PICTURE_WIDTH: f32 = 168.0;
const PICTURE_HEIGHT: f32 = 94.0;
const PICTURE_STEP_X: f32 = 34.0;
const PICTURE_STEP_Y: f32 = 12.0;

/// What the card knows: gxserver's line about who draws the artwork (`None` while reading).
#[derive(Default)]
pub(super) struct AiCard {
    note: Option<String>,
}

impl ThemeTab {
    /// Asks gxserver who would draw a designed theme's artwork (`/api/chief` `themeArtist`).
    pub(super) fn load_theme_artist(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            return;
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store,
            "/api/chief",
            json!({ "op": "themeArtist" }),
            Duration::from_secs(15),
            move |result, cx| {
                let note = result.ok().and_then(|answer| {
                    answer
                        .get("note")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                });
                let _ = this.update(cx, |page, cx| {
                    page.ai_card.note = note;
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Design a theme: Ask Ghostex AI opens with the request, and Settings closes so the chat
    /// shows (the window is removed here, as the shell's own close does).
    fn design_theme_with_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        post_store_message(&self.store, json!({ "type": "designThemeWithChief" }), cx);
        window.remove_window();
        let store = self.store.clone();
        store.update(cx, |store, cx| store.close(cx));
    }

    /// The card: the fanned pictures, then the title, what it does, Design a theme and the line.
    pub(super) fn ai_card(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        let rim = p.foreground_alpha(0.12);
        let pictures: Vec<AnyElement> = PICTURES
            .iter()
            .enumerate()
            .filter_map(|(index, id)| {
                let picture = self.artwork_thumbnail(id)?;
                let step = index as f32;
                Some(
                    div()
                        .absolute()
                        .left(px(step * PICTURE_STEP_X))
                        .top(px((2.0 - step) * PICTURE_STEP_Y))
                        .w(px(PICTURE_WIDTH))
                        .h(px(PICTURE_HEIGHT))
                        .rounded(px(8.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(hsla(rim))
                        .shadow_md()
                        .child(img(picture).size_full().object_fit(ObjectFit::Cover))
                        .into_any_element(),
                )
            })
            .collect();
        let art_width = PICTURE_WIDTH + 2.0 * PICTURE_STEP_X;
        let art_height = PICTURE_HEIGHT + 2.0 * PICTURE_STEP_Y;
        let button = settings_sized_button(
            p,
            "theme-ai-design",
            "Design a theme",
            Some("modals/settings/sparkles.svg"),
            None,
            SizedButtonVariant::Secondary,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, window, cx| page.design_theme_with_ai(window, cx),
            cx,
        );
        h_flex()
            .w_full()
            .items_center()
            .flex_wrap()
            .gap_x(px(24.0))
            .gap_y(px(16.0))
            .px(px(20.0))
            .py(px(18.0))
            .child(
                div()
                    .relative()
                    .flex_shrink_0()
                    .w(px(art_width))
                    .h(px(art_height))
                    .children(pictures),
            )
            .child(
                v_flex()
                    .flex_1()
                    .flex_basis(px(240.0))
                    .min_w_0()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_size(px(15.0))
                            .line_height(px(20.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(ghostex_i18n::tr(TITLE)),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(18.57))
                            .text_color(hsla(p.muted))
                            .child(ghostex_i18n::tr(COPY)),
                    )
                    .child(
                        h_flex()
                            .mt(px(6.0))
                            .gap(px(12.0))
                            .items_center()
                            .flex_wrap()
                            .child(button)
                            .when_some(self.ai_card.note.clone(), |this, note| {
                                this.child(
                                    div()
                                        .min_w_0()
                                        .flex_1()
                                        .flex_basis(px(160.0))
                                        .text_size(px(12.0))
                                        .line_height(px(17.0))
                                        .text_color(hsla(p.muted))
                                        .child(note),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }
}
