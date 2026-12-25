//! Session daemons whose gxserver is gone for good, ended at startup.
//!
//! CDXC:Resources 2026-11-05 WHY:
//! Resources listed 24 `zmx` processes under Orphaned / Detached (pids 47354, 47398, 47446, …).
//! Each was `zmx run S78-…`, `S7n-…` or `S6m-…`: session daemons of isolated test gxservers
//! (`GHOSTEX_HOME` under agent-work, their own port) that agents started for proofs on Oct 30
//! and 31 and then deleted with their homes. Every gxserver shares the user's zmx socket folder,
//! and a stopped gxserver leaves its daemons running on purpose (a sleeping session must survive
//! a restart), but only the owning server ends its unowned daemons
//! (`end_unowned_zmx_session_daemons` touches its own name prefix), so once a home was deleted
//! nothing could ever end them. The user: "look into this pls and fix".
//!
//! A daemon of another server id is ended only when its gxserver can never come back: the
//! `GHOSTEX_GXSERVER_AUTH_TOKEN_FILE` the daemon itself was started with names a gxserver state
//! folder that no longer exists, or one whose `identity.json` now names another server id (no row
//! of that server can own the name). A folder that exists with the same server id, a token path
//! of another shape, a daemon whose environment is unreadable, or a folder on a volume that is not
//! mounted keeps its daemon: that server may still restore the session.
//! SEE-ALSO: wire_cycle.rs (`end_unowned_zmx_session_daemons`), resources_snapshot.rs (Orphaned / Detached).

use std::path::{Component, Path};

use serde_json::json;

use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};

use super::process_identity::zmx_daemon_processes;
use super::process_owner::{
    path_in_root, process_environment_value, root_seen_by, AUTH_TOKEN_FILE_ENV,
};
use super::wire_cycle::{
    read_process_snapshot, same_run_daemon, terminate_verified_zmx_session_daemons,
    VerifiedZmxDaemon,
};

/// Ends every live session daemon of another gxserver whose state folder is gone for good. Runs beside the unowned-daemon pass at startup.
///
/// CDXC:Zmx 2026-12-25 WHY:
/// Only the very process that was judged stranded is ended, by pid and start time, never by its session name. Ending by name took the first process so named, and on 2026-12-24 that was the user's real chat while its double ran in a sealed box: starting test gxservers ended two coordinator chats at 14:04:11 and one of them again at 19:24:20 and 19:29:41 (process_owner.rs). The socket is left to zmx for the same reason: a name's socket here may be another daemon's.
pub(crate) fn end_stranded_zmx_session_daemons(logger: &GxserverLogger, server_id: &str) {
    let Ok(ps_output) = read_process_snapshot() else {
        return;
    };
    let processes = zmx_daemon_processes(&ps_output);
    let (stranded, reasons): (Vec<VerifiedZmxDaemon>, Vec<&'static str>) = processes
        .iter()
        .filter_map(|(pid, name)| stranded_daemon(*pid, name, server_id))
        .unzip();
    if stranded.is_empty() {
        return;
    }
    let outcomes = terminate_verified_zmx_session_daemons(&stranded);
    for ((daemon, reason), outcome) in stranded.into_iter().zip(reasons).zip(outcomes) {
        #[cfg(target_os = "macos")]
        if outcome.is_ok()
            && !processes
                .iter()
                .any(|(pid, name)| *name == daemon.name && *pid != daemon.pid)
        {
            // The launchd job goes by name too, so it stays while another process has the name.
            super::cleanup_macos_zmx_launchd_job(&daemon.name);
        }
        let _ = logger.log(GxserverLogInput {
            level: LogLevel::Warn,
            event: match outcome {
                Ok(_) => "strandedSessionDaemonEnded",
                Err(_) => "strandedSessionDaemonEndFailed",
            }
            .to_string(),
            server_id: Some(server_id.to_string()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: Some(match &outcome {
                Ok(_) => format!("A session terminal of another Ghostex server was still running after {reason}, so it was ended."),
                Err(error) => format!("A session terminal of another Ghostex server is still running after {reason} and could not be ended: {error}"),
            }),
            details: Some(json!({ "providerSessionId": daemon.name, "pid": daemon.pid })),
        });
    }
}

/// The daemon `pid` as a stranded one, with the reason, or `None` when its gxserver may still want it.
fn stranded_daemon(
    pid: i64,
    name: &str,
    server_id: &str,
) -> Option<(VerifiedZmxDaemon, &'static str)> {
    let owner = foreign_session_server_id(name, server_id)?;
    same_run_daemon(pid, name, || {
        let token_file = process_environment_value(pid, AUTH_TOKEN_FILE_ENV)?;
        stranded_owner_reason(owner, Path::new(&token_file), &root_seen_by(pid))
    })
}

/// The server id of a well-formed `<server>-<project>-<session>` zmx name when it is not this server's.
fn foreign_session_server_id<'a>(zmx_name: &'a str, server_id: &str) -> Option<&'a str> {
    let mut parts = zmx_name.split('-');
    let (owner, project, session) = (parts.next()?, parts.next()?, parts.next()?);
    (parts.next().is_none()
        && owner != server_id
        && crate::ids::is_gxserver_server_id(owner)
        && crate::ids::is_gxserver_project_id(project)
        && crate::ids::is_gxserver_session_id(session))
    .then_some(owner)
}

