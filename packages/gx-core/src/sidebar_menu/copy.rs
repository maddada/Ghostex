//! A session menu's Copy submenu: Copy ID first, then Copy Details, Copy Link, and every link or
//! name of the session's work.

use crate::sidebar_view::view::SessionRow;

use super::clipboard::{session_details_text, session_link_text, session_mention_text};
use super::commands::{message, MenuCommand};
use super::group::MenuGroup;
use super::item::MenuItem;

/// The Copy submenu's first row, Copy Reference (Copy ID before 2026-11-25), or `None` while the machine's daemon id is not known yet,
/// since a mention without the ref reaches nobody.
///
/// CDXC:ContextMenus 2026-11-12 DECISION:
/// User: "i want a new Copy ID that let's me just copy the id and name of an agent so i can mention it in other chats" (2026-10-28), then (2026-11-12) "move Copy ID to sit directly above Tag As": Copy ID leaves the Copy submenu and is a row of the session menu itself, right above Tag As. It copies `[<session title>](<Global Ref>)` (`session_mention` in gx-protocol), which the chats draw as the session's agent pill; dropping a session row on a chat's composer types the same text. The phone's long-press menu matches.
/// Since 2026-11-15 it was a button in the menu's quick row beside Rename and Pin instead (CDXC:ContextMenus 2026-11-15 in session.rs `full_menu`).
///
/// CDXC:ContextMenus 2026-11-18 DECISION:
/// User: "please move copy id to the top of the copy menu item in the context menu for a session in the sidebar and move Popup to be the 3rd button after rename and pin". Copy ID is the first row of the Copy submenu again (`copy_submenu`), and the quick row's third button is the desktop's Open in a Popup (`gx_store/sidebar_menus.rs`) instead. Supersedes the 2026-11-15 quick-row placement.
///
/// CDXC:SessionChat 2026-11-25 DECISION:
/// User, on the references page: "make threads and session say Copy Reference". It still copies
/// `[<session title>](<Global Ref>)`; every kind's row has the one name now
/// (gx-chat-core transcript/item_references.rs).
pub(crate) fn copy_id_row(row: &SessionRow, group: &MenuGroup<'_>) -> Option<MenuItem> {
    session_mention_text(row, &group.details())
        .filter(|text| !text.trim().is_empty())
        .map(|text| named_copy_row("Ghostex Session ID", "hash", &text).with_letter('g'))
}

/// A row that copies `text`; the copied notice says its label.
fn named_copy_row(label: &str, icon: &str, text: &str) -> MenuItem {
    MenuItem::row(
        label,
        icon,
        MenuCommand::command(message::copy_named_text(text, label)),
    )
}

/// The agent's own name for its Session ID row: "Claude", "Codex", "Grok", or a custom ACP
/// agent's display name.
fn agent_session_id_owner(row: &SessionRow) -> Option<String> {
    let built_in = row
        .agent_icon
        .as_deref()
        .and_then(crate::sidebar_view::agents::agent_name_by_icon)
        .filter(|name| *name != "Browser");
    let name = built_in
        .map(str::to_string)
        .or_else(|| row.menu_facts.agent_name.clone())?;
    let name = name.trim();
    let name = [" (cloud)", " Build", " CLI"]
        .iter()
        .fold(name, |name, suffix| {
            name.strip_suffix(suffix).unwrap_or(name)
        })
        .trim();
    (!name.is_empty()).then(|| name.to_string())
}

/// The Copy submenu's "<Agent> Session ID" row: the agent's own id for this conversation (what
/// `claude --resume <id>` or `codex resume <id>` take), or `None` while the session has none.
///
/// CDXC:ContextMenus 2026-12-22 DECISION:
/// User: "please allow me to copy the id of the session from the agent provider tool itself (claude sdk etc) if possible ... call it "Claude Session ID" or "Codex Session ID" etc. (based on name of that agent tool". It sits right after Copy Reference and is left out, never disabled, while the session has no provider id. It reads the row's live `agentSessionId`, so after a resume, fork, /clear or account switch it copies the new one. The phone's Copy submenu matches.
pub(crate) fn copy_agent_session_id_row(row: &SessionRow) -> Option<MenuItem> {
    let id = row
        .menu_facts
        .agent_session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty())?;
    let owner = agent_session_id_owner(row)?;
    let label = format!("{owner} {}", ghostex_i18n::tr("Session ID"));
    let mut item = named_copy_row(&label, "hash", id).with_letter('c');
    item.agent_icon = row.agent_icon.clone();
    Some(item)
}

/// The Copy submenu's Copy Link row (`https://ghostex.dev/open/session#<Global Ref>`), or `None`
/// while the machine's daemon id is not known yet.
pub(crate) fn copy_link_row(row: &SessionRow, group: &MenuGroup<'_>) -> Option<MenuItem> {
    session_link_text(row, &group.details())
        .filter(|text| !text.trim().is_empty())
        .map(|text| {
            named_copy_row("Session Link", "link", &text)
                .with_letter('l')
                .with_hotkey("copyFocusedSessionLink")
        })
}

