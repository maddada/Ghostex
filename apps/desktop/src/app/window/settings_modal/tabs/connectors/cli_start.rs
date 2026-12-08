//! A gh or gws sign-in while gxserver waits for the tool's link: the row says what it waits for,
//! with Cancel, and when no link comes it says why, with Try again.
//!
//! CDXC:Connectors 2026-12-08 DECISION:
//! User, of the GitHub CLI sign-in that sat on "Opening…" with nothing else happening, chose "Progress text, Cancel and Try again": while the sign-in starts the row says what it waits for, with Cancel, and when no code comes (gxserver stops waiting after 20 seconds) the row says why, with Try again, so the button never looks frozen.
//! SEE-ALSO: server/src/connectors/cli/signin.rs (`run_login`, `/api/cancelConnectorCliSignIn`).
use super::super::super::store::store_gxserver_rpc;
use super::ConnectorsTab;
use super::data::{self, busy_key};
use gpui::{Context, Task};
use serde_json::json;
use std::time::Duration;

/// gxserver stops waiting for the link after 20 seconds and says why; the page gives up a little
/// later on its own, for a gxserver that never answers.
const GIVE_UP: Duration = Duration::from_secs(30);

/// A sign-in waiting for gxserver's answer.
pub(super) struct CliStart {
    /// Which start this is, so an answer that comes after Cancel is ignored.
    generation: u64,
    _give_up: Task<()>,
}

/// The key a tool's sign-in is kept under, shared with its sign-in panel.
fn start_key(workspace: &str, tool: &str) -> String {
    busy_key(workspace, &format!("cli-{tool}"))
}

/// What the row says while the sign-in starts.
pub(super) fn waiting_line(tool: &str) -> &'static str {
    match tool {
        "gh" => "Waiting for GitHub to send a sign-in code…",
        _ => "Waiting for the sign-in link…",
    }
}

/// What the row says when nothing answered in time.
fn no_answer_line(tool: &str) -> &'static str {
    match tool {
        "gh" => "GitHub didn't send a sign-in code. Check your connection, then try again.",
        _ => "The sign-in link didn't come. Check your connection, then try again.",
    }
}

impl ConnectorsTab {
    /// The tool's sign-in is waiting for its link.
    pub(super) fn cli_starting(&self, workspace: &str, tool: &str) -> bool {
        self.cli_starts.contains_key(&start_key(workspace, tool))
    }

    /// Why the tool's last sign-in didn't start, shown until it is tried again.
    pub(super) fn cli_failure(&self, workspace: &str, tool: &str) -> Option<&str> {
        self.cli_failures
            .get(&start_key(workspace, tool))
            .map(String::as_str)
    }

    /// Starts the tool's sign-in for the workspace; Settings opens its link when it comes.
    pub(super) fn cli_sign_in(&mut self, workspace: &str, tool: &str, cx: &mut Context<Self>) {
        let key = start_key(workspace, tool);
        if self.cli_starts.contains_key(&key) {
            return;
        }
        self.cli_failures.remove(&key);
        self.cli_generation += 1;
        let generation = self.cli_generation;
        let (give_up_key, give_up_workspace, give_up_tool) =
            (key.clone(), workspace.to_string(), tool.to_string());
        let give_up = cx.spawn(async move |page, cx| {
            cx.background_executor().timer(GIVE_UP).await;
            let _ = page.update(cx, |page, cx| {
                if page.take_cli_start(&give_up_key, generation) {
                    page.cli_failures
                        .insert(give_up_key, no_answer_line(&give_up_tool).to_string());
                    page.post_cli_cancel(&give_up_workspace, &give_up_tool, cx);
                    cx.notify();
                }
            });
        });
        self.cli_starts.insert(
            key.clone(),
            CliStart {
                generation,
                _give_up: give_up,
            },
        );
        cx.notify();
        let this = cx.weak_entity();
        let (workspace, tool) = (workspace.to_string(), tool.to_string());
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/signInConnectorCli",
            json!({ "workspaceId": workspace, "tool": tool }),
            GIVE_UP + Duration::from_secs(5),
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if !page.take_cli_start(&key, generation) {
                        // Cancelled or given up: a login that started anyway is stopped too.
                        if result
                            .as_ref()
                            .is_ok_and(|result| !data::text(result, "url").is_empty())
                        {
                            page.post_cli_cancel(&workspace, &tool, cx);
                        }
                        return;
                    }
                    match result {
                        Ok(result) => page.cli_started(&workspace, &tool, result, cx),
                        Err(error) => {
                            page.cli_failures.insert(key, error);
                        }
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    /// Cancel: the row goes back to Sign in and gxserver stops the login.
    pub(super) fn cli_cancel_sign_in(
        &mut self,
        workspace: &str,
        tool: &str,
        cx: &mut Context<Self>,
    ) {
        if self
            .cli_starts
            .remove(&start_key(workspace, tool))
            .is_some()
        {
            self.post_cli_cancel(workspace, tool, cx);
            cx.notify();
        }
    }

    /// Ends the start `generation` under `key`; false when it already ended (cancelled, given up
    /// or replaced).
    fn take_cli_start(&mut self, key: &str, generation: u64) -> bool {
        if self
            .cli_starts
            .get(key)
            .is_some_and(|start| start.generation == generation)
        {
            self.cli_starts.remove(key);
            return true;
        }
        false
    }

    /// Asks gxserver to stop the tool's login. A gxserver from before this request answers that it
    /// doesn't know it, and its login stops on its own after 15 minutes.
    fn post_cli_cancel(&self, workspace: &str, tool: &str, cx: &mut Context<Self>) {
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/cancelConnectorCliSignIn",
            json!({ "workspaceId": workspace, "tool": tool }),
            Duration::from_secs(15),
            |_, _| {},
            cx,
        );
    }
}
