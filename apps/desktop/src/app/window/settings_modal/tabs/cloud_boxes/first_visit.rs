//! What someone sees who has no service and no box yet: what boxes are for, what they cost and what
//! keeps the bill small, above the services to pick from.
use super::super::super::fields::{card_inset, settings_icon, settings_section};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use super::cloud_limit::amount;
use super::rows::words_to_come;
use crate::app::window::native_modal_kit::tr_text;
use gpui::{
    AnyElement, App, FontWeight, Hsla, IntoElement, ParentElement as _, SharedString, Styled as _,
    div, px,
};
use gpui_component::{h_flex, v_flex};

/// Room for "No surprises" and the words that stand beside it in other languages.
const NAME_WIDTH: f32 = 130.0;
/// Below this a row's sentence goes under its name.
const SENTENCE_ROOM: f32 = 220.0;

impl CloudBoxesTab {
    /// CDXC:CloudBoxes 2026-12-28 DECISION:
    /// User picked "one page" on the page "Settings: a clearer Cloud Boxes page", which shows this for a first visit: it says who boxes are for, and also who should skip them. The price is the real one from gxserver's list and the limit the one that is set, so neither can go stale here.
    pub(super) fn is_it_for_you(&self, p: &SettingsPalette, cx: &App) -> Option<AnyElement> {
        // Likely amounts, for the size of the two sentences that wait for theirs.
        let (price_to_come, limit_to_come) =
            (self.to_come("sizes", cx), self.to_come("runLimit", cx));
        // The size for builds and tests, where it costs least.
        let build = (self.cloud.prices.iter())
            .flat_map(|service| &service.sizes)
            .filter(|size| size.heavy_work == Some(1))
            .map(|size| size.usd_per_hour)
            .min_by(f64::total_cmp)
            .or(price_to_come.then_some(0.05));
        let limit = (self.cloud.limit.as_ref().map(|limit| limit.kept_usd))
            .or(limit_to_come.then_some(20.0));
        let cost = match build {
            Some(usd) => ghostex_i18n::tr_args(
                "About ${price} an hour for a build box, to the service you pick and not to Ghostex. In our runs a 4 minute build cost half a cent.",
                &[("price", &format!("{usd:.2}"))],
            ),
            None => ghostex_i18n::tr(
                "For the hours a box is awake, to the service you pick and not to Ghostex.",
            )
            .to_string(),
        };
        let calm = match limit {
            Some(limit) => ghostex_i18n::tr_args(
                "Agents stop at ${limit} a day until you allow more, and idle boxes stop by themselves.",
                &[("limit", &amount(limit))],
            ),
            None => ghostex_i18n::tr(
                "Agents stop at a daily limit until you allow more, and idle boxes stop by themselves.",
            )
            .to_string(),
        };
        let lines = [
            (
                "modals/settings/bolt.svg",
                "Good for",
                ghostex_i18n::tr("Builds and tests that slow this computer down. They run on a box in the cloud, and your agent stays here.").to_string(),
                false,
            ),
            (
                "modals/settings/message-circle.svg",
                "Skip it if",
                ghostex_i18n::tr("Your builds are quick, or your agents mostly write text.").to_string(),
                false,
            ),
            ("modals/settings/chart-bar.svg", "What you pay", cost, price_to_come),
            ("modals/settings/shield-check.svg", "No surprises", calm, limit_to_come),
        ];
        let block = v_flex().w_full().gap(px(12.0)).children(lines.map(
            |(icon, name, sentence, to_come)| {
                let sentence = if to_come {
                    words_to_come(p, sentence)
                } else {
                    SharedString::from(sentence).into_any_element()
                };
                line(p, icon, name, sentence)
            },
        ));
        settings_section(p, "Is it for you?", None, None, vec![card_inset(block)])
            .map(IntoElement::into_any_element)
    }
}

fn line(
    p: &SettingsPalette,
    icon: &'static str,
    name: &'static str,
    sentence: AnyElement,
) -> AnyElement {
    h_flex()
        .w_full()
        .items_start()
        .gap(px(12.0))
        .child(
            div()
                .flex_shrink_0()
                .mt(px(1.0))
                .child(settings_icon(icon, 17.0, p.muted)),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .flex_wrap()
                .items_start()
                .gap_x(px(12.0))
                .gap_y(px(2.0))
                .text_size(px(13.0))
                .line_height(px(18.85))
                .child(
                    div()
                        .flex_shrink_0()
                        .min_w(px(NAME_WIDTH))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(Hsla::from(p.foreground))
                        .child(tr_text(name)),
                )
                .child(
                    div()
                        .flex_1()
                        .flex_basis(px(SENTENCE_ROOM))
                        .min_w_0()
                        .whitespace_normal()
                        .text_color(Hsla::from(p.muted))
                        .child(sentence),
                ),
        )
        .into_any_element()
}
