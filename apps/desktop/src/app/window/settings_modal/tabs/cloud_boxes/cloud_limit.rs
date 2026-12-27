//! "Daily limit": what the boxes of `ghostex cloud run` may cost in a day, kept by gxserver
//! (server/src/cloud_boxes/runs/limits.rs, which has the user's decision). Raising it goes with
//! this app's owner session (`is_door_call` in app/owner_security/mod.rs).
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_number_input,
};
use super::super::super::palette::SettingsPalette;
use super::cloud_spend::usd;
use super::{CloudBoxesTab, info_row};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _,
    Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::input::{InputEvent, InputState};
use serde::Deserialize;
use serde_json::json;
use std::time::Duration;

const ICON_CLOCK: &str = "titlebar/clock.svg";
const BUSY: &str = "daily-limit";

/// The answer to `runLimit`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DailyLimit {
    /// Today's.
    pub(super) limit_usd: f64,
    /// The one for every day.
    pub(super) kept_usd: f64,
    pub(super) today_usd: f64,
}

/// "20", or "20.50".
pub(super) fn amount(usd: f64) -> String {
    if usd.fract() == 0.0 {
        format!("{usd:.0}")
    } else {
        format!("{usd:.2}")
    }
}

impl CloudBoxesTab {
    pub(super) fn load_cloud_limit(&mut self, cx: &mut Context<Self>) {
        self.cloud_read::<DailyLimit>(
            "runLimit",
            json!({}),
            |cloud, result| {
                if let Ok(limit) = result {
                    cloud.limit = Some(limit);
                }
            },
            cx,
        );
    }

    /// The limit for every day; a higher one for today ends with it.
    fn save_cloud_limit(&mut self, dollars: f64, cx: &mut Context<Self>) {
        if !self.cloud.busy.insert(BUSY.to_string()) {
            return;
        }
        cx.notify();
        // Only a higher one needs to be the owner's own click.
        let raise = (self.cloud.limit.as_ref())
            .is_some_and(|now| dollars > now.kept_usd.min(now.limit_usd));
        self.cloud_rpc(
            "runLimit",
            json!({ "usd": dollars, "raise": raise }),
            Duration::from_secs(30),
            |page, result, cx| {
                page.cloud.busy.remove(BUSY);
                // The box shows what is kept now, also when this was refused.
                if let Some((_, shown)) = &mut page.cloud.limit_input {
                    shown.clear();
                }
                match result.map(serde_json::from_value::<DailyLimit>) {
                    Ok(Ok(limit)) => page.cloud.limit = Some(limit),
                    Ok(Err(_)) => page.load_cloud_limit(cx),
                    Err(error) => page.toast("warning", "Daily limit not changed", &error, cx),
                }
            },
            cx,
        );
    }

    /// The number box. It saves on Enter or when it is left, never while a number is half typed:
    /// a lower limit stops what runs.
    pub(super) fn limit_input(
        &mut self,
        kept: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if self.cloud.limit_input.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(kept.to_string()));
            let subscription = cx.subscribe_in(
                &input,
                window,
                |page: &mut Self, input, event: &InputEvent, _window, cx| {
                    if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                        return;
                    }
                    let typed = input.read(cx).value().to_string();
                    let typed = typed.trim().trim_start_matches('$').trim();
                    let Some(limit) = &page.cloud.limit else {
                        return;
                    };
                    match typed.parse::<f64>() {
                        Ok(dollars) if dollars == limit.kept_usd => {}
                        Ok(dollars) if (0.0..=1000.0).contains(&dollars) => {
                            page.save_cloud_limit((dollars * 100.0).round() / 100.0, cx);
                        }
                        // Not an amount: what is kept comes back.
                        _ => {
                            if let Some((_, shown)) = &mut page.cloud.limit_input {
                                shown.clear();
                            }
                            cx.notify();
                        }
                    }
                },
            );
            self.fields.subscriptions.push(subscription);
            self.cloud.limit_input = Some((input, kept.to_string()));
        }
        let (input, shown) = self.cloud.limit_input.as_mut().expect("made above");
        let input = input.clone();
        let typing = input.read(cx).focus_handle(cx).is_focused(window);
        if shown != kept && !typing {
            *shown = kept.to_string();
            let kept = kept.to_string();
            input.update(cx, |input, cx| input.set_value(kept, window, cx));
        }
        input
    }

    pub(super) fn limit_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut controls = Vec::new();
        let mut dot = ListItemStatus::Neutral;
        let mut state = "Reading\u{2026}".to_string();
        if let Some(limit) = self.cloud.limit.clone() {
            dot = if limit.today_usd >= limit.limit_usd * 0.85 {
                ListItemStatus::Warning
            } else {
                ListItemStatus::Success
            };
            state = if crate::app::screenshot_mode::screenshot_mode_on() {
                String::new()
            } else {
                format!("{} used today", usd(limit.today_usd))
            };
            if limit.limit_usd != limit.kept_usd {
                if !state.is_empty() {
                    state.push_str(" · ");
                }
                let way = if limit.limit_usd > limit.kept_usd {
                    "raised"
                } else {
                    "lowered"
                };
                state.push_str(&format!("{way} to ${} for today", amount(limit.limit_usd)));
                let kept = limit.kept_usd;
                controls.push(settings_button(
                    p,
                    "cloud-boxes-limit-back",
                    format!("Back to ${}", amount(kept)),
                    None,
                    ButtonVariant::Ghost,
                    self.cloud.busy.contains(BUSY),
                    None,
                    move |page: &mut Self, _window, cx| page.save_cloud_limit(kept, cx),
                    cx,
                ));
            }
            let input = self.limit_input(&amount(limit.kept_usd), window, cx);
            let word = |text: &'static str| {
                div()
                    .text_size(px(14.0))
                    .text_color(gpui::Hsla::from(p.muted))
                    .child(text)
            };
            controls.push(
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(word("$"))
                    .child(settings_number_input(p, &input, 96.0, window, cx))
                    .child(word("a day").text_size(px(13.0)))
                    .into_any_element(),
            );
        }
        info_row(
            p,
            "cloud-daily-limit",
            Some(dot),
            ICON_CLOCK,
            "Daily limit",
            "What the boxes agents run commands on and the chat boxes agents start may cost together in a day. The commands stop there, and an agent has to ask you before it starts another box. Only you can raise it.",
            Some(state),
            controls,
        )
    }
}
