//! Whether a cloud start would get its code from GitHub, asked before Claude Code runs. Why:
//! `UPLOAD_QUESTION` in crate::cloud_runner.

use super::remote::{repo_access, Login, RepoAccess};
use crate::cloud_runner::NOT_FROM_GITHUB;

/// Refuses a start whose Claude account can't read `repo` on GitHub. Without a clear answer a
/// start the user made goes on (Claude Code still asks before it uploads, and the start stops
/// there), and an agent's subworker does not: nobody watches it, and "don't ask again" would
/// upload work that was never pushed.
pub(super) fn check(
    login: Result<Login, String>,
    repo: Option<&str>,
    subworker: bool,
) -> Result<(), String> {
    let access = match (&login, repo) {
        (Ok(login), Some(repo)) => repo_access(login, repo),
        _ => RepoAccess::Unknown,
    };
    match access {
        RepoAccess::Readable => Ok(()),
        RepoAccess::NotReadable => Err(NOT_FROM_GITHUB.to_string()),
        RepoAccess::Unknown if subworker => Err(format!(
            "Ghostex could not check that this Claude account reads the repository from GitHub, so nothing was started or uploaded. {}",
            // Waiting helps only when Claude's servers gave no answer.
            login.err().unwrap_or_else(|| "Try again in a minute.".to_string())
        )),
        RepoAccess::Unknown => Ok(()),
    }
}
