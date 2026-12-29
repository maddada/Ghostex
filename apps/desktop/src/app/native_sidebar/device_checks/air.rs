//! The Computers page of Gx Air's settings: the same list as Gx Max's Devices page, without the graph and
//! the switches.

use super::super::super::window::native_modal_kit::{PressExt as _, bind_press, tr_text};
use super::super::super::window::settings_modal::air::{PillKind, air_intro, air_pill};
use super::super::super::window::settings_modal::palette::SettingsPalette;
use super::*;

impl GhostexGpuiApp {
    pub(super) fn air_computers(
        &mut self,
        dialogs: Vec<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = SettingsPalette::resolve(&self.gpui_native_panel_palette());
        let checks = &self.native_sidebar.checks;
        let add = bind_press(cx, |app: &mut Self, _, cx| {
            app.open_app_modal_from_bridge(
                json!({"type":"open","modal":"remoteSetup","device":"computer"}),
                cx,
            )
        });
        v_flex()
            .w_full()
            .gap(px(16.))
            .text_size(px(14.))
            .text_color(titlebar_active_text_color())
            .child(air_intro(
                &p,
                "Your projects can run on any of your computers. You see the same chats on all of them.",
            ))
            .children(checks.notice.clone().map(note))
            .when(checks.reports.is_empty(), |page| {
                page.child(muted(tr_text("Looking for your computers…")))
            })
            .child(self.computer_list(checks, cx))
            .child(h_flex().child(air_pill(
                &p,
                "air-add-computer",
                "Add a computer",
                Some("titlebar/plus.svg"),
                PillKind::Plain,
                add,
            )))
            .children(self.mesh_dialog(window, cx))
            .children(dialogs)
            .into_any_element()
    }
}
