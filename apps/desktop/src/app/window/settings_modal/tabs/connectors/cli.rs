//! A workspace's own sign-ins for the GitHub CLI (gh) and the Google Workspace CLI (gws), which
//! agents started in that workspace use.
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item, settings_section_named,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::post_store_message;
use super::ConnectorsTab;
use super::cli_start::waiting_line;
use super::data::{busy_key, flag, text};
use super::widgets::{detail, note_row};
use gpui::{AnyElement, Context, Div, IntoElement as _, ParentElement as _, Styled as _, px};
use gpui_component::h_flex;
use serde_json::{Value, json};

const TOOLS: [(&str, &str); 2] = [
    ("gh", "GitHub CLI (gh)"),
    ("gws", "Google Workspace CLI (gws)"),
];

impl ConnectorsTab {
    pub(super) fn cli_section(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        title: String,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cli = workspace.get("cli")?;
        let id = text(workspace, "workspaceId");
        let offline = !self.rpc_available(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        for (tool, label) in TOOLS {
            let Some(state) = cli.get(tool) else {
                continue;
            };
            let installed = state.get("installed").and_then(Value::as_bool) != Some(false);
            let signed_in = flag(state, "signedIn");
            let account = text(state, "account");
            let line = if !installed {
                "Not installed on this computer".to_string()
            } else if signed_in && !account.is_empty() {
                ghostex_i18n::tr_args("Signed in as {account}", &[("account", &account)])
            } else if signed_in {
                "Signed in".to_string()
            } else if flag(state, "needsSignInAgain") {
                // The token is in the system keychain, which some shells can't read: agents keep
                // using the usual gh until the workspace signs in again.
                if account.is_empty() {
                    "Sign-in needs redoing: its token is in the keychain, not this workspace's folder. Agents use your usual sign-in until you sign in again".to_string()
                } else {
                    ghostex_i18n::tr_args(
                        "{account}'s sign-in needs redoing: its token is in the keychain, not this workspace's folder. Agents use your usual sign-in until you sign in again",
                        &[("account", &account)],
                    )
                }
            } else {
                "Not signed in for this workspace".to_string()
            };
            // gws signs in with a Google OAuth client: the workspace's own, or the user's usual one.
            let client = state.get("client").filter(|client| client.is_object());
            let line = match client {
                Some(client) => {
                    let project = text(client, "project");
                    let whose = if flag(client, "own") {
                        ghostex_i18n::tr("this workspace's own")
                    } else {
                        ghostex_i18n::tr("your usual")
                    };
                    if project.is_empty() {
                        ghostex_i18n::tr_args(
                            "{line} · Google OAuth client: {whose}",
                            &[("line", &line), ("whose", &whose)],
                        )
                    } else {
                        ghostex_i18n::tr_args(
                            "{line} · Google OAuth client: {whose} ({project})",
                            &[("line", &line), ("whose", &whose), ("project", &project)],
                        )
                    }
                }
                None => line,
            };
            // While the sign-in starts, and after it didn't, the row says so instead.
            let starting = !signed_in && self.cli_starting(&id, tool);
            let failure = (!signed_in)
                .then(|| self.cli_failure(&id, tool))
                .flatten()
                .map(str::to_string);
            let line = if starting {
                waiting_line(tool).to_string()
            } else {
                failure.clone().unwrap_or(line)
            };
            let control = installed.then(|| {
                let target = id.clone();
                if signed_in {
                    let busy = self.is_busy(&id, &format!("cli-sign-out-{tool}"));
                    settings_button(
                        p,
                        format!("connectors-{id}-cli-sign-out-{tool}"),
                        "Sign out",
                        None,
                        ButtonVariant::Outline,
                        offline || busy,
                        None,
                        move |page: &mut Self, _window, cx| page.cli_sign_out(&target, tool, cx),
                        cx,
                    )
                } else if starting {
                    settings_button(
                        p,
                        format!("connectors-{id}-cli-sign-in-cancel-{tool}"),
                        "Cancel",
                        None,
                        ButtonVariant::Outline,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.cli_cancel_sign_in(&target, tool, cx)
                        },
                        cx,
                    )
                } else {
                    settings_button(
                        p,
                        format!("connectors-{id}-cli-sign-in-{tool}"),
                        if failure.is_some() {
                            "Try again"
                        } else {
                            "Sign in"
                        },
                        None,
                        ButtonVariant::Outline,
                        offline,
                        None,
                        move |page: &mut Self, _window, cx| page.cli_sign_in(&target, tool, cx),
                        cx,
                    )
                }
            });
            let control = match (control, client) {
                (Some(control), Some(client)) => {
                    let mut buttons = h_flex().gap(px(8.0)).child(control);
                    let busy = self.is_busy(&id, "cli-client-gws");
                    let target = id.clone();
                    buttons = buttons.child(settings_button(
                        p,
                        format!("connectors-{id}-cli-client-choose"),
                        "Choose client…",
                        None,
                        ButtonVariant::Outline,
                        offline || busy,
                        None,
                        move |page: &mut Self, _window, cx| page.cli_choose_client(&target, cx),
                        cx,
                    ));
                    // No OAuth client to sign in with yet: `gws auth setup` makes the usual one, in
                    // a Main Hub terminal with it typed in (server/src/shown_commands/).
                    let setup = text(client, "runInTerminal");
                    if !signed_in && !setup.is_empty() {
                        buttons = buttons.child(settings_button(
                            p,
                            format!("connectors-{id}-cli-client-run-in-terminal"),
                            "Run in terminal",
                            None,
                            ButtonVariant::Default,
                            offline,
                            None,
                            move |page: &mut Self, _window, cx| {
                                post_store_message(
                                    &page.store,
                                    json!({
                                        "type": "openShownCommandTerminal",
                                        "commandId": setup.clone(),
                                    }),
                                    cx,
                                )
                            },
                            cx,
                        ));
                    }
                    if flag(client, "own") {
                        let target = id.clone();
                        buttons = buttons.child(settings_button(
                            p,
                            format!("connectors-{id}-cli-client-usual"),
                            "Use usual",
                            None,
                            ButtonVariant::Outline,
                            offline || busy,
                            None,
                            move |page: &mut Self, _window, cx| {
                                page.cli_set_client(&target, None, cx)
                            },
                            cx,
                        ));
                    }
                    Some(buttons.into_any_element())
                }
                (control, _) => control,
            };
            rows.push(settings_list_item(
                p,
                Some(if signed_in {
                    ListItemStatus::Success
                } else {
                    ListItemStatus::Neutral
                }),
                None,
                label,
                Some(detail(line)),
                control,
            ));
        }
        if let Some(note) = self.notes.get(&busy_key(&id, "cli")) {
            rows.push(note_row(p, note));
        }
        for (tool, _) in TOOLS {
            rows.extend(self.sign_in_panel(p, &id, &format!("cli-{tool}"), cx));
        }
        settings_section_named(
            p,
            title,
            Some("Agents started in this workspace use these sign-ins, so work and personal accounts stay apart.".into()),
            None,
            rows,
        )
    }
}
