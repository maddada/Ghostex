//! What the page shows once all twenty are earned: the picture, Post on X and, while it is on, the
//! free call.

use std::sync::Arc;

use base64::Engine as _;
use ghostex_i18n::tr;
#[cfg(not(ghostex_web))]
use ghostex_i18n::tr_args;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FontWeight, Image, ImageFormat, IntoElement, ParentElement as _,
    Styled as _, div, img, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

use super::board::{Board, ask};
use super::page::AchievementsPage;
use crate::app::window::native_modal_kit::{
    ModalButtonTone, ModalPalette, hsla, modal_action_button, modal_icon,
};

const POST_TEXT: &str = "I earned all 20 badges in Ghostex, the free, open source workspace for coding agents. @maddada";
const POST_URL: &str = "https://ghostex.dev";

#[derive(Default)]
pub(super) struct Prize {
    picture: Option<Arc<Image>>,
    asked: bool,
    /// Post on X was pressed: the picture waits on the clipboard.
    posting: bool,
}

fn post_on_x_url() -> String {
    let mut url = gpui::http_client::Url::parse("https://x.com/intent/post")
        .expect("the X compose address parses");
    url.query_pairs_mut()
        .append_pair("text", POST_TEXT)
        .append_pair("url", POST_URL);
    url.to_string()
}

impl AchievementsPage {
    pub(super) fn load_prize(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.prize.asked, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let png = ask(json!({ "picture": true })).await.and_then(|answer| {
                base64::engine::general_purpose::STANDARD
                    .decode(answer["picture"].as_str()?)
                    .ok()
            });
            let _ = this.update(cx, |page, cx| {
                page.prize.asked = png.is_some();
                page.prize.picture =
                    png.map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                cx.notify();
            });
        })
        .detach();
    }

    fn post_on_x(&mut self, cx: &mut Context<Self>) {
        // X takes no picture from a link, so it goes along on the clipboard.
        self.prize.posting = self.copy_prize(cx);
        crate::app::helpers::telemetry::record_gpui_achievement_action_telemetry(
            "share_post_x",
            None,
        );
        crate::app::helpers::gpui_open_external_url(&post_on_x_url(), cx);
        cx.notify();
    }

    fn copy_prize(&mut self, cx: &mut Context<Self>) -> bool {
        self.prize
            .picture
            .as_ref()
            .is_some_and(|picture| crate::app::helpers::gpui_copy_picture_to_clipboard(picture, cx))
    }

    #[cfg(not(ghostex_web))]
    fn save_prize(&mut self, cx: &mut Context<Self>) {
        let (Some(picture), Some(app)) = (self.prize.picture.clone(), self.app.upgrade()) else {
            return;
        };
        crate::app::helpers::telemetry::record_gpui_achievement_action_telemetry(
            "share_save_picture",
            None,
        );
        let folder = crate::app::visual_page_pdf::page_export_folder();
        let picked = cx.prompt_for_new_path(&folder, Some("ghostex-badges.png"));
        cx.spawn(async move |_, cx| {
            let Ok(Ok(Some(path))) = picked.await else {
                return;
            };
            let written = std::fs::write(&path, picture.bytes());
            app.update(cx, |app, cx| match written {
                Ok(()) => app.dispatch_gpui_app_modal_toast(
                    "success",
                    tr("Picture saved"),
                    &tr_args("Saved to {path}", &[("path", &path.display().to_string())]),
                    cx,
                ),
                Err(error) => app.dispatch_gpui_app_modal_toast(
                    "warning",
                    tr("The picture could not be saved"),
                    &error.to_string(),
                    cx,
                ),
            });
        })
        .detach();
    }

    pub(super) fn render_prize(
        &self,
        p: &ModalPalette,
        board: &Board,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let waiting = self.prize.picture.is_none();
        #[cfg(not(ghostex_web))]
        let keep = modal_action_button(
            p,
            "achievements-save",
            "Save picture",
            None,
            ModalButtonTone::Neutral,
            waiting,
            |page: &mut Self, _, cx| page.save_prize(cx),
            cx,
        );
        #[cfg(ghostex_web)]
        let keep = modal_action_button(
            p,
            "achievements-copy",
            "Copy picture",
            None,
            ModalButtonTone::Neutral,
            waiting,
            |page: &mut Self, _, cx| {
                crate::app::helpers::telemetry::record_gpui_achievement_action_telemetry(
                    "share_copy_picture",
                    None,
                );
                let _ = page.copy_prize(cx);
            },
            cx,
        );
        let line = |text: &'static str| {
            div()
                .text_size(px(13.5))
                .line_height(px(20.0))
                .text_color(hsla(p.foreground).opacity(0.85))
                .child(tr(text))
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(px(20.0))
            .p(px(16.0))
            .rounded(px(12.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .child(
                // The picture's own shape, 1200 by 630.
                div()
                    .flex_none()
                    .w(px(380.0))
                    .h(px(199.5))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .bg(hsla(p.raised))
                    .children(
                        self.prize
                            .picture
                            .clone()
                            .map(|picture| img(picture).w(px(380.0)).h(px(199.5))),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(260.0))
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(tr("You have all 20 badges")),
                    )
                    .when(board.offer, |words| {
                        words
                            .child(line(
                                "You get a free short call with the maker of Ghostex, to get more out of your agents. To claim it, post your picture on X. The post mentions @maddada, and you get a link to pick a time.",
                            ))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(hsla(p.muted))
                                    .child(tr("Limited time.")),
                            )
                    })
                    .when(!board.offer, |words| {
                        words.child(line("Show people what you can do with your agents."))
                    })
                    .child(
                        h_flex()
                            .mt(px(6.0))
                            .w_full()
                            .gap(px(8.0))
                            .child(modal_action_button(
                                p,
                                "achievements-post",
                                "Post on X",
                                Some(
                                    modal_icon(
                                        "titlebar/brand-x-logo.svg",
                                        12.0,
                                        p.primary_button_text(),
                                    )
                                    .into_any_element(),
                                ),
                                ModalButtonTone::Primary,
                                waiting,
                                |page: &mut Self, _, cx| page.post_on_x(cx),
                                cx,
                            ))
                            .child(keep),
                    )
                    .when(self.prize.posting, |words| {
                        words.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(hsla(p.muted))
                                .child(tr("Your picture is copied. Paste it into the post.")),
                        )
                    }),
            )
            .into_any_element()
    }
}
