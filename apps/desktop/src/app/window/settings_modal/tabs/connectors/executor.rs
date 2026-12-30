//! The Executor section (Sources tab): the computer's Executor CLI (installed or not, its one
//! sign-in, which every workspace and every harness on the computer shares, or This computer for a
//! Local Executor without one), a self-hosted sign-in, and the apps the old built-in Executor left
//! until they are cleaned up; and on the Services tab the apps it reaches, with a link to manage
//! them in Executor.
//!
//! CDXC:Connectors 2026-11-27 DECISION:
//! User (Executor CLI page): one section for the whole computer, as the mockups "Signed in", "Signing in" and "Not installed" showed, with the old apps listed once (PLACEHOLDER-4). The catalog search, the remote MCP server row, the per-workspace switch and the callback address are gone: apps and their accounts are added in Executor itself.
use super::super::super::fields::{
    ButtonVariant, FieldStates, ListItemStatus, ROW_PADDING_X, ROW_PADDING_Y, settings_button,
    settings_list_item, settings_list_item_wrapped_with_status, settings_section,
    settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::ConnectorsTab;
use super::data::{busy_key, flag, list, text};
use super::widgets::{detail, note_row};
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, Window,
    div, px,
};
use gpui_component::h_flex;
use serde_json::Value;

/// The key the Executor section's busy buttons, notes and sign-in panel go under: the CLI is the
/// computer's, not a workspace's.
pub(super) const EXECUTOR_KEY: &str = "executor-cli";

fn host_input_id() -> SharedString {
    SharedString::from("connectors-executor-host")
}

/// "A, B and C".
fn joined(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => ghostex_i18n::tr_args(
            "{names} and {last}",
            &[("names", &rest.join(", ")), ("last", last)],
        ),
    }
}

/// The installer is running.
pub(super) fn installing(executor: &Value) -> bool {
    executor
        .get("install")
        .and_then(|install| install.get("status"))
        .and_then(Value::as_str)
        .is_some_and(|status| matches!(status, "queued" | "running"))
}

