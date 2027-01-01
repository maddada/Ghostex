//! The running gxserver's part: keep the login entry in step with the switch, and resume the
//! sessions found at startup.

use std::{sync::Arc, time::Duration};

use super::{
    boot_mark::note_this_boot,
    login_entry,
    resume_after_restart::{find_sessions_to_resume_with_live, resume_sessions, SessionToResume},
    ComputerStartupSettings,
};
use crate::{paths::GxserverPaths, server::AppState};

/// Retry delay only when updating the OS login entry failed.
const RETRY_DELAY: Duration = Duration::from_secs(5);

/// Runs during startup, before clients can connect (their first listing would mark the dead
/// daemons `missing` and erase what this reads). Always saves this boot's mark.
pub(crate) fn find_sessions_to_resume_after_restart(
    paths: &GxserverPaths,
    server_id: &str,
) -> Vec<SessionToResume> {
    find_sessions_to_resume_after_restart_with_live(paths, server_id, None)
}

pub(crate) fn find_sessions_to_resume_after_restart_with_live(
    paths: &GxserverPaths,
    server_id: &str,
    pre_read_live: Option<&std::collections::HashSet<String>>,
) -> Vec<SessionToResume> {
    let restarted = note_this_boot(paths);
    let resume = restarted && ComputerStartupSettings::read(paths).resume_sessions;
    let cut_off = find_sessions_to_resume_with_live(paths, server_id, pre_read_live);
    // CDXC:Coordinators 2026-11-14 DECISION in server/src/coordinators/stopped_by_restart.rs:
    // coordinator threads cut off this way wait for Carry on, unless the switch carries them on.
    if let Ok(db) = crate::storage::open_gxserver_database(paths) {
        let repository = crate::domain::DomainRepository::new(&db, server_id);
        // Q67: only threads that were working; a finished one just stays idle.
        let keys: Vec<_> = cut_off
            .iter()
            .filter(|session| session.was_working())
            .map(SessionToResume::key)
            .collect();
        // Settings > Coordinators "Continue worker threads after Ghostex closes" (W541): not held,
        // so the thread watch continues them as the restart switch would. A coordinator's Control
        // panel can say otherwise for its own.
        let continue_workers = crate::coordinators::continue_workers_after_restart(paths);
        crate::coordinators::note_restart(&repository, &keys, |coordinator| {
            let own = crate::coordinators::control::continues_workers(&db, coordinator);
            !(resume || own.unwrap_or(continue_workers))
        });
    }
    if !resume {
        return Vec::new();
    }
    cut_off
}

pub(crate) fn start_computer_startup(state: Arc<AppState>, to_resume: Vec<SessionToResume>) {
    resume_sessions(state.clone(), to_resume);
    let mut shutdown = state.shutdown_tx.subscribe();
    let mut settings_rx = crate::server::subscribe_shared_settings_changes();
    tokio::spawn(async move {
        let mut applied: Option<bool> = None;
        let mut last_error: Option<String> = None;
        let mut first_pass = true;
        loop {
            if !first_pass {
                if last_error.is_some() {
                    tokio::select! {
                        _ = shutdown.recv() => break,
                        changed = settings_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                        _ = tokio::time::sleep(RETRY_DELAY) => {}
                    }
                } else {
                    tokio::select! {
                        _ = shutdown.recv() => break,
                        changed = settings_rx.changed() => {
                            if changed.is_err() {
                                break;
                            }
                        }
                    }
                }
            }
            first_pass = false;
            let paths = state.paths.clone();
            let wanted = ComputerStartupSettings::read(&paths).start_server;
            if applied == Some(wanted) {
                last_error = None;
                continue;
            }
            let result =
                tokio::task::spawn_blocking(move || login_entry::apply(&paths, wanted)).await;
            match result {
                Ok(Ok(())) => {
                    applied = Some(wanted);
                    last_error = None;
                }
                // Tried again on the retry timer or next settings change; logged once per distinct problem.
                Ok(Err(error)) => {
                    let message = format!("{error:#}");
                    if last_error.as_deref() != Some(message.as_str()) {
                        eprintln!("update the Ghostex login entry failed: {message}");
                        last_error = Some(message);
                    }
                }
                Err(_) => {}
            }
        }
    });
}
