//! Sign-ins with a remote computer selected. The picker selects a tunnel, never a relay.
//! A check supplies the server id for one explicit action. Switching targets discards the reply.
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item_wrapped_with_status,
    settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_machine_gxserver_rpc;
use super::super::machine_picker;
use super::ConnectorsTab;
use super::data::text;
use super::widgets::detail;
use gpui::{Context, Div, IntoElement, ParentElement as _, Styled as _, px};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Default)]
pub(super) struct RemoteExecutor {
    machine: String,
    answer: Value,
    error: Option<String>,
    busy: bool,
}

impl ConnectorsTab {
    fn ask_executor(&mut self, machine: &str, action: &str, cx: &mut Context<Self>) {
        if self.remote_executor.busy
            || self.store.read(cx).picked_machine() != Some(machine)
            || self.remote_executor.machine != machine
        {
            return;
        }
        let mut params = json!({"action": action});
        if action != "check" {
            let answer = &self.remote_executor.answer;
            let id = text(answer, "serverId");
            if id.is_empty() || text(answer, "next") != action {
                return;
            }
            params["serverId"] = json!(id);
        }
        self.remote_executor.busy = true;
        self.remote_executor.error = None;
        self.remote_generation += 1;
        let generation = self.remote_generation;
        cx.notify();
        let this = cx.weak_entity();
        let requested = machine.to_string();
        store_machine_gxserver_rpc(
            &self.store,
            Some(machine),
            "/api/executorSetup",
            params,
            Duration::from_secs(75),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.remote_generation != generation {
                        return;
                    }
                    page.remote_executor.busy = false;
                    if page.store.read(cx).picked_machine() != Some(requested.as_str()) {
                        page.remote_executor = RemoteExecutor::default();
                    } else {
                        match result {
                            Ok(value) if !text(&value, "serverId").is_empty()
                                && !text(&value, "name").is_empty()
                                && !text(&value, "message").is_empty() =>
                            {
                                page.remote_executor.answer = value;
                            }
                            Ok(_) => {
                                page.remote_executor.answer = Value::Null;
                                page.remote_executor.error = Some("Check the selected computer. Its Executor response was incomplete.".into());
                            }
                            Err(error) => {
                                page.remote_executor.answer = Value::Null;
                                page.remote_executor.error = Some(error);
                            }
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    pub(super) fn remote_executor_section(
        &mut self,
        p: &SettingsPalette,
        choice: machine_picker::MachineChoice,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let machine = choice.machine_id?;
        if self.remote_executor.machine != machine {
            self.remote_generation += 1;
            self.remote_executor = RemoteExecutor {
                machine: machine.clone(),
                ..Default::default()
            };
        }
        let state = &self.remote_executor;
        let answer = &state.answer;
        let id = text(answer, "serverId");
        let title = if id.is_empty() {
            ghostex_i18n::tr_args("Executor on {name}", &[("name", &choice.name)])
        } else {
            ghostex_i18n::tr_args(
                "Executor on {name} ({id})",
                &[("name", &text(answer, "name")), ("id", &id)],
            )
        };
        let mut message = state.error.clone().unwrap_or_else(|| {
            if answer.is_null() {
                "Check the installation and sign-in first.".to_string()
            } else {
                text(answer, "message")
            }
        });
        if let Some(version) = answer["version"].as_str() {
            message = format!(
                "{} {}",
                ghostex_i18n::tr_args("Executor {version}.", &[("version", version)]),
                ghostex_i18n::tr(&message)
            );
        }
        let target = machine.clone();
        let check = settings_button(
            p,
            "remote-executor-check",
            if state.busy { "Waiting…" } else { "Check" },
            None,
            ButtonVariant::Outline,
            state.busy,
            None,
            move |page: &mut Self, _, cx| page.ask_executor(&target, "check", cx),
            cx,
        );
        let (action, label) = match text(answer, "next").as_str() {
            "install" => ("install", "Install"),
            "signIn" => ("signIn", "Sign in"),
            "manage" => ("manage", "Manage apps"),
            _ => ("", "Open sign-in page"),
        };
        let link = text(answer, "url");
        let has_link = [
            "https://executor.sh/",
            "https://app.executor.sh/",
            "https://api.executor.sh/",
        ]
        .iter()
        .any(|prefix| link.starts_with(prefix));
        let button = (!action.is_empty() || has_link).then(|| {
            settings_button(
                p,
                "remote-executor-action",
                label,
                None,
                ButtonVariant::Outline,
                state.busy,
                None,
                move |page: &mut Self, _, cx| {
                    if page.store.read(cx).picked_machine() != Some(machine.as_str()) {
                        return;
                    }
                    match action {
                        "manage" => page.open_url("https://app.executor.sh/", cx),
                        "" => page.open_url(&link, cx),
                        _ => page.ask_executor(&machine, action, cx),
                    }
                },
                cx,
            )
        });
        let row = settings_list_item_wrapped_with_status(
            p,
            if state.error.is_some() {
                ListItemStatus::Warning
            } else {
                ListItemStatus::Neutral
            },
            title,
            detail(message),
            Some(
                h_flex()
                    .gap(px(6.))
                    .child(check)
                    .children(button)
                    .into_any_element(),
            ),
        );
        settings_section(p, "Executor", Some("Your device asks you to confirm before installing or signing in. This does not change the main computer for connectors.".into()), None, vec![row])
    }
}
