//! The code box of an agent's own sign-in in Settings: Settings > Accounts' Antigravity entry and
//! Settings > Agents' Antigravity private profile. gxserver runs the sign-in and says where it
//! stands (server/src/agent_sign_in.rs); this draws it: the waiting line, the field for the code
//! the sign-in page shows with Continue, Copy link, Open browser and Cancel, then the checking line.
//!
//! CDXC:Security 2026-12-01 WHY: the code lives only in the field until Continue (or Enter) sends it
//! to `/api/agentSignInCode` for the sign-in it was shown for; the field is then dropped, so the
//! code is kept in no page state, draft or log. Each sign-in gets a field of its own (its id is in
//! the field's), so a code typed for an earlier sign-in never goes to a newer one.
//! SEE-ALSO: packages/gx-chat-core/src/questions/sign_in.rs (the chat card's box),
//! apps/mobile/app/src/accounts/AntigravitySignInCard.tsx (the phone's).

use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    FieldStates, SettingsPage, SizedButtonSize, SizedButtonVariant, settings_sized_button,
    settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_copy_to_clipboard};
use super::connect::spinner;
use gpui::{
    AnyElement, Context, FontWeight, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::InputEvent;
use gpui_component::{h_flex, v_flex};
use serde_json::json;

/// Where the sign-in stands, as the box draws it.
pub(crate) enum CodeBoxPhase {
    /// The sign-in runs: the field shows once its page is out (`url`) and the sign-in a code is
    /// for is known (`sign_in_id`).
    Waiting {
        /// The spinner's line; `None` when the row above already says it (the profile row).
        title: Option<String>,
        detail: String,
        url: Option<String>,
        sign_in_id: Option<String>,
    },
    /// The code went in and the agent checks it: only Cancel is left.
    Checking {
        title: Option<String>,
        detail: String,
    },
}

/// One sign-in's box.
pub(crate) struct CodeBox {
    /// The start of every element id in the box.
    pub(crate) id: String,
    pub(crate) phase: CodeBoxPhase,
    /// A code is on its way to gxserver.
    pub(crate) sending: bool,
    /// Why the last code was not taken (gxserver's sentence).
    pub(crate) error: Option<String>,
    /// Draws Copy link beside Open browser (Settings > Accounts; the profile row has none).
    pub(crate) copy_link: bool,
}

/// What a press of Continue (or Enter in the field) hands the page: the code and the sign-in it is
/// for.
pub(crate) type SendCode<V> = std::rc::Rc<dyn Fn(&mut V, String, String, &mut Context<V>)>;

/// The spinner and its title with a muted sentence under it, or the sentence alone.
fn phase_line(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    title: Option<String>,
    detail: String,
) -> AnyElement {
    match title {
        Some(title) => waiting_line(p, id, title, detail),
        None => div()
            .text_size(px(12.5))
            .line_height(px(17.0))
            .text_color(hsla(p.muted))
            .child(detail)
            .into_any_element(),
    }
}

/// The spinner with a title and a muted sentence under it.
pub(crate) fn waiting_line(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
) -> AnyElement {
    h_flex()
        .w_full()
        .gap(px(10.0))
        .items_start()
        .child(
            div()
                .flex_none()
                .pt(px(2.0))
                .child(spinner(id, p.foreground)),
        )
        .child(
            // The sentence wraps inside the card instead of running past its edge.
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground))
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(17.0))
                        .text_color(hsla(p.muted))
                        .child(detail.into()),
                ),
        )
        .into_any_element()
}

/// A row's right side while its sign-in runs: the spinner and a short muted word (the private
/// profile's Profile account row, mockup d9).
pub(crate) fn waiting_readout(
    p: &SettingsPalette,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
) -> AnyElement {
    h_flex()
        .flex_none()
        .gap(px(8.0))
        .items_center()
        .child(spinner(id, p.muted))
        .child(
            div()
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child(text.into()),
        )
        .into_any_element()
}

/// Drops the code fields of the box `prefix` (a `CodeBox`'s `id`), so a code typed but not sent
/// doesn't stay in memory once its sign-in is cancelled or ended.
pub(crate) fn forget_code_fields<V: SettingsPage>(page: &mut V, prefix: &str) {
    let start = format!("{prefix}-code-");
    page.field_states()
        .texts
        .retain(|id, _| !id.starts_with(start.as_str()));
}

