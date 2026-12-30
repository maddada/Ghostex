//! Claude Swap and Codex Swap as installed on the shown computer: reading them, running an install,
//! update or uninstall (with a poll while one runs and its result as a toast), the setup row while
//! saved accounts wait for a missing one, and the confirmation before Uninstall. Their page is
//! `render_tools_view` in views.rs, behind Accounts' More rows (CDXC:Settings 2026-12-28 in
//! overview.rs).
//! SEE-ALSO: server/src/accounts/helper_tools.rs, the Trycua row (Computer use on your screen) in tabs/integrations.rs.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::action_words::{done_words, failed_words};
use super::super::super::fields::{
    ListItemStatus, SizedButtonSize, SizedButtonVariant, settings_icon, settings_list_item,
    settings_list_item_wrapped_with_icon, settings_sized_button, tooltip_text,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_copy_to_clipboard};
use super::AccountsTab;
use super::data::{HelperTool, helper_label, provider_label, running_words};
use super::settled::Notice;
use super::widgets::account_logo;
use ghostex_i18n::{tr, tr_args};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, div, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::time::Duration;

/// `setInterval(load, 2000)` while an action runs.
const RUNNING_POLL: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct HelperToolsState {
    pub(crate) tools: Vec<HelperTool>,
    pub(crate) checking: bool,
    /// The last `finishedAt` announced per provider.
    seen_finish: HashMap<String, String>,
    pub(crate) poll: Option<Task<()>>,
    /// The provider whose Uninstall confirmation shows.
    pub(crate) confirm_uninstall: Option<String>,
    /// Goes up each time the page shows another computer: an answer to a question asked before
    /// that is the last computer's, and is dropped.
    pub(super) computer_epoch: u64,
    /// The shown computer stopped answering, so its helpers are read again once it is back.
    pub(crate) missed: bool,
}

impl AccountsTab {
    /// The page shows another computer: the last one's helpers, menus and running poll go, and an
    /// open page reads the new computer's (a page just opening reads them in `sync_active`).
    pub(super) fn reset_helper_tools(&mut self, cx: &mut Context<Self>) {
        self.helpers = HelperToolsState {
            computer_epoch: self.helpers.computer_epoch + 1,
            ..Default::default()
        };
        if self.was_active {
            self.load_helper_tools(false, false, cx);
        }
    }

    fn helper_toast(&self, level: &str, title: &str, description: &str, cx: &mut gpui::App) {
        self.store
            .update(cx, |store, cx| store.toast(level, title, description, cx));
    }

