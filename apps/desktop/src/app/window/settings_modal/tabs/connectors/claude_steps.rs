//! The Claude logins helper (decision 5, server/src/connectors/claude_logins/): getting a service
//! onto every saved Claude login that lacks it. "Add on claude.ai" walks the logins one after
//! another: each step opens claude.ai's connector page in that login's own Browser profile, and
//! Check asks gxserver whether the service landed before the next login's page opens. For a
//! service with its own MCP server, a step can instead add that server to the login and open a
//! pop-up Claude chat on it that signs it in ("Sign in with a Claude chat").
//!
//! The steps live outside the page: opening claude.ai steps Settings aside (its window closes, app
//! claude_cloud_sign_in_return.rs), and Back to Settings opens a new page, which takes the steps up
//! again and checks the login it left at.
//! SEE-ALSO: map.rs (where the Map and Services offer it), apps/desktop/src/app/connectors_sign_in_chat.rs.
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, settings_button, settings_list_item_wrapped_with_status,
    settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{post_store_message, store_gxserver_rpc};
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::widgets::{detail, note_row};
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, px,
};
use gpui_component::h_flex;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::time::Duration;

/// A check starts the login's Claude for a moment (up to 45 seconds on gxserver's side).
const CHECK_TIMEOUT: Duration = Duration::from_secs(70);
const ADD_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone)]
struct Login {
    id: String,
    label: String,
    email: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    /// claude.ai's connector page in the login's Browser profile.
    Browser,
    /// The pop-up Claude chat that signs in the server Ghostex added.
    Chat,
}

#[derive(Clone)]
struct Steps {
    service: String,
    name: String,
    /// The service's own MCP server, which a step can add to the login instead.
    server: Option<String>,
    logins: Vec<Login>,
    index: usize,
    way: Way,
    landed: Vec<String>,
    skipped: Vec<String>,
    /// A check or an add is out.
    busy: bool,
    /// What the last check found, or what to do now.
    line: Option<String>,
    /// Settings stepped aside for claude.ai: the next page checks this step when it opens.
    check_on_return: bool,
}

thread_local! {
    static STEPS: RefCell<Option<Steps>> = const { RefCell::new(None) };
}

fn with_steps<T>(change: impl FnOnce(&mut Option<Steps>) -> T) -> T {
    STEPS.with(|steps| change(&mut steps.borrow_mut()))
}

impl ConnectorsTab {
    /// A new page takes up steps that were waiting for Back to Settings.
    pub(super) fn resume_claude_steps(&mut self, cx: &mut Context<Self>) {
        let due = with_steps(|steps| {
            steps
                .as_mut()
                .filter(|steps| steps.check_on_return && !steps.busy)
                .map(|steps| steps.check_on_return = false)
                .is_some()
        });
        if due {
            self.check_claude_step(cx);
        }
    }

    /// "Add on claude.ai": the steps for the saved Claude logins `row` names as missing.
    fn start_claude_steps(&mut self, row: &Value, agents: &[Value], cx: &mut Context<Self>) {
        let missing: Vec<String> = list(row, "claudeMissing")
            .iter()
            .filter_map(|id| id.as_str().map(str::to_string))
            .collect();
        let logins: Vec<Login> = agents
            .iter()
            .filter(|agent| flag(agent, "savedLogin") && missing.contains(&text(agent, "id")))
            .map(|agent| Login {
                id: text(agent, "id"),
                label: text(agent, "label"),
                email: text(agent, "detail"),
            })
            .collect();
        if logins.is_empty() {
            return;
        }
        let server = row
            .get("ownServer")
            .and_then(Value::as_str)
            .map(str::to_string);
        with_steps(|steps| {
            *steps = Some(Steps {
                service: text(row, "service"),
                name: text(row, "name"),
                server,
                logins,
                index: 0,
                way: Way::Browser,
                landed: Vec::new(),
                skipped: Vec::new(),
                busy: false,
                line: None,
                check_on_return: false,
            })
        });
        self.open_claude_step(cx);
    }

    /// Opens claude.ai's connector page for the current login, in its own Browser profile.
    fn open_claude_step(&mut self, cx: &mut Context<Self>) {
        let Some(login) = with_steps(|steps| {
            let steps = steps.as_mut()?;
            let login = steps.logins.get(steps.index)?.clone();
            steps.way = Way::Browser;
            steps.check_on_return = true;
            steps.line = Some(format!(
                "Connect {} on claude.ai in the page that opened for {}, then come back to Settings.",
                steps.name, login.label
            ));
            Some(login)
        }) else {
            return;
        };
        post_store_message(
            &self.store,
            json!({
                "type": "openClaudeAccountConnectors",
                "accountId": login.id,
                "name": login.label,
                "email": login.email,
                "returnTab": "connectors",
            }),
            cx,
        );
        cx.notify();
    }

