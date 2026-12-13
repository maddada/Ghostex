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
    /// The shortcut tab these controls belong to. Search results and the full
    /// list belong to none.
    tab: Option<&'static str>,
}

/// The Remote shortcuts, in the order the tab strip shows them. Search and links
/// enter the same controls, even with the rail pin hidden.
const TABS: [(&str, &str); 6] = [
    ("Pairing & access", "easyConnect"),
    ("Saved computers", "remoteMachines"),
    ("This computer", "currentMachine"),
    ("Tailscale", "tailscale"),
    ("Screen sharing", "remoteScreen"),
    ("Advanced", "remoteAdvanced"),
];
const OVERVIEW: &str = "overview";

/// Where the top bar's back arrow goes.
pub(super) enum Back {
    Close,
    Overview,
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

    fn show_overview(&mut self, cx: &mut Context<Self>) {
        if self.native_sidebar.checks.controls.view.is_none()
            && self.native_sidebar.checks.controls.request.is_none()
        {
            return;
        }
        self.flush_remote_controls(cx);
        self.native_sidebar.checks.controls = Controls::default();
        self.request_device_checks(false, cx);
        cx.notify();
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
            _ => "All connection settings",
        };
        let tab = match section.as_deref() {
            _ if editing => Some("remoteMachines"),
            _ if searching => None,
            Some("remoteMachines" | "addComputer" | "addComputerSsh") => Some("remoteMachines"),
            Some("remoteAdvanced" | "advancedRemote") => Some("remoteAdvanced"),
            Some(other) => TABS.iter().map(|(_, s)| *s).find(|s| *s == other),
            None => None,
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
            tab,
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
        // A shortcut's own name is already the selected tab. Only search,
        // editing and the full list need a word after Remote.
        let crumb = (!TABS.iter().any(|(label, _)| *label == c.title)).then(|| c.title.clone());
        let tab = c.tab;
        let compact = window.viewport_size().width < px(1150.);
        Some(
            v_flex()
                .size_full()
                .min_h_0()
                .p(px(if compact { 16. } else { 28. }))
                .gap(px(16.))
                .text_color(titlebar_active_text_color())
                .text_size(px(14.))
                .child(top_bar(Back::Overview, crumb, None, None, tab, cx))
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

/// One card at the top of every Remote view: back, the title with the current
/// status under it, the view's main actions, then the tabs.
///
/// CDXC:RemoteMachines 2026-12-13 DECISION: the user found Remote "very ugly and disorganized" and asked for a cleanup. The graph is the Overview tab and each settings section is a tab beside it, so one strip replaces the separate shortcut buttons, Back to mesh and the Remote / section heading. Every section, search result and the edit view stay reachable.
pub(super) fn top_bar(
    back: Back,
    crumb: Option<String>,
    subtitle: Option<gpui::SharedString>,
    actions: Option<AnyElement>,
    active: Option<&'static str>,
    cx: &mut Context<GhostexGpuiApp>,
) -> gpui::Div {
    let ink = titlebar_active_text_color();
    let hover = titlebar_popup_menu_hover_color();
    let closing = matches!(back, Back::Close);
    let title = h_flex()
        .gap(px(8.))
        .items_center()
        .min_w_0()
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Remote"),
        )
        .when_some(crumb, |row, crumb| {
            row.child(
                div()
                    .text_size(px(16.))
                    .text_color(ink.opacity(0.55))
                    .child("/"),
            )
            .child(div().text_size(px(16.)).truncate().child(crumb))
        });
    let heading = h_flex()
        .w_full()
        .gap(px(10.))
        .items_center()
        .flex_wrap()
        .child(
            h_flex()
                .id("checks-close")
                .flex_none()
                .focusable()
                .tab_stop(true)
                .focus_visible(move |v| {
                    v.bg(hover)
                        .shadow(super::super::focus_order::sidebar_focus_ring(ink, 1., true))
                })
                .aria_label(if closing {
                    "Close Remote"
                } else {
                    "Back to overview"
                })
                .role(gpui::Role::Button)
                .cursor_pointer()
                .p(px(7.))
                .rounded(px(7.))
                .hover(|v| v.bg(hover))
                .child(titlebar_svg_icon("titlebar/arrow-left.svg", 18., ink))
                .on_click(cx.listener(move |app, _, _, cx| {
                    if closing {
                        app.close_device_checks(cx)
                    } else {
                        app.show_overview(cx)
                    }
                })),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w(px(180.))
                .gap(px(2.))
                .child(title)
                .when_some(subtitle, |col, line| {
                    col.child(muted(line).line_height(px(18.)))
                }),
        )
        .when_some(actions, |row, actions| row.child(actions));
    v_flex()
        .w_full()
        .flex_none()
        .bg(card_fill())
        .rounded(px(12.))
        .px(px(10.))
        .pt(px(8.))
        .pb(px(6.))
        .gap(px(8.))
        .child(heading)
        .child(
            div()
                .w_full()
                .h(px(1.))
                .bg(titlebar_popup_menu_border_color()),
        )
        .child(navigation(active, cx))
}

/// Overview plus the settings sections. The selected one is filled.
fn navigation(active: Option<&'static str>, cx: &mut Context<GhostexGpuiApp>) -> AnyElement {
    let ink = titlebar_active_text_color();
    let hover = titlebar_popup_menu_hover_color();
    let mut row = h_flex()
        .id("remote-tabs")
        .flex_wrap()
        .gap(px(2.))
        .flex_none()
        .role(gpui::Role::TabList)
        .aria_label("Remote sections");
    for (index, (label, section)) in std::iter::once(("Overview", OVERVIEW))
        .chain(TABS)
        .enumerate()
    {
        let selected = active == Some(section);
        row = row.child(
            h_flex()
                .id(("remote-tab", index))
                .role(gpui::Role::Tab)
                .aria_label(label)
                .aria_selected(selected)
                .focusable()
                .tab_stop(true)
                .cursor_pointer()
                .px(px(11.))
                .py(px(6.))
                .rounded(px(7.))
                .border_1()
                .border_color(gpui::transparent_black())
                .focus_visible(move |s| s.border_color(ink))
                .text_size(px(13.5))
                .map(|tab| {
                    if selected {
                        tab.bg(titlebar_active_segment_color())
                            .font_weight(FontWeight::SEMIBOLD)
                    } else {
                        tab.text_color(ink.opacity(0.72))
                            .hover(move |s| s.bg(hover).text_color(ink))
                    }
                })
                .child(label)
                .on_click(cx.listener(move |app, _, _, cx| {
                    if section == OVERVIEW {
                        app.show_overview(cx)
                    } else {
                        app.show_controls(section, cx)
                    }
                })),
        );
    }
    row.into_any_element()
}
