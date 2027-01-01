use super::{data::*, panel::AccountUsagePanel, style::*};
use crate::*;
use ghostex_gx_protocol::limit_resets;
use serde_json::Value;

impl AccountUsagePanel {
    /// CDXC:AgentProviders 2026-09-12 DECISION:
    /// User: Claude's Fable limit must stay visible beside the five-hour and weekly limits; additional models start collapsed.
    /// SEE-ALSO: titlebar/account_readings.rs, limit_rows. When there is no five-hour window the chip starts with Fable.
    pub(super) fn render_limits(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let p = self.palette;
        if p.provider.usage_only() {
            return self.render_usage_only_limits();
        }
        let windows = array(&self.account, "usage");
        let rows = crate::app::titlebar::account_readings::limit_rows(windows, p.codex);
        let other: Vec<_> = windows
            .iter()
            .filter(|w| {
                w["id"] != "spend"
                    && !rows
                        .iter()
                        .any(|(row, _)| row.is_some_and(|selected| std::ptr::eq(*w, selected)))
            })
            .collect();
        let mut bars = v_flex().w_full().gap(px(LIMIT_GAP));
        for (row, label) in rows {
            let title = match (label, row) {
                (None, Some(model)) => model_limit_label(model),
                _ => label.unwrap_or_default().to_string(),
            };
            bars = bars.child(self.render_bar(row, title, 13.0));
        }
        let mut card = p.card().child(bars);
        if !other.is_empty() {
            let mut models = v_flex().w_full().mt(px(LIMIT_GAP));
            models = models.child(
                h_flex()
                    .id("account-usage-models-toggle")
                    .track_focus(&self.model_focus)
                    .focus_visible(|this| this.shadow(focus_ring()))
                    .items_center()
                    .self_start()
                    .gap(px(6.0))
                    .py(px(3.0))
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.muted)
                    .cursor_pointer()
                    .hover(move |this| this.text_color(p.ink))
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle_models(cx);
                    }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.toggle_models(cx);
                        }
                    }))
                    .child(chevron(self.models_open, false, p.muted))
                    .child(ghostex_i18n::tr("More model limits"))
                    .child(crate::app::element::count_badge(
                        other.len().to_string(),
                        p.ink,
                        1.0,
                    )),
            );
            if self.models_open {
                models =
                    models.child(
                        v_flex()
                            .w_full()
                            .mt(px(LIMIT_GAP))
                            .pl(px(12.0))
                            .border_l_1()
                            .border_color(p.line)
                            .gap(px(LIMIT_GAP))
                            .children(other.into_iter().map(|w| {
                                self.render_bar(Some(w), text(w, "label").to_string(), 12.0)
                            })),
                    );
            }
            card = card.child(models);
        }
        let row = |title: &'static str| {
            h_flex()
                .w_full()
                .min_h(px(KV_ROW_HEIGHT))
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .text_size(px(12.5))
                .text_color(p.muted)
                .child(title)
        };
        // CDXC:AgentProviders 2026-09-24 DECISION:
        // User: Claude resets must be shown and usable like Codex resets. Claude keeps its Extra usage row and gains the same Rate limit resets row beneath it once Anthropic reports the reset program for the account.
        let reports_resets = p.codex
            || self.account["resetCredits"].is_u64()
            || !text(&self.account, "resetCreditsError").is_empty();
        if !p.codex || reports_resets {
            card = card.child(separator(p));
        }
        if !p.codex {
            let extra = windows
                .iter()
                .find(|w| w["id"] == "spend")
                .and_then(|w| w["usedPercent"].as_f64())
                .map(|n| format!("{}% used", n.round()))
                .unwrap_or_else(|| "Not reported".into());
            card = card.child(row("Extra usage").child(label(
                extra,
                12.5,
                chrome_ink().opacity(0.80).into(),
            )));
        }
        if reports_resets {
            let resets_text = self.account["resetCredits"]
                .as_u64()
                .map(
                    |n| match limit_resets::all_for(array(&self.account, "resetCreditDetails")) {
                        Some(model) if n > 0 => format!("{n} for {model}"),
                        _ => format!("{n} available"),
                    },
                )
                .unwrap_or_else(|| "Not reported".into());
            card = card.child(
                row("Rate limit resets").child(
                    p.control("account-usage-reset-toggle")
                        .track_focus(&self.reset_focus)
                        .focus_visible(|this| this.shadow(focus_ring()))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_resets(cx);
                        }))
                        .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                this.toggle_resets(cx);
                            }
                        }))
                        .child(resets_text)
                        .child(chevron(
                            true,
                            self.resets_open,
                            chrome_ink().opacity(0.70).into(),
                        )),
                ),
            );
            if self.resets_fold.present() {
                card = card.child(self.render_resets_fold(cx));
            }
        }
        card.into_any_element()
    }

    /// A Gemini, Cursor or Copilot account's card: a row for each window gxserver lists, then its
    /// plan and the details it reported (CDXC:AgentProviders 2026-11-11 in provider.rs).
    fn render_usage_only_limits(&self) -> AnyElement {
        let p = self.palette;
        let windows = array(&self.account, "usage");
        let mut bars = v_flex().w_full().gap(px(LIMIT_GAP));
        if windows.is_empty() {
            bars = bars.child(self.render_bar(None, "Usage".into(), 13.0));
        }
        for window in windows {
            bars = bars.child(self.render_bar(
                Some(window),
                super::provider::window_limit_label(window),
                13.0,
            ));
        }
        let mut rows: Vec<(String, String)> = Vec::new();
        if let Some(plan) = self.account["plan"]
            .as_str()
            .filter(|plan| !plan.is_empty())
        {
            rows.push(("Plan".into(), plan.to_string()));
        }
        for detail in array(&self.account, "details") {
            rows.push((
                text(detail, "label").to_string(),
                text(detail, "value").to_string(),
            ));
        }
        let mut card = p.card().child(bars);
        if !rows.is_empty() {
            card = card.child(separator(p));
        }
        for (title, value) in rows {
            card = card.child(
                h_flex()
                    .w_full()
                    .min_h(px(KV_ROW_HEIGHT))
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .text_size(px(12.5))
                    .text_color(p.muted)
                    .child(title)
                    .child(label(value, 12.5, chrome_ink().opacity(0.80).into())),
            );
        }
        card.into_any_element()
    }

    fn render_bar(&self, bar: Option<&Value>, title: String, label_size: f32) -> AnyElement {
        let p = self.palette;
        let bar = bar.unwrap_or(&Value::Null);
        let percent = bar["usedPercent"].as_f64();
        let warning = if p.codex {
            pace_warning(bar, self.now)
        } else {
            String::new()
        };
        let reset = text(bar, "resetsAt");
        let reset = if reset.is_empty() {
            String::new()
        } else {
            reset_text(reset, self.now)
        };
        let mut meta = h_flex()
            .flex_shrink_0()
            .items_baseline()
            .whitespace_nowrap()
            .font_features(tabular_numbers())
            .text_size(px(12.0))
            .line_height(px(LIMIT_LINE))
            .text_color(p.muted);
        if let Some(percent) = percent {
            meta = meta
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(p.ink)
                        .child(if text(&self.account, "provider") != "claude" {
                            format!("{}%", percent.round())
                        } else {
                            let used = percent.round();
                            format!("{used}% used · {}% left", (100.0 - used).max(0.0))
                        }),
                )
                .when(!reset.is_empty(), |this| {
                    this.child(div().ml(px(4.0)).child(format!("\u{b7} {reset}")))
                });
        } else {
            meta = meta.child(if reset.is_empty() {
                "Not reported".into()
            } else {
                reset
            });
        }
        let stale_reading = self.account["usageStale"] == true
            || crate::app::titlebar::account_readings::overdue(&self.account, self.now);
        let dim_stale = stale_reading && percent.is_some_and(|n| n < 100.0);
        // Red near the limit and amber when it is close or on pace to run out; the provider's own
        // colour otherwise.
        let fill: Hsla = if percent.unwrap_or(0.0) >= 95.0 {
            rgb(0xe5534b).into()
        } else if !warning.is_empty() || percent.unwrap_or(0.0) >= 80.0 {
            amber()
        } else {
            p.accent
        };
        v_flex()
            .w_full()
            .flex_shrink_0()
            .when(dim_stale, |this| this.opacity(0.6))
            .child(
                h_flex()
                    .w_full()
                    .h(px(LIMIT_LINE))
                    .items_baseline()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        label(title, label_size, p.ink)
                            .line_height(px(LIMIT_LINE))
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .child(meta),
            )
            .child(
                div()
                    .w_full()
                    .mt(px(LIMIT_BAR_GAP))
                    .h(px(LIMIT_BAR_HEIGHT))
                    .rounded(px(2.0))
                    .overflow_hidden()
                    .bg(p.track)
                    .child(
                        div()
                            .h_full()
                            .w(gpui::relative(
                                (percent.unwrap_or(0.0).clamp(0.0, 100.0) / 100.0) as f32,
                            ))
                            .rounded(px(2.0))
                            .bg(fill),
                    ),
            )
            .when(!warning.is_empty(), |this| {
                this.child(
                    h_flex()
                        .mt(px(6.0))
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(11.0))
                        .line_height(px(WARNING_LINE))
                        .text_color(amber())
                        .child(
                            div()
                                .size(px(6.0))
                                .flex_shrink_0()
                                .rounded_full()
                                .bg(amber()),
                        )
                        .child(warning),
                )
            })
            .into_any_element()
    }
}

