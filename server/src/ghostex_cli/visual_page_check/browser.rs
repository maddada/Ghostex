//! The headless browser a page check runs in: started with a throwaway profile, driven over the
//! DevTools protocol, and always ended with the check.
//!
//! CDXC:AgentSandbox 2026-12-18 WHY:
//! GitHub #1797: gxserver starts this browser outside any agent's sandbox, so nobody else may drive it. On macOS and Linux it takes its commands over a pipe only this process holds: the DevTools port it used before (`--remote-debugging-port`) answers any process on the computer, and a sandboxed agent that found it during a check could have had the browser read files for it. The pipe also ends the browser when this process dies, however it dies. Native Windows still uses the port, with the check running in the caller's own CLI (visual_page_check/ `check_from_cli`), since that browser can do no more than its caller.

use std::{
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use serde_json::{json, Value};

use super::gate::Gate;
use crate::ghostex_cli::rpc::{CliError, CliResult};

#[cfg(unix)]
use super::link_pipe::Link;
#[cfg(windows)]
use super::link_port::Link;

const START_TIMEOUT: Duration = Duration::from_secs(20);
const CALL_TIMEOUT: Duration = Duration::from_secs(20);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Closed through `Browser.close` when dropped, which lets macOS Chrome delete its temporary
/// code-sign clone, and killed when it has not ended in time.
pub(super) struct Browser {
    child: Child,
    link: Link,
    next_id: u64,
    /// The page tab's DevTools session, once attached.
    session: Option<String>,
    deadline: Instant,
}

impl Browser {
    /// Starts `chrome` behind `gate` and attaches to its page tab. No call waits past `deadline`.
    pub(super) fn start(
        chrome: &Path,
        profile: &Path,
        gate: &Gate,
        deadline: Instant,
    ) -> CliResult<Browser> {
        #[cfg(windows)]
        super::scratch::settle_blank_password_test(profile).map_err(|error| {
            CliError::Other(format!(
                "Could not prepare the browser that checks the page: {error}"
            ))
        })?;
        let mut command = Command::new(chrome);
        command.args([
            "--headless=new",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--block-new-web-contents",
            "--hide-scrollbars",
            "--mute-audio",
            // Without these Chrome asks the macOS keychain for its "Chrome Safe Storage" key, and where
            // the sandbox blocks ~/Library/Keychains macOS shows a "Keychain Not Found" popup.
            "--use-mock-keychain",
            "--password-store=basic",
        ]);
        command.args(gate.browser_args());
        // On macOS, full Chrome clones its ~2 GB app bundle into
        // `$TMPDIR/../X/com.google.Chrome.code_sign_clone/` on startup unless this feature is
        // disabled; disabling it prevents stranded clones even if our process is killed abruptly.
        #[cfg(target_os = "macos")]
        command.arg("--disable-features=MacAppCodeSignClone");
        command
            .arg(format!("--user-data-dir={}", profile.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A headless browser shows nothing, yet Chrome still connects to the desktop's display when
        // these name one, and waits forever on a display that does not answer.
        for display in ["DISPLAY", "WAYLAND_DISPLAY", "WAYLAND_SOCKET"] {
            command.env_remove(display);
        }
        let started = deadline.min(Instant::now() + START_TIMEOUT);
        let (child, link) = Link::start(command, profile, started).map_err(|error| {
            CliError::Other(format!(
                "{} did not start a headless browser to check the page with: {error}",
                chrome.display()
            ))
        })?;
        let mut browser = Browser {
            child,
            link,
            next_id: 1,
            session: None,
            deadline,
        };
        browser.attach().map_err(|error| {
            CliError::Other(format!(
                "{} did not start a headless browser to check the page with: {error}",
                chrome.display()
            ))
        })?;
        Ok(browser)
    }

    fn attach(&mut self) -> CliResult<()> {
        // The page chooses no file on this computer: a download it starts is dropped.
        self.call("Browser.setDownloadBehavior", json!({ "behavior": "deny" }))?;
        let target = self.call("Target.createTarget", json!({ "url": "about:blank" }))?;
        let session = self.call(
            "Target.attachToTarget",
            json!({ "targetId": target["targetId"], "flatten": true }),
        )?;
        self.session = session["sessionId"].as_str().map(str::to_string);
        if self.session.is_none() {
            return Err(CliError::Other("it opened no page".to_string()));
        }
        Ok(())
    }

    /// One DevTools call to the page tab (to the browser itself before it is attached), answered
    /// in order; events are dropped.
    pub(super) fn call(&mut self, method: &str, params: Value) -> CliResult<Value> {
        let deadline = self.deadline.min(Instant::now() + CALL_TIMEOUT);
        let session = self.session.clone();
        self.call_until(method, params, session, deadline)
    }

    fn call_until(
        &mut self,
        method: &str,
        params: Value,
        session: Option<String>,
        deadline: Instant,
    ) -> CliResult<Value> {
        let stopped = |error: String| CliError::Other(format!("Chrome stopped answering: {error}"));
        let id = self.next_id;
        self.next_id += 1;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = Value::String(session);
        }
        self.link.send(&message.to_string()).map_err(stopped)?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(CliError::Other(if Instant::now() >= self.deadline {
                    "The page took too long to check.".to_string()
                } else {
                    format!("Chrome did not answer {method} in time.")
                }));
            }
            let Some(text) = self.link.receive(left).map_err(stopped)? else {
                continue;
            };
            let Ok(answer) = serde_json::from_slice::<Value>(&text) else {
                continue;
            };
            if answer.get("id").and_then(Value::as_u64) != Some(id) {
                continue;
            }
            if let Some(error) = answer.get("error") {
                return Err(CliError::Other(format!(
                    "Chrome refused {method}: {}",
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown error")
                )));
            }
            return Ok(answer.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        let _ = self.call_until("Browser.close", json!({}), None, deadline);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        // The browser leads a process group of its own, so its helpers end with it.
        #[cfg(unix)]
        if let Ok(group) = libc::pid_t::try_from(self.child.id()) {
            // SAFETY: the child is still running (not reaped above), so the group is its own.
            unsafe {
                libc::killpg(group, libc::SIGKILL);
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
