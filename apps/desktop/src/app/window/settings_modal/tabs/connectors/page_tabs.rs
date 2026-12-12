//! CDXC:Connectors 2026-12-12 DECISION:
//! User (Q31): default to the service list but let me switch to accounts. Explain the best way to connect each app and show Claude logins with that app. Supersedes the separate Map, Services and Sources tabs of Q1098. Keep per-chat details and the existing search section keys.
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
    Accounts,
    Services,
    Sources,
    Rules,
}

impl PageTab {
    pub(super) const ALL: [PageTab; 4] = [
        PageTab::Map,
        PageTab::Accounts,
        PageTab::Sources,
        PageTab::Rules,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            PageTab::Map => "By app",
            PageTab::Accounts => "By account",
            PageTab::Services => "Manage connections",
            PageTab::Sources => "Sign-ins",
            PageTab::Rules => "Rules",
        }
    }

    /// The tab a Settings search section (packages/settings-catalog pages/connectors.rs) is on.
    pub(super) fn shows_section(self, section: &str) -> bool {
        matches!(
            (self, section),
            (PageTab::Map | PageTab::Accounts, "map")
                | (PageTab::Services, "services")
                | (PageTab::Sources, "composio" | "executor" | "cli")
                | (PageTab::Rules, "rules")
        )
    }
}

impl ConnectorsTab {
    pub(super) fn set_page_tab(&mut self, tab: PageTab, cx: &mut Context<Self>) {
        self.page_tab = tab;
        self.expanded_app = None;
        self.compare = None;
        if self.store.read(cx).is_searching() {
            self.store
                .update(cx, |store, cx| store.set_search_query(String::new(), cx));
        }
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
            .unwrap_or(usize::MAX);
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