/// The hairline between the limits and the rows under them.
fn separator(p: Palette) -> gpui::Div {
    div()
        .w_full()
        .h(px(1.0))
        .my(px(SEPARATOR_MARGIN))
        .bg(p.line)
}

/// A limit's label line, the bar below it, and the gap between limits.
pub(super) const LIMIT_LINE: f32 = 17.0;
pub(super) const LIMIT_BAR_GAP: f32 = 5.0;
pub(super) const LIMIT_BAR_HEIGHT: f32 = 4.0;
pub(super) const LIMIT_GAP: f32 = 10.0;
pub(super) const WARNING_LINE: f32 = 16.0;
pub(super) const SEPARATOR_MARGIN: f32 = 10.0;
pub(super) const KV_ROW_HEIGHT: f32 = 24.0;

/// A model window's row: "<Model> 5h limit" or "<Model> 7d limit" by the window's own length.
///
/// CDXC:AgentProviders 2026-11-11 WHY:
/// This row always said "<Model> 7d limit", right for Claude's Fable but wrong for a Gemini account,
/// whose first model window is Antigravity's "Claude/GPT 5h". Windows are named 5h and 7d by their
/// length (the 2026-10-14 rule), so the row reads its length.
fn model_limit_label(window: &Value) -> String {
    let model = text(window, "model");
    let span = match window["limitWindowSeconds"].as_f64() {
        Some(seconds) if seconds > 0.0 && seconds < 86_400.0 && seconds % 3_600.0 == 0.0 => {
            format!("{}h", (seconds / 3_600.0) as i64)
        }
        Some(seconds) if seconds > 0.0 && seconds < 604_800.0 && seconds % 86_400.0 == 0.0 => {
            format!("{}d", (seconds / 86_400.0) as i64)
        }
        _ => "7d".to_string(),
    };
    format!("{model} {span} limit")
}