    /// `apply(next, announce)`: stores the tools and toasts each newly finished action.
    fn apply_helper_tools(
        &mut self,
        next: Vec<HelperTool>,
        announce: bool,
        cx: &mut Context<Self>,
    ) {
        let mut finished = false;
        let mut installs: Vec<(&'static str, bool)> = Vec::new();
        for tool in &next {
            let Some(job) = tool.job() else {
                continue;
            };
            let Some(finished_at) = job["finishedAt"].as_str().filter(|at| !at.is_empty()) else {
                continue;
            };
            let provider = tool.provider();
            if self.helpers.seen_finish.get(&provider).map(String::as_str) == Some(finished_at) {
                continue;
            }
            self.helpers
                .seen_finish
                .insert(provider.clone(), finished_at.to_string());
            if !announce {
                continue;
            }
            finished = true;
            if job["action"] == "install"
                && let Some(known) = super::data::PROVIDERS
                    .into_iter()
                    .find(|known| *known == provider)
            {
                installs.push((known, job["status"] == "complete"));
            }
            let name = helper_label(&provider);
            let action = job["action"].as_str().unwrap_or_default();
            if job["status"] == "complete" {
                if let Some(message) = tool.pending_switch_message() {
                    self.helper_toast(
                        "success",
                        &ghostex_i18n::tr_args("{name} is ready", &[("name", &name)]),
                        &message,
                        cx,
                    );
                    continue;
                }
                let description = if job["action"] == "uninstall" {
                    "Saved logins and shared conversations were kept.".to_string()
                } else if let Some(version) = tool.version() {
                    ghostex_i18n::tr_args(
                        "Version {version} is installed.",
                        &[("version", &version)],
                    )
                } else {
                    ghostex_i18n::tr_args("{name} is installed.", &[("name", &name)])
                };
                self.helper_toast("success", &done_words(action, &name), &description, cx);
            } else {
                self.helper_toast(
                    "error",
                    &failed_words(action, &name),
                    job["error"]
                        .as_str()
                        .unwrap_or("The command did not finish."),
                    cx,
                );
            }
        }
        self.helpers.tools = next;
        // Install & sign in opens the browser once its install ends (overview.rs), after reading
        // the accounts again; any other finished action just reads them again.
        let continues = installs
            .iter()
            .any(|(provider, _)| self.install_then_sign_in.contains(provider));
        for (provider, installed) in installs {
            self.continue_after_install(provider, installed, cx);
        }
        if finished && !continues {
            self.account_request(json!({ "operation": "list", "refresh": true }), None, cx);
        }
        self.sync_helper_poll(cx);
        cx.notify();
    }

    /// Polls while any action runs.
    fn sync_helper_poll(&mut self, cx: &mut Context<Self>) {
        let running = self
            .helpers
            .tools
            .iter()
            .any(|tool| tool.running_action().is_some());
        if !running {
            self.helpers.poll = None;
            return;
        }
        if self.helpers.poll.is_some() {
            return;
        }
        self.helpers.poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(RUNNING_POLL).await;
                if this
                    .update(cx, |page, cx| page.load_helper_tools(false, true, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// `load(fresh, announce)`: `helperStatus`.
    pub(crate) fn load_helper_tools(
        &mut self,
        fresh: bool,
        announce: bool,
        cx: &mut Context<Self>,
    ) {
        self.load_helper_tools_then(fresh, announce, None, cx);
    }

    /// Whether this computer's helpers were read before. Such a read's news (an install that ended)
    /// happened while the page watched, so it is announced and Install & sign in goes on; a first
    /// read's finished jobs are old.
    pub(super) fn helpers_were_read(&self) -> bool {
        !self.helpers.tools.is_empty()
    }

    /// The shown computer answers again: its helpers may have changed, or were never read. A read
    /// that fails is tried again on the next answer.
    pub(super) fn reload_missed_helpers(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.helpers.missed) {
            return;
        }
        self.load_helper_tools_then(
            false,
            self.helpers_were_read(),
            Some(Box::new(|page, tools, _cx| {
                page.helpers.missed |= tools.is_err();
            })),
            cx,
        );
    }

    /// [`Self::load_helper_tools`], then `then` with the answer. Neither happens when the page has
    /// moved to another computer meanwhile.
    pub(super) fn load_helper_tools_then(
        &mut self,
        fresh: bool,
        announce: bool,
        then: Option<
            Box<dyn FnOnce(&mut Self, Result<Vec<HelperTool>, String>, &mut Context<Self>)>,
        >,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let epoch = self.helpers.computer_epoch;
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "helperStatus", "fresh": fresh }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.helpers.computer_epoch != epoch {
                        return;
                    }
                    let tools = result.map(|state| parse_tools(&state));
                    if let Ok(tools) = &tools
                        && !tools.is_empty()
                    {
                        page.apply_helper_tools(tools.clone(), announce, cx);
                    }
                    if let Some(then) = then {
                        then(page, tools, cx);
                    }
                });
            },
            cx,
        );
    }

    /// `checkForUpdates(provider)`.
    pub(super) fn check_helper_updates(&mut self, provider: String, cx: &mut Context<Self>) {
        self.helpers.checking = true;
        cx.notify();
        self.load_helper_tools_then(
            true,
            false,
            Some(Box::new(move |page, result, cx| {
                page.helpers.checking = false;
                cx.notify();
                let name = helper_label(&provider);
                match result {
                    Ok(tools) => {
                        let Some(tool) = tools.into_iter().find(|tool| tool.provider() == provider)
                        else {
                            return;
                        };
                        match tool.update_available() {
                            Some(true) => page.helper_toast(
                                "info",
                                &ghostex_i18n::tr_args(
                                    "{name} update available",
                                    &[("name", &name)],
                                ),
                                &ghostex_i18n::tr_args(
                                    "Version {latest} is available; {version} is installed.",
                                    &[
                                        ("latest", &tool.latest_version().unwrap_or_default()),
                                        ("version", &tool.version().unwrap_or_default()),
                                    ],
                                ),
                                cx,
                            ),
                            Some(false) => page.helper_toast(
                                "success",
                                &ghostex_i18n::tr_args("{name} is up to date", &[("name", &name)]),
                                &ghostex_i18n::tr_args(
                                    "Version {version} is the latest release.",
                                    &[("version", &tool.version().unwrap_or_default())],
                                ),
                                cx,
                            ),
                            None => page.helper_toast(
                                "warning",
                                &ghostex_i18n::tr_args(
                                    "Couldn't check for {name} updates",
                                    &[("name", &name)],
                                ),
                                &tool
                                    .check_error()
                                    .unwrap_or_else(|| "Try again in a moment.".into()),
                                cx,
                            ),
                        }
                    }
                    Err(error) => page.helper_toast(
                        "error",
                        "Update check failed",
                        if error.is_empty() {
                            "Try again in a moment."
                        } else {
                            &error
                        },
                        cx,
                    ),
                }
            })),
            cx,
        );
    }

    /// `run(provider, action)`: `helperAction`.
    pub(crate) fn run_helper_action(
        &mut self,
        provider: String,
        action: &'static str,
        cx: &mut Context<Self>,
    ) {
        let this = cx.weak_entity();
        let epoch = self.helpers.computer_epoch;
        super::client::AccountsClient::call(
            &self.client.clone(),
            json!({ "operation": "helperAction", "provider": provider, "action": action }),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if page.helpers.computer_epoch != epoch {
                        return;
                    }
                    match result {
                        Ok(state) => {
                            let tools = parse_tools(&state);
                            if !tools.is_empty() {
                                page.apply_helper_tools(tools, true, cx);
                            }
                        }
                        Err(error) => {
                            page.helper_toast(
                                "error",
                                &failed_words(action, helper_label(&provider)),
                                if error.is_empty() {
                                    "The command could not start."
                                } else {
                                    &error
                                },
                                cx,
                            );
                        }
                    }
                });
            },
            cx,
        );
    }

    /// The provider's helper as last read. Until then, what the accounts' answer says: whether it
    /// is installed.
    pub(super) fn helper_tool(&self, provider: &str, cx: &gpui::App) -> Option<HelperTool> {
        if self.helpers_were_read() {
            let mut tools = self.helpers.tools.iter();
            return tools.find(|tool| tool.provider() == provider).cloned();
        }
        // Before the first answer it is likely there: its words are to come (views.rs).
        let installed = self.never_read(cx)
            || (self.client.read(cx).data.as_ref())?.helper(provider)?["installed"].as_bool()?;
        let actions = if installed { vec![] } else { vec!["install"] };
        Some(HelperTool {
            raw: json!({ "provider": provider, "installed": installed, "actions": actions }),
        })
    }

    /// `accountHelperOffersInstall`.
    pub(crate) fn helper_offers_install(&self, provider: &str) -> bool {
        self.helpers
            .tools
            .iter()
            .find(|tool| tool.provider() == provider)
            .is_some_and(HelperTool::offers_install)
    }

    /// `AccountHelperInstallButton` without its copy-command fallback (callers keep theirs):
    /// Install with gxserver's plan as the tooltip, or the running install. `None` when gxserver
    /// cannot install the helper.
    ///
    /// CDXC:ManagedTools 2026-09-29 DECISION:
    /// User: "when they click on something, we help them install it on windows/macos/linux automatically (show a button with a tooltip explaining how we'll install) but 1 click installs it for them as much as possible". A missing Claude Swap or Codex Swap is one Install button whose tooltip is gxserver's `installPlan`; the job runs on the computer the accounts belong to. Supersedes the copyable install command the Accounts page, the Add account flow and the connection guide showed, which stays only for a computer whose gxserver cannot install helpers yet.
    /// SEE-ALSO: server/src/accounts/helper_tools.rs (`install_plan`, `Work::UvInstall`); used by the helper row, the Add account flow (manager.rs) and the guide (guide.rs).
    pub(crate) fn render_helper_install_button(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        id_prefix: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let tool = self
            .helper_tool(provider, cx)
            .filter(HelperTool::offers_install)?;
        let name = helper_label(provider);
        let running = tool.running_action();
        let installing = running.as_deref() == Some("install");
        let unavailable = tool.unavailable_reason();
        let tooltip: SharedString = unavailable
            .clone()
            .or_else(|| tool.install_plan())
            .unwrap_or_else(|| tr_args("Install {name}", &[("name", name)]))
            .into();
        let button = settings_sized_button(
            p,
            SharedString::from(format!("{id_prefix}-{provider}-install")),
            if installing {
                tr_args("Installing {name}…", &[("name", name)])
            } else {
                tr_args("Install {name}", &[("name", name)])
            },
            Some(if installing {
                "modals/settings/loader-2.svg"
            } else {
                "modals/settings/download.svg"
            }),
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            installing || unavailable.is_some() || running.is_some(),
            Some(if installing {
                tr_args("Installing {name}…", &[("name", name)]).into()
            } else {
                unavailable
                    .map(SharedString::from)
                    .unwrap_or_else(|| tr_args("Installing {name}…", &[("name", name)]).into())
            }),
            move |page: &mut Self, _window, cx| {
                page.run_helper_action(provider.to_string(), "install", cx)
            },
            cx,
        );
        Some(
            div()
                .id(SharedString::from(format!(
                    "{id_prefix}-{provider}-install-tip"
                )))
                .flex_shrink_0()
                .tooltip(tooltip_text(tooltip))
                .child(button)
                .into_any_element(),
        )
    }

    /// The missing helper of `provider` and how many saved accounts (paused ones aside) wait for
    /// it, while the Accounts section shows its setup row.
    pub(crate) fn helper_setup_needed(
        &self,
        provider: &str,
        cx: &gpui::App,
    ) -> Option<(HelperTool, usize)> {
        let tool = self
            .helper_tool(provider, cx)
            .filter(HelperTool::offers_install)?;
        let waiting = self
            .client
            .read(cx)
            .data
            .as_ref()?
            .registered(provider)
            .iter()
            .filter(|account| !account.user_disabled())
            .count();
        (waiting > 0).then_some((tool, waiting))
    }

    /// This computer's name, or the remote machine the page shows.
    pub(crate) fn helper_place(&self, cx: &gpui::App) -> String {
        self.shown_machine_name(cx)
            .unwrap_or_else(crate::host_name::local_computer_name)
    }

    /// `here` on this computer; on another one the page shows, `there` with its name, since "here"
    /// would read as the computer the user sits at. Both are whole sentences: they are translated.
    pub(crate) fn here_or_there(
        &self,
        here: &str,
        there: impl FnOnce(&str) -> String,
        cx: &gpui::App,
    ) -> String {
        match self.shown_machine_name(cx) {
            Some(name) => there(&name),
            None => here.to_string(),
        }
    }

    /// What an account's sign-in box (and a sign-in that failed) says while its helper is
    /// missing: it names the setup row, never a Settings page, and follows that row's state.
    pub(crate) fn helper_missing_sentence(&self, provider: &str, cx: &gpui::App) -> Option<String> {
        let (tool, _) = self.helper_setup_needed(provider, cx)?;
        let place = self.helper_place(cx);
        let named = [
            ("helper", helper_label(provider)),
            ("computer", place.as_str()),
        ];
        Some(if tool.running_action().is_some() {
            tr_args(
                "{helper} is installing on {computer}. You can sign in here when it finishes.",
                &named,
            )
        } else if tool.failed_install().is_some() {
            tr_args(
                "{helper} didn't install on {computer}. Try again in the {helper} row at the top.",
                &named,
            )
        } else {
            tr_args(
                "Signing in here needs {helper}, which isn't on {computer} yet. Install it with the button in the {helper} row at the top.",
                &named,
            )
        })
    }

    /// The Accounts section's first rows: one per missing Claude Swap or Codex Swap that saved
    /// accounts wait for, `top` as in `render_accounts_section`.
    ///
    /// CDXC:AgentProviders 2026-11-17 DECISION:
    /// User, of a synced Claude account's sign-in failing with "Install Claude Swap in Settings > Accounts first." while on that page, Install only in the ⋯ menu: "how do u expect people to find this install button????? and why does this warning/error refer to the same page i'm already in". They picked a setup row at the top of Accounts (Q3724 C) that says the helper is missing, how many accounts wait for it and what it is (that sentence is the consent, Q3725 A), installs in place and shows the install running; a failed install says why in plain words with Try again and Copy details (Q3726), or the fix Ghostex can run itself (curl and certificates for Codex Swap's installer). "We need exact same ux for codex swap also". The row owns Install on the page: the account's box, its failed sign-in, Add account and the account list name the row instead of a Settings page.
    /// SEE-ALSO: `needsSystemTools` in server/src/accounts/helper_tools.rs `tool_view`; editor.rs, connect.rs, list.rs and manager.rs read `helper_setup_needed`.
    pub(super) fn render_helper_setup_rows(
        &mut self,
        p: &SettingsPalette,
        top: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for provider in super::data::PROVIDERS {
            if self.settled.on_top(Notice::Setup(provider)) != top {
                continue;
            }
            if let Some((tool, waiting)) = self.helper_setup_needed(provider, cx) {
                rows.push(self.render_helper_setup_row(p, provider, &tool, waiting, cx));
            }
        }
        rows
    }

    pub(super) fn render_helper_setup_row(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        tool: &HelperTool,
        waiting: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = helper_label(provider);
        let label = provider_label(provider);
        let remote = self.shown_machine_name(cx).is_some();
        let place = self.helper_place(cx);
        let count = waiting.to_string();
        let named = [
            ("helper", name),
            ("agent", label),
            ("computer", place.as_str()),
            ("count", count.as_str()),
        ];
        // Who waits for it, then what it takes: two whole sentences.
        let needs_it = |then: String| {
            let who = if waiting == 1 {
                tr_args("1 {agent} account needs it on {computer}.", &named)
            } else {
                tr_args("{count} {agent} accounts need it on {computer}.", &named)
            };
            format!("{who} {then}")
        };
        let missing = tr_args("{helper} isn't on {computer}", &named);
        let button = |id: &str,
                      text: &'static str,
                      primary: bool,
                      disabled: Option<String>,
                      press: Box<dyn Fn(&mut Self, &mut Context<Self>)>,
                      cx: &mut Context<Self>| {
            settings_sized_button(
                p,
                SharedString::from(format!("helper-{provider}-setup-{id}")),
                text,
                None,
                None,
                if primary {
                    SizedButtonVariant::Primary
                } else {
                    SizedButtonVariant::Outline
                },
                SizedButtonSize::Sm,
                disabled.is_some(),
                disabled.map(SharedString::from),
                move |page: &mut Self, _window, cx| press(page, cx),
                cx,
            )
        };
        let check_again = |cx: &mut Context<Self>| {
            button(
                "check",
                "Check again",
                false,
                None,
                Box::new(|page, cx| page.load_helper_tools(true, false, cx)),
                cx,
            )
        };
        let (icon, title, detail, controls) = if tool.running_action().is_some() {
            (
                settings_icon("modals/settings/loader-2.svg", 18.0, p.muted).into_any_element(),
                running_words("install", name),
                tr_args(
                    "About a minute. Your {agent} accounts can sign in on {computer} when it finishes.",
                    &named,
                ),
                Vec::new(),
            )
        } else if tool.needs_system_tools() {
            let mut controls = Vec::new();
            let detail = if remote {
                needs_it(tr_args(
                    "Its installer needs curl and security certificates first: install them from a terminal on {computer}, then check again.",
                    &named,
                ))
            } else {
                controls.push(button(
                    "system-tools",
                    "Install curl and certificates",
                    true,
                    None,
                    Box::new(|page, cx| {
                        post_store_message(
                            &page.store,
                            json!({ "type": "runManagedToolTerminalCommand", "toolId": "systemTools" }),
                            cx,
                        )
                    }),
                    cx,
                ));
                needs_it(tr_args(
                    "Its installer needs curl and security certificates first; Ghostex installs them in a terminal, where your password is asked.",
                    &named,
                ))
            };
            controls.push(check_again(cx));
            (account_logo(p, provider, 20.0), missing, detail, controls)
        } else if let Some((error, output)) = tool.failed_install() {
            let details = format!("{error}\n\n{output}").trim().to_string();
            let blocked = tool.unavailable_reason().or_else(|| {
                (!tool.can("install"))
                    .then(|| tr_args("{name} can't be installed here.", &[("name", name)]))
            });
            let controls = vec![
                button(
                    "retry",
                    "Try again",
                    true,
                    blocked,
                    Box::new(move |page, cx| {
                        page.run_helper_action(provider.to_string(), "install", cx)
                    }),
                    cx,
                ),
                button(
                    "copy",
                    "Copy details",
                    false,
                    None,
                    Box::new(move |page, cx| {
                        store_copy_to_clipboard(&page.store, details.clone(), cx)
                    }),
                    cx,
                ),
            ];
            (
                account_logo(p, provider, 20.0),
                tr_args("Couldn't install {name}", &[("name", name)]),
                tr(plain_install_failure(&format!("{error} {output}"))).to_string(),
                controls,
            )
        } else if let Some(reason) = tool.unavailable_reason() {
            (
                account_logo(p, provider, 20.0),
                missing,
                needs_it(ghostex_i18n::tr_sent(&reason)),
                Vec::new(),
            )
        } else {
            (
                account_logo(p, provider, 20.0),
                missing,
                needs_it(tr_args(
                    "It's a free helper that keeps several {agent} logins apart, and installing takes about a minute.",
                    &named,
                )),
                self.render_helper_install_button(p, provider, "setup-row", cx)
                    .into_iter()
                    .collect(),
            )
        };
        div()
            .id(SharedString::from(format!("helper-{provider}-setup-row")))
            .w_full()
            .child(settings_list_item_wrapped_with_icon(
                p,
                icon,
                title,
                div().child(detail).into_any_element(),
                (!controls.is_empty()).then(|| {
                    h_flex()
                        .items_center()
                        .gap(px(8.0))
                        .children(controls)
                        .into_any_element()
                }),
            ))
            .into_any_element()
    }

    /// While Claude Swap or Codex Swap works, its status line, and the Uninstall confirmation.
    pub(crate) fn render_helper_footer(
        &mut self,
        p: &SettingsPalette,
        provider: &'static str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(tool) = self
            .helpers
            .tools
            .iter()
            .find(|tool| tool.provider() == provider)
            .cloned()
        else {
            return Vec::new();
        };
        let running = tool.running_action();
        let name = helper_label(provider);
        let provider_name = if provider == "claude" {
            "Claude"
        } else {
            "Codex"
        };
        if tool.offers_install() && running.is_none() {
            // Installing is in the setup row, on its own page and in Add account.
            return Vec::new();
        }
        if !tool.installed() && self.helper_setup_needed(provider, cx).is_some() {
            // The setup row at the top shows the running install.
            return Vec::new();
        }
        if !tool.installed() && running.is_none() {
            return Vec::new();
        }
        // A switch that waits for running sessions offers no action: each would replace files they use.
        if let (Some(message), None) = (tool.pending_switch_message(), &running) {
            return vec![footer_line(
                p,
                provider,
                ListItemStatus::Warning,
                message,
                Vec::new(),
            )];
        }
        let mut rows = Vec::new();
        if let Some(action) = &running {
            rows.push(footer_line(
                p,
                provider,
                ListItemStatus::Warning,
                running_words(action, name),
                Vec::new(),
            ));
        }
        if self.helpers.confirm_uninstall.as_deref() == Some(provider) && running.is_none() {
            let cancel = settings_sized_button(
                p,
                SharedString::from(format!("helper-{provider}-uninstall-cancel")),
                "Cancel",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| {
                    page.helpers.confirm_uninstall = None;
                    cx.notify();
                },
                cx,
            );
            let confirm = settings_sized_button(
                p,
                SharedString::from(format!("helper-{provider}-uninstall-confirm")),
                "Uninstall",
                None,
                None,
                SizedButtonVariant::Destructive,
                SizedButtonSize::Sm,
                false,
                None,
                move |page: &mut Self, _window, cx| {
                    page.helpers.confirm_uninstall = None;
                    page.run_helper_action(provider.to_string(), "uninstall", cx);
                },
                cx,
            );
            rows.push(
                div()
                    .w_full()
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.raised))
                    .child(settings_list_item(
                        p,
                        Some(ListItemStatus::Warning),
                        None,
                        super::super::machine_picker::question_naming(
                            &ghostex_i18n::tr_args("Uninstall {name}?", &[("name", &name)]),
                            "from",
                            super::super::machine_picker::changed_computer(self.store.read(cx))
                                .as_deref(),
                        ),
                        Some(
                            div()
                                .whitespace_normal()
                                .child(ghostex_i18n::tr_args("Saved logins and shared conversations stay. Ghostex can't add, reconnect or switch {agent} accounts until you install it again.", &[("agent", &provider_name)]))
                                .into_any_element(),
                        ),
                        Some(
                            h_flex()
                                .items_center()
                                .gap(px(8.0))
                                .child(cancel)
                                .child(confirm)
                                .into_any_element(),
                        ),
                    ))
                    .into_any_element(),
            );
        }
        rows
    }
}