/// The Copy submenu of one row. Copy ID leads (when the daemon id is known) and Copy Details is always there; the other rows only when the session
/// has something for them (a branch from the git probe or work mode, the work-mode links).
///
/// CDXC:ContextMenus 2026-10-09 DECISION:
/// User: Copy Details moves into a Copy submenu next to Copy Branch, Copy Linear ID, Copy PR Link and the like, for normal and work-mode sessions; it stays always available so anyone can hand a session to another agent. Supersedes the 2026-09-26 decision that kept Copy Details under Advanced.
///
/// CDXC:ContextMenus 2026-10-31 DECISION:
/// User (GitHub issue #373): a "Copy link" item next to Copy Details and Copy ID, named Copy Link to match the other Copy rows, and it copies the https page that works where people paste it (`session_page_url` in gx-protocol). Left out when the machine's daemon id is not known yet, since a link without the ref reaches nobody. The phone's Copy submenu matches.
///
/// CDXC:ContextMenus 2026-12-22 DECISION:
/// User: "make the copy buttons list what we are copying better instead of repeating the word copy on each one. Copy Reference -> Ghostex Session ID. Copy Details -> Ghostex Details. same for other cases". Inside the Copy submenu each row names what it copies: Ghostex Session ID, <Agent> Session ID, Ghostex Details, Session Link, Branch Name, Linear ID(s), Linear Issue Link, PR Link, Issue Link, Linear Project Link, claude.ai Link. The submenu keeps the name Copy. Supersedes the "Copy …" row names of the decisions above; elsewhere (thread and message menus) Copy Reference keeps its name. The phone matches.
///
/// CDXC:ContextMenus 2026-12-25 DECISION:
/// User: "C -> C should copy Claude Session ID here. C -> G should copy Ghostex Session ID". So C is always the agent's own Session ID, whichever agent it is and whether or not its name has a C, and G always the Ghostex Session ID, never Ghostex Details (D). Every row names its letter itself, in every language, and none passes to another row: with no agent id yet, C does nothing. The submenu names C too, so C, C works in a translated menu. This supersedes the letter I that Ghostex Session ID had since 2026-12-24.
pub(crate) fn copy_submenu(id: &str, row: &SessionRow, group: &MenuGroup<'_>) -> MenuItem {
    let mut children: Vec<MenuItem> = copy_id_row(row, group).into_iter().collect();
    children.extend(copy_agent_session_id_row(row));
    let details = "Ghostex Details";
    children.push(
        MenuItem::row(
            details,
            "copy",
            MenuCommand::command(message::copy_session_details(
                id,
                &session_details_text(row, &group.details()),
                details,
            )),
        )
        .with_letter('d'),
    );
    if let Some(link) = copy_link_row(row, group) {
        children.push(link);
    }
    let mut copy_row = |letter: char, label: &str, icon: &str, text: Option<String>| {
        if let Some(text) = text.filter(|text| !text.trim().is_empty()) {
            children.push(named_copy_row(label, icon, &text).with_letter(letter));
        }
    };
    copy_row(
        'b',
        "Branch Name",
        "git-branch",
        row.menu_facts.branch.clone(),
    );
    let work = row.work.as_ref();
    let linear_issues = work
        .map(|work| work.linear_issues.as_slice())
        .unwrap_or(&[]);
    // Several issues shipped in one PR copy as one comma-joined line, which is what a PR title or
    // a Linear search takes.
    copy_row(
        'i',
        if linear_issues.len() > 1 {
            "Linear IDs"
        } else {
            "Linear ID"
        },
        "hash",
        (!linear_issues.is_empty()).then(|| {
            linear_issues
                .iter()
                .map(|issue| issue.identifier.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        }),
    );
    copy_row(
        'n',
        "Linear Issue Link",
        "link",
        joined_lines(
            linear_issues
                .iter()
                .filter_map(|issue| issue.url.as_deref()),
        ),
    );
    copy_row(
        'p',
        "PR Link",
        "git-pull-request",
        work.and_then(|work| work.pull_request.as_ref())
            .and_then(|pr| pr.url.clone()),
    );
    copy_row(
        's',
        "Issue Link",
        "circle-dot",
        joined_lines(
            work.map(|work| work.github_issues.as_slice())
                .unwrap_or(&[])
                .iter()
                .filter_map(|issue| issue.url.as_deref()),
        ),
    );
    copy_row(
        'j',
        "Linear Project Link",
        "box",
        work.and_then(|work| work.linear_project.as_ref())
            .and_then(|project| project.url.clone()),
    );
    // The claude.ai conversation a Claude cloud session's row is linked to.
    copy_row(
        'a',
        "claude.ai Link",
        "link",
        row.claude_cloud
            .as_ref()
            .and_then(|cloud| cloud.url.clone()),
    );
    MenuItem::submenu("Copy", "copy", children).with_letter('c')
}

fn joined_lines<'a>(values: impl Iterator<Item = &'a str>) -> Option<String> {
    let values: Vec<&str> = values.filter(|value| !value.trim().is_empty()).collect();
    (!values.is_empty()).then(|| values.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{MachineId, SessionKey};
    use crate::sidebar_menu::clipboard::MORE_DETAILS_LINE;

    fn row() -> SessionRow {
        SessionRow {
            key: Some(SessionKey {
                machine: MachineId::Local,
                project_id: "P3lv0".to_string(),
                session_id: "G7hgi".to_string(),
            }),
            alias: "Model and effort inventory for agent CLIs".to_string(),
            agent_icon: Some("claude".to_string()),
            ..SessionRow::default()
        }
    }

    fn group(server_id: Option<&str>) -> MenuGroup<'static> {
        MenuGroup {
            group_id: "P3lv0",
            storage_id: "P3lv0",
            title: "Ghostex",
            is_remote: false,
            remote_machine_name: None,
            is_stale: false,
            can_create_session_group: false,
            can_focus_mode: false,
            project: None,
            can_remove_project: false,
            git_remote_origin_url: None,
            server_id: server_id.map(str::to_string),
            agent_place: Default::default(),
        }
    }

    /// The submenu's rows as (label, copied text).
    fn copied(group: &MenuGroup<'_>) -> Vec<(String, String)> {
        copy_submenu("G7hgi", &row(), group)
            .children
            .unwrap_or_default()
            .into_iter()
            .map(|child| {
                let message = child
                    .command
                    .as_ref()
                    .map(MenuCommand::to_json)
                    .unwrap_or_default();
                let message = &message["message"];
                let text = message["text"]
                    .as_str()
                    .or_else(|| message["detailsText"].as_str())
                    .unwrap_or_default()
                    .to_string();
                (child.label.unwrap_or_default(), text)
            })
            .collect()
    }

    /// What `letter` picks in the submenu, by its label.
    fn picked(row: &SessionRow, letter: char) -> Option<String> {
        let rows: Vec<_> = copy_submenu("G7hgi", row, &group(Some("S90")))
            .children
            .unwrap_or_default()
            .iter()
            .map(MenuItem::to_json)
            .collect();
        let letters = crate::menu_letters::MenuRowLetters::new(&rows, str::to_string);
        let (index, _) = letters.picks(letter)?;
        rows[index]["label"].as_str().map(str::to_string)
    }

    #[test]
    fn c_is_the_agents_id_and_g_the_ghostex_id_for_every_agent() {
        for (icon, label) in [
            ("claude", "Claude Session ID"),
            ("codex", "Codex Session ID"),
            ("antigravity-cli", "Antigravity Session ID"),
        ] {
            let mut row = row();
            row.agent_icon = Some(icon.to_string());
            row.menu_facts.agent_session_id = Some("0195-abc".to_string());
            row.menu_facts.branch = Some("main".to_string());
            assert_eq!(picked(&row, 'c').as_deref(), Some(label));
            assert_eq!(picked(&row, 'g').as_deref(), Some("Ghostex Session ID"));
            assert_eq!(picked(&row, 'd').as_deref(), Some("Ghostex Details"));
            assert_eq!(picked(&row, 'l').as_deref(), Some("Session Link"));
            assert_eq!(picked(&row, 'b').as_deref(), Some("Branch Name"));
        }
    }

    #[test]
    fn a_missing_copy_row_leaves_its_letter_dead() {
        assert_eq!(picked(&row(), 'c'), None);
        assert_eq!(picked(&row(), 'b'), None);
    }

    #[test]
    fn copy_id_copies_a_mention() {
        let item = copy_id_row(&row(), &group(Some("S90"))).expect("a Copy ID row");
        assert_eq!(item.label.as_deref(), Some("Ghostex Session ID"));
        let message = item
            .command
            .as_ref()
            .map(MenuCommand::to_json)
            .unwrap_or_default();
        assert_eq!(
            message["message"]["text"],
            "[Model and effort inventory for agent CLIs](S90:P3lv0:G7hgi)"
        );
        assert!(copy_id_row(&row(), &group(None)).is_none());
    }

    #[test]
    fn copy_link_copies_the_page_under_copy_details() {
        let rows = copied(&group(Some("S90")));
        assert_eq!(rows[0].0, "Ghostex Session ID");
        assert_eq!(rows[1].0, "Ghostex Details");
        assert_eq!(
            rows[2],
            (
                "Session Link".to_string(),
                "https://ghostex.dev/open/session#S90:P3lv0:G7hgi".to_string()
            )
        );
    }

    #[test]
    fn copy_link_waits_for_the_daemon_id() {
        let labels: Vec<String> = copied(&group(None)).into_iter().map(|row| row.0).collect();
        assert_eq!(labels, vec!["Ghostex Details".to_string()]);
    }

    #[test]
    fn copy_details_ends_by_pointing_at_ghostex_agents() {
        let rows = copied(&group(Some("S90")));
        let details = &rows[1].1;
        assert_eq!(details.lines().last(), Some(MORE_DETAILS_LINE));
        assert!(details.contains("Global Ref: S90:P3lv0:G7hgi"));
        assert!(!details.contains('$'), "no skill reference: {details}");
        assert!(MORE_DETAILS_LINE.contains("`ghostex agents`"));
    }
}
