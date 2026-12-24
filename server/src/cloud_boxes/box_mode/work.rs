//! `ghostex box work-status` (D13): uncommitted or unpushed work in the box's checkouts keeps the
//! box from being deleted until the user pushes it or deletes anyway.

use std::path::Path;

use ghostex_gx_protocol::cloud_box::{BoxCheckoutWork, BoxWorkStatus};

use super::git::git;
use super::state;

fn checkout_work(path: &Path, placed: &state::Placed) -> Result<BoxCheckoutWork, String> {
    let uncommitted_files = git(path, &["status", "--porcelain"])?
        .lines()
        .filter_map(|line| line.get(3..))
        .filter(|file| {
            let absolute = path.join(file.trim_matches('"'));
            !placed
                .secret_files
                .iter()
                .any(|secret| Path::new(&secret.path) == absolute)
        })
        .count() as u64;
    // Commits no remote has. A branch with no upstream that adds nothing to what was fetched
    // counts zero; "all of the branch's history" would make every fresh branch look unpushed.
    let unpushed_commits = if git(path, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok() {
        git(path, &["rev-list", "--count", "HEAD", "--not", "--remotes"])?
            .parse::<u64>()
            .map_err(|error| error.to_string())?
    } else {
        // A repository without a first commit.
        0
    };
    Ok(BoxCheckoutWork {
        path: path.to_string_lossy().into_owned(),
        branch: git(path, &["rev-parse", "--abbrev-ref", "HEAD"])
            .ok()
            .filter(|name| name != "HEAD"),
        uncommitted_files,
        unpushed_commits,
    })
}

/// An error when git can't tell what a checkout holds: home then keeps the box ("can't be
/// checked", D13) instead of deleting it as clean.
pub(crate) fn run_work_status() -> Result<BoxWorkStatus, String> {
    state::require_ticket()?;
    let placed = state::read_placed()?;
    let checkouts: Vec<BoxCheckoutWork> = placed
        .checkouts
        .iter()
        .map(Path::new)
        .filter(|path| path.exists())
        .map(|path| checkout_work(path, &placed))
        .collect::<Result<_, _>>()?;
    Ok(BoxWorkStatus {
        has_unpushed_work: checkouts
            .iter()
            .any(|work| work.uncommitted_files > 0 || work.unpushed_commits > 0),
        checkouts,
    })
}
