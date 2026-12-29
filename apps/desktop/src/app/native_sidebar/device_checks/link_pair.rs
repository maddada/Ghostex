//! Connect two computers to each other from a third one that reaches both: Settings › Devices'
//! Connect to… on a pair this app is not part of (or not the owner side of).
//!
//! CDXC:RemotePairing 2026-12-17 DECISION:
//! User (W578, after Link these computers ran on a pair and the graph still showed it one-way or
//! not connected): "i'm still not able to connect computers to each other from a 3rd computer ...
//! i should be able to do this!!!!". Earlier, 2026-12-16: "i want u to fix my ability from the
//! windows machine to connect macbook 14 to arch machine headlessly for both ... i selected
//! "connect to" and picked the macbook 14 but nothing happened". The graph's arrows are saved
//! computers (one computer can open the other's chats and terminals), so the pair's button now
//! adds each missing direction the way the phone's Link computers does (link_computers.rs): the
//! computer that is added gives its code, the other connects to it through the owner-only ask
//! (CDXC:RemotePairing 2026-12-17 in server/src/remote_access/connect_back.rs), and this app
//! approves that on the first with its usual Approve. Nothing is let in by this alone: this app
//! acts only where each computer let it manage it (one "Let <this computer> manage <computer>?"
//! there, and the line says where). This replaces the agents-only server link of 2026-12-16
//! (`ghostex computers add`), which the arrows never showed and which a computer refuses from
//! one it already has through the app; that link stays a terminal command for computers with no
//! app.
//! SEE-ALSO: apps/desktop/src/app/link_computers.rs, apps/mobile/app/src/machines/linkComputers.ts
//! (the phone's side).

use super::*;
use crate::app::model::GpuiRemoteGxserverRequestTarget;

/// Numbers every link this app starts, so a task left from a closed Devices page never writes
/// into a newer link's line.
static NEXT_RUN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A link this page started between two computers, and the line it shows for it.
#[derive(Clone, Debug, Default)]
pub(super) struct LinkJob {
    /// The pair under review, as `Checks::pair` holds it.
    pub(super) pair: (String, String),
    /// "<computer> and <computer>", for another pair's panel while this one runs.
    pub(super) names: String,
    pub(super) line: String,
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

    /// Whether `a` and `b` match `job`'s pair in either order.
    pub(super) fn has_link_job(c: &Checks, from: &str, to: &str) -> bool {
        c.link
            .as_ref()
            .is_some_and(|job| same_pair(&job.pair, from, to))
    }

    /// Whether Connect both ways can run for this pair from here.
    pub(super) fn can_link_pair(&self, a: &str, b: &str) -> bool {
        a != b && self.link_pair_target(a).is_some() && self.link_pair_target(b).is_some()
    }

    /// `a` adds `b`; unless `one_way` (`b` already has `a`), `b` then adds `a`.
    pub(super) fn start_link_pair(
        &mut self,
        pair: (String, String),
        a: Computer,
        b: Computer,
        one_way: bool,
        cx: &mut Context<Self>,
    ) {
        self.start_link_pair_directions(pair, a, b, true, !one_way, cx);
    }

    /// Adds the missing direction(s) between `a` and `b`:
    /// - `add_ab`: `a` adds `b` (`b` gives its code, `a` connects to `b`).
    /// - `add_ba`: `b` adds `a` (`a` gives its code, `b` connects to `a`).
    pub(super) fn start_link_pair_directions(
        &mut self,
        pair: (String, String),
        a: Computer,
        b: Computer,
        add_ab: bool,
        add_ba: bool,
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
        if !add_ab && !add_ba {
            return;
        }
        let run = NEXT_RUN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let first_host = if add_ab { &b.name } else { &a.name };
        checks.link = Some(LinkJob {
            pair,
            names: format!("{} and {}", a.name, b.name),
            line: format!(
                "Connecting {} and {}… (preparing {first_host})",
                a.name, b.name
            ),
            run,
            ..Default::default()
        });
        cx.notify();
        // The web build reaches no computer for pairing (`connected_for_pairing`), so it never
        // gets here; it has no owner keys to approve with either.
        #[cfg(not(ghostex_web))]
        let clicked = std::time::Instant::now();
        #[cfg(not(ghostex_web))]
        cx.spawn(async move |this, cx| {
            use crate::app::link_computers::{self as link, LinkEnd, pending_id_of};
            let background = cx.background_executor().clone();
            let a = LinkEnd {
                name: a.name,
                target: target_a,
            };
            let b = LinkEnd {
                name: b.name,
                target: target_b,
            };
            // (host, joiner): the joiner adds the host.
            let mut ways = Vec::new();
            if add_ab {
                ways.push((b.clone(), a.clone()));
            }
            if add_ba {
                ways.push((a.clone(), b.clone()));
            }
            for (host, joiner) in ways {
                set_line(&this, run, format!("Preparing {}…", host.name), cx);
                let added: Result<(), String> = async {
                    let code = link::code_of(&host, &background).await?;
                    set_line(
                        &this,
                        run,
                        format!("Connecting {} to {}…", joiner.name, host.name),
                        cx,
                    );
                    let asked = link::ask_to_connect(&joiner, code).await?;
                    let pending_id = pending_id_of(&asked).unwrap_or_default();
                    set_line(
                        &this,
                        run,
                        format!("Approving {} on {}…", joiner.name, host.name),
                        cx,
                    );
                    link::approve_on(&host, &joiner.name, &pending_id, &background).await?;
                    set_line(
                        &this,
                        run,
                        format!("Saving {} on {}…", host.name, joiner.name),
                        cx,
                    );
                    link::wait_added(&joiner, &host.name, &pending_id, &background).await
                }
                .await;
                if let Err(message) = added {
                    finish(&this, run, message, true, cx);
                    return;
                }
            }
            let saved_message = match (add_ab, add_ba) {
                (true, true) => format!(
                    "Saved connections between {} and {}. Checking status…",
                    a.name, b.name
                ),
                (true, false) => format!("Saved {} on {}. Checking status…", b.name, a.name),
                (false, true) => format!("Saved {} on {}. Checking status…", a.name, b.name),
                (false, false) => return,
            };
            finish(&this, run, saved_message, false, cx);
            // Both come in with the others, as computers connected to this one do.
            let _ = this.update(cx, |app, cx| {
                for end in [a, b] {
                    if let Some(target) = end.target {
                        app.join_after_connecting(&target.machine_id, clicked, cx);
                    }
                }
            });
        })
        .detach();
        #[cfg(ghostex_web)]
        let _ = (target_a, target_b, add_ab, add_ba);
    }

