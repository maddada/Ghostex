//! The main computer for connectors on the Sources tab: which of the user's computers holds every
//! connector sign-in, and whether it answers now (`connectorsMain` in `/api/readConnectors`;
//! older gxservers don't send it, and the row stays hidden).
//! SEE-ALSO: server/src/connectors/main_computer/ (the routing and CDXC:Connectors 2026-12-11).
use super::super::super::catalog::SettingOption;
use super::super::super::fields::{ListItemStatus, settings_section, settings_select};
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
            format!(
                "Connector sign-ins live on {name}. Agents here use them, and sign-ins you start here finish there."
            ),
        ),
        "paused" | "older" => (ListItemStatus::Warning, text(main, "message")),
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
            .unwrap_or_else(|| "this computer".to_string());
        let mut options = vec![
            SettingOption {
                label: format!("Auto ({sync_main})"),
                value: "auto".to_string(),
            },
            SettingOption {
                label: "This computer".to_string(),
                value: "this".to_string(),
            },
        ];
        options.extend(
            choices
                .iter()
                .filter(|choice| !flag(choice, "thisComputer"))
                .map(|choice| SettingOption {
                    label: if flag(choice, "connected") {
                        text(choice, "name")
                    } else {
                        format!("{} (not connected)", text(choice, "name"))
                    },
                    value: text(choice, "serverId"),
                }),
        );
        let value = match text(&main, "pick").as_str() {
            "computer" if flag(&main, "thisComputer") => "this".to_string(),
            "computer" => text(&main, "serverId"),
            pick => pick.to_string(),
        };
        let control = settings_select(
            self,
            p,
            "connectors-main-computer",
            &options,
            &value,
            None,
            false,
            None,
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