impl ConnectorsTab {
    /// The first row: the CLI's state and the one action it needs next.
    fn executor_cli_row(
        &mut self,
        p: &SettingsPalette,
        executor: &Value,
        offline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let version = text(executor, "version");
        let installed = flag(executor, "installed");
        let title = if installed && !version.is_empty() {
            format!("Executor CLI {version}")
        } else {
            "Executor CLI".to_string()
        };
        if !installed {
            let running = installing(executor) || self.is_busy(EXECUTOR_KEY, "install");
            let install_error = executor
                .get("install")
                .and_then(|install| install.get("error"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let problem = text(executor, "problem");
            let (status, line) = if running {
                (
                    ListItemStatus::Neutral,
                    "Running Executor's installer…".to_string(),
                )
            } else if !problem.is_empty() {
                (ListItemStatus::Warning, problem)
            } else if let Some(error) = install_error {
                (ListItemStatus::Warning, error)
            } else {
                (
                    ListItemStatus::Neutral,
                    "Not installed on this computer".to_string(),
                )
            };
            let install = settings_button(
                p,
                "connectors-executor-install",
                if running { "Installing…" } else { "Install" },
                Some("modals/settings/download.svg"),
                ButtonVariant::Outline,
                offline || running,
                None,
                |page: &mut Self, _window, cx| page.executor_install(cx),
                cx,
            );
            return settings_list_item_wrapped_with_status(
                p,
                status,
                title,
                detail(line),
                Some(install),
            );
        }
        if flag(executor, "local") {
            let stopping = self.is_busy(EXECUTOR_KEY, "sign-out");
            let stop = settings_button(
                p,
                "connectors-executor-stop-local",
                if stopping {
                    "Stopping…"
                } else {
                    "Stop using"
                },
                None,
                ButtonVariant::Outline,
                offline || stopping,
                None,
                |page: &mut Self, _window, cx| page.executor_sign_out(cx),
                cx,
            );
            // CDXC:Connectors 2026-12-13 WHY: choosing Local may succeed even
            // when its first dependency download fails. Never report it as ready then.
            let (status, line) = if flag(executor, "usable") {
                (
                    ListItemStatus::Success,
                    "Using local apps on the connectors computer. Stopping local use may restore a saved hosted account.",
                )
            } else {
                (
                    ListItemStatus::Warning,
                    "Local Executor is selected but unavailable. Check the service on the connectors computer. Ghostex won’t switch to hosted apps.",
                )
            };
            return settings_list_item_wrapped_with_status(
                p,
                status,
                title,
                detail(line),
                Some(stop),
            );
        }
        if flag(executor, "signedIn") {
            let organization = text(executor, "organization");
            let account = if organization.is_empty() {
                ghostex_i18n::tr_args(
                    "Signed in to {host}",
                    &[("host", &text(executor, "hostLabel"))],
                )
            } else {
                ghostex_i18n::tr_args(
                    "Signed in to {host} as @{organization}",
                    &[
                        ("host", &text(executor, "hostLabel")),
                        ("organization", &organization),
                    ],
                )
            };
            let line = ghostex_i18n::tr_args(
                "{account} · {access} · approvals in {mode} mode",
                &[
                    ("account", &account),
                    ("access", &text(executor, "access")),
                    ("mode", &text(executor, "mode")),
                ],
            );
            let error = text(executor, "error");
            let signing_out = self.is_busy(EXECUTOR_KEY, "sign-out");
            let sign_out = settings_button(
                p,
                "connectors-executor-sign-out",
                if signing_out {
                    "Signing out…".to_string()
                } else {
                    super::super::machine_picker::label_naming(
                        "Sign out",
                        "on",
                        super::super::machine_picker::this_computer_among_others(
                            self.store.read(cx),
                        )
                        .as_deref(),
                    )
                },
                None,
                ButtonVariant::Outline,
                offline || signing_out,
                None,
                |page: &mut Self, _window, cx| page.executor_sign_out(cx),
                cx,
            );
            if error.is_empty() {
                return settings_list_item(
                    p,
                    Some(ListItemStatus::Success),
                    None,
                    title,
                    Some(detail(line)),
                    Some(sign_out),
                );
            }
            return settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Warning,
                title,
                detail(format!("{line}. {error}")),
                Some(sign_out),
            );
        }
        let signing_in = self.is_busy(EXECUTOR_KEY, "sign-in");
        let this_computer = settings_button(
            p,
            "connectors-executor-this-computer",
            "This computer",
            None,
            ButtonVariant::Ghost,
            offline || signing_in,
            None,
            |page: &mut Self, _window, cx| page.executor_use_this_computer(cx),
            cx,
        );
        let self_hosted = settings_button(
            p,
            "connectors-executor-self-hosted",
            "Self-hosted…",
            None,
            ButtonVariant::Ghost,
            offline || signing_in,
            None,
            |page: &mut Self, _window, cx| {
                page.executor_host_open = !page.executor_host_open;
                cx.notify();
            },
            cx,
        );
        let sign_in = settings_button(
            p,
            "connectors-executor-sign-in",
            if signing_in { "Opening…" } else { "Sign in" },
            None,
            ButtonVariant::Outline,
            offline || signing_in,
            None,
            |page: &mut Self, _window, cx| page.executor_sign_in(None, cx),
            cx,
        );
        let error = text(executor, "error");
        let line = if error.is_empty() {
            "Choose This computer for local apps without signing in. Sign in connects to hosted executor.sh.".to_string()
        } else {
            error
        };
        settings_list_item_wrapped_with_status(
            p,
            ListItemStatus::Warning,
            title,
            detail(line),
            Some(
                h_flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(this_computer)
                    .child(self_hosted)
                    .child(sign_in)
                    .into_any_element(),
            ),
        )
    }

    /// The address of a self-hosted Executor to sign in to.
    fn executor_host_row(
        &mut self,
        p: &SettingsPalette,
        offline: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let input = FieldStates::text_state(
            self,
            &host_input_id(),
            "",
            Some("https://… address of your Executor"),
            |_: &mut Self, _, _, _| {},
            window,
            cx,
        );
        let signing_in = self.is_busy(EXECUTOR_KEY, "sign-in");
        let sign_in = settings_button(
            p,
            "connectors-executor-host-sign-in",
            "Sign in",
            None,
            ButtonVariant::Outline,
            offline || signing_in,
            None,
            |page: &mut Self, _window, cx| {
                let host = page
                    .fields
                    .texts
                    .get(&host_input_id())
                    .map(|state| state.input.read(cx).value().trim().to_string())
                    .unwrap_or_default();
                page.executor_sign_in(Some(host), cx);
            },
            cx,
        );
        h_flex()
            .w_full()
            .px(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y))
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(settings_text_input(p, &input, None, false, window, cx)),
            )
            .child(sign_in)
            .into_any_element()
    }

    /// The apps the sign-in reaches, and where to manage them.
    fn executor_apps_row(
        &mut self,
        p: &SettingsPalette,
        executor: &Value,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let names: Vec<String> = list(executor, "apps")
            .iter()
            .map(|app| text(app, "name"))
            .filter(|name| !name.is_empty())
            .collect();
        let apps_error = text(executor, "appsError");
        let line = if !names.is_empty() {
            names.join(", ")
        } else if !apps_error.is_empty() {
            apps_error
        } else {
            "None yet".to_string()
        };
        let manage_url = text(executor, "manageUrl");
        let manage = (!manage_url.is_empty()).then(|| {
            settings_button(
                p,
                "connectors-executor-manage",
                "Manage in Executor",
                Some("modals/settings/external-link.svg"),
                ButtonVariant::Outline,
                false,
                None,
                move |page: &mut Self, _window, cx| page.open_url(&manage_url, cx),
                cx,
            )
        });
        settings_list_item(p, None, None, "Apps", Some(detail(line)), manage)
    }

    /// The apps the old built-in Executor had, until their data is removed.
    fn executor_old_apps_row(
        &mut self,
        p: &SettingsPalette,
        old: &Value,
        offline: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let names: Vec<String> = list(old, "apps")
            .iter()
            .filter_map(|name| name.as_str().map(str::to_string))
            .collect();
        let removing = self.is_busy(EXECUTOR_KEY, "remove-old");
        let remove = settings_button(
            p,
            "connectors-executor-remove-old",
            if removing { "Removing…" } else { "Remove" },
            None,
            ButtonVariant::Outline,
            offline || removing,
            None,
            |page: &mut Self, _window, cx| page.executor_remove_old(cx),
            cx,
        );
        // Apps whose names couldn't be read (`git` couldn't run) still count, so the row stays.
        let unreadable = old.get("unreadable").and_then(Value::as_u64).unwrap_or(0);
        let which = match (names.is_empty(), unreadable) {
            (true, _) => ghostex_i18n::tr("Some apps").to_string(),
            (false, 0) => joined(&names),
            (false, 1) => ghostex_i18n::tr_args(
                "{names} and 1 app Ghostex couldn't name",
                &[("names", &joined(&names))],
            ),
            (false, more) => ghostex_i18n::tr_args(
                "{names} and {count} apps Ghostex couldn't name",
                &[("names", &joined(&names)), ("count", &more.to_string())],
            ),
        };
        settings_list_item_wrapped_with_status(
            p,
            ListItemStatus::Warning,
            "Apps on the old Executor",
            detail(ghostex_i18n::tr_args(
                "{which} ran on Ghostex's own Executor. Add them again in Executor; their sign-ins can't move.",
                &[("which", &which)],
            )),
            Some(remove),
        )
    }

    /// Services: the apps the Executor CLI reaches, once it is signed in or uses This computer.
    pub(super) fn executor_apps_section(
        &mut self,
        p: &SettingsPalette,
        executor: &Value,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if !flag(executor, "signedIn") && !flag(executor, "local") {
            return None;
        }
        let row = self.executor_apps_row(p, executor, cx);
        settings_section(
            p,
            "Executor".to_string(),
            Some("The apps the computer's Executor reaches, for every workspace. Add apps and their accounts in Executor itself.".into()),
            None,
            vec![row],
        )
    }

    pub(super) fn executor_section(
        &mut self,
        p: &SettingsPalette,
        executor: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let offline = !self.rpc_available(cx);
        let mut rows: Vec<AnyElement> = vec![self.executor_cli_row(p, executor, offline, cx)];
        let signed_in = flag(executor, "signedIn");
        if flag(executor, "installed")
            && !signed_in
            && !flag(executor, "local")
            && self.executor_host_open
        {
            rows.push(self.executor_host_row(p, offline, window, cx));
        }
        rows.extend(self.sign_in_panel(p, EXECUTOR_KEY, "executor", cx));
        if let Some(old) = executor.get("oldApps").filter(|old| !old.is_null()) {
            rows.push(self.executor_old_apps_row(p, old, offline, cx));
        }
        if let Some(note) = self.notes.get(&busy_key(EXECUTOR_KEY, "executor")) {
            rows.push(note_row(p, note));
        }
        settings_section(
            p,
            "Executor".to_string(),
            Some("Set up your tools once and every agent can use them, so switching between Claude, Codex and others keeps your tools.".into()),
            None,
            rows,
        )
    }
}
