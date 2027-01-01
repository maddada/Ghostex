//! "All Prices": the pop-up with what a box costs an hour at each service for every size, from
//! gxserver's one list (packages/gx-cloud `prices::price_list`, which has the user's decision).
//!
//! CDXC:CloudBoxes 2026-12-28 DECISION:
//! User, asked on the page "Settings: a clearer Cloud Boxes page" where the prices should be: "on the service", with the note "show in pop up the full prices table". So each service's row shows what one normal box costs an hour, and the table that took a group of the page on 2026-12-25 opens from All Prices.
use super::super::super::fields::{ButtonVariant, Off, settings_button, settings_dialog_sheet};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use ghostex_gx_protocol::cloud_box::{CloudPrice, CloudPrices};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::collections::BTreeMap;

const SIZE_WIDTH: f32 = 130.0;
/// The pop-up's.
const WIDTH: f32 = 680.0;

/// "$0.034", with a fourth digit where the third would hide the price.
pub(super) fn an_hour(usd: f64) -> String {
    if usd < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.3}")
    }
}

/// "25 December 2026".
fn plain_day(iso: &str) -> String {
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map(|day| crate::app::window::settings_modal::fields::dates::day(day, "%-d %B %Y"))
        .unwrap_or_else(|_| iso.to_string())
}

impl CloudBoxesTab {
    /// The button that opens the pop-up; it waits for the prices.
    pub(super) fn prices_button(
        &self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let to_come = self.cloud.prices.is_empty() && self.to_come("sizes", cx);
        let off = if to_come {
            self.cloud.off("sizes", cx)
        } else {
            Off::No
        };
        (to_come || !self.cloud.prices.is_empty()).then(|| {
            settings_button(
                p,
                "cloud-boxes-all-prices",
                "All Prices",
                None,
                ButtonVariant::Ghost,
                off,
                None,
                |page: &mut Self, window, cx| {
                    page.prices_open = true;
                    page.prices_focus.focus(window, cx);
                    cx.notify();
                },
                cx,
            )
        })
    }

    /// The pop-up, while it is open.
    pub(super) fn render_prices(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let services = self.cloud.prices.clone();
        let first = services.first().filter(|_| self.prices_open)?;
        let p = &p.nested_dialog();
        let description = ghostex_i18n::tr_args(
            "What a box costs for every hour it is awake, as each service lists it on {day}.",
            &[("day", &plain_day(&first.as_of))],
        );
        let body = vec![
            price_table(p, &services),
            self.price_notes(p, &services, cx),
        ];
        let max_height = f32::from(window.viewport_size().height) - 48.0;
        Some(settings_dialog_sheet(
            p,
            "cloud-prices-dialog",
            &self.prices_focus.clone(),
            ghostex_i18n::tr("All prices").to_string(),
            Some(div().child(description).into_any_element()),
            WIDTH,
            Some(max_height),
            20.0,
            18.0,
            true,
            body,
            None,
            |page: &mut Self, _window, cx| {
                page.prices_open = false;
                cx.notify();
            },
            window,
            cx,
        ))
    }

    /// What there is to pay beside the hours, and what a new account gets for nothing.
    fn price_notes(
        &self,
        p: &SettingsPalette,
        services: &[CloudPrices],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let link = Hsla::from(p.foreground);
        v_flex()
            .w_full()
            .gap(px(8.0))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .text_color(Hsla::from(p.muted))
            .children(services.iter().map(|service| {
                let url = service.url.clone();
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "cloud-prices-page-{}",
                                service.provider.as_str()
                            )))
                            .role(gpui::Role::Link)
                            .flex_shrink_0()
                            .w(px(SIZE_WIDTH - 8.0))
                            .text_color(link)
                            .underline()
                            .cursor_pointer()
                            .child(service.provider.label().to_string())
                            .on_click(cx.listener(move |page, _, _, cx| page.open_url(&url, cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(format!("{} {}", service.plan, service.free)),
                    )
            }))
            .into_any_element()
    }
}

/// A row per size, a column per service.
fn price_table(p: &SettingsPalette, services: &[CloudPrices]) -> AnyElement {
    let (muted, ink) = (Hsla::from(p.muted), Hsla::from(p.foreground));
    let mut sizes: BTreeMap<(u64, u64), &str> = BTreeMap::new();
    for size in services.iter().flat_map(|service| &service.sizes) {
        sizes.insert((size.vcpus, size.mem_mib), &size.label);
    }
    let line = || h_flex().w_full().gap(px(8.0)).text_size(px(13.0));
    let head = line()
        .pb(px(6.0))
        .text_color(muted)
        .child(
            div()
                .w(px(SIZE_WIDTH))
                .flex_shrink_0()
                .child(ghostex_i18n::tr("Size")),
        )
        .children(services.iter().map(|service| {
            div()
                .flex_1()
                .min_w_0()
                .child(service.provider.label().to_string())
        }));
    let hairline = Hsla::from(p.hairline);
    v_flex()
        .w_full()
        .child(head)
        .children(sizes.into_iter().map(|((vcpus, mem_mib), label)| {
            line()
                .py(px(6.0))
                .items_start()
                .border_t_1()
                .border_color(hairline)
                .child(
                    div()
                        .w(px(SIZE_WIDTH))
                        .flex_shrink_0()
                        .text_color(ink)
                        .child(label.to_string()),
                )
                .children(services.iter().map(|service| {
                    let price = service
                        .sizes
                        .iter()
                        .find(|size| (size.vcpus, size.mem_mib) == (vcpus, mem_mib));
                    price_cell(price, ink, muted)
                }))
        }))
        .into_any_element()
}

fn price_cell(price: Option<&CloudPrice>, ink: Hsla, muted: Hsla) -> AnyElement {
    let Some(price) = price else {
        return div()
            .flex_1()
            .min_w_0()
            .text_color(muted)
            .child("\u{2013}")
            .into_any_element();
    };
    let more: Vec<String> = (price.heavy_work == Some(1))
        .then(|| ghostex_i18n::tr("builds and tests").to_string())
        .into_iter()
        .chain(price.needs.clone())
        .collect();
    v_flex()
        .flex_1()
        .min_w_0()
        .child(div().text_color(ink).child(an_hour(price.usd_per_hour)))
        .when(!more.is_empty(), |cell| {
            cell.child(
                div()
                    .text_size(px(12.0))
                    .text_color(muted)
                    .child(more.join(", ")),
            )
        })
        .into_any_element()
}
