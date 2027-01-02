//! Which part of Settings › Connectors is open: the home list, one app, one agent, the sign-ins
//! or the rules. There are no tabs; every other view has "‹ Connectors" back to the home list.
//!
//! CDXC:Connectors 2026-12-21 DECISION:
//! User picked "A. Connected list" (Q2119) after "man connectors page still needs to be made clearer … i just see lots of connections now there and i don't also know how to connect a new one / it's just way too much", then "Grouped by agent" (Q2120) and "Keep both" (Q2122). So the page opens on what agents can use: Needs attention, Shared with all agents, Built into your agents (one row per agent with its own claude.ai connectors and settings' servers) and Approvals and sign-ins, with one Connect app button; an app or agent opens its own view. Supersedes Q31's By app / By account / Sign-ins / Rules tabs and the Compare all grid; the Settings search section keys (map, services, composio, executor, cli, rules) stay.
//! SEE-ALSO: phone ConnectorsPage.tsx (the same views and words), packages/settings-catalog/src/pages/connectors.rs (the search rows).
use super::ConnectorsTab;
use gpui::Context;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum View {
    Home,
    App { workspace: String, service: String },
    Agent { workspace: String, agent: String },
    SignIns,
    Rules,
}

impl View {
    /// The view a Settings search section (packages/settings-catalog pages/connectors.rs) is on.
    pub(super) fn shows_section(&self, section: &str) -> bool {
        matches!(
            (self, section),
            (View::Home, "map" | "services" | "start")
                | (View::SignIns, "composio" | "executor" | "cli")
                | (View::Rules, "rules")
        )
    }
}

impl ConnectorsTab {
    pub(super) fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        let sign_ins = view == View::SignIns;
        self.view = view;
        self.store
            .update(cx, |store, cx| store.set_connectors_sign_ins(sign_ins, cx));
        if self.store.read(cx).is_searching() {
            self.store
                .update(cx, |store, cx| store.set_search_query(String::new(), cx));
        }
        cx.notify();
    }
}