/// Why the gxserver behind `auth_token_file` can never restore a session of `owner`, or `None` when it might. The path is looked up below `seen_root`, the file system the daemon itself sees.
fn stranded_owner_reason(
    owner: &str,
    auth_token_file: &Path,
    seen_root: &Path,
) -> Option<&'static str> {
    if !auth_token_file.is_absolute()
        || auth_token_file.file_name()? != "token"
        || auth_token_file.parent()?.file_name()? != "auth"
    {
        return None;
    }
    // Unreadable (the daemon just ended, or may not be looked into) proves nothing.
    if !seen_root.is_dir() {
        return None;
    }
    let root = auth_token_file.parent()?.parent()?;
    let seen = path_in_root(seen_root, root);
    match std::fs::read_to_string(seen.join("identity.json")) {
        Ok(text) => {
            let value: serde_json::Value = serde_json::from_str(&text).ok()?;
            let current = value.get("serverId")?.as_str()?;
            (crate::ids::is_gxserver_server_id(current) && current != owner)
                .then_some("its Ghostex state folder was reset")
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => (!seen.exists()
            && on_present_volume_in(seen_root, root))
        .then_some("its Ghostex state folder was deleted"),
        Err(_) => None,
    }
}

/// False when the deepest folder of `path` that still exists is the root or a mount parent (`/Volumes`, `/media/<user>`, …): the folder may only be on a disk that is not mounted right now.
pub(crate) fn on_present_volume(path: &Path) -> bool {
    on_present_volume_in(Path::new("/"), path)
}

