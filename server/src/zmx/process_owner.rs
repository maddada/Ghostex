//! Which gxserver a session process (its `zmx run` daemon or its `acp-host`) belongs to.
//!
//! CDXC:Zmx 2026-12-25 WHY:
//! A session name does not say whose process it is. On 2026-12-24 agents ran a gxserver on a private copy of the user's data in a sealed box (bwrap, its own process and mount namespaces), and it woke the coordinator chats a second time under the same names. A box's processes are visible from outside, and both ways of reading them by name went wrong: every test gxserver that started took the double for stranded (its state folder exists only inside the box) and ended the first process with that name, which was the user's real chat; and the real gxserver then left the lost chat down for five minutes because "its" process, the double, was still running. So a process counts as a session's own only when it is not another gxserver's: the `auth` folder its `GHOSTEX_GXSERVER_AUTH_TOKEN_FILE` names, looked up the way that process sees the file system, must be this gxserver's own folder. The folder is compared, not the token file, because a rewritten token is a new file for a moment.
//! Only a proven other owner is left out. A process whose environment or folder cannot be read still counts as the session's: taking a live agent for dead would start a second one on the same conversation (GitHub #786).
//! SEE-ALSO: stranded_daemons.rs, wire_cycle.rs (`zmx_daemon_ownership`), session_tree.rs, process_table_macos.rs. wmx needs none of this: Windows has no such namespaces, and a wmx host is found through its own state folder's lock.

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub(crate) const AUTH_TOKEN_FILE_ENV: &str = "GHOSTEX_GXSERVER_AUTH_TOKEN_FILE";

/// The root folder as `pid` sees it. A process in a sealed box or a container has a file system of its own, where a path from its environment can name another folder than it does here.
#[cfg(not(target_os = "macos"))]
pub(crate) fn root_seen_by(pid: i64) -> PathBuf {
    PathBuf::from(format!("/proc/{pid}/root"))
}

#[cfg(target_os = "macos")]
pub(crate) fn root_seen_by(_pid: i64) -> PathBuf {
    PathBuf::from("/")
}

/// Absolute `path` below `root`.
pub(crate) fn path_in_root(root: &Path, path: &Path) -> PathBuf {
    root.join(path.strip_prefix("/").unwrap_or(path))
}

#[cfg(target_os = "macos")]
pub(crate) fn process_environment_value(pid: i64, name: &str) -> Option<String> {
    super::process_table_macos::process_environment_value(pid, name)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn process_environment_value(pid: i64, name: &str) -> Option<String> {
    let environment = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let prefix = format!("{name}=");
    environment
        .split(|byte| *byte == 0)
        .find_map(|entry| entry.strip_prefix(prefix.as_bytes()))
        .map(|value| String::from_utf8_lossy(value).into_owned())
}

/// Whether `pid` provably belongs to another gxserver than this one.
pub(crate) fn belongs_to_another_server(pid: i64) -> bool {
    belongs_to_another_server_than(pid, &crate::paths::get_gxserver_paths(None).auth_token_file)
}

pub(super) fn belongs_to_another_server_than(pid: i64, own_token_file: &Path) -> bool {
    let Some(token_file) = process_environment_value(pid, AUTH_TOKEN_FILE_ENV) else {
        return false;
    };
    let token_file = Path::new(&token_file);
    if !token_file.is_absolute() {
        return false;
    }
    let folder = |token_file: &Path| {
        let folder = std::fs::metadata(token_file.parent()?).ok()?;
        Some((folder.dev(), folder.ino()))
    };
    match (
        folder(&path_in_root(&root_seen_by(pid), token_file)),
        folder(own_token_file),
    ) {
        (Some(process), Some(own)) => process != own,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zmx::wire_cycle::verified_daemon_tests::{end, fake_daemon};

    fn token_in(home: &Path) -> PathBuf {
        let auth = home.join("state/gxserver/auth");
        std::fs::create_dir_all(&auth).unwrap();
        std::fs::write(auth.join("token"), "t").unwrap();
        auth.join("token")
    }

    #[test]
    fn only_a_process_of_another_state_folder_is_another_servers() {
        let folder = tempfile::tempdir().unwrap();
        let own = token_in(&folder.path().join("own"));
        let copy = token_in(&folder.path().join("copy"));
        let name = "S1b-P1-G1";

        let double = fake_daemon(folder.path(), name, Some(&copy));
        assert!(belongs_to_another_server_than(i64::from(double.id()), &own));
        assert!(!belongs_to_another_server_than(
            i64::from(double.id()),
            &copy
        ));
        end(double);

        // The same folder through a link is still this server's.
        let link = folder.path().join("link");
        std::os::unix::fs::symlink(folder.path().join("own"), &link).unwrap();
        let linked = fake_daemon(
            folder.path(),
            name,
            Some(&link.join("state/gxserver/auth/token")),
        );
        assert!(!belongs_to_another_server_than(
            i64::from(linked.id()),
            &own
        ));
        end(linked);

        // What cannot be proven stays the session's own.
        let unmarked = fake_daemon(folder.path(), name, None);
        assert!(!belongs_to_another_server_than(
            i64::from(unmarked.id()),
            &own
        ));
        end(unmarked);
        let gone = fake_daemon(
            folder.path(),
            name,
            Some(&folder.path().join("gone/state/gxserver/auth/token")),
        );
        assert!(!belongs_to_another_server_than(i64::from(gone.id()), &own));
        end(gone);
    }
}
