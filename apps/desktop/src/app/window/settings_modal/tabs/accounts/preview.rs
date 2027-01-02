//! The preview binary's states (bin/native_modal_demo/settings_f1.rs): the pane, flow or menu each
//! named state opens, with the sign-in jobs gxserver would report.
use super::connect::FlowState;
use super::editor::EditorDraft;
use super::overview::AccountsView;
use super::{AccountsTab, Pane};
use gpui::{Context, Window};
use serde_json::{Value, json};

/// A sign-in job as `setupStatus` reports it.
fn job(provider: &str, email: &str, status: &str, extra: Value) -> Value {
    let mut job = json!({
        "id": format!("preview-{provider}-{status}"),
        "provider": provider,
        "email": email,
        "status": status,
        "url": "https://claude.ai/oauth/authorize",
        "output": "Opening the sign-in page in your browser…\nPaste code here if prompted >",
        "acknowledged": false,
        "createdAt": 1,
    });
    if let (Some(job), Some(extra)) = (job.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            job.insert(key.clone(), value.clone());
        }
    }
    job
}

impl AccountsTab {
    /// The account's pane draft, as its first render would make it, changed by `apply`.
    fn preview_draft(
        &mut self,
        id: &str,
        apply: impl FnOnce(&mut EditorDraft),
        cx: &mut Context<Self>,
    ) {
        let Some(account) = self.client.read(cx).data.as_ref().and_then(|data| {
            data.accounts()
                .into_iter()
                .find(|account| account.id() == id)
        }) else {
            return;
        };
        let mut draft = EditorDraft::new(&account);
        apply(&mut draft);
        self.editors.insert(id.to_string(), draft);
    }

