use super::super::native_modal_kit::{hsla, modal_icon, words};
use super::picture::Colors;
use crate::hotkey_label::{flow_overview_label, terminal_overlay_hotkey_chord_label as keys};
use ghostex_settings_catalog::{Platform, swipe_keys};
use gpui::{Div, ParentElement as _, SharedString, Styled as _, div, px};
use gpui_component::v_flex;

/// CDXC:Islands 2027-01-02 DECISION:
/// The user wants the Flow welcome window to show how to get around with a mouse and keyboard, and how to open All panes from the rail or keyboard to rearrange panes.
pub(crate) struct FlowHelloShortcuts {
    pub(super) shift_on_bar: bool,
    projects: SharedString,
    sideways: SharedString,
    focus: SharedString,
    move_pane: SharedString,
    overview: SharedString,
}

impl FlowHelloShortcuts {
    pub(crate) fn new(read: impl Fn(&str) -> Option<String>, custom_focus: bool) -> Self {
        let platform = Platform::current();
        let projects = swipe_keys::chosen(platform, swipe_keys::FLOW_KEY, &read);
        let sideways = swipe_keys::chosen(platform, swipe_keys::FLOW_SIDEWAYS_KEY, &read);
        let wheel = |held: &str| {
            if held == swipe_keys::OFF {
                return words::tr_text("Wheel shortcut off");
            }
            ghostex_i18n::tr_args("{keys} mouse wheel", &[("keys", keys(held).as_str())]).into()
        };
        Self {
            shift_on_bar: platform != Platform::MacOs
                && projects != "shift"
                && swipe_keys::chosen(platform, swipe_keys::SPACES_KEY, read) != "shift",
            projects: wheel(&projects),
            sideways: wheel(&sideways),
            // Each direction can be rebound or cleared independently.
            focus: if custom_focus {
                words::tr_text("Settings > Hotkeys")
            } else {
                keys("cmd+alt+left+right+up+down").into()
            },
            move_pane: keys("cmd+alt+shift+left+right+up+down").into(),
            overview: ghostex_i18n::tr_args(
                "Click All panes in the rail or press {keys}. Drag panes to rearrange them.",
                &[("keys", flow_overview_label().as_str())],
            )
            .into(),
        }
    }

    pub(super) fn render(&self, c: &Colors) -> Div {
        let row = |action: &'static str, shortcut: &SharedString| {
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .text_color(hsla(c.muted))
                        .child(words::tr_text(action)),
                )
                .child(div().flex_none().child(shortcut.clone()))
        };
        let column = || v_flex().flex_1().min_w_0().gap(px(6.0));
        v_flex()
            .w_full()
            .flex_none()
            .px(px(16.0))
            .py(px(12.0))
            .gap(px(10.0))
            .rounded(px(10.0))
            .bg(hsla(c.ground))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .gap(px(32.0))
                    .child(
                        column()
                            .child(row("Switch projects", &self.projects))
                            .child(row("Scroll sideways", &self.sideways)),
                    )
                    .child(
                        column()
                            .child(row("Go to a pane", &self.focus))
                            .child(row("Move a pane", &self.move_pane)),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_t_1()
                    .border_color(hsla(c.line))
                    .pt(px(10.0))
                    .gap(px(8.0))
                    .child(modal_icon("titlebar/panes-overview.svg", 16.0, c.text).flex_none())
                    .child(div().min_w_0().child(self.overview.clone())),
            )
    }
}
