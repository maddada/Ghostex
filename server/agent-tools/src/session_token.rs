//! How a process in a Ghostex session holds its session's own `gxs_` token.
//!
//! CDXC:Security 2026-12-29 WHY:
//! The token used to be in the environment itself, which every program of the session inherits and any process listing with environments (`ps` with its `e` option, `env`, `/proc/<pid>/environ`) prints, so listing processes put the keys of every open session into a chat or a log. The environment now names a file that only this account may open, and the token is read from it. This stops accidents only: another program of the same user can still open the file, the documented same-user limit (ai/security-tokens-and-approvals.md).
//! Sessions started by an older Ghostex have the value in [`VALUE_ENV`] and outlive the update, so it is still read when no file is named. It can go once no session can still run that was started before the first release with [`FILE_ENV`].
//! A file that is named and can't be read is never "no token": the session ended, and falling back to the user's token file would let what it left running act as the user.
//! SEE-ALSO: server/src/security/session_token_files.rs (who writes the file), server/src/ghostex_cli/rpc.rs `read_local_gxserver_auth_token`, server/src/agent_hooks/ancestor_session.rs.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Names the file that holds the session's token.
pub const FILE_ENV: &str = "GHOSTEX_SESSION_TOKEN_FILE";
/// The token itself in sessions an older Ghostex started, or [`IN_FILE`] beside [`FILE_ENV`].
pub const VALUE_ENV: &str = "GHOSTEX_SESSION_TOKEN";
/// Fixed value set in [`VALUE_ENV`] beside [`FILE_ENV`]. Keeps running sessions working with an
/// older `ghostex`; never a token of its own.
pub const IN_FILE: &str = "gxs_in-file";
const PREFIX: &str = "gxs_";

/// Whether `value` has the form of a session token (and is not [`IN_FILE`]).
pub fn is_token(value: &str) -> bool {
    value.starts_with(PREFIX) && value != IN_FILE
}

/// What a set of variables says about the session's token. No `Debug`: it holds the token.
#[derive(Clone, PartialEq, Eq)]
pub enum Held {
    /// No session's variables.
    None,
    /// The session's key file is missing or unreadable: its session has ended.
    Ended,
    Token {
        token: String,
        /// The file it was read from.
        file: Option<PathBuf>,
    },
}

impl Held {
    pub fn token(self) -> Option<String> {
        match self {
            Held::Token { token, .. } => Some(token),
            Held::None | Held::Ended => None,
        }
    }

    pub fn is_token(&self) -> bool {
        matches!(self, Held::Token { .. })
    }

    /// Whether this process says it is a session's, also one that has ended: gxserver refuses that
    /// one, so it must never be taken for a process outside every session, which is the user's.
    pub fn is_of_a_session(&self) -> bool {
        !matches!(self, Held::None)
    }
}

/// The token this process holds.
pub fn held() -> Held {
    held_in(|key| std::env::var(key).ok())
}

/// The token the variables `get` answers for hold (another process's environment).
pub fn held_in(get: impl Fn(&str) -> Option<String>) -> Held {
    let read = |key: &str| {
        get(key)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    };
    if let Some(file) = read(FILE_ENV).map(PathBuf::from) {
        return match read_file(&file) {
            Some(token) => Held::Token {
                token,
                file: Some(file),
            },
            None => Held::Ended,
        };
    }
    match read(VALUE_ENV) {
        Some(token) if token == IN_FILE => Held::Ended,
        Some(token) if token.starts_with(PREFIX) => Held::Token { token, file: None },
        _ => Held::None,
    }
}

/// The token in `file`, when it holds one.
pub fn read_file(file: &Path) -> Option<String> {
    let text = std::fs::read_to_string(file).ok()?;
    let token = text.trim();
    is_token(token).then(|| token.to_string())
}

/// The variable this process names a session's token with, readable or not.
pub fn named_by() -> Option<&'static str> {
    [FILE_ENV, VALUE_ENV]
        .into_iter()
        .find(|key| std::env::var(key).is_ok_and(|value| !value.trim().is_empty()))
}

