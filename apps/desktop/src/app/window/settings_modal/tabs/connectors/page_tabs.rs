//! The Connectors Hub page's tabs: Map, Services, Sources and Rules.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Connectors Hub, Q1098 A, "Hub home: Settings › Connectors"): Settings › Connectors is rebuilt as the Connectors Hub with Map, Services, Sources and Rules tabs; Session details keeps its per-chat list. Map shows what reaches each agent account; Services the apps connected in the hub; Sources where they come from (Composio, Executor, gh and gws); Rules the Ask / Allow / Never rules. A search shows every matching section whatever the tab.
use super::super::super::super::native_modal_kit::*;
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _,
    div, px,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PageTab {
    Map,
    Services,
    Sources,
    Rules,
}

impl PageTab {
    pub(super) const ALL: [PageTab; 4] = [
        PageTab::Map,
        PageTab::Services,
        PageTab::Sources,
        PageTab::Rules,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            PageTab::Map => "Map",
            PageTab::Services => "Services",
            PageTab::Sources => "Sources",
            PageTab::Rules => "Rules",
        }
    }

    /// The tab a Settings search section (packages/settings-catalog pages/connectors.rs) is on.
    pub(super) fn shows_section(self, section: &str) -> bool {
        matches!(
            (self, section),
            (PageTab::Map, "map")
                | (PageTab::Services, "services")
                | (PageTab::Sources, "composio" | "executor" | "cli")
                | (PageTab::Rules, "rules")
        )
    }
}

impl ConnectorsTab {
    pub(super) fn set_page_tab(&mut self, tab: PageTab, cx: &mut Context<Self>) {
        self.page_tab = tab;
        cx.notify();
    }

    pub(super) fn render_page_tabs(
        &mut self,
        p: &SettingsPalette,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = PageTab::ALL
            .iter()
            .position(|tab| *tab == self.page_tab)
            .unwrap_or(0);
        let needs_you = self.map_needs_you();
        let items: Vec<ModalRailItem> = PageTab::ALL
            .iter()
            .map(|tab| ModalRailItem {
                label: tab.label().into(),
                trailing: (*tab == PageTab::Map && needs_you > 0)
                    .then(|| needs_you.to_string().into()),
                dot: None,
            })
            .collect();
        let strip = modal_bordered_segmented_control(
            p.foreground,
            p.hairline,
            p.muted,
            "connectors-page-tabs",
            &items,
            if searching { usize::MAX } else { selected },
            |page: &mut Self, index, _window, cx| {
                if let Some(tab) = PageTab::ALL.get(index) {
                    page.set_page_tab(*tab, cx);
                }
            },
            cx,
        )
        .w_full();
        div()
            .id("connectors-page-tabs-bar")
            .w_full()
            .pb(px(4.0))
            .child(strip)
            .into_any_element()
    }
}
