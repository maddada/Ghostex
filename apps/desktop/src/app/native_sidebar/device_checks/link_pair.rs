//! Link two computers from a third one that reaches both: Settings › Devices' Connect to… on a
//! pair this app is not part of (or not the owner side of).
//!
//! CDXC:RemotePairing 2026-12-16 DECISION:
//! User: "i want u to fix my ability from the windows machine to connect macbook 14 to arch machine headlessly for both ... i selected "connect to" and picked the macbook 14 but nothing happened". The pair under review offered no action when neither computer had a link to the other, or only told the user to go to the other computer. When this app reaches both computers, Link these computers does what `ghostex computer-code` on one and `ghostex computers add <code>` on the other do: it asks the first for its code (`/api/remotePairingCode`) and has the second start a server link with it (`/api/serverLinks` `add`), so the two gxservers keep the link themselves, both ways, with no app open. Nothing is let in by this alone: the owner still approves "Let <computer> link its agents with <computer>?" with its three words (one click when this app owns both, CDXC:ServerLinks 2026-12-05 in server/src/remote_access/server_links.rs). When the first computer has no code to give (Easy Connect off there), the second gives it instead.
//! SEE-ALSO: server/src/ghostex_cli/server_links_cli.rs (the same steps and wording from a terminal).

use super::*;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

const ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const POLL_EVERY: std::time::Duration = std::time::Duration::from_secs(3);
/// A link waits for its approval about this long; the page stops following it after this.
const FOLLOW_FOR: std::time::Duration = std::time::Duration::from_secs(15 * 60);
/// Numbers every link this app starts, so a task left from a closed Devices page never writes
/// into a newer link's line.
static NEXT_RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A link this page started between two computers, and the line it shows for it.
#[derive(Clone, Debug, Default)]
pub(super) struct LinkJob {
    /// The pair under review, as `Checks::pair` holds it.
    pub(super) pair: (String, String),
    /// "<computer> and <computer>", for another pair's panel while this one runs.
    names: String,
    pub(super) line: String,
    pub(super) words: String,
    pub(super) failed: bool,
    pub(super) done: bool,
    run: u64,
}

impl GhostexGpuiApp {
    /// Where this app sends a call for computer `id`: `Some(None)` is this computer, `Some(target)`
    /// a computer this app is connected to now, `None` one it can't reach.
    pub(super) fn link_pair_target(
        &self,
        id: &str,
    ) -> Option<Option<GpuiRemoteGxserverRequestTarget>> {
        if local_id(id) {
            return Some(None);
        }
        if !connected_for_pairing(self, id) {
            return None;
        }
        self.gpui_remote_gxserver_request_target(id).map(Some)
    }

    /// Whether Link these computers can run for this pair from here.
    /// Whether this panel shows a link this page started for the pair `from` → `to`.
    pub(super) fn has_link_job(c: &Checks, from: &str, to: &str) -> bool {
        c.link
            .as_ref()
            .is_some_and(|job| same_pair(&job.pair, from, to))
    }

    pub(super) fn can_link_pair(&self, a: &str, b: &str) -> bool {
        a != b && self.link_pair_target(a).is_some() && self.link_pair_target(b).is_some()
    }

