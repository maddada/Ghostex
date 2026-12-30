//! The file each session reads its own `gxs_` token from; its environment holds only the path
//! (`ghostex_agent_tools::session_token`, which reads it).

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use ghostex_agent_tools::session_token::{read_file, saved_file_path};

use super::persist::write_file_private;

/// Inside the auth folder, 0700.
const FOLDER: &str = "session-keys";
/// Beside the auth folder, 0300: see [`SessionTokenFiles::new_file`].
const API_CHAT_FOLDER: &str = "../session-keys-api";

#[derive(Clone, Debug)]
pub(super) struct SessionTokenFiles {
    auth_dir: PathBuf,
}

impl SessionTokenFiles {
    pub(super) fn new(auth_dir: &Path) -> Self {
        Self {
            auth_dir: auth_dir.to_path_buf(),
        }
    }

    /// A name for a session's file, as `security.json` keeps it. The session keeps it for good, so
    /// what outlives a restart of its terminal reads the present token.
    ///
    /// CDXC:Security 2026-12-29 WHY:
    /// A GBot API chat takes text from outside, and its Codex runs in a sandbox that may read everything except Ghostex's private folders, the auth folder among them (agents/home_secret_folders.rs `gxserver_private_paths`). Codex's sandbox can't open one file inside a folder it closes (measured with codex-cli 0.180.0), and in an open folder such a chat could read every other session's token, which it can't today. So these chats' files are beside the auth folder, under names that can't be guessed, in a folder that can be passed through but not listed; inside the sandbox its mode can't be changed either.
    /// Not on Windows: there the folder could be listed, and no sandbox there closes the auth folder to `ghostex` (Codex GBots are refused, Claude's rules bind only its file tools).
    /// Only their files are there, because a folder that can't be listed can't be deleted with `rm -rf` either: it goes with its last file.
    pub(super) fn new_file(api_chat: bool) -> String {
        let folder = if api_chat && cfg!(unix) {
            API_CHAT_FOLDER
        } else {
            FOLDER
        };
        format!("{folder}/{}.key", uuid::Uuid::new_v4().simple())
    }

    pub(super) fn path(&self, file: &str) -> PathBuf {
        saved_file_path(&self.auth_dir, file)
    }

    pub(super) fn write(&self, file: &str, token: &str) -> io::Result<()> {
        let path = self.path(file);
        if let Some(folder) = path.parent() {
            make_private_folder(folder, file.starts_with(API_CHAT_FOLDER))?;
        }
        write_file_private(&path, token.as_bytes())
    }

    pub(super) fn remove(&self, file: &str) {
        let path = self.path(file);
        let _ = fs::remove_file(&path);
        if file.starts_with(API_CHAT_FOLDER) {
            // Only when it is empty.
            let _ = path.parent().map(fs::remove_dir);
        }
    }

    /// At gxserver's start: every session's file holds the session's token again (one may have
    /// been lost, or be behind the save of a renewed one), and files of sessions that are gone go.
    /// Returns `(token, file)` for any live session whose file name an older gxserver forgot.
    pub(super) fn bring_up_to_date(
        &self,
        sessions: &[(String, Option<String>)],
    ) -> Vec<(String, String)> {
        for (token, file) in sessions {
            let Some(file) = file else { continue };
            if read_file(&self.path(file)).as_deref() != Some(token) {
                if let Err(error) = self.write(file, token) {
                    eprintln!("[gxserver] could not write a session's key file: {error}");
                }
            }
        }
        // By content, not by name: a file an older gxserver forgot the name of may still be read by
        // a running session.
        let mut recovered = Vec::new();
        for entry in fs::read_dir(self.path(FOLDER)).into_iter().flatten() {
            let Ok(entry) = entry else { continue };
            // A write that was cut off leaves its temporary file, with a token in it.
            let held = read_file(&entry.path())
                .filter(|_| entry.path().extension().is_some_and(|kind| kind == "key"));
            if let Some((token, saved_file)) = held
                .as_ref()
                .and_then(|held| sessions.iter().find(|(token, _)| token == held))
            {
                if saved_file.is_none() && !recovered.iter().any(|(seen, _)| seen == token) {
                    if let Some(name) = entry.file_name().to_str() {
                        recovered.push((token.clone(), format!("{FOLDER}/{name}")));
                    }
                }
            } else {
                let _ = fs::remove_file(entry.path());
            }
        }
        recovered
    }
}

