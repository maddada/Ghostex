//! "Prices": what a box costs an hour at each service, from gxserver's one list
//! (packages/gx-cloud `prices::price_list`, which has the user's decision).
use super::super::super::fields::{card_inset, settings_section};
use super::super::super::palette::SettingsPalette;
use super::CloudBoxesTab;
use ghostex_gx_protocol::cloud_box::{CloudPrice, CloudPrices};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::collections::BTreeMap;

const SIZE_WIDTH: f32 = 130.0;

/// "$0.034", with a fourth digit where the third would hide the price.
fn an_hour(usd: f64) -> String {
    if usd < 0.01 {
        format!("${usd:.4}")
    } else {
        format!("${usd:.3}")
    }
}

/// "25 December 2026".
fn plain_day(iso: &str) -> String {
    chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d")
        .map(|day| day.format("%-d %B %Y").to_string())
        .unwrap_or_else(|_| iso.to_string())
}

impl CloudBoxesTab {
    pub(super) fn cloud_prices_section(
        &mut self,
        p: &SettingsPalette,
        show: impl Fn(&str) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let services = self.cloud.prices.clone();
        let first = services.first().filter(|_| show("cloudBoxesPrices"))?;
        let description = format!(
            "Per hour a box is awake, as each service lists it on {}.",
            plain_day(&first.as_of)
        );
        let table = v_flex()
            .w_full()
            .gap(px(16.0))
            .child(price_table(p, &services))
            .child(self.price_notes(p, &services, cx));
        settings_section(
            p,
            "Prices",
            Some(description.into()),
            None,
            vec![card_inset(table)],
        )
        .map(IntoElement::into_any_element)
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
        .child(div().w(px(SIZE_WIDTH)).flex_shrink_0().child("Size"))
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
        .then(|| "builds and tests".to_string())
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