    /// `a` dials and `b` gives its code. With `fixed` unset, `a` gives it when `b` has none; set
    /// when one direction is already saved, where only the computer missing it may dial (the other
    /// computer refuses a link from one it already has through the app).
    pub(super) fn start_link_pair(
        &mut self,
        pair: (String, String),
        a: Computer,
        b: Computer,
        fixed: bool,
        cx: &mut Context<Self>,
    ) {
        let (Some(target_a), Some(target_b)) =
            (self.link_pair_target(&a.id), self.link_pair_target(&b.id))
        else {
            return;
        };
        let checks = &mut self.native_sidebar.checks;
        if checks
            .link
            .as_ref()
            .is_some_and(|job| !job.failed && !job.done)
        {
            return;
        }
        let run = NEXT_RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        checks.link = Some(LinkJob {
            pair,
            names: format!("{} and {}", a.name, b.name),
            line: format!("Asking {} for its code…", b.name),
            run,
            ..Default::default()
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            // `b` gives the code and `a` dials; when `b` has none to give, the other way round.
            let mut attempt = read_code(target_b.clone()).await;
            let (dialer, giver, dialer_target) = match attempt {
                Ok(_) => (a, b, target_a),
                Err(_) if fixed => (a, b, target_a),
                Err(_) => {
                    let swapped = read_code(target_a.clone()).await;
                    // `a`'s answer is kept unless it only says Easy Connect is off there, so a
                    // real error from `a` is never reported as Easy Connect being off on both.
                    if matches!(swapped, Err(CodeError::EasyConnectOff)) {
                        (a, b, target_a)
                    } else {
                        attempt = swapped;
                        (b, a, target_b)
                    }
                }
            };
            let code = match attempt {
                Ok(code) => code,
                Err(error) => {
                    let line = match error {
                        CodeError::EasyConnectOff if fixed => format!(
                            "Easy Connect is off on {}. Turn it on there in Settings › Devices, then try again.",
                            giver.name
                        ),
                        CodeError::EasyConnectOff => format!(
                            "Neither computer has Easy Connect on. Turn it on on {} in Settings › Devices, then try again.",
                            giver.name
                        ),
                        CodeError::Other(message) => format!(
                            "Couldn't get {}'s code: {message}",
                            giver.name
                        ),
                    };
                    finish(&this, run, line, true, cx);
                    return;
                }
            };
            let started = crate::app::gx_store::gx_rpc_with_timeout(
                dialer_target.clone(),
                "/api/serverLinks",
                json!({ "op": "add", "code": code }),
                ASK_TIMEOUT,
            )
            .await;
            let started = match started {
                Ok(started) => started,
                Err(error) => {
                    let line = if error.message.contains("No gxserver endpoint") {
                        format!(
                            "{}'s Ghostex is too old to link computers. Update it, then try again.",
                            dialer.name
                        )
                    } else {
                        format!("{} couldn't start the link: {}", dialer.name, error.message)
                    };
                    finish(&this, run, line, true, cx);
                    return;
                }
            };
            let server_id = text(&started, "serverId");
            let words = words(started.get("words"));
            let blocked = text(&started, "linkBackBlocked");
            let mut line = format!(
                "Approve it in Ghostex or on your phone, where it asks \"Let {} link its agents with {}?\", only if it shows these words.",
                dialer.name, giver.name
            );
            if !blocked.is_empty() {
                line.push_str(&format!(" Only one way for now: {blocked}"));
            }
            let _ = this.update(cx, |app, cx| {
                if let Some(job) = app.link_job(run) {
                    job.line = line;
                    job.words = words;
                    cx.notify();
                }
            });
            follow(this, run, dialer, giver, dialer_target, server_id, cx).await;
        })
        .detach();
    }

    fn link_job(&mut self, run: u64) -> Option<&mut LinkJob> {
        self.native_sidebar
            .checks
            .link
            .as_mut()
            .filter(|job| job.run == run)
    }