/// The field for the code and Continue, for the sign-in `sign_in_id`.
fn code_field<V: SettingsPage>(
    page: &mut V,
    p: &SettingsPalette,
    prefix: &str,
    sign_in_id: &str,
    sending: bool,
    on_send: SendCode<V>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let field_id = SharedString::from(format!("{prefix}-code-{sign_in_id}"));
    let new_field = !page.field_states().texts.contains_key(&field_id);
    let input = FieldStates::text_state(
        page,
        &field_id,
        "",
        Some("Code or the page's address"),
        |_page: &mut V, _text, _window, cx| cx.notify(),
        window,
        cx,
    );
    let send = {
        let (field_id, sign_in_id, on_send) =
            (field_id.clone(), sign_in_id.to_string(), on_send.clone());
        move |page: &mut V, cx: &mut Context<V>| {
            let Some(state) = page.field_states().texts.remove(&field_id) else {
                return;
            };
            let code = state.input.read(cx).value().trim().to_string();
            if code.is_empty() {
                page.field_states().texts.insert(field_id.clone(), state);
                return;
            }
            on_send(page, sign_in_id.clone(), code, cx);
            cx.notify();
        }
    };
    if new_field {
        let send = send.clone();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |page: &mut V, _input, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    send(page, cx);
                }
            },
        );
        page.field_states().subscriptions.push(subscription);
    }
    let empty = input.read(cx).value().trim().is_empty();
    h_flex()
        .gap(px(8.0))
        .items_center()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(settings_text_input(p, &input, None, true, window, cx)),
        )
        .child(settings_sized_button(
            p,
            SharedString::from(format!("{prefix}-continue")),
            "Continue",
            None,
            None,
            SizedButtonVariant::Primary,
            SizedButtonSize::Default,
            empty || sending,
            None,
            move |page: &mut V, _window, cx| send(page, cx),
            cx,
        ))
        .into_any_element()
}

/// The whole box for one sign-in.
pub(crate) fn code_box<V: SettingsPage>(
    page: &mut V,
    p: &SettingsPalette,
    code_box: CodeBox,
    on_send: SendCode<V>,
    on_cancel: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let prefix = code_box.id;
    let store = page.settings_store().clone();
    let mut children: Vec<AnyElement> = Vec::new();
    let mut actions: Vec<AnyElement> = Vec::new();
    match code_box.phase {
        CodeBoxPhase::Waiting {
            title,
            detail,
            url,
            sign_in_id,
        } => {
            children.push(phase_line(p, format!("{prefix}-spinner"), title, detail));
            if let (Some(_), Some(sign_in_id)) = (&url, &sign_in_id) {
                children.push(code_field(
                    page,
                    p,
                    &prefix,
                    sign_in_id,
                    code_box.sending,
                    on_send,
                    window,
                    cx,
                ));
            }
            if let Some(error) = code_box.error {
                children.push(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.destructive))
                        .child(crate::app::screenshot_mode::masked_string(error))
                        .into_any_element(),
                );
            }
            if let Some(url) = url {
                if code_box.copy_link {
                    let (copy, store) = (url.clone(), store.clone());
                    actions.push(settings_sized_button(
                        p,
                        SharedString::from(format!("{prefix}-copy-link")),
                        "Copy link",
                        None,
                        None,
                        SizedButtonVariant::Outline,
                        SizedButtonSize::Sm,
                        false,
                        None,
                        move |_page: &mut V, _window, cx| {
                            store_copy_to_clipboard(&store, copy.clone(), cx)
                        },
                        cx,
                    ));
                }
                let store = store.clone();
                actions.push(settings_sized_button(
                    p,
                    SharedString::from(format!("{prefix}-open")),
                    "Open browser",
                    None,
                    None,
                    SizedButtonVariant::Outline,
                    SizedButtonSize::Sm,
                    false,
                    None,
                    move |_page: &mut V, _window, cx| {
                        post_store_message(
                            &store,
                            json!({ "type": "openExternalUrl", "url": url }),
                            cx,
                        )
                    },
                    cx,
                ));
            }
        }
        CodeBoxPhase::Checking { title, detail } => {
            children.push(phase_line(p, format!("{prefix}-spinner"), title, detail));
        }
    }
    actions.push(settings_sized_button(
        p,
        SharedString::from(format!("{prefix}-cancel")),
        "Cancel",
        None,
        None,
        SizedButtonVariant::Outline,
        SizedButtonSize::Sm,
        false,
        None,
        on_cancel,
        cx,
    ));
    children.push(
        h_flex()
            .flex_wrap()
            .gap(px(8.0))
            .children(actions)
            .into_any_element(),
    );
    v_flex()
        .w_full()
        .gap(px(10.0))
        .children(children)
        .into_any_element()
}