/// Both variables for a program that is to speak with `token`; `None` takes one away. When a file
/// is named, [`VALUE_ENV`] holds [`IN_FILE`], which keeps running sessions working with an older
/// `ghostex`.
pub fn variables(token: &str, file: Option<&Path>) -> [(&'static str, Option<OsString>); 2] {
    match file {
        Some(file) => [
            (FILE_ENV, Some(file.as_os_str().to_owned())),
            (VALUE_ENV, Some(OsString::from(IN_FILE))),
        ],
        None => [(FILE_ENV, None), (VALUE_ENV, Some(OsString::from(token)))],
    }
}

/// The path of a token file as `auth/security.json` keeps it: inside the auth folder, or beside
/// it when it starts with `../`. Written without the `..`, because a sandbox that closes the auth
/// folder also closes every path that leads through it.
pub fn saved_file_path(auth_dir: &Path, saved: &str) -> PathBuf {
    match (saved.strip_prefix("../"), auth_dir.parent()) {
        (Some(beside), Some(parent)) => parent.join(beside),
        _ => auth_dir.join(saved),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held_with(variables: &[(&str, &str)]) -> Held {
        held_in(|key| {
            variables
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.to_string())
        })
    }

    #[test]
    fn the_named_file_is_read_and_wins_over_an_inherited_value() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.key");
        std::fs::write(&file, "gxs_from_file\n").unwrap();
        let named = file.to_str().unwrap();
        assert!(held_with(&[(FILE_ENV, named), (VALUE_ENV, "gxs_value")])
            .token()
            .is_some_and(|token| token == "gxs_from_file"));
        assert!(held_with(&[(FILE_ENV, named), (VALUE_ENV, IN_FILE)])
            .token()
            .is_some_and(|token| token == "gxs_from_file"));
    }

    #[test]
    fn a_session_of_an_older_ghostex_still_holds_its_value() {
        assert!(held_with(&[(VALUE_ENV, " gxs_value ")])
            .token()
            .is_some_and(|token| token == "gxs_value"));
        assert!(held_with(&[(FILE_ENV, " "), (VALUE_ENV, "gxs_value")]).is_token());
        assert!(held_with(&[(VALUE_ENV, "something else")]) == Held::None);
        assert!(held_with(&[]) == Held::None);
    }

    #[test]
    fn a_named_file_without_a_token_is_an_ended_session_never_none() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("a.key");
        let named = file.to_str().unwrap();
        assert!(held_with(&[(FILE_ENV, named)]) == Held::Ended);
        assert!(held_with(&[(FILE_ENV, named), (VALUE_ENV, "gxs_value")]) == Held::Ended);
        assert!(held_with(&[(FILE_ENV, named), (VALUE_ENV, IN_FILE)]) == Held::Ended);
        std::fs::write(&file, "the owner's token").unwrap();
        assert!(held_with(&[(FILE_ENV, named)]) == Held::Ended);
        std::fs::write(&file, IN_FILE).unwrap();
        assert!(held_with(&[(FILE_ENV, named)]) == Held::Ended);
    }

    #[test]
    fn the_in_file_value_alone_is_never_a_token_or_missing_session() {
        assert!(!is_token(IN_FILE));
        assert!(is_token("gxs_real"));
        assert!(held_with(&[(VALUE_ENV, IN_FILE)]) == Held::Ended);
        assert!(held_with(&[(VALUE_ENV, IN_FILE)]).is_of_a_session());
        assert!(held_with(&[(VALUE_ENV, " gxs_in-file ")]) == Held::Ended);
        assert!(held_with(&[(FILE_ENV, " "), (VALUE_ENV, IN_FILE)]) == Held::Ended);
    }

    #[test]
    fn a_program_gets_the_in_file_value_beside_a_file_and_the_token_without_one() {
        let with_file = variables("gxs_a", Some(Path::new("/keys/a.key")));
        assert!(with_file[0] == (FILE_ENV, Some("/keys/a.key".into())));
        assert!(with_file[1] == (VALUE_ENV, Some(IN_FILE.into())));
        let without = variables("gxs_a", None);
        assert!(without[0] == (FILE_ENV, None) && without[1] == (VALUE_ENV, Some("gxs_a".into())));
    }

    #[test]
    fn a_saved_file_beside_the_auth_folder_has_no_parent_step_in_its_path() {
        let auth = Path::new("/state/gxserver/auth");
        assert_eq!(
            saved_file_path(auth, "session-keys/a.key"),
            Path::new("/state/gxserver/auth/session-keys/a.key")
        );
        assert_eq!(
            saved_file_path(auth, "../closed/a.key"),
            Path::new("/state/gxserver/closed/a.key")
        );
    }
}