    /// Check: did the service land on the current login? Landed moves on to the next login.
    fn check_claude_step(&mut self, cx: &mut Context<Self>) {
        let Some((account, service)) = with_steps(|steps| {
            let steps = steps.as_mut()?;
            let login = steps.logins.get(steps.index)?;
            steps.busy = true;
            steps.line = Some(format!("Checking {}…", login.label));
            Some((login.id.clone(), steps.service.clone()))
        }) else {
            return;
        };
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/checkClaudeLoginConnectors",
            json!({ "accountId": account, "service": service }),
            CHECK_TIMEOUT,
            move |result, cx| {
                let landed = with_steps(|steps| {
                    let steps = steps.as_mut()?;
                    steps.busy = false;
                    let login = steps.logins.get(steps.index)?.clone();
                    match result {
                        Ok(answer) if answer.get("landed") == Some(&Value::Bool(true)) => {
                            steps.landed.push(login.label);
                            steps.index += 1;
                            steps.line = None;
                            Some(true)
                        }
                        Ok(_) => {
                            steps.line = Some(match steps.way {
                                Way::Browser => format!(
                                    "{} isn't on {} yet. Connect it on claude.ai, then press Check again.",
                                    steps.name, login.label
                                ),
                                Way::Chat => format!(
                                    "{} isn't signed in on {} yet. Finish in the Claude chat, then press Check again.",
                                    steps.name, login.label
                                ),
                            });
                            Some(false)
                        }
                        Err(error) => {
                            steps.line = Some(error);
                            Some(false)
                        }
                    }
                });
                let _ = this.update(cx, |page, cx| {
                    if landed == Some(true) {
                        page.read_map(cx);
                        if with_steps(|steps| {
                            steps.as_ref().is_some_and(|s| s.index < s.logins.len())
                        }) {
                            page.open_claude_step(cx);
                        }
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Skip this login and go on to the next.
    fn skip_claude_step(&mut self, cx: &mut Context<Self>) {
        let more = with_steps(|steps| {
            let steps = steps.as_mut()?;
            let login = steps.logins.get(steps.index)?.label.clone();
            steps.skipped.push(login);
            steps.index += 1;
            steps.line = None;
            Some(steps.index < steps.logins.len())
        });
        if more == Some(true) {
            self.open_claude_step(cx);
        }
        cx.notify();
    }

    /// Adds the service's own server to the current login, then opens the pop-up Claude chat that
    /// signs it in.
    fn claude_step_with_chat(&mut self, cx: &mut Context<Self>) {
        let Some((account, server)) = with_steps(|steps| {
            let steps = steps.as_mut()?;
            let login = steps.logins.get(steps.index)?;
            let server = steps.server.clone()?;
            steps.busy = true;
            steps.check_on_return = false;
            steps.line = Some(format!("Adding {} to {}…", steps.name, login.label));
            Some((login.id.clone(), server))
        }) else {
            return;
        };
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/addServerToClaudeLogin",
            json!({ "accountId": account, "server": server }),
            ADD_TIMEOUT,
            move |result, cx| {
                let opened = with_steps(|steps| {
                    let steps = steps.as_mut()?;
                    steps.busy = false;
                    let label = steps.logins.get(steps.index)?.label.clone();
                    match result {
                        Ok(answer) => {
                            steps.way = Way::Chat;
                            steps.line = Some(format!(
                                "Sign in to {} in the Claude chat that opened for {label}, then press Check.",
                                steps.name
                            ));
                            Some(answer)
                        }
                        Err(error) => {
                            steps.line = Some(error);
                            None
                        }
                    }
                });
                if let Some(answer) = opened {
                    post_store_message(
                        &store,
                        json!({
                            "type": "openConnectorsSignInChat",
                            "accountId": answer.get("accountId"),
                            "serviceName": answer.get("serviceName"),
                            "prompt": answer.get("prompt"),
                        }),
                        cx,
                    );
                }
                let _ = this.update(cx, |_, cx| cx.notify());
            },
            cx,
        );
    }

    /// The steps' panel, above the Map and Services sections while steps are going.
    pub(super) fn claude_steps_section(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let steps = with_steps(|steps| steps.clone())?;
        let offline = !self.rpc_available(cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        let total = steps.logins.len();
        let done = steps.index >= total;
        if done {
            let mut line = if steps.landed.is_empty() {
                format!("{} wasn't added to any Claude login.", steps.name)
            } else {
                format!("{} is on {}.", steps.name, steps.landed.join(", "))
            };
            if !steps.skipped.is_empty() {
                line.push_str(&format!(" Skipped: {}.", steps.skipped.join(", ")));
            }
            rows.push(note_row(p, &line));
        } else if let Some(login) = steps.logins.get(steps.index) {
            let mut controls = h_flex().items_center().gap(px(8.0));
            controls = controls.child(settings_button(
                p,
                "connectors-claude-steps-check",
                if steps.busy { "Checking…" } else { "Check" },
                None,
                ButtonVariant::Default,
                offline || steps.busy,
                None,
                |page: &mut Self, _window, cx| page.check_claude_step(cx),
                cx,
            ));
            controls = controls.child(settings_button(
                p,
                "connectors-claude-steps-open",
                "Open claude.ai",
                Some("modals/settings/external-link.svg"),
                ButtonVariant::Outline,
                steps.busy,
                None,
                |page: &mut Self, _window, cx| page.open_claude_step(cx),
                cx,
            ));
            if steps.server.is_some() {
                controls = controls.child(settings_button(
                    p,
                    "connectors-claude-steps-chat",
                    "Sign in with a Claude chat",
                    None,
                    ButtonVariant::Outline,
                    offline || steps.busy,
                    None,
                    |page: &mut Self, _window, cx| page.claude_step_with_chat(cx),
                    cx,
                ));
            }
            if total > 1 {
                controls = controls.child(settings_button(
                    p,
                    "connectors-claude-steps-skip",
                    "Skip",
                    None,
                    ButtonVariant::Ghost,
                    steps.busy,
                    None,
                    |page: &mut Self, _window, cx| page.skip_claude_step(cx),
                    cx,
                ));
            }
            let title = format!("{} of {total} · {}", steps.index + 1, login.label);
            let line = steps.line.clone().unwrap_or_else(|| {
                format!(
                    "Connect {} on claude.ai for {}, then press Check.",
                    steps.name, login.label
                )
            });
            rows.push(settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Neutral,
                title,
                detail(line),
                Some(controls.into_any_element()),
            ));
            if !steps.landed.is_empty() {
                rows.push(note_row(
                    p,
                    &format!("Already there: {}.", steps.landed.join(", ")),
                ));
            }
        }
        let close = settings_button(
            p,
            "connectors-claude-steps-close",
            if done { "Done" } else { "Stop" },
            None,
            ButtonVariant::Outline,
            false,
            None,
            |_page: &mut Self, _window, cx| {
                with_steps(|steps| *steps = None);
                cx.notify();
            },
            cx,
        );
        settings_section(
            p,
            format!("Add {} to your Claude logins", steps.name),
            Some(
                "Each Claude login keeps its own claude.ai connectors. Ghostex opens claude.ai in each login's own browser, one after another, and checks it landed."
                    .into(),
            ),
            Some(close.into_any_element()),
            rows,
        )
    }

    /// The sections that offer the helper, one per workspace: services some saved Claude logins
    /// lack on claude.ai. On the Map, those another login already has there; on Services, the
    /// hub's.
    pub(super) fn claude_logins_sections(
        &mut self,
        p: &SettingsPalette,
        hub_only: bool,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Div)> {
        let Some(map) = self.map.clone() else {
            return Vec::new();
        };
        let workspaces_enabled = flag(&map, "workspacesEnabled");
        let mut sections = Vec::new();
        for workspace in super::data::workspaces(Some(&map)) {
            let rows = self.claude_logins_rows(p, &workspace, hub_only, cx);
            let id = text(&workspace, "workspaceId");
            let title = if workspaces_enabled {
                format!("{} · Claude logins", text(&workspace, "name"))
            } else {
                "Claude logins".to_string()
            };
            let description = if hub_only {
                "Services your Claude logins don't have on claude.ai yet. Add one there and that login's chats use it directly."
            } else {
                "Services one Claude login has on claude.ai and others don't."
            };
            if let Some(section) = settings_section(p, title, Some(description.into()), None, rows)
            {
                let key = if hub_only {
                    "services-claude"
                } else {
                    "map-claude"
                };
                sections.push((format!("{id}-{key}"), section));
            }
        }
        sections
    }

    fn claude_logins_rows(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        hub_only: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let agents = list(workspace, "agents");
        let workspace_id = text(workspace, "workspaceId");
        let offline = !self.rpc_available(cx);
        let going = with_steps(|steps| steps.is_some());
        let mut rows = Vec::new();
        for (index, row) in list(workspace, "rows").into_iter().enumerate() {
            let missing = list(&row, "claudeMissing");
            if missing.is_empty() {
                continue;
            }
            let has = row.get("claudeHas").and_then(Value::as_u64).unwrap_or(0);
            if (hub_only && !flag(&row, "inHub")) || (!hub_only && has == 0) {
                continue;
            }
            let names: Vec<String> = agents
                .iter()
                .filter(|agent| missing.contains(&Value::String(text(agent, "id"))))
                .map(|agent| text(agent, "label"))
                .collect();
            let line = format!("Not on claude.ai for {}", names.join(", "));
            let agents = agents.clone();
            let button_row = row.clone();
            let control = settings_button(
                p,
                SharedString::from(format!(
                    "connectors-{}-claude-add-{workspace_id}-{index}",
                    if hub_only { "services" } else { "map" }
                )),
                "Add on claude.ai",
                Some("modals/settings/external-link.svg"),
                ButtonVariant::Outline,
                offline || going,
                None,
                move |page: &mut Self, _window, cx| {
                    page.start_claude_steps(&button_row, &agents, cx)
                },
                cx,
            );
            rows.push(settings_list_item_wrapped_with_status(
                p,
                ListItemStatus::Neutral,
                text(&row, "name"),
                detail(line),
                Some(control.into_any_element()),
            ));
        }
        rows
    }
}