fn on_present_volume_in(seen_root: &Path, path: &Path) -> bool {
    let Some(existing) = path
        .ancestors()
        .find(|ancestor| path_in_root(seen_root, ancestor).is_dir())
    else {
        return false;
    };
    let names: Vec<_> = existing
        .components()
        .filter_map(|component| match component {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    !matches!(
        names.as_slice(),
        [] | ["Volumes"]
            | ["media"]
            | ["media", _]
            | ["mnt"]
            | ["run", "media"]
            | ["run", "media", _]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server_root(home: &Path, server_id: Option<&str>) -> std::path::PathBuf {
        let root = home.join("state").join("gxserver");
        std::fs::create_dir_all(root.join("auth")).expect("root");
        if let Some(server_id) = server_id {
            std::fs::write(
                root.join("identity.json"),
                format!(
                    "{{\"createdAt\":\"2026-10-30T07:00:00.000Z\",\"serverId\":\"{server_id}\"}}\n"
                ),
            )
            .expect("identity");
        }
        root
    }

    #[test]
    fn only_well_formed_names_of_other_servers_are_candidates() {
        assert_eq!(
            foreign_session_server_id("S78-P4z2j-G8swm", "S90"),
            Some("S78")
        );
        assert_eq!(foreign_session_server_id("S90-P3lv0-G9jt7", "S90"), None);
        assert_eq!(foreign_session_server_id("S78-P4z2j-G8swm-x", "S90"), None);
        assert_eq!(foreign_session_server_id("S78-P4z2j", "S90"), None);
        assert_eq!(
            foreign_session_server_id("scratch-P4z2j-G8swm", "S90"),
            None
        );
        assert_eq!(foreign_session_server_id("S78-project-G8swm", "S90"), None);
    }

    #[test]
    fn a_deleted_state_folder_strands_its_daemons() {
        let parent = tempfile::tempdir().expect("tempdir");
        let home = parent.path().join("gx-home");
        let root = server_root(&home, Some("S78"));
        let token = root.join("auth").join("token");
        assert_eq!(
            stranded_owner_reason("S78", &token, Path::new("/")),
            None,
            "a live home keeps its daemons"
        );
        std::fs::remove_dir_all(&home).expect("delete home");
        assert_eq!(
            stranded_owner_reason("S78", &token, Path::new("/")),
            Some("its Ghostex state folder was deleted")
        );
    }

    #[test]
    fn a_state_folder_now_owned_by_another_server_strands_its_daemons() {
        let home = tempfile::tempdir().expect("tempdir");
        let root = server_root(home.path(), Some("S12"));
        assert_eq!(
            stranded_owner_reason("S78", &root.join("auth").join("token"), Path::new("/")),
            Some("its Ghostex state folder was reset")
        );
    }

    #[test]
    fn a_sleeping_servers_daemons_survive() {
        // The folder is there and still names the daemon's server: that server, running or not, may restore the session.
        let home = tempfile::tempdir().expect("tempdir");
        let root = server_root(home.path(), Some("S78"));
        assert_eq!(
            stranded_owner_reason("S78", &root.join("auth").join("token"), Path::new("/")),
            None
        );
    }

    #[test]
    fn unclear_ownership_keeps_the_daemon() {
        let home = tempfile::tempdir().expect("tempdir");
        let root = server_root(home.path(), None);
        let token = root.join("auth").join("token");
        assert_eq!(
            stranded_owner_reason("S78", &token, Path::new("/")),
            None,
            "no identity yet"
        );
        std::fs::write(root.join("identity.json"), "not json").expect("identity");
        assert_eq!(
            stranded_owner_reason("S78", &token, Path::new("/")),
            None,
            "unreadable identity"
        );
        assert_eq!(
            stranded_owner_reason(
                "S78",
                Path::new("relative/state/gxserver/auth/token"),
                Path::new("/")
            ),
            None
        );
        assert_eq!(
            stranded_owner_reason(
                "S78",
                &home.path().join("gone").join("token"),
                Path::new("/")
            ),
            None,
            "not an auth/token path"
        );
        assert_eq!(
            stranded_owner_reason(
                "S78",
                Path::new("/Volumes/ghostex-not-mounted-0d9e/gx-home/state/gxserver/auth/token"),
                Path::new("/")
            ),
            None,
            "a disk that is not mounted"
        );
    }

    #[test]
    fn mount_parents_are_not_present_volumes() {
        assert!(!on_present_volume(Path::new(
            "/Volumes/ghostex-not-mounted-0d9e/a/b"
        )));
        assert!(!on_present_volume(Path::new(
            "/ghostex-not-a-folder-0d9e/a"
        )));
        let home = tempfile::tempdir().expect("tempdir");
        assert!(on_present_volume(
            &home.path().join("deleted").join("state")
        ));
    }

    /// The user's real chat, a double of it whose server is gone, and only the double ends: the lost coordinator chats of 2026-12-24.
    #[test]
    fn only_the_stranded_process_of_a_name_is_ended() {
        use crate::zmx::wire_cycle::verified_daemon_tests::{end, fake_daemon};
        let folder = tempfile::tempdir().expect("tempdir");
        let name = "S78-P4z2j-G8swm";
        let real_token = server_root(&folder.path().join("real"), Some("S78")).join("auth/token");
        let copy_home = folder.path().join("copy");
        let copy_token = server_root(&copy_home, Some("S78")).join("auth/token");
        let real = fake_daemon(folder.path(), name, Some(&real_token));
        let double = fake_daemon(folder.path(), name, Some(&copy_token));
        let (real_pid, double_pid) = (i64::from(real.id()), i64::from(double.id()));
        let judged = |pid: i64| stranded_daemon(pid, name, "S90");
        assert!(judged(real_pid).is_none() && judged(double_pid).is_none());

        std::fs::remove_dir_all(&copy_home).expect("delete the copy");
        assert!(judged(real_pid).is_none(), "the real chat is not stranded");
        let (daemon, _) = judged(double_pid).expect("the double is stranded");
        assert_eq!(daemon.pid, double_pid);
        // Reaped beside the signals: a zombie of this test keeps its start time.
        let reaped = std::thread::spawn(move || {
            let mut double = double;
            let _ = double.wait();
        });
        assert_eq!(
            terminate_verified_zmx_session_daemons(&[daemon]),
            vec![Ok("terminated".to_string())]
        );
        reaped.join().expect("the double ended");
        assert!(
            judged(real_pid).is_none()
                && crate::zmx::wire_cycle::same_run_daemon(real_pid, name, || Some(())).is_some(),
            "the real chat still runs"
        );
        end(real);
    }

    /// A state folder that only exists in the file system the daemon sees is not a deleted one.
    #[test]
    fn a_folder_is_looked_up_where_the_daemon_sees_it() {
        let seen = tempfile::tempdir().expect("tempdir");
        server_root(&seen.path().join("tmp/box-home"), Some("S78"));
        let token = Path::new("/tmp/box-home/state/gxserver/auth/token");
        assert_eq!(stranded_owner_reason("S78", token, seen.path()), None);
        assert_eq!(
            stranded_owner_reason("S78", token, &seen.path().join("ended")),
            None,
            "a file system that cannot be read"
        );
    }
}
