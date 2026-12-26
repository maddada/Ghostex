//! What an agent reads about the boxes: one paragraph in its first instructions, and
//! `ghostex cloud guide`.

use std::path::Path;

use ghostex_gx_cloud::agentbox;
use ghostex_gx_protocol::cloud_box::CloudProviderId;

use super::store;
use super::{keep_here, limits, project};
use crate::paths::GxserverPaths;

pub(super) const NOT_CONNECTED: &str = "No cloud box service is connected. The user connects one in Settings › Cloud Boxes (`ghostex settings open --tab cloudBoxes`), or you do it for them with a key they give on a private card: `ghostex secret request --label \"Instabox key\" --reason \"<what it is for, in the user's words>\"`, then `ghostex cloud connect instabox --key-stdin --for \"<the same words>\" < <the private file>`.";

/// Instabox (added for: "…") and the like.
fn services(paths: &GxserverPaths) -> Vec<String> {
    project::connected(paths)
        .iter()
        .map(|stored| match stored.row.purpose.as_deref() {
            Some(purpose) => format!("{} (added for: \"{purpose}\")", stored.row.id.label()),
            None => stored.row.id.label().to_string(),
        })
        .collect()
}

/// The paragraph new agents and threads get in a project whose agents may use boxes.
///
/// CDXC:CloudBoxes 2026-12-25 DECISION:
/// User: "give my agent here. knowledge that i have cloud boxes it can run work remotely on to save on local resources", then, asked when agents should use one: "we need good boosts about this i believe that can be used for these cases". So the paragraph tells them the boxes exist and what they were added for, and leaves the start to the user, a Boost or a brief. Only in projects the user allowed ("ask per project"); other projects hear nothing. It and `guide.md` hold facts and options, never a way of working: on the Boosts' texts the user said "you are being VERY perspective on what to do and that will affect the way the user's agent does the work on the remote boxes". What protects the user is in the command (`job::begin`, `source`, `limits`, `project::approval_for`).
pub(crate) fn agent_note(paths: &GxserverPaths, folder: &Path) -> Option<String> {
    if !crate::agentbox::cloud_boxes_enabled() {
        return None;
    }
    let services = services(paths);
    // The projects are read before git is asked: most sessions have none.
    if services.is_empty() || store::projects(paths).ok()?.is_empty() {
        return None;
    }
    let project = project::of_folder(&folder.to_string_lossy()).ok()?;
    store::project(paths, &project.key).ok()??;
    if !matches!(keep_here::kept_by(paths, &project.worktree), Ok(None)) {
        return None;
    }
    Some(format!(
        "The user has cloud boxes for heavy work in this project: {}. `ghostex cloud run -- <command>` runs a command on one with this project's files as they are now, `ghostex cloud look` uses an app there and brings pictures back, and `ghostex cloud guide` has the rest. They cost money, so they are for when the user, a Boost or your brief asks; you can always suggest one.",
        services.join(", ")
    ))
}

/// `ghostex cloud guide`.
pub(super) fn text(paths: &GxserverPaths, cwd: &str) -> String {
    let services = services(paths);
    let here = match project::of_folder(cwd) {
        Err(message) => message,
        Ok(project) if project::is_security_work(&project) => {
            "This worktree holds security work, so nothing of it goes to a box.".to_string()
        }
        Ok(project) if keep_here::check(paths, &project.worktree).is_err() => {
            "This folder is never sent to a Cloud Box. Run commands here, or from a git worktree of your own. Only the user can turn this off.".to_string()
        }
        Ok(project) => match store::project(paths, &project.key) {
            Ok(Some(allowed)) => format!(
                "{} may use the boxes.{}",
                project.name,
                if allowed.images.is_empty() {
                    ""
                } else {
                    " It has a saved box, so a new one starts with its tools installed."
                }
            ),
            _ => format!(
                "{} hasn't used a box yet. Your first run asks the user once: the question waits in the Inbox and on their phone, and the command goes on by itself after a yes. If your command ends first, Ghostex tells you the answer.",
                project.name
            ),
        },
    };
    let mut connected = if services.is_empty() {
        NOT_CONNECTED.to_string()
    } else {
        format!("Connected: {}.", services.join(", "))
    };
    let agentbox = CloudProviderId::from_wire(agentbox::PROVIDER);
    if project::agentbox_ready(paths, Some(&agentbox)).is_ok() {
        connected.push_str(
            " AgentBox is installed: --on agentbox runs in a free box in Docker on this computer.",
        );
    }
    format!(
        "{connected}\n{here}\nToday the boxes cost ${:.2} of the ${:.2} daily limit.\n\n{}",
        limits::spent_today(paths).unwrap_or_default(),
        limits::daily_limit(paths),
        include_str!("guide.md")
    )
}
