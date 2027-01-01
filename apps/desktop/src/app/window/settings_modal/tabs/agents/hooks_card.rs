//! Agents in the terminal, on Settings > Agents while Settings > General shows them (Daily): how
//! their chats open, and whether they pick up where they left off (their session resume hooks), with
//! Install while one is missing and a ⋯ menu with the rest. With another computer picked it is that
//! computer's card, whatever this one shows.
//!
//! CDXC:AgentHooks 2026-10-06 DECISION:
//! User: "ok implement the plan" for the Agents page redesign. The bulk hook tools leave the top of the agent list for this card at the bottom; the list keeps only a summary line (counting agents that are on) with Fix all. This replaces the 2026-08-28 roster toolbar ("quiet whole-set controls, a readiness chip and an info tooltip"), because a "3/23 hooks ready" count of every supported agent named agents the user never turned on.
use super::super::super::super::native_modal_kit::*;
use super::super::super::catalog::{module, settings_catalog};
use super::super::super::fields::notice::settings_notice_colors;
use super::super::super::fields::{
    ButtonSize, ButtonVariant, MenuRow, RowSpec, SettingsDialogSpec, dialog_footer, reset_key,
    select_field, setting_row, settings_button, settings_button_sized, settings_dialog,
    settings_section, skeleton, unseen,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::search::{TabSearch, should_show_setting};
use super::super::super::store::post_store_message;
use super::AgentsTab;
use super::icons;
use super::model::{any_hook_removable, hook_agent_id};

use gpui::{
    AnyElement, Context, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

const PREFERRED_INTERFACE: &str = "preferredAgentInterface";
/// What a session resume hook does for the user, here and on an agent's own page.
pub(super) const PICK_UP_LABEL: &str = "Pick up where you left off after a restart";
// CDXC:AgentHooks 2026-11-13 WHY: Claude Code, Codex and OpenCode need no hook
// (server/src/agent_hooks/hook_free.rs), so this no longer says hooks are what make resume work;
// Use agent hooks is among the page's Power User Flags.
pub(super) const PICK_UP_DETAIL: &str = "Claude Code, Codex and OpenCode need nothing for this. Other agents in the terminal use a session resume hook, a small helper that lets Ghostex resume the exact conversation after sleep, reload or a restart.";

/// "Copilot", "Copilot and Amp CLI", "Copilot, Amp CLI and 2 more".
fn helper_names(hooks: &[String]) -> String {
    let name = |hook: &String| {
        super::model::default_agent_by_id(hook)
            .map(|agent| agent.name.clone())
            .unwrap_or_else(|| hook.clone())
    };
    match hooks {
        [] => String::new(),
        [one] => name(one),
        [one, two] => ghostex_i18n::tr_args("{a} and {b}", &[("a", &name(one)), ("b", &name(two))]),
        [one, two, rest @ ..] => ghostex_i18n::tr_args(
            "{a}, {b} and {count} more",
            &[
                ("a", &name(one)),
                ("b", &name(two)),
                ("count", &rest.len().to_string()),
            ],
        ),
    }
}

impl AgentsTab {
    /// Open their chats in: Chat or Terminal, for the agents that have both.
    fn preferred_interface_row(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let values = self.store.read(cx).values();
        let options =
            settings_catalog().options(module::SETTINGS, "PREFERRED_AGENT_INTERFACE_OPTIONS");
        let allowed: Vec<String> = options.iter().map(|option| option.value.clone()).collect();
        let current = values.choice(PREFERRED_INTERFACE, &allowed);
        select_field(
            self,
            p,
            PREFERRED_INTERFACE,
            RowSpec::new("Open their chats in")
                .description("Chat switches on automatically as soon as Ghostex detects a compatible agent. The terminal stays live in the background.")
                .keyed(&values, PREFERRED_INTERFACE),
            Some(reset_key::<Self>(PREFERRED_INTERFACE)),
            &options,
            &current,
            None,
            |page: &mut Self, value, _window, cx| {
                page.save(PREFERRED_INTERFACE, json!(value), cx)
            },
            window,
            cx,
        )
    }

    pub(super) fn render_hooks_card(
        &mut self,
        p: &SettingsPalette,
        search: &TabSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let section = search.section(super::HOOKS_ANCHOR);
        // With a remote machine picked the card is that machine's (remote_hooks.rs): its agents
        // are the CLIs installed there, since turning agents on is this computer's setting.
        let remote = self.shown_machine.is_some();
        let (status, loading) = if remote {
            (self.remote_hook_status(), self.remote_hooks_loading)
        } else {
            (self.local_hook_status(cx), self.hook_status_loading)
        };
        let mut on_hooks: Vec<String> = if remote {
            status
                .iter()
                .flat_map(|status| &status.agents)
                .filter(|item| !matches!(item.status.as_str(), "cliMissing" | "notRequired"))
                .map(|item| item.agent_id.clone())
                .collect()
        } else {
            // An agent Ghostex follows without its hook (`notRequired`, Use agent hooks off)
            // needs none, so it is neither counted nor installed.
            self.all_agents(cx)
                .iter()
                .filter(|agent| agent.enabled)
                .filter_map(hook_agent_id)
                .filter(|hook| {
                    status
                        .as_ref()
                        .and_then(|status| status.item(hook))
                        .is_none_or(|item| item.status != "notRequired")
                })
                .collect()
        };
        on_hooks.sort();
        on_hooks.dedup();
        let mut rows: Vec<AnyElement> = Vec::new();
        // Every row here is about agents that run in a terminal, so the card goes with them.
        if !remote && !self.terminal_agents_shown(cx) {
            return None;
        }
        if !remote && should_show_setting(&section, PREFERRED_INTERFACE, self.row_tier) {
            rows.push(self.preferred_interface_row(p, window, cx));
        }
        // The picked machine, when its Ghostex is too old to answer for its hooks.
        let mut older_remote: Option<String> = None;
        if should_show_setting(&section, "agentResumeHooks", self.row_tier) {
            let installed = |hook: &String| {
                status
                    .as_ref()
                    .and_then(|status| status.item(hook))
                    .is_some_and(|item| item.status == "installed")
            };
            let missing: Vec<String> = on_hooks
                .iter()
                .filter(|hook| !installed(hook))
                .cloned()
                .collect();
            let mut error = None;
            let summary = match &status {
                Some(status) if status.error_message.is_some() => {
                    // CDXC:AgentHooks 2026-11-08 WHY: a machine on an older Ghostex showed that
                    // message twice, here in red under the same words at the top of the page (the
                    // remote tile audit, finding 6). The card says only what it means for hooks:
                    // a notice card under it with Update (`older_remote_notice`).
                    let message = status.error_message.clone().unwrap_or_default();
                    if message.contains("runs an older Ghostex") && self.shown_machine.is_some() {
                        older_remote = self.shown_machine.clone();
                    } else {
                        error = Some(message);
                    }
                    Some("Ghostex could not check this.".to_string())
                }
                Some(_) if remote && on_hooks.is_empty() => Some(ghostex_i18n::tr_args(
                    "No agent that needs a helper for this is installed on {computer}.",
                    &[("computer", &self.cli_machine_label().to_string())],
                )),
                Some(_) if on_hooks.is_empty() => {
                    Some("The agents you use need nothing for this.".to_string())
                }
                Some(_) if missing.is_empty() => Some("Ready".to_string()),
                Some(_) => {
                    let names = helper_names(&missing);
                    Some(if missing.len() == 1 {
                        ghostex_i18n::tr_args(
                            "{names} needs a small helper for this.",
                            &[("names", &names)],
                        )
                    } else {
                        ghostex_i18n::tr_args(
                            "{names} need a small helper for this.",
                            &[("names", &names)],
                        )
                    })
                }
                None => None,
            };
            let loading_reason: SharedString = "Hook status is being checked.".into();
            // CDXC:Settings 2026-10-10 DECISION:
            // User: "i dont like 3 buttons next to each other like this. and make the refresh button just refresh icon". The row is [Install] (only while one is missing) and a ⋯ menu; Refresh joined the menu with layout A of the Agents page (2026-12-28), whose drawing has one button here.
            let needs_install = !on_hooks.is_empty()
                && status
                    .as_ref()
                    .is_none_or(|status| status.error_message.is_some() || !missing.is_empty());
            // Its room stays when the card was drawn before it could say whether it is needed.
            let unknown = status.is_none() && (remote || !on_hooks.is_empty());
            let keeps_room = self.install_keeps_room(unknown);
            let install = (needs_install || keeps_room).then(|| {
                let install_ids = on_hooks.clone();
                settings_button_sized(
                    p,
                    "agents-hooks-install-all",
                    "Install",
                    Some(icons::DOWNLOAD),
                    ButtonVariant::Outline,
                    ButtonSize::Sm,
                    loading,
                    Some(loading_reason),
                    move |page: &mut Self, _window, cx| {
                        page.install_hooks(Some(install_ids.clone()), cx);
                        cx.notify();
                    },
                    cx,
                )
            });
            let install = install.map(|install| {
                if unknown {
                    skeleton(p, install).into_any_element()
                } else if needs_install {
                    install
                } else {
                    unseen(install)
                }
            });
            let mut menu = vec![
                MenuRow::action("Check again", |page: &mut Self, cx| {
                    page.request_hook_status(cx)
                })
                .enabled(!loading),
            ];
            // The folder the hooks keep their state in.
            if let Some(folder) = status
                .as_ref()
                .map(|status| status.hook_state_directory.clone())
                .filter(|folder| !folder.is_empty())
            {
                menu.push(MenuRow::action(
                    "Copy the helpers' folder",
                    move |page: &mut Self, cx| {
                        super::super::super::store::store_copy_to_clipboard(
                            &page.store,
                            folder.clone(),
                            cx,
                        );
                    },
                ));
            }
            if any_hook_removable(status.as_ref()) {
                menu.push(
                    MenuRow::action_in("Uninstall all", |page: &mut Self, window, cx| {
                        page.confirming_uninstall_hooks = true;
                        page.confirm_focus.focus(window, cx);
                    })
                    .enabled(!loading)
                    .group(),
                );
            }
            let more = self.render_more_menu(p, "hooks", "More", menu, cx);
            let spec = RowSpec::new(PICK_UP_LABEL).description(PICK_UP_DETAIL);
            let spec = match (error, summary) {
                (Some(error), _) => spec.hint(error),
                (None, Some(summary)) => spec.hint(summary),
                // It is asked for whenever the page opens without it.
                (None, None) => spec.hint_coming("Ready"),
            };
            rows.push(setting_row(
                p,
                "agentResumeHooks",
                spec,
                None,
                h_flex()
                    .flex_shrink_0()
                    .gap(px(10.0))
                    .items_center()
                    .children(install)
                    .child(more)
                    .into_any_element(),
                cx,
            ));
        }
        // Install the hook when I turn on an agent is in the page's Power User Flags since
        // CDXC:Settings 2026-11-27 (config.rs `render_agents_advanced`).
        let title = if remote {
            "Session resume hooks"
        } else {
            "Agents in the terminal"
        };
        let section = settings_section(p, title, None, None, rows)?;
        Some(match older_remote {
            Some(machine_id) => v_flex()
                .w_full()
                .gap(px(12.0))
                .child(section)
                .child(self.older_remote_notice(p, machine_id, cx)),
            None => section,
        })
    }

    /// The picked machine runs a Ghostex too old to set hooks from here: Update installs the
    /// newer one there, as its Update button in Settings > Devices does.
    fn older_remote_notice(
        &mut self,
        p: &SettingsPalette,
        machine_id: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let machine = self.cli_machine_label();
        let card = NoticeCard::new(
            "agents-hooks-older-remote",
            "titlebar/download.svg",
            ghostex_i18n::tr_args("Update Ghostex on {computer}", &[("computer", &machine)]),
        )
        .body("It needs a newer Ghostex to set hooks from here.");
        crate::app::remote_conn::app_update::with_remote_update_action(
            card,
            &machine_id,
            &machine,
            |op| {
                let machine_id = machine_id.clone();
                bind_press(cx, move |page: &mut Self, _window, cx| {
                    post_store_message(
                        &page.store,
                        json!({
                            "type": "remoteAppUpdate",
                            "op": op,
                            "remoteMachineId": machine_id,
                        }),
                        cx,
                    );
                })
            },
        )
        .render(&settings_notice_colors(p))
    }

    /// The Uninstall hooks for all agents? confirmation, in the Skip permissions? dialog's style.
    ///
    /// CDXC:Settings 2026-10-10 DECISION:
    /// User (via the coordinator): "show a confirmation before Uninstall all (e.g. 'Uninstall hooks for all agents?' with Uninstall / Cancel), using the existing Settings confirm style ('Skip permissions?')".
    pub(super) fn render_uninstall_hooks_dialog(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let p = &p.nested_dialog();
        if !self.confirming_uninstall_hooks {
            return None;
        }
        let cancel = settings_button(
            p,
            "agents-hooks-uninstall-cancel",
            "Cancel",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.confirming_uninstall_hooks = false;
                cx.notify();
            },
            cx,
        );
        let confirm = settings_button(
            p,
            "agents-hooks-uninstall-confirm",
            "Uninstall",
            None,
            ButtonVariant::DestructiveDialog,
            false,
            None,
            |page: &mut Self, _window, cx| {
                page.confirming_uninstall_hooks = false;
                page.uninstall_hooks(None, cx);
                cx.notify();
            },
            cx,
        );
        let focus = self.confirm_focus.clone();
        Some(settings_dialog(
            p,
            SettingsDialogSpec::new(
                "agents-hooks-uninstall",
                super::super::machine_picker::question_naming(
                    "Uninstall hooks for all agents?",
                    "on",
                    super::super::machine_picker::changed_computer(self.store.read(cx)).as_deref(),
                ),
            )
                .width(400.0)
                .spacing(20.0, 16.0)
                .description(
                    "Agents that use a hook will no longer resume the exact conversation after sleep, reload or restart until their hooks are installed again. Claude Code, Codex and OpenCode need none."
                        .into_any_element(),
                ),
            Vec::new(),
            Some(dialog_footer(vec![cancel, confirm])),
            Some(&focus),
            |page: &mut Self, _window, cx| {
                page.confirming_uninstall_hooks = false;
                cx.notify();
            },
            window,
            cx,
        ))
    }
}