    /// The pair panel's line and Link these computers button, for the pair `from` → `to` as the
    /// panel shows it. `gap` is a pair with one direction saved (`from` → `to`), where `to` dials.
    pub(super) fn link_pair_controls(
        &self,
        c: &Checks,
        from: &Computer,
        to: &Computer,
        gap: bool,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, Option<AnyElement>)> {
        let pair = (from.id.clone(), to.id.clone());
        let (a, b) = if gap { (to, from) } else { (from, to) };
        if let Some(other) = c
            .link
            .as_ref()
            .filter(|job| !same_pair(&job.pair, &pair.0, &pair.1) && !job.failed && !job.done)
        {
            return Some((
                muted(format!(
                    "Still linking {}. Link these computers once that one is done.",
                    other.names
                ))
                .into_any_element(),
                None,
            ));
        }
        let job = c
            .link
            .as_ref()
            .filter(|job| same_pair(&job.pair, &pair.0, &pair.1));
        let running = job.is_some_and(|job| !job.failed && !job.done);
        // Never a silent nothing: a pair this app can't link says which computer to reconnect.
        if !running && !job.is_some_and(|job| job.done) && !self.can_link_pair(&a.id, &b.id) {
            let away: Vec<&str> = [a, b]
                .into_iter()
                .filter(|m| self.link_pair_target(&m.id).is_none())
                .map(|m| m.name.as_str())
                .collect();
            let line = match away.as_slice() {
                [one] => format!(
                    "This computer isn't connected to {one} right now, so it can't link {} and {}. Reconnect {one} here (its row in the sidebar or Saved computers), then come back to link them.",
                    a.name, b.name
                ),
                _ => format!(
                    "This computer isn't connected to {} or {} right now. Reconnect them here, then come back to link them.",
                    a.name, b.name
                ),
            };
            return Some((muted(line).into_any_element(), None));
        }
        let mut status = v_flex().gap(px(6.));
        match job {
            Some(job) => {
                status = status.child(muted(job.line.clone()));
                if running && !job.words.is_empty() {
                    status = status.child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::app::screenshot_mode::masked_string(
                                job.words.clone(),
                            )),
                    );
                }
            }
            None => {
                status = status.child(muted(format!(
                    "Link {} and {} from here, both ways. Their agents reach each other with no app open. You approve it once.",
                    a.name, b.name
                )));
            }
        }
        let button = (!running && !job.is_some_and(|job| job.done)).then(|| {
            let (a, b, pair) = (a.clone(), b.clone(), pair.clone());
            button(
                if job.is_some() {
                    "Try again"
                } else {
                    "Link these computers"
                },
                2,
                Look::Primary,
                None,
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.start_link_pair(pair.clone(), a.clone(), b.clone(), gap, cx)
            }))
            .into_any_element()
        });
        Some((status.into_any_element(), button))
    }
}

/// The panel shows a pair either way round, depending on which direction its checks saw saved.
fn same_pair(pair: &(String, String), a: &str, b: &str) -> bool {
    (pair.0 == a && pair.1 == b) || (pair.0 == b && pair.1 == a)
}

enum CodeError {
    EasyConnectOff,
    Other(String),
}

/// A computer's pairing code, as `ghostex computer-code` reads it.
async fn read_code(target: Option<GpuiRemoteGxserverRequestTarget>) -> Result<String, CodeError> {
    let answer = crate::app::gx_store::gx_rpc_with_timeout(
        target,
        "/api/remotePairingCode",
        json!({ "openTunnel": true }),
        ASK_TIMEOUT,
    )
    .await
    .map_err(|error| CodeError::Other(error.message))?;
    let Some(entry) = answer.get("easyConnect").filter(|entry| !entry.is_null()) else {
        return Err(CodeError::EasyConnectOff);
    };
    let code = text(entry, "text");
    if code.is_empty() {
        return Err(CodeError::Other(
            "it didn't give one. Update Ghostex there, then try again.".to_string(),
        ));
    }
    Ok(code)
}