/// `folder` for this account alone; one that can't be made so is an error, before any key is in it.
#[cfg_attr(not(unix), allow(unused_variables))]
fn make_private_folder(folder: &Path, unlisted: bool) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if unlisted { 0o300 } else { 0o700 };
        fs::set_permissions(folder, fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    crate::platform::owner_only::restrict_dir_or_fail(folder).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::security::{Principal, SecurityState, SessionRole};

    // Failures here never print a token: `assert!` on a comparison, not `assert_eq!`.

    struct Keys {
        _temp: tempfile::TempDir,
        auth_dir: PathBuf,
        state: SecurityState,
    }

    impl Keys {
        fn new() -> Self {
            let temp = tempfile::tempdir().unwrap();
            let auth_dir = temp.path().join("gxserver/auth");
            fs::create_dir_all(&auth_dir).unwrap();
            let state = SecurityState::load(&auth_dir, "S1").unwrap();
            Self {
                _temp: temp,
                auth_dir,
                state,
            }
        }

        /// What a gxserver restart keeps.
        fn restart(&mut self) {
            self.state = SecurityState::load(&self.auth_dir, "S1").unwrap();
        }

        fn start(&self, session: &str) -> String {
            self.state
                .renew_session_token("P1", session, SessionRole::Agent, false)
                .unwrap()
        }

        fn file(&self, session: &str) -> PathBuf {
            self.state.session_token_file("P1", session).unwrap()
        }

        fn is_session(&self, token: &str, session: &str) -> bool {
            matches!(
                self.state.session_tokens.resolve(token),
                Some(Principal::Session { session_id, .. }) if session_id == session
            )
        }
    }

    impl Drop for Keys {
        /// A folder that can't be listed can't be removed with the test's own.
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(
                    saved_file_path(&self.auth_dir, API_CHAT_FOLDER),
                    fs::Permissions::from_mode(0o700),
                );
            }
        }
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn only_this_account_may_open_a_key_file() {
        let keys = Keys::new();
        let token = keys.start("G1");
        let file = keys.file("G1");
        assert!(read_file(&file).is_some_and(|held| held == token));
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
    }

    #[test]
    fn a_session_started_again_reads_its_new_token_at_the_same_path() {
        let keys = Keys::new();
        let first = keys.start("G1");
        let file = keys.file("G1");
        let second = keys.start("G1");
        assert!(first != second);
        assert_eq!(keys.file("G1"), file);
        assert!(read_file(&file).is_some_and(|held| held == second));
        assert!(keys.state.session_tokens.resolve(&first).is_none());
        assert!(keys.is_session(&second, "G1"));
    }

    #[test]
    fn a_start_that_finds_the_session_running_changes_nothing() {
        let keys = Keys::new();
        let token = keys.start("G1");
        let file = keys.file("G1");
        let again = keys
            .state
            .issue_session_token("P1", "G1", SessionRole::Agent, false)
            .unwrap();
        assert!(again == token && keys.file("G1") == file);
        assert!(read_file(&file).is_some_and(|held| held == token));
    }

    #[test]
    fn the_file_goes_with_its_session_and_only_that_one() {
        let keys = Keys::new();
        keys.start("G1");
        keys.start("G2");
        let (ended, open) = (keys.file("G1"), keys.file("G2"));
        keys.state.revoke_session_token("P1", "G1");
        assert!(!ended.exists() && open.exists());
        assert!(keys.state.session_token_file("P1", "G1").is_none());
    }

    #[test]
    fn a_gxserver_restart_keeps_the_keys_of_running_sessions_and_clears_what_is_left_over() {
        let mut keys = Keys::new();
        let token = keys.start("G1");
        let other = keys.start("G2");
        let (file, lost) = (keys.file("G1"), keys.file("G2"));
        let left_over = file.with_file_name("left-over.key");
        fs::write(&left_over, "gxs_of_no_session").unwrap();
        let cut_off = file.with_extension("json.tmp-1");
        fs::write(&cut_off, &token).unwrap();
        fs::remove_file(&lost).unwrap();
        keys.restart();
        assert!(read_file(&file).is_some_and(|held| held == token));
        assert!(keys.is_session(&token, "G1"));
        assert!(read_file(&lost).is_some_and(|held| held == other));
        assert!(!left_over.exists() && !cut_off.exists());
    }

    /// A session an older gxserver started has no file; it must go on with the token it holds.
    #[test]
    fn a_session_from_before_the_files_keeps_its_token_until_it_starts_again() {
        let mut keys = Keys::new();
        let older = r#"{"version":1,"sessionTokens":[{"token":"gxs_older","projectId":"P1","sessionId":"G1","role":"agent"}]}"#;
        fs::write(super::super::persist::security_file(&keys.auth_dir), older).unwrap();
        keys.restart();
        assert!(keys.is_session("gxs_older", "G1"));
        assert!(keys.state.session_token_file("P1", "G1").is_none());
        let renewed = keys.start("G1");
        assert!(keys.state.session_tokens.resolve("gxs_older").is_none());
        assert!(read_file(&keys.file("G1")).is_some_and(|held| held == renewed));
    }

    /// Makes every write of `path` fail, whoever runs the test.
    fn block(path: &Path) {
        let _ = fs::remove_file(path);
        fs::create_dir(path).unwrap();
    }

    #[test]
    fn a_new_token_that_cannot_be_saved_leaves_the_session_its_earlier_one() {
        let keys = Keys::new();
        let token = keys.start("G1");
        block(&super::super::persist::security_file(&keys.auth_dir));
        assert!(keys.start("G1") == token);
        assert!(keys.is_session(&token, "G1"));
        assert!(read_file(&keys.file("G1")).is_some_and(|held| held == token));
    }

    #[test]
    fn a_new_token_whose_file_cannot_be_written_is_taken_back_and_not_saved() {
        let mut keys = Keys::new();
        let token = keys.start("G1");
        block(&keys.file("G1"));
        assert!(keys.start("G1") == token);
        assert_eq!(fs::read_dir(keys.auth_dir.join(FOLDER)).unwrap().count(), 1);
        fs::remove_dir(keys.file("G1")).unwrap();
        keys.restart();
        assert!(keys.is_session(&token, "G1"));
        assert!(read_file(&keys.file("G1")).is_some_and(|held| held == token));
    }

    /// Its commands and its Native host go on with the token they have.
    #[test]
    fn a_start_that_finds_the_session_running_and_fails_leaves_its_token() {
        for saving_fails in [true, false] {
            let mut keys = Keys::new();
            let token = keys.start("G1");
            let saved = super::super::persist::security_file(&keys.auth_dir);
            let blocked = if saving_fails {
                saved.clone()
            } else {
                keys.file("G1")
            };
            block(&blocked);
            let again = keys
                .state
                .issue_session_token("P1", "G1", SessionRole::Agent, false);
            assert!(again.is_ok_and(|again| again == token));
            assert!(keys.is_session(&token, "G1"));
            fs::remove_dir(&blocked).unwrap();
            if saving_fails {
                // The next save of anything.
                keys.state.save().unwrap();
            }
            keys.restart();
            assert!(keys.is_session(&token, "G1"));
            assert!(read_file(&keys.file("G1")).is_some_and(|held| held == token));
        }
    }

    /// Without a file there is nothing to start such a session with, so the start is told.
    #[test]
    fn a_failed_start_gives_no_session_a_token_nobody_saved() {
        let mut keys = Keys::new();
        let saved = super::super::persist::security_file(&keys.auth_dir);
        let older = r#"{"version":1,"sessionTokens":[{"token":"gxs_older","projectId":"P1","sessionId":"G1","role":"agent"}]}"#;
        fs::write(&saved, older).unwrap();
        keys.restart();
        block(&saved);
        for session in ["G1", "G2"] {
            let start = keys
                .state
                .renew_session_token("P1", session, SessionRole::Agent, false);
            assert!(start.is_err());
            assert!(keys.state.session_token_file("P1", session).is_none());
        }
        assert!(keys.is_session("gxs_older", "G1"));
        assert!(keys.state.session_tokens.held("P1", "G2").is_none());
        assert!(!keys.auth_dir.join(FOLDER).exists());
    }

    /// Going back a version drops the names from `security.json`, not the sessions.
    #[test]
    fn a_running_sessions_file_stays_when_an_older_gxserver_forgot_its_name() {
        let mut keys = Keys::new();
        let token = keys.start("G1");
        let file = keys.file("G1");
        let saved = super::super::persist::security_file(&keys.auth_dir);
        let mut json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&saved).unwrap()).unwrap();
        let entry = json["sessionTokens"][0].as_object_mut().unwrap();
        entry.remove("file");
        entry.remove("channelSecretFromToken");
        fs::write(&saved, json.to_string()).unwrap();
        keys.restart();
        assert!(read_file(&file).is_some_and(|held| held == token));
        assert!(keys.is_session(&token, "G1"));
        assert_eq!(keys.file("G1"), file);
        let renewed = keys.start("G1");
        assert_eq!(keys.file("G1"), file);
        assert!(read_file(&file).is_some_and(|held| held == renewed));
        keys.state.revoke_session_token("P1", "G1");
        assert!(!file.exists());
    }

    #[cfg(unix)]
    #[test]
    fn an_api_chats_file_can_be_read_by_path_but_not_found() {
        let keys = Keys::new();
        let token = keys
            .state
            .renew_session_token("P1", "G1", SessionRole::Agent, true)
            .unwrap();
        let file = keys.file("G1");
        let folder = file.parent().unwrap();
        assert!(!file.starts_with(&keys.auth_dir));
        assert_eq!((mode(&file), mode(folder)), (0o600, 0o300));
        assert!(read_file(&file).is_some_and(|held| held == token));
        // A second chat, and a renewal inside the folder that can't be listed.
        let renewed = keys
            .state
            .renew_session_token("P1", "G1", SessionRole::Agent, true)
            .unwrap();
        assert!(renewed != token && read_file(&file).is_some_and(|held| held == renewed));
        keys.state
            .renew_session_token("P1", "G2", SessionRole::Agent, true)
            .unwrap();
        assert_eq!(keys.file("G2").parent(), Some(folder));
        keys.state.revoke_session_token("P1", "G2");
        assert!(read_file(&file).is_some());
        // SAFETY: only reads this process's user id.
        if unsafe { libc::geteuid() } != 0 {
            assert!(fs::read_dir(folder).is_err());
        }
        keys.state.revoke_session_token("P1", "G1");
        assert!(!folder.exists());
    }

    #[test]
    fn a_session_fails_to_issue_when_its_key_file_cannot_be_written() {
        let keys = Keys::new();
        // A regular file where `session-keys/` would be created blocks writing the key file.
        fs::write(keys.auth_dir.join(FOLDER), "not a folder").unwrap();
        assert!(keys
            .state
            .issue_session_token("P1", "G1", SessionRole::Agent, false)
            .is_err());
        assert!(keys.state.session_tokens.held("P1", "G1").is_none());
        assert!(keys.state.session_token_file("P1", "G1").is_none());
    }
}
