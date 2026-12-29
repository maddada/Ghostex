//! Why the last read of a linked PR or merge request got no answer (`gh` or `glab` missing or
//! signed out, the host unreachable), so a watched link can say that checking it fails instead of
//! staying quiet (issue #1736). Memory only: the next read that answers clears it.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::SessionLinkRef;

/// The last unanswered read of each link, by its web URL.
fn errors() -> &'static Mutex<HashMap<String, String>> {
    static ERRORS: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    ERRORS.get_or_init(Default::default)
}

/// Remembers why the read of the link at `url` got no answer.
pub(crate) fn note_link_read_error(url: &str, error: String) {
    if let Ok(mut errors) = errors().lock() {
        let key = url.trim_end_matches('/').to_ascii_lowercase();
        let prev = errors.insert(key, error.clone());
        if prev.as_deref() != Some(error.as_str()) {
            super::note_presentation_changed();
        }
    }
}

/// The read of the link at `url` answered.
pub(crate) fn clear_link_read_error(url: &str) {
    if let Ok(mut errors) = errors().lock() {
        if errors
            .remove(&url.trim_end_matches('/').to_ascii_lowercase())
            .is_some()
        {
            super::note_presentation_changed();
        }
    }
}

/// Whether a program named `name` is on the PATH Ghostex runs `gh` and `glab` with.
fn program_on_path(name: &str) -> bool {
    std::env::split_paths(&crate::managed_tools::run::job_path(&[]))
        .any(|folder| folder.join(name).is_file() || folder.join(format!("{name}.exe")).is_file())
}

/// The pass skipped reading these links because their CLI is missing or signed out
/// (`gh_cli_is_available`, `glab_cli_is_available`): each says which, so a watched one shows it.
pub(crate) fn note_cli_unavailable(links: &[SessionLinkRef]) {
    let gh = program_on_path("gh");
    let glab = program_on_path("glab");
    for link in links {
        let (url, error) = match link {
            SessionLinkRef::Gitlab { host, .. } => {
                (
                    link.web_url(),
                    if glab {
                        format!("glab isn't signed in to {host}. Run glab auth login --hostname {host}.")
                    } else {
                        "GitLab CLI (glab) isn't installed on this computer.".to_string()
                    },
                )
            }
            _ => (
                link.github_url(),
                if gh {
                    "gh isn't signed in. Run gh auth login.".to_string()
                } else {
                    "GitHub CLI (gh) isn't installed on this computer.".to_string()
                },
            ),
        };
        if let Some(url) = url {
            note_link_read_error(&url, error);
        }
    }
}

/// Why checking the link fails right now, if it does.
pub(crate) fn link_read_error(link: &SessionLinkRef) -> Option<String> {
    let url = link.github_url().or_else(|| link.web_url())?;
    errors()
        .lock()
        .ok()?
        .get(&url.trim_end_matches('/').to_ascii_lowercase())
        .cloned()
}