/// Follows the link on the computer that dialed until both ways stand, as
/// `ghostex computers add` does.
async fn follow(
    this: gpui::WeakEntity<GhostexGpuiApp>,
    run: u64,
    dialer: Computer,
    giver: Computer,
    target: Option<GpuiRemoteGxserverRequestTarget>,
    server_id: String,
    cx: &mut gpui::AsyncApp,
) {
    let (here, other) = (dialer.name, giver.name);
    let deadline = std::time::Instant::now() + FOLLOW_FOR;
    let mut said_linked = false;
    while std::time::Instant::now() < deadline {
        cx.background_executor().timer(POLL_EVERY).await;
        let alive = this
            .update(cx, |app, _| app.link_job(run).is_some())
            .unwrap_or(false);
        if !alive {
            return;
        }
        let Ok(answer) = crate::app::gx_store::gx_rpc_with_timeout(
            target.clone(),
            "/api/serverLinks",
            json!({ "op": "list" }),
            ASK_TIMEOUT,
        )
        .await
        else {
            continue;
        };
        let row = answer
            .get("links")
            .and_then(Value::as_array)
            .and_then(|rows| rows.iter().find(|row| text(row, "serverId") == server_id))
            .cloned();
        let Some(row) = row else {
            finish(
                &this,
                run,
                format!("The link was removed on {here} before it was approved. Try again."),
                true,
                cx,
            );
            return;
        };
        if text(&row, "state") == "ended" {
            let error = text(&row, "error");
            finish(&this, run, format!("Not linked: {error}"), true, cx);
            return;
        }
        if text(&row, "state") == "linked" {
            said_linked = true;
        }
        if !said_linked {
            continue;
        }
        let flag = |row: &Value, key: &str| row.get(key).and_then(Value::as_bool) == Some(true);
        if flag(&row, "incoming") && flag(&row, "incomingLive") {
            finish(
                &this,
                run,
                format!("{here} and {other} are linked both ways."),
                false,
                cx,
            );
            return;
        }
        let reverse = row.get("reverse").filter(|reverse| !reverse.is_null());
        let (line, words, end) = match reverse {
            Some(reverse) if flag(reverse, "waitsForOwner") => (
                format!(
                    "Linked one way: {here} can use {other}. {other} links back once {here} has an owner."
                ),
                String::new(),
                true,
            ),
            Some(reverse) if flag(reverse, "denied") => (
                format!("Linked one way: {here} can use {other}. Its ask to link back was denied."),
                String::new(),
                true,
            ),
            Some(reverse) if flag(reverse, "refused") => (
                format!(
                    "Linked one way: {here} can use {other}. {}",
                    text(reverse, "error")
                ),
                String::new(),
                true,
            ),
            Some(reverse) if !text(reverse, "error").is_empty() => (
                format!(
                    "Linked one way. {other} couldn't ask to link back yet ({}). It asks again in five minutes.",
                    text(reverse, "error")
                ),
                String::new(),
                false,
            ),
            Some(reverse) => (
                format!(
                    "Linked one way. Now approve \"Let {other} link its agents with {here}?\", only if it shows these words."
                ),
                words(reverse.get("words")),
                false,
            ),
            None => (
                format!("Linked one way: {here} can use {other}. Waiting for the link back."),
                String::new(),
                false,
            ),
        };
        if end {
            finish(&this, run, line, false, cx);
            return;
        }
        let _ = this.update(cx, |app, cx| {
            if let Some(job) = app.link_job(run) {
                job.line = line;
                job.words = words;
                cx.notify();
            }
        });
    }
    finish(
        &this,
        run,
        "Stopped following. The link keeps going: check again to see where it stands.".into(),
        false,
        cx,
    );
}

fn finish(
    this: &gpui::WeakEntity<GhostexGpuiApp>,
    run: u64,
    line: String,
    failed: bool,
    cx: &mut gpui::AsyncApp,
) {
    let _ = this.update(cx, |app, cx| {
        if let Some(job) = app.link_job(run) {
            job.line = line;
            job.words.clear();
            job.failed = failed;
            job.done = !failed;
            // The graph still shows the old links: it asks for a recheck rather than running one,
            // which would close this pair and its line.
            if !failed {
                app.native_sidebar.checks.stale = true;
            }
            cx.notify();
        }
    });
}

fn text(row: &Value, key: &str) -> String {
    row.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn words(value: Option<&Value>) -> String {
    value
        .and_then(Value::as_array)
        .map(|words| {
            words
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .unwrap_or_default()
}
