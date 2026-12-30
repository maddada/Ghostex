//! The main computer for connectors on the Sources tab: which of the user's computers holds every
//! connector sign-in, and whether it answers now (`connectorsMain` in `/api/readConnectors`;
//! older gxservers don't send it, and the row stays hidden).
//! SEE-ALSO: server/src/connectors/main_computer/ (the routing and CDXC:Connectors 2026-12-11).
use super::super::super::fields::{
    ComputerDropdownLook, ComputerOption, ListItemStatus, computer_dropdown, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::widgets::detail;
use gpui::{AnyElement, Context, Div, Window};
use serde_json::{Value, json};
use std::time::Duration;

const SET_TIMEOUT: Duration = Duration::from_secs(15);

fn status_line(main: &Value) -> (ListItemStatus, String) {
    let name = text(main, "name");
    match text(main, "state").as_str() {
        "there" => (
            ListItemStatus::Success,
            ghostex_i18n::tr_args("Connector sign-ins live on {name}. Agents here use them, and sign-ins you start here finish there.", &[("name", &name)]),
        ),
        "paused" | "older" => (
            ListItemStatus::Warning,
            ghostex_i18n::tr_sent(&text(main, "message")),
        ),
        _ => (
            ListItemStatus::Success,
            "Connector sign-ins live on this computer. Your other computers send their agents' connector calls here.".to_string(),
        ),
    }
}

impl ConnectorsTab {
    /// The section, while the user has more than one computer (or picked another one).
    pub(super) fn main_computer_section(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let main = self
            .connectors
            .as_ref()
            .and_then(|connectors| connectors.get("connectorsMain"))
            .filter(|main| main.is_object())?
            .clone();
        let choices = list(&main, "choices");
        if choices.len() < 2 && flag(&main, "thisComputer") {
            return None;
        }
        let sync_main = main
            .get("syncMain")
            .filter(|sync| sync.is_object())
            .map(|sync| text(sync, "name"))
            .unwrap_or_else(|| ghostex_i18n::tr("this computer").to_string());
        let mut options = vec![ComputerOption::choice(
            "auto",
            ghostex_i18n::tr_args("Auto ({sync_main})", &[("sync_main", &sync_main)]),
        )];
        // This computer first, whatever the answer's order is.
        options.push(ComputerOption {
            id: "this".to_string(),
            name: crate::host_name::local_computer_name(),
            icon: Some(crate::app::gx_chat::session_directory::machine_icon(
                ghostex_gx_core::LOCAL_MACHINE_ID,
            )),
            this_computer: true,
            unavailable: None,
        });
        for choice in choices
            .iter()
            .filter(|choice| !flag(choice, "thisComputer"))
        {
            let id = text(choice, "serverId");
            // One that is away can still be picked, as before, so it is named, not greyed.
            let name = text(choice, "name");
            options.push(ComputerOption {
                name: if flag(choice, "connected") {
                    name
                } else {
                    ghostex_i18n::tr_args("{name} (not connected)", &[("name", &name)])
                },
                icon: Some(crate::app::gx_chat::session_directory::computer_icon(&id)),
                this_computer: false,
                unavailable: None,
                id,
            });
        }
        let value = match text(&main, "pick").as_str() {
            "computer" if flag(&main, "thisComputer") => "this".to_string(),
            "computer" => text(&main, "serverId"),
            pick => pick.to_string(),
        };
        let control = computer_dropdown(
            p,
            "connectors-main-computer",
            options,
            &value,
            ComputerDropdownLook::fill(),
            |page: &mut Self, pick, _window, cx| page.set_main_computer(pick, cx),
            window,
            cx,
        );
        let (status, line) = status_line(&main);
        let rows: Vec<AnyElement> = vec![
            super::super::super::fields::settings_list_item_wrapped_with_status(
                p,
                status,
                "Main computer for connectors",
                detail(line),
                Some(control),
            ),
        ];
        settings_section(
            p,
            "Main computer",
            Some(
                "One computer holds every connector sign-in. Your other computers' agents use it over their link, so you sign in once."
                    .into(),
            ),
            None,
            rows,
        )
    }

    fn set_main_computer(&mut self, pick: String, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setConnectorsMainComputer",
            json!({ "pick": pick }),
            SET_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Err(error) = result {
                        page.store.update(cx, |store, cx| {
                            store.toast("error", "Couldn't change the main computer", &error, cx)
                        });
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }
}
