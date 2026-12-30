//! The form for a Claude token the user already has: a password field, the day it was made and Save.
//! Settings › Accounts (`long_token.rs`) and Settings › Cloud Boxes (`cloud_boxes/cloud_logins.rs`)
//! draw it under the account's row, beside making a new one.
//!
//! CDXC:Security 2026-12-27 WHY: the token lives only in the field. Save sends it to gxserver, which
//! tries it and seals it (server/src/cloud_boxes/pasted_token.rs), and the field goes with the form:
//! once it is saved, on Cancel, and when another account's page opens.

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SettingsPage, SizedButtonSize, SizedButtonVariant, settings_sized_button, settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, Subscription, Window, div, px,
};
use gpui_component::date_picker::{DatePicker, DatePickerState};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{FocusableExt as _, h_flex, v_flex};
use serde_json::{Value, json};
use std::time::Duration;

/// gxserver tries the token with Claude, for at most 45 seconds.
pub(crate) const TOKEN_PASTE_TIMEOUT: Duration = Duration::from_secs(75);

pub(crate) struct TokenPaste {
    pub(crate) account_id: String,
    token: Entity<InputState>,
    made: Entity<DatePickerState>,
    /// gxserver is trying the token.
    pub(crate) checking: bool,
    /// Why the last try wasn't saved (gxserver's sentence).
    pub(crate) error: Option<String>,
    _enter: Subscription,
}

impl TokenPaste {
    /// `save` runs on Enter in the field.
    pub(crate) fn new<V: 'static>(
        account_id: String,
        save: fn(&mut V, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let token = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("sk-ant-oat…")
        });
        // Any other day is refused: a token lasts a year.
        let today = chrono::Local::now().date_naive();
        let oldest = today - chrono::Days::new(364);
        let made = cx.new(|cx| {
            DatePickerState::new(window, cx)
                .date_format("%-d %b %Y")
                .disabled_matcher(move |day: &chrono::NaiveDate| *day > today || *day < oldest)
        });
        token.update(cx, |token, cx| token.focus(window, cx));
        let enter = cx.subscribe(
            &token,
            move |page: &mut V, _, event: &InputEvent, cx| match event {
                InputEvent::PressEnter { .. } => save(page, cx),
                InputEvent::Change => cx.notify(),
                _ => {}
            },
        );
        Self {
            account_id,
            token,
            made,
            checking: false,
            error: None,
            _enter: enter,
        }
    }

    pub(crate) fn is_empty(&self, cx: &gpui::App) -> bool {
        self.token.read(cx).value().trim().is_empty()
    }

    /// The request for what is in the form, which is `checking` from here on; `None` while there is
    /// nothing to save.
    pub(crate) fn submit(&mut self, boxes: bool, cx: &gpui::App) -> Option<Value> {
        if self.checking || self.is_empty(cx) {
            return None;
        }
        self.checking = true;
        self.error = None;
        let made = self.made.read(cx).date().start();
        Some(json!({
            "operation": "longTokenPaste",
            "id": self.account_id,
            "token": self.token.read(cx).value().to_string(),
            "madeOn": made.map(|day| day.format("%Y-%m-%d").to_string()).unwrap_or_default(),
            "boxes": boxes,
        }))
    }

    pub(crate) fn failed(&mut self, why: String) {
        self.checking = false;
        self.error = Some(why);
    }

    pub(crate) fn render<V: SettingsPage>(
        &self,
        p: &SettingsPalette,
        save: fn(&mut V, &mut Context<V>),
        cancel: fn(&mut V, &mut Context<V>),
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> AnyElement {
        let id = &self.account_id;
        let idle = self.checking || self.is_empty(cx);
        let mut button = |name: &str,
                          label: &'static str,
                          variant: SizedButtonVariant,
                          disabled: bool,
                          press: fn(&mut V, &mut Context<V>)| {
            settings_sized_button(
                p,
                SharedString::from(format!("token-paste-{id}-{name}")),
                label,
                None,
                None,
                variant,
                SizedButtonSize::Default,
                disabled,
                None,
                move |page: &mut V, _window, cx| press(page, cx),
                cx,
            )
        };
        let save = button(
            "save",
            if self.checking { "Checking…" } else { "Save" },
            SizedButtonVariant::Primary,
            idle,
            save,
        );
        let cancel = button(
            "cancel",
            "Cancel",
            SizedButtonVariant::Outline,
            false,
            cancel,
        );
        let line = |text: SharedString, color| {
            div()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(color)
                .child(crate::app::window::native_modal_kit::tr_text(text))
        };
        v_flex()
            .w_full()
            .px(px(16.0))
            .pt(px(14.0))
            .pb(px(14.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(settings_text_input(p, &self.token, None, true, window, cx)),
                    )
                    .child(
                        div().flex_none().w(px(230.0)).child(
                            DatePicker::new(&self.made)
                                .placeholder(crate::app::window::native_modal_kit::tr_text("Day it was made (optional)"))
                                .cleanable(true)
                                .focus_ring(false),
                        ),
                    )
                    .child(save)
                    .child(cancel),
            )
            .children(
                self.error
                    .clone()
                    .map(|error| line(error.into(), hsla(p.destructive))),
            )
            .child(line(
                "It lasts a year from that day. Claude doesn't say which account a token is for, so check that it's this one."
                    .into(),
                hsla(p.muted),
            ))
            .into_any_element()
    }
}
