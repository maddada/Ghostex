//! The rail owns Remote. Settings forwards its exact search, section and machine here.
//! Keep the same host callbacks, owner checks and saved-machine model as other settings.
use super::*;
use crate::app::window::settings_modal::{
    SettingsOpenRequest, model::SettingsTabId, palette::SettingsPalette, store::SettingsStore,
    tabs::remote::RemoteTab,
};
use gpui::Entity;

#[derive(Default)]
pub(super) struct Controls {
    request: Option<SettingsOpenRequest>,
    pub(crate) store: Option<Entity<SettingsStore>>,
    view: Option<Entity<RemoteTab>>,
    title: String,
}

impl GhostexGpuiApp {
    pub(crate) fn remote_store(&self) -> Option<Entity<SettingsStore>> {
        self.native_sidebar.checks.controls.store.clone()
    }

    pub(crate) fn remote_state_changed(&mut self, message: &Value, cx: &mut Context<Self>) {
        if let Some(store) = self.remote_store() {
            let palette = SettingsPalette::resolve(&self.gpui_native_panel_palette());
            store.update(cx, |s, cx| {
                s.receive_sidebar_state(message.clone(), cx);
                s.receive_palette(palette, cx);
            });
        }
    }

    pub(super) fn flush_remote_controls(&self, cx: &mut Context<Self>) {
        if let Some(store) = self.remote_store() {
            store.update(cx, |s, cx| s.flush_pending_patch(cx));
        }
    }
    pub(crate) fn route_remote(
        &mut self,
        mut request: SettingsOpenRequest,
        cx: &mut Context<Self>,
    ) {
        self.flush_remote_controls(cx);
        self.remove_settings_window(cx);
        self.open_remote_graph(cx);
        let checks = &mut self.native_sidebar.checks;
        checks.controls = Controls::default();
        checks.removal = None;
        let section = request
            .initial_remote_section
            .take()
            .or(request.initial_section.take());
        let editing = request.initial_remote_machine_id.is_some();
        let searching = request
            .initial_search_query
            .as_ref()
            .is_some_and(|v| !v.trim().is_empty());
        if section.is_none() && !editing && !searching {
            cx.notify();
            return;
        }
        let title = match section.as_deref() {
            _ if editing => "Edit computer",
            _ if searching => "Matching controls",
            Some("remoteScreen") => "Screen sharing",
            Some("currentMachine") => "This computer",
            Some("tailscale") => "Tailscale",
            Some("remoteMachines" | "addComputer" | "addComputerSsh") => "Saved computers",
            Some("easyConnect") => "Pairing & access",
            Some("remoteAdvanced" | "advancedRemote") => "Advanced",
            _ => "Manage connections",
        };
        request.initial_remote_section = section.map(|anchor| match anchor.as_str() {
            "easyConnect" | "remoteMachines" | "currentMachine" | "tailscale" | "remoteScreen"
            | "remoteAdvanced" | "advancedRemote" | "addComputerSsh" | "addComputer" => anchor,
            _ => "manage".into(),
        });
        request.initial_tab = Some(SettingsTabId::Remote);
        checks.controls = Controls {
            request: Some(request),
            title: title.into(),
            ..Default::default()
        };
        cx.notify();
    }

    pub(super) fn show_controls(&mut self, section: &str, cx: &mut Context<Self>) {
        self.route_remote(
            SettingsOpenRequest {
                initial_remote_section: Some(section.into()),
                ..Default::default()
            },
            cx,
        );
    }
    pub(super) fn remote_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(request) = self.native_sidebar.checks.controls.request.take() {
            let store = self.make_remote_store(request, cx);
            let view = cx.new(|cx| RemoteTab::new(store.clone(), window, cx));
            let c = &mut self.native_sidebar.checks.controls;
            c.store = Some(store);
            c.view = Some(view);
        }
        let c = &self.native_sidebar.checks.controls;
        let view = c.view.clone()?;
        Some(
            v_flex()
                .size_full()
                .min_h_0()
                .p(px(15.))
                .gap(px(12.))
                .text_color(titlebar_active_text_color())
                .text_size(px(14.))
                .child(
                    h_flex()
                        .bg(card_fill())
                        .rounded(px(9.))
                        .p(px(6.))
                        .gap(px(10.))
                        .flex_wrap()
                        .child(
                            action("Back to mesh", 0).on_click(cx.listener(|app, _, _, cx| {
                                app.flush_remote_controls(cx);
                                app.native_sidebar.checks.controls = Controls::default();
                                app.request_device_checks(false, cx);
                                cx.notify();
                            })),
                        )
                        .child(
                            div()
                                .text_size(px(19.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(format!("Remote  /  {}", c.title)),
                        ),
                )
                .child(navigation(cx))
                .child(
                    div()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .rounded(px(12.))
                        .bg(card_fill())
                        .child(view),
                )
                .into_any_element(),
        )
    }
}

/// Search and links enter the same controls as these shortcuts, even with the rail pin hidden.
pub(super) fn navigation(cx: &mut Context<GhostexGpuiApp>) -> AnyElement {
    let mut row = h_flex().flex_wrap().gap(px(7.)).flex_none();
    for (label, section) in [
        ("Pairing & access", "easyConnect"),
        ("Saved computers", "remoteMachines"),
        ("This computer", "currentMachine"),
        ("Tailscale", "tailscale"),
        ("Screen sharing", "remoteScreen"),
        ("Advanced", "remoteAdvanced"),
    ] {
        row = row.child(
            action(label, 1)
                .on_click(cx.listener(move |app, _, _, cx| app.show_controls(section, cx))),
        );
    }
    row.into_any_element()
}