    fn link_job(&mut self, run: u64) -> Option<&mut LinkJob> {
        self.native_sidebar
            .checks
            .link
            .as_mut()
            .filter(|job| job.run == run)
    }

    /// The pair panel's line and Connect both ways button, for the pair `from` → `to` as the
    /// panel shows it. `gap` is a pair with one direction saved (`from` → `to`), where `to` adds
    /// `from`.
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
                    "Still connecting {}. Connect these two once that is done.",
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
        // Never a silent nothing: a pair this app can't connect says which computer to reconnect.
        if !running && !job.is_some_and(|job| job.done) && !self.can_link_pair(&a.id, &b.id) {
            let away: Vec<&str> = [a, b]
                .into_iter()
                .filter(|m| self.link_pair_target(&m.id).is_none())
                .map(|m| m.name.as_str())
                .collect();
            let line = match away.as_slice() {
                [one] => format!(
                    "This computer isn't connected to {one} right now, so it can't connect {} and {}. Reconnect {one} here (its row in the sidebar or Saved computers), then come back.",
                    a.name, b.name
                ),
                _ => format!(
                    "This computer isn't connected to {} or {} right now. Reconnect them here, then come back.",
                    a.name, b.name
                ),
            };
            return Some((muted(line).into_any_element(), None));
        }
        let status = match job {
            Some(job) => muted(job.line.clone()),
            None if gap => muted(format!(
                "Let {} open {} too, from here. This computer approves it for you where it manages both.",
                a.name, b.name
            )),
            None => muted(format!(
                "Connect {} and {} to each other from here, so each can open the other. This computer approves it for you where it manages both.",
                a.name, b.name
            )),
        };
        let button = (!running && !job.is_some_and(|job| job.done)).then(|| {
            let (a, b, pair) = (a.clone(), b.clone(), pair.clone());
            button(
                if job.is_some() {
                    "Try again"
                } else {
                    "Connect both ways"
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

pub(super) fn is_pair(job: &LinkJob, a: &str, b: &str) -> bool {
    same_pair(&job.pair, a, b)
}

/// The panel shows a pair either way round, depending on which direction its checks saw saved.
fn same_pair(pair: &(String, String), a: &str, b: &str) -> bool {
    (pair.0 == a && pair.1 == b) || (pair.0 == b && pair.1 == a)
}

#[cfg_attr(ghostex_web, allow(dead_code))]
fn set_line(
    this: &gpui::WeakEntity<GhostexGpuiApp>,
    run: u64,
    line: String,
    cx: &mut gpui::AsyncApp,
) {
    let _ = this.update(cx, |app, cx| {
        if let Some(job) = app.link_job(run) {
            job.line = line;
            cx.notify();
        }
    });
}

#[cfg_attr(ghostex_web, allow(dead_code))]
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
            job.failed = failed;
            job.done = !failed;
            if !failed {
                app.native_sidebar.checks.stale = true;
                if app.native_sidebar.checks.open {
                    if app.native_sidebar.checks.busy || app.native_sidebar.checks.running.is_some()
                    {
                        app.native_sidebar.checks.pending_refresh = true;
                    } else {
                        app.request_device_checks(true, cx);
                    }
                }
            }
            cx.notify();
        }
    });
}