/// A failed install's cause in plain words; its raw text stays behind Copy details.
fn plain_install_failure(raw: &str) -> &'static str {
    let raw = raw.to_ascii_lowercase();
    let unreachable = [
        "timed out",
        "timeout",
        "could not resolve",
        "couldn't resolve",
        "failed to fetch",
        "connection",
        "network",
        "unreachable",
    ];
    if unreachable.iter().any(|word| raw.contains(word)) {
        "This computer couldn't reach the download. Check your connection, then try again."
    } else if raw.contains("permission denied") || raw.contains("access is denied") {
        "This computer didn't allow the install. Try again, or copy the details to ask for help."
    } else {
        "The install didn't finish. Try again, or copy the details to ask for help."
    }
}

/// One helper's quiet line: status dot, text, and its buttons.
fn footer_line(
    p: &SettingsPalette,
    provider: &str,
    status: ListItemStatus,
    text: String,
    buttons: Vec<AnyElement>,
) -> AnyElement {
    h_flex()
        .id(SharedString::from(format!("helper-{provider}-line")))
        .w_full()
        .min_h(px(32.0))
        .px(px(4.0))
        .gap(px(8.0))
        .items_center()
        .child(
            div()
                .flex_shrink_0()
                .size(px(6.0))
                .rounded_full()
                .bg(hsla(status.dot_color(p))),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.5))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(text)),
        )
        .children(buttons)
        .into_any_element()
}

fn parse_tools(state: &Value) -> Vec<HelperTool> {
    state["helperTools"]
        .as_array()
        .map(|tools| {
            tools
                .iter()
                .map(|raw| HelperTool { raw: raw.clone() })
                .collect()
        })
        .unwrap_or_default()
}
