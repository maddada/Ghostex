//! CDXC:RemoteMachines 2026-12-21 DECISION: Q2099 keeps Agent access on by
//! default and puts the exception in each computer's menu. Expand in place
//! so the actions stay inside even the narrowest Settings sheet.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::Off;
use super::{RemoteTab, style::*};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement, SharedString, Styled,
    px,
};
use gpui_component::h_flex;

pub(super) fn trigger(
    t: &RemoteTokens,
    id: String,
    off: Off,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    compact_button(
        &t.p,
        SharedString::from(format!("more-{id}")),
        "•••",
        None,
        Look::Filled,
        26.,
        13.,
        None,
        off,
        None,
        move |tab: &mut RemoteTab, _, cx| {
            tab.computer_menu = (tab.computer_menu.as_ref() != Some(&id)).then(|| id.clone());
            cx.notify();
        },
        cx,
    )
}

pub(super) fn actions(
    t: &RemoteTokens,
    id: &str,
    on: bool,
    remove: AnyElement,
    toggle: impl Fn(&mut RemoteTab, bool, &mut Context<RemoteTab>) + 'static,
    cx: &mut Context<RemoteTab>,
) -> AnyElement {
    h_flex()
        .w_full()
        .flex_wrap()
        .justify_end()
        .gap(px(8.))
        .py(px(4.))
        .child(
            h_flex()
                .id(SharedString::from(format!("access-{id}")))
                .gap(px(8.))
                .px(px(10.))
                .h(px(28.))
                .items_center()
                .text_size(px(14.))
                .text_color(gpui::Hsla::from(t.foreground))
                .switch_row_press(
                    switch_row_wash(t.p.foreground),
                    false,
                    RowToggle {
                        press: bind_press(cx, move |tab: &mut RemoteTab, _, cx| {
                            tab.computer_menu = None;
                            toggle(tab, !on, cx);
                            cx.notify();
                        }),
                        switch: Some(RowSwitchA11y {
                            label: "Agent access".into(),
                            checked: on,
                            accessibility_id: None,
                        }),
                    },
                )
                .child(ghostex_i18n::tr("Agent access"))
                .child(small_switch(&t.p, on)),
        )
        .child(remove)
        .into_any_element()
}