    pub(crate) fn apply_preview_pane(
        &mut self,
        state: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let flow = |email: &str, job: Option<Value>, terminal: bool| {
            let mut flow = FlowState::new(email.to_string(), true, job);
            flow.terminal = terminal;
            flow
        };
        match state {
            "accounts-editor" | "accounts-fable-reset" => {
                self.pane = Some(Pane::Account("claude-1".into()))
            }
            "accounts-editor-personal" => self.pane = Some(Pane::Account("claude-2".into())),
            // Keep its chats apart was pressed while chats run on the account.
            "accounts-apart-waits" => {
                self.pane = Some(Pane::Account("claude-1".into()));
                self.preview_draft("claude-1", |draft| draft.apart_waits = Some((true, 2)), cx);
            }
            // GitHub #1656: the Fable-only reset's "Use one Fable reset for Work?".
            "accounts-fable-reset-confirm" => {
                self.pane = Some(Pane::Account("claude-1".into()));
                self.preview_draft(
                    "claude-1",
                    |draft| {
                        draft.resets_open = true;
                        draft.confirm_reset = Some("grant_fable#1".into());
                    },
                    cx,
                );
            }
            state
                if state.starts_with("accounts-token") && state != "accounts-token-cover-list" =>
            {
                // Its rows are on their own page; `accounts-token-row` is the account's line to it.
                self.pane = Some(if state == "accounts-token-row" {
                    Pane::SignIns("claude-1".into())
                } else {
                    Pane::Token("claude-1".into())
                });
                match state {
                    "accounts-token-ending" => self.preview_token_ending("claude-1"),
                    "accounts-token-paste" => {
                        self.preview_token_paste("claude-1", None, window, cx)
                    }
                    "accounts-token-paste-refused" => self.preview_token_paste(
                        "claude-1",
                        Some("Claude didn't accept this token. Check that you copied all of it, or make a new one."),
                        window,
                        cx,
                    ),
                    _ => {}
                }
            }
            "accounts-antigravity" | "accounts-antigravity-signed-out" => {
                self.pane = Some(Pane::Account("antigravity-1".into()))
            }
            // The entry's code box: waiting for the code, checking it, a Switch waiting, and a
            // Switch that agy ended at once without a page.
            "accounts-antigravity-signed-out-waiting"
            | "accounts-antigravity-signed-out-checking"
            | "accounts-antigravity-switching"
            | "accounts-antigravity-kept" => {
                self.pane = Some(Pane::Account("antigravity-1".into()));
                let switch = matches!(
                    state,
                    "accounts-antigravity-switching" | "accounts-antigravity-kept"
                );
                let answer = json!({
                    "state": match state {
                        "accounts-antigravity-signed-out-checking" => "checking",
                        "accounts-antigravity-kept" => "failed",
                        _ => "waiting",
                    },
                    "signInId": "preview-sign-in",
                    "url": "https://accounts.google.com/o/oauth2/auth?client_id=preview",
                    "startedFrom": "settings",
                    "switching": switch,
                    "keptAccount": state == "accounts-antigravity-kept",
                });
                let failed = (state == "accounts-antigravity-kept").then_some(
                    "Antigravity kept the same account and showed no sign-in page. To use another account, sign out in Antigravity first.",
                );
                self.antigravity_sign_in =
                    Some(super::antigravity_sign_in::AntigravityFlow::preview(
                        "antigravity-1",
                        switch,
                        answer,
                        failed,
                    ));
            }
            "accounts-bot-login" | "accounts-bot-login-remove" => {
                self.pane = Some(Pane::GrokLogin("work".into()));
                self.grok_login_remove = state == "accounts-bot-login-remove";
            }
            "accounts-several-grok-add" => self.pane = Some(Pane::Add("grok")),
            "accounts-several-grok-account" => self.pane = Some(Pane::Account("grok_2".into())),
            "accounts-several-grok-rules" => {
                self.view = AccountsView::Rules;
                self.rules_provider = "grok";
            }
            "accounts-hubs" => self.pane = Some(Pane::Hub("hub-preview".into())),
            "accounts-hub-add-account" => {
                self.pane = Some(Pane::Hub("hub-preview".into()));
                self.cliproxy_card_collapsed = true;
                self.hub_drafts.insert(
                    "hub-preview".into(),
                    super::hubs::HubDraft {
                        url: "http://127.0.0.1:8317".into(),
                        label: "Home hub".into(),
                        pick_add_account: true,
                        ..Default::default()
                    },
                );
            }
            "accounts-hub-oauth" => {
                self.pane = Some(Pane::Hub("hub-preview".into()));
                self.cliproxy_card_collapsed = true;
                self.hub_oauth = Some(super::hubs::HubOAuthFlow {
                    id: 1,
                    hub_id: "hub-preview".into(),
                    provider: "claude",
                    url: "https://claude.ai/oauth/authorize?client_id=cliproxy&state=preview-state"
                        .into(),
                    state: "preview-state".into(),
                    is_local: true,
                    status: "waiting".into(),
                    error: None,
                    input: String::new(),
                    submitting: false,
                    poll: None,
                });
            }
            "accounts-cliproxy-guide" => self.open_cliproxy_guide(window, cx),
            "accounts-hub-account" => self.pane = Some(Pane::HubAccount("hub-preview:a1".into())),
            "accounts-hub-add" => self.pane = Some(Pane::AddHub),
            // The Hubs page with no hub yet: the CLIProxyAPI card folded, or open.
            "accounts-cliproxy-setup" => self.view = AccountsView::Hubs,
            "accounts-cliproxy-setup-open" => {
                self.view = AccountsView::Hubs;
                self.cliproxy_card_collapsed = false;
            }
            // Set up a hub's wizard: step 1 with each answer picked, then each step 2.
            // Sign in to Claude once a year: the card, then the wizard's screens. What they say
            // comes from the preview's gxserver answer (native_modal_demo/settings_year.rs).
            state if state.starts_with("accounts-year") => {
                use super::year_state::Step;
                let step = match state {
                    "accounts-year-offer"
                    | "accounts-year-on"
                    | "accounts-year-ends"
                    | "accounts-year-paused" => None,
                    "accounts-year-added" => {
                        self.pane = Some(Pane::Added("claude-1".into()));
                        None
                    }
                    "accounts-year-choose" | "accounts-year-choose-one" => Some(Step::Choose),
                    "accounts-year-back" => Some(Step::GoBack),
                    "accounts-year-lost" | "accounts-year-lost-checked" => Some(Step::Lost),
                    state if state.starts_with("accounts-year-done") => Some(Step::Done),
                    _ => Some(Step::Approve),
                };
                if let Some(step) = step {
                    self.year.show(step);
                    self.pane = Some(Pane::YearSignIn);
                    if state == "accounts-year-done-open" {
                        self.year.open = Some("claude-1".into());
                    }
                    if state == "accounts-year-lost-checked" {
                        self.year.lost = Some("macbook".into());
                        self.year.taken_out.insert("macbook".into());
                    }
                }
            }
            "accounts-hub-wizard" => self.pane = Some(Pane::HubWizard),
            "accounts-hub-wizard-have" => {
                self.pane = Some(Pane::HubWizard);
                self.hub_wizard_have = true;
            }
            "accounts-hub-wizard-create-step" => {
                self.pane = Some(Pane::SetUpHub);
                self.hub_wizard_step_two = true;
            }
            "accounts-hub-wizard-have-step" => {
                self.pane = Some(Pane::AddHub);
                self.hub_wizard_step_two = true;
            }
            "accounts-hub-setup" | "accounts-hub-setup-running" | "accounts-hub-setup-done" => {
                self.preview_hub_setup(&state, cx);
                self.pane = Some(Pane::SetUpHub);
            }
            state if state.starts_with("accounts-line") => {
                self.pane = Some(Pane::Account("claude-1".into()))
            }
            "accounts-sign-ins" => self.pane = Some(Pane::SignIns("claude-1".into())),
            "accounts-resets" => {
                self.pane = Some(Pane::Account("claude-1".into()));
                self.preview_draft("claude-1", |draft| draft.resets_open = true, cx);
            }
            "accounts-editor-actions" | "accounts-advanced" => {
                self.pane = Some(Pane::SignIns("claude-1".into()));
                self.preview_draft("claude-1", |draft| draft.advanced = true, cx);
            }
            "accounts-defaults" | "accounts-rules" => self.pane = Some(Pane::Rules("claude")),
            "accounts-add" => self.pane = Some(Pane::Add("claude")),
            "accounts-add-codex" => self.pane = Some(Pane::Add("codex")),
            // Add account's wizard: step 1, each agent's step 2, and the receipt.
            "accounts-add-pick" | "accounts-add-wizard" => self.pane = Some(Pane::AddWizard),
            "accounts-added" | "accounts-add-wizard-done" => {
                self.pane = Some(Pane::Added("claude-1".into()))
            }
            "accounts-antigravity-added" => self.pane = Some(Pane::Added("antigravity-1".into())),
            "accounts-add-wizard-codex" => {
                self.pane = Some(Pane::Add("codex"));
                self.add_wizard_step_two = true;
                self.flows.insert(
                    "setup:codex:new".into(),
                    flow(
                        "",
                        Some(job(
                            "codex",
                            "",
                            "signingIn",
                            json!({ "email": null, "url": "https://auth.openai.com/oauth/authorize", "output": "Opening the sign-in page in your browser…" }),
                        )),
                        false,
                    ),
                );
            }
            "accounts-add-wizard-grok-signin"
            | "accounts-add-wizard-copilot-code"
            | "accounts-add-wizard-copilot-usage"
            | "accounts-add-wizard-antigravity"
            | "accounts-add-antigravity"
            | "accounts-add-antigravity-unavailable"
            | "accounts-add-grok" => self.preview_cli_login(state),
            "accounts-privacy" => self.view = AccountsView::Privacy,
            "accounts-tools" => self.view = AccountsView::Tools,
            "accounts-hubs-view" => self.view = AccountsView::Hubs,
            "accounts-grok" | "accounts-grok-signed-out" => {
                self.pane = Some(Pane::Account("grok-1".into()))
            }
            "accounts-guide" => self.open_guide("claude".into(), window, cx),
            "accounts-uninstall" => {
                self.view = AccountsView::Tools;
                self.helpers.confirm_uninstall = Some("claude".into());
            }
            "accounts-needs-sign-in" => self.pane = Some(Pane::Account("codex-1".into())),
            "accounts-disabled" => self.pane = Some(Pane::Account("claude-5".into())),
            "accounts-reconnect" => {
                self.pane = Some(Pane::Account("codex-1".into()));
                self.flows.insert(
                    "reconnect:codex-1".into(),
                    flow(
                        "team@example.com",
                        Some(job(
                            "codex",
                            "team@example.com",
                            "signingIn",
                            json!({ "output": "Opening the sign-in page in your browser…" }),
                        )),
                        false,
                    ),
                );
            }
            "accounts-code" => {
                self.pane = Some(Pane::Account("claude-1".into()));
                self.flows.insert(
                    "reconnect:claude-1".into(),
                    flow(
                        "mohamad.work@example.com",
                        Some(job(
                            "claude",
                            "mohamad.work@example.com",
                            "signingIn",
                            json!({}),
                        )),
                        true,
                    ),
                );
            }
            "accounts-connected" => {
                self.pane = Some(Pane::Account("claude-1".into()));
                self.flows.insert(
                    "reconnect:claude-1".into(),
                    flow(
                        "mohamad.work@example.com",
                        Some(job(
                            "claude",
                            "mohamad.work@example.com",
                            "complete",
                            json!({ "accountId": "claude-1", "output": "", "url": null }),
                        )),
                        false,
                    ),
                );
                self.connected = Some(("claude-1".into(), gpui::Task::ready(())));
            }
            "accounts-wrong" => {
                self.pane = Some(Pane::Account("codex-1".into()));
                self.flows.insert(
                    "reconnect:codex-1".into(),
                    flow(
                        "team@example.com",
                        Some(job(
                            "codex",
                            "team@example.com",
                            "failed",
                            json!({ "error": "The browser signed in to a different account.", "wrongAccount": { "signedIn": "other@example.com" } }),
                        )),
                        false,
                    ),
                );
            }
            "accounts-blockers" => {
                self.pane = Some(Pane::Account("codex-1".into()));
                self.flows.insert(
                    "reconnect:codex-1".into(),
                    flow(
                        "team@example.com",
                        Some(job(
                            "codex",
                            "team@example.com",
                            "failed",
                            json!({
                                "error": "Codex is still running and has to stop before this login can finish.",
                                "blockers": { "sessions": [
                                    { "projectId": "p", "sessionId": "s1", "title": "Fix the login check" },
                                    { "projectId": "p", "sessionId": "s2", "title": "Write release notes" }
                                ], "others": 0 }
                            }),
                        )),
                        false,
                    ),
                );
            }
            "accounts-add-waiting" => {
                self.pane = Some(Pane::Add("claude"));
                self.flows.insert(
                    "setup:claude:new".into(),
                    flow(
                        "",
                        Some(job(
                            "claude",
                            "",
                            "signingIn",
                            json!({ "email": null, "output": "Opening the sign-in page in your browser…" }),
                        )),
                        false,
                    ),
                );
            }
            "accounts-remove" => {
                self.pane = Some(Pane::SignIns("claude-1".into()));
                self.preview_draft("claude-1", |draft| draft.remove = true, cx);
            }
            _ => {}
        }
    }

