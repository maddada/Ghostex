//! Usage's model card and prices editor, drawn over the dashboard (moved out of render.rs
//! unchanged).

use super::*;

impl UsageWindowRoot {
    pub(super) fn render_model_detail(
        &self,
        view: &View,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (agent, model) = self.model_detail.clone()?;
        let row = view
            .models
            .iter()
            .find(|m| m.agent.id == agent && m.model == model)?
            .clone();
        let agent = &row.agent;
        let sum = row.sum;
        let cost_total = view.total.cost();
        let per_million = if sum.tokens() > 0.0 {
            sum.cost() / sum.tokens() * 1_000_000.0
        } else {
            0.0
        };
        let tiles = [
            ("Cost", data::money(sum.cost())),
            ("Tokens", data::tokens(sum.tokens())),
            ("Per 1M tokens", data::money(per_million)),
            (
                "Cache hit",
                format!("{}%", (sum.cache_hit() * 100.0).round() as u64),
            ),
        ];
        let peak = row
            .per_bucket
            .iter()
            .map(|s| s.value(self.metric))
            .fold(0.0_f64, f64::max);
        let color = p.agent_color(agent);
        let bars = h_flex()
            .mt(px(10.0))
            .h(px(70.0))
            .items_end()
            .gap(px(2.0))
            .border_b_1()
            .border_color(p.line)
            .children(row.per_bucket.iter().map(|s| {
                let v = s.value(self.metric);
                div()
                    .flex_1()
                    .min_w_0()
                    .h(relative(if peak > 0.0 && v > 0.0 {
                        ((v / peak) as f32).max(0.03)
                    } else {
                        0.0
                    }))
                    .rounded_t(px(1.5))
                    .bg(color.opacity(0.75))
            }));
        let own = view.own_prices.contains_key(&model.to_ascii_lowercase());
        let model_for_prices = model.clone();
        let panel = card(p)
            .w(px(440.0))
            .px(px(16.0))
            .py(px(14.0))
            .bg(gpui::Hsla::from(chrome_color(0x17181b, 0xffffff)))
            .shadow_lg()
            .child(
                h_flex()
                    .gap(px(7.0))
                    .child(agent_icon(agent, 15.0, p))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child(model.clone()),
                    )
                    .child(div().flex_1())
                    .child(close_button("usage-model-close", p, cx, |this, cx| {
                        this.model_detail = None;
                        cx.notify();
                    })),
            )
            .child(label(
                format!(
                    "{} · {} of cost · {} sessions",
                    agent.name,
                    data::share(sum.cost(), cost_total),
                    row.sessions
                ),
                11.5,
                p.muted,
            ))
            .child(
                h_flex()
                    .mt(px(10.0))
                    .gap(px(8.0))
                    .children(tiles.into_iter().map(|(title, value)| {
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .px(px(9.0))
                            .py(px(6.0))
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(p.line)
                            .child(label(title, 11.0, p.muted))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.ink)
                                    .child(value),
                            )
                    })),
            )
            .child(bars)
            .child(render_by_type(
                &sum,
                Metric::Cost,
                p,
                "Cost by type",
                "Cost by type",
            ))
            .child(render_by_type(
                &sum,
                Metric::Tokens,
                p,
                "Tokens by type",
                "Tokens by type",
            ))
            .child(
                h_flex()
                    .mt(px(12.0))
                    .gap(px(8.0))
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child(if sum.unpriced > 0.0 {
                        format!("{} tokens have no known price", data::tokens(sum.unpriced))
                    } else if own {
                        "Priced with your own prices".to_string()
                    } else if view.list_prices.contains_key(&model) {
                        "Priced at the public API list".to_string()
                    } else if sum.cost() == 0.0 {
                        // A model the list lacks whose agent recorded a real 0 (only Empryo's
                        // local models count a 0 as free, usage_summary.rs).
                        "Free, as the agent recorded it".to_string()
                    } else {
                        // A model the list lacks, priced with the cost its agent recorded.
                        "Priced at the cost the agent recorded".to_string()
                    })
                    .child(div().flex_1())
                    .child(
                        button("usage-model-set-price", "Set price", false, p).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let view = this.view();
                                this.open_prices(model_for_prices.clone(), &view, window, cx);
                            }),
                        ),
                    ),
            );
        Some(overlay("usage-model-overlay", panel, cx, |this, cx| {
            this.model_detail = None;
            cx.notify();
        }))
    }

    pub(super) fn render_prices(
        &self,
        view: &View,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let editor = self.prices.as_ref()?;
        let selected = editor.model.clone();
        let models: Vec<(String, bool)> = {
            let mut list: Vec<(String, bool)> = view
                .models
                .iter()
                .map(|m| (m.model.clone(), m.priced || m.sum.cost() > 0.0))
                .collect();
            for model in view.own_prices.keys() {
                if !list.iter().any(|(m, _)| m.eq_ignore_ascii_case(model)) {
                    list.push((model.clone(), true));
                }
            }
            if !selected.is_empty() && !list.iter().any(|(m, _)| *m == selected) {
                list.push((selected.clone(), false));
            }
            list
        };
        let price_text = |model: &str| -> [String; 3] {
            let own = view.own_prices.get(&model.to_ascii_lowercase());
            let list = view.list_prices.get(model);
            match own.or(list) {
                Some(price) => {
                    if own.is_none() {
                        return ["Automatic".into(), String::new(), String::new()];
                    }
                    let f = |k: &str| {
                        price[k]
                            .as_f64()
                            .map(|v| format!("{v:.2}"))
                            .unwrap_or_default()
                    };
                    [f("input"), f("output"), f("cacheRead")]
                }
                None => ["No price".into(), String::new(), String::new()],
            }
        };
        let table_cell = |text: String, w: f32| {
            div()
                .w(px(w))
                .flex_shrink_0()
                .text_size(px(12.0))
                .whitespace_nowrap()
                .child(text)
        };
        let header = h_flex()
            .py(px(3.0))
            .border_b_1()
            .border_color(p.line)
            .text_color(p.muted)
            .child(div().flex_1().text_size(px(11.0)).child("Model"))
            .child(table_cell("Input".into(), 70.0).text_size(px(11.0)))
            .child(table_cell("Output".into(), 70.0).text_size(px(11.0)))
            .child(table_cell("Cache read".into(), 74.0).text_size(px(11.0)));
        let rows: Vec<AnyElement> = models
            .into_iter()
            .enumerate()
            .map(|(index, (model, _priced))| {
                let [input, output, cache] = price_text(&model);
                let on = model == selected;
                let pick = model.clone();
                let automatic = input == "Automatic" || input == "No price";
                h_flex()
                    .id(("usage-price-row", index))
                    .py(px(5.0))
                    .px(px(4.0))
                    .rounded(px(6.0))
                    .border_b_1()
                    .border_color(p.line)
                    .text_color(p.ink)
                    .when(on, |this| this.bg(p.selected))
                    .cursor_pointer()
                    .hover(move |this| this.bg(p.raised))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .child(model),
                    )
                    .child(table_cell(input, 70.0).when(automatic, |this| this.text_color(p.muted)))
                    .child(table_cell(output, 70.0))
                    .child(table_cell(cache, 74.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let view = this.view();
                        this.open_prices(pick.clone(), &view, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        let field = |index: usize, title: &'static str| {
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(label(title, 11.0, p.muted))
                .child(
                    div()
                        .h(px(28.0))
                        .px(px(8.0))
                        .flex()
                        .items_center()
                        .rounded(px(7.0))
                        .border_1()
                        .border_color(p.line)
                        .bg(p.raised)
                        .child(
                            Input::new(&editor.fields[index])
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .w_full()
                                .text_size(px(12.5)),
                        ),
                )
        };
        let has_own = view.own_prices.contains_key(&selected.to_ascii_lowercase());
        let unpriced = view.total.unpriced;
        let panel = card(p)
            .w(px(520.0))
            .px(px(16.0))
            .py(px(14.0))
            .bg(gpui::Hsla::from(chrome_color(0x17181b, 0xffffff)))
            .shadow_lg()
            .child(
                h_flex()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child("Model prices"),
                    )
                    .child(div().flex_1())
                    .child(label("$ per 1M tokens", 11.5, p.muted))
                    .child(div().w(px(8.0)))
                    .child(close_button("usage-prices-close", p, cx, |this, cx| {
                        this.prices = None;
                        cx.notify();
                    })),
            )
            .child(v_flex().mt(px(8.0)).child(header).children(rows))
            .child(
                div()
                    .mt(px(12.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink)
                    .child(if selected.is_empty() {
                        "Pick a model above".to_string()
                    } else {
                        selected.clone()
                    }),
            )
            .child(
                h_flex()
                    .mt(px(6.0))
                    .gap(px(8.0))
                    .child(field(0, "Input"))
                    .child(field(1, "Output"))
                    .child(field(2, "Cache read"))
                    .child(field(3, "Cache write")),
            )
            .when_some(editor.error.clone(), |this, error| {
                this.child(
                    div()
                        .mt(px(6.0))
                        .text_size(px(11.5))
                        .text_color(gpui::Hsla::from(chrome_color(0xf07171, 0xc0392b)))
                        .child(crate::app::screenshot_mode::masked_string(error)),
                )
            })
            .child(
                h_flex()
                    .mt(px(12.0))
                    .gap(px(8.0))
                    .text_size(px(11.5))
                    .text_color(p.muted)
                    .child(if unpriced > 0.0 {
                        format!("{} tokens have no known price", data::tokens(unpriced))
                    } else {
                        "Every model has a price".to_string()
                    })
                    .child(div().flex_1())
                    .when(has_own, |this| {
                        this.child(
                            button("usage-prices-automatic", "Automatic", false, p).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.save_prices(true, cx)
                                }),
                            ),
                        )
                    })
                    .child(
                        button(
                            "usage-prices-save",
                            if editor.saving { "Saving…" } else { "Save" },
                            true,
                            p,
                        )
                        .when(
                            !selected.is_empty() && !editor.saving,
                            |this| {
                                this.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.save_prices(false, cx)
                                }))
                            },
                        ),
                    ),
            );
        Some(overlay("usage-prices-overlay", panel, cx, |this, cx| {
            this.prices = None;
            cx.notify();
        }))
    }
}
