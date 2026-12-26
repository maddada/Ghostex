//! The agent CLI install rows: one gxserver `/api/agentCliMaintenance` job lifecycle per row
//! (read, poll every 1.5s while a job runs, install through the first runnable method, add to
//! PATH), and the events a row reports to the Setting your agents up screen. Port of packages/core-ui/agent-cli/use-agent-cli-job.ts (deleted 2026-10-01)
//! and packages/core-ui/onboarding/agent-install.ts (deleted 2026-10-01).
//!
//! CDXC:Onboarding 2026-09-15 WHY:
//! The setup screen must only ever show real job state, so every event is derived from the polled
//! CLI state and only jobs a row saw running (started here, or found running on the server) are
//! reported: a job that already finished before the row was made is not reported as if it just
//! happened.
use super::{GpuiOnboardingWindow, OnboardingCommand};
use gpui::Context;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How often a running install job is re-read from gxserver.
const POLL: Duration = Duration::from_millis(1500);
const LOG_LINE_MAX: usize = 72;

#[derive(Clone, Debug)]
pub(crate) enum AgentCliRequest {
    Read,
    Start { method_id: String },
    AddToPath,
}

#[derive(Clone, Debug)]
pub(crate) struct CliMethod {
    pub(crate) id: String,
    pub(crate) unavailable_reason: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct CliJob {
    pub(crate) id: String,
    pub(crate) status: String,
    pub(crate) output: String,
    pub(crate) error: Option<String>,
    /// Run in terminal's id on a failed install (server/src/shown_commands/installs.rs); `None`
    /// from an older gxserver.
    pub(crate) run_in_terminal: Option<String>,
    /// gxserver found the computer offline (before the download, or as why it failed); `false`
    /// from an older gxserver.
    pub(crate) offline: bool,
}

impl CliJob {
    fn active(&self) -> bool {
        self.status == "queued" || self.status == "running"
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CliState {
    pub(crate) executable_path: Option<String>,
    pub(crate) path_directory: Option<String>,
    pub(crate) methods: Vec<CliMethod>,
    pub(crate) job: Option<CliJob>,
}

impl CliState {
    fn parse(value: &Value) -> Self {
        let text = |value: &Value, key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
        };
        Self {
            executable_path: text(value, "executablePath"),
            path_directory: text(value, "pathDirectory"),
            methods: value
                .get("methods")
                .and_then(Value::as_array)
                .map(|methods| {
                    methods
                        .iter()
                        .filter_map(|method| {
                            Some(CliMethod {
                                id: text(method, "id")?,
                                unavailable_reason: text(method, "unavailableReason"),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            job: value.get("job").and_then(|job| {
                Some(CliJob {
                    id: text(job, "id")?,
                    status: text(job, "status").unwrap_or_default(),
                    output: job
                        .get("output")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    error: text(job, "error"),
                    run_in_terminal: text(job, "runInTerminal"),
                    offline: job.get("offline").and_then(Value::as_bool) == Some(true),
                })
            }),
        }
    }

    /// `defaultAgentCliInstallMethod`: the first method the computer can run, else the first listed
    /// (so its reason can show); none once the CLI is installed.
    pub(crate) fn default_method(&self) -> Option<&CliMethod> {
        if self.executable_path.is_some() {
            return None;
        }
        self.methods
            .iter()
            .find(|method| method.unavailable_reason.is_none())
            .or_else(|| self.methods.first())
    }
}

/// `output` without ANSI CSI sequences (colours, cursor moves).
pub(crate) fn strip_ansi(output: &str) -> String {
    let mut plain = String::with_capacity(output.len());
    let mut chars = output.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            // Parameter and intermediate bytes, then one final byte.
            while let Some(&next) = chars.peek() {
                chars.next();
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
            continue;
        }
        plain.push(ch);
    }
    plain
}

/// `lastOutputLine`: the last non-empty line of a job's output without ANSI codes, short enough for one scan-log row.
pub(crate) fn last_output_line(output: &str) -> Option<String> {
    strip_ansi(output)
        .split(['\n', '\r'])
        .map(str::trim)
        .rev()
        .find(|line| !line.is_empty())
        .map(|line| {
            if line.chars().count() > LOG_LINE_MAX {
                let mut short: String = line.chars().take(LOG_LINE_MAX - 1).collect();
                short.push('…');
                short
            } else {
                line.to_string()
            }
        })
}

/// What an install row tells the setup screen, from real job state.
#[derive(Clone, Debug)]
pub(crate) enum InstallEvent {
    Succeeded {
        agent_id: String,
    },
    Failed {
        agent_id: String,
        error: String,
        offline: bool,
    },
}

pub(crate) struct CliRow {
    pub(crate) agent_id: String,
    pub(crate) state: Option<CliState>,
    loading: bool,
    pub(crate) action_error: Option<String>,
    starting: bool,
    poll_at: Option<Instant>,
    tracked: HashSet<String>,
    reported_job: Option<String>,
    reported_ended: Option<String>,
    reported_action_error: Option<String>,
}

impl CliRow {
    fn job(&self) -> Option<&CliJob> {
        self.state.as_ref().and_then(|state| state.job.as_ref())
    }

    pub(crate) fn running(&self) -> bool {
        self.starting || self.job().is_some_and(CliJob::active)
    }

    pub(crate) fn queued(&self) -> bool {
        self.job().is_some_and(|job| job.status == "queued")
    }

    pub(crate) fn installed(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.executable_path.is_some())
    }

    /// The running job's latest output line, for the row while it installs.
    pub(crate) fn progress_line(&self) -> Option<String> {
        self.job()
            .filter(|job| job.active())
            .and_then(|job| last_output_line(&job.output))
    }

    pub(crate) fn path_directory(&self) -> Option<&str> {
        self.state
            .as_ref()
            .and_then(|state| state.path_directory.as_deref())
    }

    /// Run in terminal's id while the row shows its job's failed install.
    pub(crate) fn run_in_terminal(&self) -> Option<String> {
        self.job()
            .filter(|job| job.status == "failed")
            .and_then(|job| job.run_in_terminal.clone())
    }

    /// The events this state change narrates (`useAgentInstallRow`'s effects).
    fn narrate(&mut self) -> Vec<InstallEvent> {
        let mut events = Vec::new();
        let Some(state) = self.state.clone() else {
            return self.narrate_action_error(events);
        };
        if let Some(job) = &state.job {
            if job.active() {
                self.tracked.insert(job.id.clone());
            }
            if self.tracked.contains(&job.id) {
                if self.reported_job.as_deref() != Some(job.id.as_str()) {
                    self.reported_job = Some(job.id.clone());
                    self.reported_ended = None;
                }
                if job.status == "failed" && self.reported_ended.as_deref() != Some(job.id.as_str())
                {
                    self.reported_ended = Some(job.id.clone());
                    events.push(InstallEvent::Failed {
                        agent_id: self.agent_id.clone(),
                        error: job
                            .error
                            .clone()
                            .or_else(|| last_output_line(&job.output))
                            .unwrap_or_else(|| "The install failed.".to_string()),
                        offline: job.offline,
                    });
                }
                if job.status == "succeeded"
                    && self.reported_ended.as_deref() != Some(job.id.as_str())
                {
                    self.reported_ended = Some(job.id.clone());
                    events.push(InstallEvent::Succeeded {
                        agent_id: self.agent_id.clone(),
                    });
                }
            }
        }
        self.narrate_action_error(events)
    }

    fn narrate_action_error(&mut self, mut events: Vec<InstallEvent>) -> Vec<InstallEvent> {
        if let Some(error) = &self.action_error
            && self.reported_action_error.as_ref() != Some(error)
        {
            self.reported_action_error = Some(error.clone());
            events.push(InstallEvent::Failed {
                agent_id: self.agent_id.clone(),
                error: error.clone(),
                offline: false,
            });
        }
        events
    }
}

#[derive(Clone, Copy, Debug)]
enum Pending {
    Read,
    InstallRead,
    InstallStart,
    AddToPath,
}

#[derive(Default)]
pub(crate) struct CliRows {
    rows: HashMap<String, CliRow>,
    pending: HashMap<u64, (String, Pending)>,
}

impl CliRows {
    pub(crate) fn get(&self, key: &str) -> Option<&CliRow> {
        self.rows.get(key)
    }

    /// A row waits for its next read (a running install).
    pub(crate) fn next_poll(&self) -> Option<Instant> {
        self.rows.values().filter_map(|row| row.poll_at).min()
    }
}

impl GpuiOnboardingWindow {
    /// Mounts an install row (`useAgentInstallRow`), which reads its state right away.
    pub(super) fn ensure_cli_row(&mut self, key: &str, agent_id: &str, cx: &mut Context<Self>) {
        if self.cli_rows.rows.contains_key(key) {
            return;
        }
        self.cli_rows.rows.insert(
            key.to_string(),
            CliRow {
                agent_id: agent_id.to_string(),
                state: None,
                loading: false,
                action_error: None,
                starting: false,
                poll_at: None,
                tracked: HashSet::new(),
                reported_job: None,
                reported_ended: None,
                reported_action_error: None,
            },
        );
        if self.cli_available {
            self.cli_read(key, cx);
        }
    }

    fn cli_send(
        &mut self,
        key: &str,
        pending: Pending,
        request: AgentCliRequest,
        cx: &mut Context<Self>,
    ) {
        let Some(row) = self.cli_rows.rows.get(key) else {
            return;
        };
        let agent_id = row.agent_id.clone();
        let request_id = self.next_request_id();
        self.cli_rows
            .pending
            .insert(request_id, (key.to_string(), pending));
        self.send(
            OnboardingCommand::AgentCli {
                request_id,
                agent_id,
                request,
            },
            cx,
        );
    }

    fn cli_read(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(row) = self.cli_rows.rows.get_mut(key) {
            row.loading = true;
            row.poll_at = None;
        }
        self.cli_send(key, Pending::Read, AgentCliRequest::Read, cx);
    }

    /// `install()`: read the state when it is not loaded, then start the default method.
    pub(super) fn cli_install(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.cli_available {
            return;
        }
        let Some(row) = self.cli_rows.rows.get_mut(key) else {
            return;
        };
        if row.running() {
            return;
        }
        row.starting = true;
        row.action_error = None;
        match row.state.clone() {
            None => self.cli_send(key, Pending::InstallRead, AgentCliRequest::Read, cx),
            Some(state) => self.cli_start_with(key, &state, cx),
        }
    }

    fn cli_start_with(&mut self, key: &str, state: &CliState, cx: &mut Context<Self>) {
        if state.executable_path.is_some() || state.job.as_ref().is_some_and(CliJob::active) {
            if let Some(row) = self.cli_rows.rows.get_mut(key) {
                row.starting = false;
            }
            self.cli_read(key, cx);
            return;
        }
        let method = match state.default_method() {
            None => Err(
                "No install method is available on this computer. Follow the install docs."
                    .to_string(),
            ),
            Some(method) => match &method.unavailable_reason {
                Some(reason) => Err(reason.clone()),
                None => Ok(method.id.clone()),
            },
        };
        match method {
            Ok(method_id) => {
                self.cli_send(
                    key,
                    Pending::InstallStart,
                    AgentCliRequest::Start { method_id },
                    cx,
                );
            }
            Err(error) => {
                if let Some(row) = self.cli_rows.rows.get_mut(key) {
                    row.action_error = Some(error);
                    row.starting = false;
                }
                self.cli_after_change(key, cx);
                self.cli_read(key, cx);
            }
        }
    }

    /// `addToPath()`, then a rescan: an install that landed in a folder not on PATH.
    pub(super) fn cli_add_to_path(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.cli_available {
            return;
        }
        let Some(row) = self.cli_rows.rows.get_mut(key) else {
            return;
        };
        row.starting = true;
        row.action_error = None;
        self.cli_send(key, Pending::AddToPath, AgentCliRequest::AddToPath, cx);
    }

    pub(super) fn handle_cli_result(
        &mut self,
        request_id: u64,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        let Some((key, pending)) = self.cli_rows.pending.remove(&request_id) else {
            return;
        };
        if !self.cli_rows.rows.contains_key(&key) {
            return;
        }
        let now = Instant::now();
        match pending {
            Pending::Read => {
                if let Some(row) = self.cli_rows.rows.get_mut(&key) {
                    row.loading = false;
                    if let Ok(value) = &result {
                        row.state = Some(CliState::parse(value));
                    }
                    if row.job().is_some_and(CliJob::active) {
                        row.poll_at = Some(now + POLL);
                    }
                }
                self.cli_after_change(&key, cx);
            }
            Pending::InstallRead => match result {
                Ok(value) => {
                    let state = CliState::parse(&value);
                    if let Some(row) = self.cli_rows.rows.get_mut(&key) {
                        row.state = Some(state.clone());
                    }
                    self.cli_after_change(&key, cx);
                    self.cli_start_with(&key, &state, cx);
                }
                Err(error) => {
                    if let Some(row) = self.cli_rows.rows.get_mut(&key) {
                        row.action_error = Some(error);
                        row.starting = false;
                    }
                    self.cli_after_change(&key, cx);
                    self.cli_read(&key, cx);
                }
            },
            Pending::InstallStart => {
                if let Some(row) = self.cli_rows.rows.get_mut(&key) {
                    row.starting = false;
                    match &result {
                        Ok(value) => {
                            let state = CliState::parse(value);
                            // A job this row started is its own even when it never ran (gxserver
                            // refuses a download while offline with an already failed job).
                            if let Some(job) = &state.job {
                                row.tracked.insert(job.id.clone());
                            }
                            row.state = Some(state);
                        }
                        // A timed-out start can still have started the server-owned job; the read below finds it.
                        Err(error) => row.action_error = Some(error.clone()),
                    }
                }
                self.cli_after_change(&key, cx);
                self.cli_read(&key, cx);
            }
            Pending::AddToPath => {
                if let Some(row) = self.cli_rows.rows.get_mut(&key) {
                    row.starting = false;
                    match &result {
                        Ok(value) => row.state = Some(CliState::parse(value)),
                        Err(error) => row.action_error = Some(error.clone()),
                    }
                }
                self.cli_after_change(&key, cx);
                self.rescan_agents(cx);
            }
        }
    }

    fn cli_after_change(&mut self, key: &str, cx: &mut Context<Self>) {
        let events = self
            .cli_rows
            .rows
            .get_mut(key)
            .map(CliRow::narrate)
            .unwrap_or_default();
        for event in events {
            self.on_install_event(event, cx);
        }
    }

    pub(super) fn tick_cli_rows(&mut self, now: Instant, cx: &mut Context<Self>) {
        let due: Vec<String> = self
            .cli_rows
            .rows
            .iter()
            .filter(|(_, row)| row.poll_at.is_some_and(|at| at <= now))
            .map(|(key, _)| key.clone())
            .collect();
        for key in due {
            self.cli_read(&key, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(state: Option<Value>) -> CliRow {
        CliRow {
            agent_id: "qoder".into(),
            state: state.as_ref().map(CliState::parse),
            loading: false,
            action_error: None,
            starting: false,
            poll_at: None,
            tracked: HashSet::new(),
            reported_job: None,
            reported_ended: None,
            reported_action_error: None,
        }
    }

    fn job(status: &str, output: &str) -> Value {
        json!({"agentId": "qoder", "methods": [{"id": "npm", "label": "npm", "command": "npm i -g x"}],
            "job": {"id": "j1", "command": "npm i -g x", "status": status, "output": output}})
    }

    #[test]
    fn a_row_goes_from_installing_to_installed() {
        let mut cli = row(None);
        assert!(!cli.running());
        cli.starting = true;
        assert!(cli.running());
        cli.starting = false;
        cli.state = Some(CliState::parse(&job("queued", "")));
        assert!(cli.queued());
        cli.state = Some(CliState::parse(&job("running", "added 12 packages\n")));
        assert!(cli.running());
        assert_eq!(cli.progress_line().as_deref(), Some("added 12 packages"));
        let mut done = job("succeeded", "ok");
        done["executablePath"] = json!("/usr/local/bin/qodercli");
        cli.state = Some(CliState::parse(&done));
        assert!(cli.installed());
        assert_eq!(cli.progress_line(), None);
    }

    #[test]
    fn a_failed_install_says_why() {
        let mut cli = row(Some(job("running", "")));
        assert!(cli.narrate().is_empty());
        cli.state = Some(CliState::parse(&job(
            "failed",
            "\u{1b}[31mnpm ERR! code EACCES\u{1b}[0m\n",
        )));
        assert!(matches!(
            cli.narrate().as_slice(),
            [InstallEvent::Failed { error, .. }] if error == "npm ERR! code EACCES"
        ));
        let mut refused = row(None);
        refused.action_error = Some("No install method".into());
        assert!(matches!(
            refused.narrate().as_slice(),
            [InstallEvent::Failed { error, .. }] if error == "No install method"
        ));
    }
}