    /// Add account's second step of an agent that keeps one account per computer, as gxserver's
    /// `cliLogin` would report it: Grok Build waiting in the browser, Copilot's GitHub code (then
    /// its usage code), Antigravity's code box, and an Antigravity or Grok Build already signed in.
    fn preview_cli_login(&mut self, state: &str) {
        let (provider, view, started): (&'static str, Value, bool) = match state {
            "accounts-add-wizard-grok-signin" => (
                "grok",
                json!({
                    "provider": "grok", "cli": "grok", "installed": true, "signedIn": false,
                    "signingIn": true, "kind": "browser", "startedFrom": "settings",
                    "url": "https://accounts.x.ai/oauth2/auth?client_id=preview",
                }),
                true,
            ),
            "accounts-add-wizard-copilot-code" => (
                "copilot",
                json!({
                    "provider": "copilot", "cli": "copilot", "installed": true, "signedIn": false,
                    "signingIn": true, "kind": "deviceCode", "startedFrom": "settings",
                    "url": "https://github.com/login/device", "userCode": "8F3A-21CD",
                }),
                true,
            ),
            "accounts-add-wizard-copilot-usage" => (
                "copilot",
                json!({
                    "provider": "copilot", "cli": "copilot", "installed": true, "signedIn": true,
                    "who": "octocat", "signingIn": false,
                }),
                true,
            ),
            "accounts-add-wizard-antigravity" => (
                "antigravity",
                json!({
                    "provider": "antigravity", "cli": "agy", "installed": true, "signedIn": false,
                    "signingIn": true, "kind": "code", "takesCode": true,
                    "signInId": "preview-sign-in", "startedFrom": "settings",
                    "url": "https://accounts.google.com/o/oauth2/auth?client_id=preview",
                }),
                true,
            ),
            "accounts-add-antigravity" | "accounts-add-antigravity-unavailable" => (
                "antigravity",
                json!({
                    "provider": "antigravity", "cli": "agy", "installed": true, "signedIn": true,
                    "signingIn": false,
                }),
                false,
            ),
            _ => (
                "grok",
                json!({
                    "provider": "grok", "cli": "grok", "installed": true, "signedIn": true,
                    "who": "dev@example.com", "signingIn": false,
                }),
                false,
            ),
        };
        self.pane = Some(Pane::AddUsage(provider));
        self.add_wizard_step_two = true;
        self.cli_login = Some(super::add_wizard::CliLoginStep::preview(
            provider, view, started,
        ));
        if provider == "antigravity" && !started {
            let job = if state == "accounts-add-antigravity-unavailable" {
                json!({"status": "failed", "error": "Ghostex couldn't read Antigravity usage. Try again in a moment."})
            } else {
                json!({"status": "saving"})
            };
            self.usage_sign_in = Some(super::usage_flow::UsageSignIn::preview(provider, job));
        } else if state == "accounts-add-wizard-copilot-usage" {
            self.usage_sign_in = Some(super::usage_flow::UsageSignIn::preview(
                "copilot",
                json!({
                    "id": "preview-copilot-usage", "provider": "copilot", "status": "waiting",
                    "url": "https://github.com/login/device", "userCode": "D41B-77EF",
                }),
            ));
        }
    }
}
