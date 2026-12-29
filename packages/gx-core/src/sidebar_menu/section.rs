//! A section heading's context menu (Parked and Autopilot).

use serde_json::json;

use crate::sidebar_view::view::{GroupView, SectionView};
use crate::sidebar_view::SectionId;

use super::capabilities::can_sleep;
use super::commands::{message, MenuCommand};
use super::item::MenuItem;

/// The menu a right click on a section heading opens, or `None` for a heading that has none.
///
/// CDXC:Sessions 2026-10-09 DECISION:
/// User: right-clicking the Parked header offers Sleep All and Close All. Both act on every parked session of the project, the ones a collapsed heading hides too.
pub(crate) fn section_menu(
    group: &GroupView,
    section: &SectionView,
    menu_panels: bool,
) -> Option<Vec<MenuItem>> {
    if section.id == SectionId::Autopilot {
        return menu_panels.then(|| {
            vec![MenuItem::row(
                "Autopilot Settings…",
                "settings",
                MenuCommand::host(json!({ "type": "openAutopilotSettings" })),
            )]
        });
    }
    if section.id != SectionId::Parked {
        return None;
    }
    // A chat whose computer is out of reach takes neither.
    let away: Vec<&String> = (group.core.sessions.iter())
        .filter(|session| (session.row.is_out_of_reach).unwrap_or(group.core.is_stale))
        .map(|session| &session.row.sidebar_session_id)
        .collect();
    let member_ids: Vec<String> = (section.member_ids.iter())
        .filter(|id| !away.contains(id))
        .cloned()
        .collect();
    if member_ids.is_empty() {
        return None;
    }
    let sleepable: Vec<String> = group
        .core
        .sessions
        .iter()
        .filter(|session| {
            member_ids
                .iter()
                .any(|id| *id == session.row.sidebar_session_id)
                && !session.row.is_browser
                && can_sleep(&session.row)
        })
        .map(|session| session.row.sidebar_session_id.clone())
        .collect();
    Some(vec![
        MenuItem::row(
            "Sleep All",
            "moon",
            MenuCommand::command(message::sleep_sessions(&sleepable)),
        )
        .with_disabled(sleepable.is_empty()),
        MenuItem::separator(),
        MenuItem::row(
            "Close All",
            "x",
            MenuCommand::command(message::close_sessions(&member_ids, "sectionCloseAll")),
        )
        .with_danger()
        .with_confirm(),
    ])
}
