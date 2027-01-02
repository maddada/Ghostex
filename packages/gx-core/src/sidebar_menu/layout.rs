//! The one session menu: which rows a session's menu shows, in what order, under what name and
//! icon, wherever it opens.
//!
//! CDXC:ContextMenus 2026-11-20 DECISION:
//! User: "I'd like the session context menus to be SMALL in the different spots I see them", with
//! consistency "between the chat box and the sidebar", then picked "Apply as shown" (Q4292) on the
//! drawn proposal. Every session menu (the sidebar row, the chat box ⋯, the phone's long-press,
//! chat ⋯ and terminal ⋯) is this one list: a quick row of tiles (Rename first, then the spot's
//! own), the spot's own rows, the shared rows (Coordinator, Mark Thread Done, Copy, Tag As), one
//! More submenu (the shared rows, then the spot's own rare ones) and Close. One name per action, in
//! Title Case; Advanced, Agent and Project became More. Focus, View 1st Message and Generate Title
//! left the menus for the command palette. This supersedes the ChatGPT order (2026-10-01), the
//! quick row with Sleep under Advanced (2026-11-15, Q3420/Q3421) and the chat box's layout A
//! (2026-11-12, native_chat/actions.rs). The phone reads this list through its chat core
//! (`gx_session_menu_layout` in packages/gx-chat-wasm), so its menus cannot drift from it.
//!
//! CDXC:ContextMenus 2026-11-20 DECISION:
//! User: the project right-click menu is "way too long" (17 rows on main), then picked layout A
//! (Q4313) on the drawn proposals, with "New Browser Tab" named "New Tab" and "Rename" named
//! "Edit Project". The project menu follows the session menu's rules from this same list: a tile
//! row (Edit Project, Add Worktree, New Terminal), Copy ›, Organise › (Project Group, Spaces,
//! Move to Workspace), Hide, one More › with everything else (Advanced › Autopilot became More ›
//! Autopilot), then Close Inactive and Close Project. On 2026-11-29 the user took New Tab out of
//! the project's menus ("take away new tab pls from the options for project, no need for it",
//! Q240); every other action stays. `project_menu_layout` is it, for the sidebar (desktop and web) and the
//! phone's project menu.
//!
//! CDXC:ContextMenus 2026-11-20 SEE-ALSO: session.rs (the sidebar fills this list),
//! apps/desktop/src/app/native_chat/actions.rs (the chat box ⋯), apps/mobile/app/src/session-menu/
//! (the phone's three menus), packages/gx-chat-wasm/src/lib.rs (the phone's door to it), project.rs
//! (the sidebar's project menu fills `project_menu_layout`), apps/mobile/app/src/screens/
//! sessions-screen/sidebar-menus.ts `buildProjectMenu` (the phone's).

use ghostex_gx_protocol::coordinator_icon::COORDINATOR_ICON;
use serde_json::{json, Map, Value};

use super::item::MenuItem;

/// Where a session's menu opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionMenuSpot {
    /// The sidebar row's right-click (desktop and web).
    Sidebar,
    /// The chat box's ⋯ (desktop and web).
    ChatBox,
    /// The phone's long-press on a session row.
    PhoneRow,
    /// The phone chat's ⋯.
    PhoneChat,
    /// The phone terminal view's ⋯.
    PhoneTerminal,
}

impl SessionMenuSpot {
    pub const ALL: [SessionMenuSpot; 5] = [
        SessionMenuSpot::Sidebar,
        SessionMenuSpot::ChatBox,
        SessionMenuSpot::PhoneRow,
        SessionMenuSpot::PhoneChat,
        SessionMenuSpot::PhoneTerminal,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SessionMenuSpot::Sidebar => "sidebar",
            SessionMenuSpot::ChatBox => "chatBox",
            SessionMenuSpot::PhoneRow => "phoneRow",
            SessionMenuSpot::PhoneChat => "phoneChat",
            SessionMenuSpot::PhoneTerminal => "phoneTerminal",
        }
    }
}

/// Where a project's menu opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectMenuSpot {
    /// The project header's right-click and ⋯ (desktop and web).
    Sidebar,
    /// The phone's project header menu.
    Phone,
}

impl ProjectMenuSpot {
    pub const ALL: [ProjectMenuSpot; 2] = [ProjectMenuSpot::Sidebar, ProjectMenuSpot::Phone];

    pub fn as_str(self) -> &'static str {
        match self {
            ProjectMenuSpot::Sidebar => "project",
            ProjectMenuSpot::Phone => "phoneProject",
        }
    }
}

/// One row of the list: its one name and icon (and the reverse a toggle reads: Unpin, Wake…).
#[derive(Clone, Copy, Debug)]
pub struct SessionMenuEntry {
    pub id: &'static str,
    /// Empty for a host slot: rows the spot draws itself (the chat box's folded toolbar controls,
    /// its Context window and options), whose words depend on the moment.
    pub label: &'static str,
    pub alt_label: Option<&'static str>,
    /// The shorter name a phone chat's tile shows; screen readers still read `label`.
    pub tile_label: Option<&'static str>,
    pub icon: &'static str,
    pub alt_icon: Option<&'static str>,
    /// The hotkey catalog action whose key the row shows.
    pub hotkey: Option<&'static str>,
    pub danger: bool,
    /// The row asks "Are you sure?" in its own place before it runs (crate::confirm_in_place).
    pub confirm: bool,
}

const fn row(id: &'static str, label: &'static str, icon: &'static str) -> SessionMenuEntry {
    SessionMenuEntry {
        id,
        label,
        alt_label: None,
        tile_label: None,
        icon,
        alt_icon: None,
        hotkey: None,
        danger: false,
        confirm: false,
    }
}

const fn toggle(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    alt_label: &'static str,
    alt_icon: &'static str,
) -> SessionMenuEntry {
    SessionMenuEntry {
        alt_label: Some(alt_label),
        alt_icon: Some(alt_icon),
        ..row(id, label, icon)
    }
}

const fn keyed(mut entry: SessionMenuEntry, hotkey: &'static str) -> SessionMenuEntry {
    entry.hotkey = Some(hotkey);
    entry
}

const fn short_tile(mut entry: SessionMenuEntry, tile_label: &'static str) -> SessionMenuEntry {
    entry.tile_label = Some(tile_label);
    entry
}

const fn danger(mut entry: SessionMenuEntry) -> SessionMenuEntry {
    entry.danger = true;
    entry
}

/// A destructive row that acts at once: it asks "Are you sure?" in its own place first.
const fn confirmed(mut entry: SessionMenuEntry) -> SessionMenuEntry {
    entry.confirm = true;
    danger(entry)
}

const fn host(id: &'static str) -> SessionMenuEntry {
    row(id, "", "")
}

/// Every row any session menu can show, under its one name.
pub const ENTRIES: &[SessionMenuEntry] = &[
    // Shared by every spot.
    keyed(row("rename", "Rename", "pencil"), "renameActiveSession"),
    row("coordinator", "Coordinator", COORDINATOR_ICON),
    toggle(
        "markThreadDone",
        "Mark Thread Done",
        "circle-check",
        "Reopen Thread",
        "rotate-clockwise",
    ),
    // Only for a worker whose coordinator could move away (`Move Coordinator…`).
    toggle(
        "stayHere",
        "Keep on This Computer",
        "device-desktop",
        "Let It Move with Its Coordinator",
        "device-desktop",
    ),
    row("copy", "Copy", "copy"),
    row("tagAs", "Tag As", "tag"),
    keyed(
        toggle("sleep", "Sleep", "moon", "Wake", "player-play"),
        "sleepFocusedSession",
    ),
    keyed(row("fork", "Fork", "git-fork"), "forkSession"),
    keyed(row("fullReload", "Full Reload", "refresh"), "reloadSession"),
    row("switchAccount", "Switch Account", "switch-horizontal"),
    keyed(
        row("delayedSend", "Delayed Send", "clock-check"),
        "delayedSend",
    ),
    keyed(row("note", "Note", "note"), "sessionNote"),
    row("closeAfterDone", "Close After Done", "clock"),
    row("export", "Export", "file-export"),
    row("linkTo", "Link to", "link"),
    row("branches", "Branches", "git-branch"),
    row("makeCoordinator", "Make Coordinator", COORDINATOR_ICON),
    row("postponeBy", "Postpone By", "clock"),
    keyed(confirmed(row("close", "Close", "x")), "closeFocusedSession"),
    // The desktop's own (delete_chat.rs); the phone's menus don't have it.
    confirmed(row("delete", "Delete", "trash")),
    // A spot's own.
    keyed(
        toggle("pin", "Pin", "pin-outline", "Unpin", "pin-filled"),
        "pinFocusedSession",
    ),
    keyed(row("popout", "Popout", "external-link"), "popOutPane"),
    keyed(
        row("voiceCall", "Voice Call", "headset"),
        "voiceCallAboutSession",
    ),
    keyed(
        row("filesLinks", "Files & Links", "link"),
        "toggleChatFilesLinks",
    ),
    row("sideChat", "Side Chat", "message-circle"),
    row("switchToNative", "Switch to Native", "bolt"),
    row("view", "View", "eye"),
    row("stopReading", "Stop Reading", "player-stop"),
    // The phone shows it as Find (`PHONE_LABELS` in its session-menu/layout.ts).
    row("searchConversation", "Search Conversation", "search"),
    // The phone chat's tile; elsewhere Attach is one of `chatToolbar`'s rows.
    short_tile(
        row("attach", "Attach a file or folder", "paperclip"),
        "Attach",
    ),
    keyed(row("promptEditor", "Prompt Editor", "edit"), "promptEditor"),
    keyed(
        toggle("snooze", "Snooze", "alarm", "Unsnooze", "alarm"),
        "snoozeFocusedSession",
    ),
    row("markUnread", "Mark Unread", "circle-dot"),
    keyed(
        toggle("park", "Park", "archive", "Unpark", "archive"),
        "parkFocusedSession",
    ),
    row("box", "Box", "world"),
    row("cleanUpWorktree", "Clean Up Worktree", "archive"),
    row("keepWorktree", "Keep Worktree", "x"),
    row("claudeAi", "claude.ai", "external-link"),
    // A chat in No project (session.rs `move_to_project_item`, Q5262 B); the desktop has it in More
    // for a chat of a project (`moveToOtherProject`).
    row("moveToProject", "Move to Project", "folders"),
    row("moveToOtherProject", "Move to Project", "folders"),
    row(
        "moveToGroup",
        "Move to Group",
        "layout-sidebar-right-expand",
    ),
    row("sleepBelow", "Sleep Below", "moon"),
    confirmed(row("closeBelow", "Close Below", "x")),
    // A pinned session's place among the pinned sessions drawn with it (the phone's long-press).
    row("moveToTop", "Move to Top", "arrow-bar-to-up"),
    row("moveUp", "Move Up", "arrow-up"),
    row("moveDown", "Move Down", "arrow-down"),
    row("moveToBottom", "Move to Bottom", "arrow-bar-to-down"),
    keyed(
        row("stashPrompt", "Stash Prompt", "stack-push"),
        "stashPrompt",
    ),
    row("skills", "Skills", "sparkles"),
    row("links", "Links", "link"),
    row("changes", "Changes", "file-diff"),
    row("beads", "Beads", "checklist"),
    row("projectActions", "Actions…", "player-play"),
    row("catchUp", "Catch Me Up", "history"),
    row("files", "Files", "folder"),
    row("newTerminal", "New Terminal", "terminal-2"),
    row("openTerminal", "Open Terminal", "terminal-2"),
    row("attachFile", "Send & Attach File", "paperclip"),
    row("terminalSettings", "Settings", "settings"),
    danger(row("disconnect", "Disconnect", "plug-x")),
    danger(row("killSession", "Kill Session", "x")),
    // The project menu's (`project_menu_layout`). New Terminal, Copy, More and Full Reload are the
    // session menu's rows above, under the same names.
    row("renameProject", "Edit Project", "pencil"),
    row("addWorktree", "Add Worktree", "git-branch"),
    row("copyPath", "Copy Path", "copy"),
    row("copyRemoteUrl", "Copy Remote URL", "link"),
    row("projectFolders", "Folders", "folders"),
    row("organise", "Organise", "folders"),
    row("projectGroup", "Project Group", "folder"),
    row("spaces", "Spaces", "stack"),
    row("moveToWorkspace", "Move to Workspace", "switch-horizontal"),
    toggle("mute", "Mute", "bell-off", "Unmute", "bell"),
    toggle("hide", "Hide", "eye-off", "Unhide", "eye"),
    row("history", "History", "history"),
    row("openFolder", "Open Folder", "folder-open"),
    row("openIn", "Open in", "external-link"),
    row("cloneOn", "Clone on…", "copy-plus"),
    row("computers", "Computers", "device-desktop"),
    toggle(
        "sleepInactive",
        "Sleep Inactive",
        "moon",
        "Wake",
        "player-play",
    ),
    row("autopilot", "Autopilot", "plane"),
    confirmed(row("closeInactive", "Close Inactive", "x")),
    confirmed(row("closeProject", "Close Project", "x")),
    danger(row("deleteWorktree", "Delete Worktree", "trash")),
    row("moveProjectUp", "Move Project Up", "arrow-up"),
    row("moveProjectDown", "Move Project Down", "arrow-down"),
    row("refreshSessions", "Refresh Sessions", "refresh"),
    row("projectDetails", "Details", "info-circle"),
    // Rows a spot draws itself in a fixed place.
    host("chatToolbar"),
    host("chatOptions"),
    host("terminalLeading"),
    // The project's Create Linear Ticket… or Create GitHub Issue…, and its pinned Actions.
    host("createTicket"),
    host("pinnedActions"),
];

/// The More submenu's own row.
pub const MORE: SessionMenuEntry = row("more", "More", "dots");

pub fn entry(id: &str) -> Option<&'static SessionMenuEntry> {
    ENTRIES.iter().find(|entry| entry.id == id)
}

/// One place in a menu's layout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutNode {
    /// A quick row of tiles (the phone chat has two, every other menu one).
    Tiles(Vec<&'static str>),
    Row(&'static str),
    Separator,
    /// The More submenu.
    More(Vec<LayoutNode>),
    /// A submenu named by its entry (the project menu's Copy and Organise). A submenu left with
    /// one row shows that row in its place.
    Submenu(&'static str, Vec<LayoutNode>),
    /// A named group of rows inside More (only the phone chat's: Write and Chat),
    /// which the phone draws as a heading over a grid of tiles. Elsewhere it reads as a heading
    /// and its rows.
    Group(&'static str, Vec<LayoutNode>),
}

const SEP: &str = "-";
const SHARED_TILES: &[&str] = &["rename"];
/// The phone chat's second row of tiles (the reason is at `phone_chat_more`).
const PHONE_CHAT_LOWER_TILES: &[&str] = &["files", "changes", "newTerminal", "searchConversation"];
const SHARED_ROWS: &[&str] = &["coordinator", "markThreadDone", "copy", "tagAs"];
const SHARED_MORE: &[&str] = &[
    "sleep",
    "fork",
    "fullReload",
    "switchAccount",
    "delayedSend",
    "note",
    SEP,
    "closeAfterDone",
    "export",
    "linkTo",
    "branches",
    "makeCoordinator",
    "postponeBy",
];
const SHARED_AFTER: &[&str] = &["close"];

/// A spot's own rows: tiles after Rename, rows above the shared ones, rows at the end of More.
struct SpotRows {
    tiles: &'static [&'static str],
    rows: &'static [&'static str],
    more: &'static [&'static str],
}

/// CDXC:Sidebar 2026-11-29 DECISION:
/// User (Q5443): on the phone, a pinned session gets "move up and down", and "move to bottom move
/// to top also needs to be there". The phone row's More starts with Move to Top, Move Up, Move Down
/// and Move to Bottom, filled only for a pinned session while Pinned order is Manual, and only
/// with the moves its place allows (apps/mobile/app/src/screens/sessions-screen/pinned-move.ts).
/// They are More rows like the phone project menu's Move Project Up and Down, so the menu stays
/// small. The desktop moves a pinned session by dragging it and has no such rows.
///
/// CDXC:WorkMode 2026-11-25 DECISION:
/// User picked option D for merged-PR rows: the row's PR badge turns into a merge icon that opens
/// the Clean up / Keep popup, and "the same two entries (Clean up worktree, Keep worktree) are
/// added to the row's right-click menu while the offer stands". They lead the sidebar's and the
/// phone row's own rows and are empty while gxserver makes no offer for the row.
///
/// CDXC:ContextMenus 2026-12-25 DECISION:
/// User, of Move to Project, Show under project and Its own line: "i just want to hide it more (move
/// it somehow to be under more or something)" and "I feel there's too many options now". Picked:
/// "Only Move to project, inside More" (Q2823) and, for a chat in No project, whose way into a
/// project it is, "Keep the row in the main menu, but ask once" (Q2824). Showing a chat under
/// another project or on its own line is left to dragging (sidebar_drag/session_place.rs), and the
/// row is spelled like the others: "make capitiilization match for all the options pls".
fn spot_rows(spot: SessionMenuSpot) -> SpotRows {
    match spot {
        SessionMenuSpot::Sidebar => SpotRows {
            tiles: &["pin", "popout"],
            rows: &[
                "cleanUpWorktree",
                "keepWorktree",
                "markUnread",
                "snooze",
                "park",
                "moveToProject",
                "box",
                "claudeAi",
            ],
            more: &[
                "links",
                "stayHere",
                "moveToGroup",
                "moveToOtherProject",
                "sleepBelow",
                "closeBelow",
            ],
        },
        SessionMenuSpot::ChatBox => SpotRows {
            tiles: &["filesLinks", "sideChat"],
            rows: &["chatToolbar", "switchToNative", "view", "stopReading"],
            more: &["stashPrompt", "skills", "chatOptions"],
        },
        SessionMenuSpot::PhoneRow => SpotRows {
            tiles: &["pin", "voiceCall"],
            rows: &[
                "cleanUpWorktree",
                "keepWorktree",
                "markUnread",
                "snooze",
                "park",
                "moveToProject",
            ],
            more: &[
                "moveToTop",
                "moveUp",
                "moveDown",
                "moveToBottom",
                SEP,
                "openTerminal",
                "links",
                "changes",
                "beads",
                "projectActions",
                "sleepBelow",
                "closeBelow",
            ],
        },
        // The phone chat's More is grouped instead (`phone_chat_more`); these are only the
        // rows it holds, in the flat order an older phone page draws them.
        SessionMenuSpot::PhoneChat => SpotRows {
            tiles: &["filesLinks", "sideChat", "attach"],
            rows: &["chatToolbar", "switchToNative", "view", "stopReading"],
            more: &[
                "voiceCall",
                "catchUp",
                "stashPrompt",
                "skills",
                "chatOptions",
                "beads",
                "killSession",
            ],
        },
        SessionMenuSpot::PhoneTerminal => SpotRows {
            tiles: &["searchConversation"],
            rows: &["terminalLeading"],
            more: &[
                "files",
                "changes",
                "beads",
                "skills",
                SEP,
                "attachFile",
                "newTerminal",
                "terminalSettings",
                "disconnect",
                "killSession",
            ],
        },
    }
}

fn nodes(ids: &[&'static str]) -> Vec<LayoutNode> {
    ids.iter()
        .map(|id| {
            if *id == SEP {
                LayoutNode::Separator
            } else {
                LayoutNode::Row(id)
            }
        })
        .collect()
}

/// CDXC:ContextMenus 2026-12-06 DECISION:
/// User (phone menus survey, Q670 B): a phone chat's More sheet is a grid of tiles, four to a row,
/// in three groups by what you do (Write, Files and code, Chat), with Kill Session alone as a row
/// at the bottom, so it fits a phone screen without scrolling. Every row of the old list stays.
/// With it the user said "remove prompt editor from the phone fully": the phone's chat and
/// terminal menus have no Prompt Editor (the desktop keeps its own). Supersedes the phone chat's
/// flat More of 2026-11-20 (Q4292); the other spots keep theirs.
///
/// CDXC:ContextMenus 2026-12-26 DECISION:
/// User, on the pull requests for ghostex-mobile#501 (Q3071): "Take them with “Find”". The phone
/// chat's ⋯ starts with two rows of four tiles: Rename, Files & Links, Side Chat and Attach, then
/// Files, Changes, New Terminal and Find (`searchConversation`), so a project's files and changes
/// are one tap closer. Attach and Find leave the rows below, so Close still fits on the smallest
/// iPhone. Supersedes the grouping above: with Files, Changes and New Terminal among
/// the tiles and Branches in Chat, Files and code would be a heading over Beads alone and push Kill
/// Session further down, so Beads is the last tile of Chat and that group is gone. In this menu
/// alone it also supersedes the one quick row and the one name per action of 2026-11-20 (top of this
/// file): there are two rows, and Attach shows a shorter name on its tile. Branches
/// stands beside Fork because it lists this chat's forks, not Git's branches. `chatToolbar` still
/// stands for Attach too: a phone page without the tile draws it there.
fn phone_chat_more() -> Vec<LayoutNode> {
    use LayoutNode::{Group, Row, Separator};
    vec![
        Group(
            "Write",
            nodes(&[
                "stashPrompt",
                "skills",
                "voiceCall",
                "catchUp",
                "delayedSend",
                "note",
            ]),
        ),
        Group(
            "Chat",
            nodes(&[
                "fork",
                "branches",
                "switchAccount",
                "linkTo",
                "export",
                "fullReload",
                "sleep",
                "closeAfterDone",
                "makeCoordinator",
                "postponeBy",
                "chatOptions",
                "beads",
            ]),
        ),
        Separator,
        Row("killSession"),
    ]
}

/// The menu a spot shows: its tiles, its own rows, a line, the shared rows, More, a line, Close.
pub fn session_menu_layout(spot: SessionMenuSpot) -> Vec<LayoutNode> {
    let own = spot_rows(spot);
    let mut tiles: Vec<&'static str> = SHARED_TILES.to_vec();
    tiles.extend_from_slice(own.tiles);
    let more = if spot == SessionMenuSpot::PhoneChat {
        phone_chat_more()
    } else {
        let mut more = nodes(SHARED_MORE);
        more.push(LayoutNode::Separator);
        more.extend(nodes(own.more));
        more
    };
    let mut layout = vec![LayoutNode::Tiles(tiles)];
    if spot == SessionMenuSpot::PhoneChat {
        layout.push(LayoutNode::Tiles(PHONE_CHAT_LOWER_TILES.to_vec()));
    }
    layout.extend(nodes(own.rows));
    layout.push(LayoutNode::Separator);
    layout.extend(nodes(SHARED_ROWS));
    layout.push(LayoutNode::More(more));
    layout.push(LayoutNode::Separator);
    layout.extend(nodes(SHARED_AFTER));
    if matches!(spot, SessionMenuSpot::Sidebar | SessionMenuSpot::ChatBox) {
        layout.push(LayoutNode::Row("delete"));
    }
    layout
}

/// Drops a line that would open, end or double up a list.
pub fn tidy_separators<T>(items: Vec<T>, is_separator: impl Fn(&T) -> bool) -> Vec<T> {
    let mut out: Vec<T> = Vec::with_capacity(items.len());
    for item in items {
        if is_separator(&item) && out.last().is_none_or(&is_separator) {
            continue;
        }
        out.push(item);
    }
    while out.last().is_some_and(&is_separator) {
        out.pop();
    }
    out
}

/// The project menu a spot shows (CDXC:ContextMenus 2026-11-20, Q4313 A): its tiles, Copy ›,
/// Organise ›, Hide, More ›, then the two Close rows. The phone has no Add Worktree or
/// Hide of its own, has Edit Project as a plain row, and adds its own rows to More. Its Close Project parks the project
/// in Recent Projects as the desktop's does, so it takes the same last place.
///
/// CDXC:ContextMenus 2026-12-06 DECISION:
/// User, about the phone's project menu opening on a big New Terminal tile: "Wtf is this very ugly
/// man. Remove terminal button from here please". The phone's project header already has its own
/// terminal button, so the phone's project menu has no tiles: New Terminal is gone and Actions… is
/// a plain row. Supersedes Q4313's New Terminal tile for the phone only; the desktop sidebar keeps
/// its tiles, since its project header has no terminal button of its own.
pub fn project_menu_layout(spot: ProjectMenuSpot) -> Vec<LayoutNode> {
    use LayoutNode::{More, Row, Separator, Submenu, Tiles};
    match spot {
        ProjectMenuSpot::Sidebar => vec![
            Tiles(vec!["renameProject", "addWorktree", "newTerminal"]),
            Row("computers"),
            Submenu("copy", nodes(&["copyPath", "copyRemoteUrl"])),
            Row("projectFolders"),
            Submenu(
                "organise",
                nodes(&["projectGroup", "spaces", "moveToWorkspace"]),
            ),
            Row("mute"),
            Row("hide"),
            More(nodes(&[
                "history",
                "openFolder",
                "openIn",
                "createTicket",
                "pinnedActions",
                "cloneOn",
                SEP,
                "sleepInactive",
                "fullReload",
                "autopilot",
            ])),
            Separator,
            Row("closeInactive"),
            Row("closeProject"),
            Row("deleteWorktree"),
        ],
        ProjectMenuSpot::Phone => vec![
            Row("projectActions"),
            Row("computers"),
            Row("renameProject"),
            Submenu("copy", nodes(&["copyPath"])),
            Row("projectFolders"),
            Submenu("organise", nodes(&["projectGroup"])),
            Row("files"),
            Row("mute"),
            More(nodes(&[
                "projectDetails",
                "moveProjectUp",
                "moveProjectDown",
                "refreshSessions",
                SEP,
                "sleepInactive",
                "fullReload",
            ])),
            Separator,
            Row("closeInactive"),
            Row("closeProject"),
        ],
    }
}

/// A menu built from `layout`: `fill` answers each row id with the rows shown for it right now
/// (none, one, or a block such as a coordinator's). Tiles become one quick row, More and a
/// Submenu one submenu each (a Submenu left with one row shows that row instead); any of them is
/// left out when empty, and stray lines are dropped.
pub fn assemble_menu(
    layout: &[LayoutNode],
    fill: &mut dyn FnMut(&str) -> Vec<MenuItem>,
) -> Vec<MenuItem> {
    fn rows_of(
        children: &[LayoutNode],
        fill: &mut dyn FnMut(&str) -> Vec<MenuItem>,
    ) -> Vec<MenuItem> {
        let rows: Vec<MenuItem> = children
            .iter()
            .flat_map(|child| match child {
                LayoutNode::Row(id) => fill(id),
                LayoutNode::Group(label, rows) => {
                    let rows = rows_of(rows, fill);
                    if rows.is_empty() {
                        return Vec::new();
                    }
                    let mut items = vec![MenuItem::separator(), MenuItem::heading(label)];
                    items.extend(rows);
                    items
                }
                _ => vec![MenuItem::separator()],
            })
            .collect();
        tidy_separators(rows, |item| item.separator)
    }
    let mut items = Vec::new();
    for node in layout {
        match node {
            LayoutNode::Row(id) => items.extend(fill(id)),
            LayoutNode::Separator => items.push(MenuItem::separator()),
            LayoutNode::Tiles(ids) => {
                let tiles: Vec<MenuItem> = ids.iter().flat_map(|id| fill(id)).collect();
                if !tiles.is_empty() {
                    items.push(MenuItem::quick_row(tiles));
                }
            }
            LayoutNode::More(children) => {
                let rows = rows_of(children, fill);
                if !rows.is_empty() {
                    items.push(MenuItem::submenu(MORE.label, MORE.icon, rows));
                }
            }
            LayoutNode::Group(..) => items.extend(rows_of(std::slice::from_ref(node), fill)),
            LayoutNode::Submenu(id, children) => {
                let mut rows = rows_of(children, fill);
                if rows.len() == 1 {
                    items.append(&mut rows);
                } else if !rows.is_empty() {
                    let head = entry(id).copied().unwrap_or(MORE);
                    items.push(MenuItem::submenu(head.label, head.icon, rows));
                }
            }
        }
    }
    tidy_separators(items, |item| item.separator)
}

/// A spot's menu built from its layout: `fill` answers each row id with the rows the spot shows
/// for it right now (none, one, or a block such as a coordinator's).
pub fn assemble_session_menu(
    spot: SessionMenuSpot,
    mut fill: impl FnMut(&str) -> Vec<MenuItem>,
) -> Vec<MenuItem> {
    assemble_menu(&session_menu_layout(spot), &mut fill)
}

/// A spot's project menu built from its layout, as [`assemble_session_menu`].
pub fn assemble_project_menu(
    spot: ProjectMenuSpot,
    mut fill: impl FnMut(&str) -> Vec<MenuItem>,
) -> Vec<MenuItem> {
    assemble_menu(&project_menu_layout(spot), &mut fill)
}

/// A row from the list: its one name and icon (the reverse when `alt`), its hotkey and colour.
pub(crate) fn entry_row(id: &str, alt: bool, command: super::commands::MenuCommand) -> MenuItem {
    let Some(entry) = entry(id) else {
        return MenuItem::row(id, "", command);
    };
    let label = if alt {
        entry.alt_label.unwrap_or(entry.label)
    } else {
        entry.label
    };
    let icon = if alt {
        entry.alt_icon.unwrap_or(entry.icon)
    } else {
        entry.icon
    };
    let mut item = MenuItem::row(label, icon, command);
    if let Some(hotkey) = entry.hotkey {
        item = item.with_hotkey(hotkey);
    }
    if entry.danger {
        item = item.with_danger();
    }
    if entry.confirm {
        item = item.with_confirm();
    }
    item
}

fn node_json(node: &LayoutNode) -> Value {
    match node {
        LayoutNode::Tiles(ids) => json!({ "tiles": ids }),
        LayoutNode::Row(id) => json!({ "row": id }),
        LayoutNode::Separator => json!({ "separator": true }),
        // A More with groups also lists its rows flat under `more` (a line between groups), so a
        // phone page from before groups still draws every row; a newer one reads `groups`.
        LayoutNode::More(children)
            if children.iter().any(|c| matches!(c, LayoutNode::Group(..))) =>
        {
            let mut flat = Vec::new();
            for child in children {
                match child {
                    LayoutNode::Group(_, rows) => {
                        flat.push(json!({ "separator": true }));
                        flat.extend(rows.iter().map(node_json));
                    }
                    other => flat.push(node_json(other)),
                }
            }
            json!({
                "more": flat,
                "groups": children.iter().map(node_json).collect::<Vec<_>>(),
            })
        }
        LayoutNode::More(children) => {
            json!({ "more": children.iter().map(node_json).collect::<Vec<_>>() })
        }
        LayoutNode::Group(label, rows) => json!({
            "group": label,
            "rows": rows.iter().map(node_json).collect::<Vec<_>>(),
        }),
        LayoutNode::Submenu(id, children) => json!({
            "submenu": id,
            "rows": children.iter().map(node_json).collect::<Vec<_>>(),
        }),
    }
}

fn entry_json(entry: &SessionMenuEntry) -> Value {
    let mut object = Map::new();
    object.insert("label".into(), json!(entry.label));
    object.insert("icon".into(), json!(entry.icon));
    if let Some(label) = entry.alt_label {
        object.insert("altLabel".into(), json!(label));
    }
    if let Some(label) = entry.tile_label {
        object.insert("tileLabel".into(), json!(label));
    }
    if let Some(icon) = entry.alt_icon {
        object.insert("altIcon".into(), json!(icon));
    }
    if let Some(hotkey) = entry.hotkey {
        object.insert("hotkey".into(), json!(hotkey));
    }
    if entry.danger {
        object.insert("danger".into(), json!(true));
    }
    if entry.label.is_empty() {
        object.insert("host".into(), json!(true));
    }
    Value::Object(object)
}

/// The whole list as JSON, for the phone: `{ entries: {id: {label, icon, altLabel?, tileLabel?,
/// altIcon?, hotkey?, danger?, host?}}, more: {label, icon}, spots: {phoneRow: [node…], …, project:
/// […], phoneProject: […]} }`, where a node is `{tiles: [id…]}`, `{row: id}`, `{separator: true}`,
/// `{more: [node…], groups?: [node…]}`, `{group: label, rows: [node…]}` (inside `groups` only) or
/// `{submenu: id, rows: [node…]}`.
pub fn session_menu_layout_json() -> Value {
    let entries: Map<String, Value> = ENTRIES
        .iter()
        .map(|entry| (entry.id.to_string(), entry_json(entry)))
        .collect();
    let mut spots: Map<String, Value> = SessionMenuSpot::ALL
        .iter()
        .map(|spot| {
            (
                spot.as_str().to_string(),
                Value::Array(session_menu_layout(*spot).iter().map(node_json).collect()),
            )
        })
        .collect();
    for spot in ProjectMenuSpot::ALL {
        spots.insert(
            spot.as_str().to_string(),
            Value::Array(project_menu_layout(spot).iter().map(node_json).collect()),
        );
    }
    json!({
        "entries": entries,
        "more": { "label": MORE.label, "icon": MORE.icon },
        "spots": spots,
    })
}

#[cfg(test)]
mod project_layout_tests {
    use super::*;
    use crate::sidebar_menu::commands::MenuCommand;

    fn labels(items: &[MenuItem]) -> Vec<String> {
        items
            .iter()
            .map(|item| {
                if item.separator {
                    "-".to_string()
                } else if let Some(tiles) = &item.quick {
                    format!("[{}]", labels(tiles).join(", "))
                } else if let Some(children) = &item.children {
                    format!(
                        "{} › ({})",
                        item.label.as_deref().unwrap_or(""),
                        labels(children).join(", ")
                    )
                } else {
                    item.label.clone().unwrap_or_default()
                }
            })
            .collect()
    }

    fn filled(spot: ProjectMenuSpot, shown: &[&str]) -> Vec<String> {
        labels(&assemble_project_menu(spot, |id| {
            if shown.contains(&id) {
                vec![entry_row(
                    id,
                    false,
                    MenuCommand::command(serde_json::json!({})),
                )]
            } else {
                Vec::new()
            }
        }))
    }

    /// Q4313 A: tiles, Copy ›, Organise ›, Mute, Hide, More ›, then the two Close rows.
    #[test]
    fn the_sidebar_project_menu_is_layout_a() {
        let every: Vec<&str> = ENTRIES.iter().map(|entry| entry.id).collect();
        assert_eq!(
            filled(ProjectMenuSpot::Sidebar, &every),
            [
                "[Edit Project, Add Worktree, New Terminal]",
                "Computers",
                "Copy › (Copy Path, Copy Remote URL)",
                "Folders",
                "Organise › (Project Group, Spaces, Move to Workspace)",
                "Mute",
                "Hide",
                "More › (History, Open Folder, Open in, , , Clone on…, -, Sleep Inactive, Full Reload, Autopilot)",
                "-",
                "Close Inactive",
                "Close Project",
                "Delete Worktree",
            ]
        );
    }

    /// A submenu left with one row shows that row; an empty one and its stray lines go.
    #[test]
    fn a_submenu_of_one_row_shows_the_row() {
        assert_eq!(
            filled(
                ProjectMenuSpot::Sidebar,
                &[
                    "newTerminal",
                    "copyPath",
                    "projectGroup",
                    "hide",
                    "openFolder",
                    "closeProject"
                ]
            ),
            [
                "[New Terminal]",
                "Copy Path",
                "Project Group",
                "Hide",
                "More › (Open Folder)",
                "-",
                "Close Project",
            ]
        );
    }

    #[test]
    fn the_phone_project_menu_folds_its_own_rows_into_more() {
        let every: Vec<&str> = ENTRIES.iter().map(|entry| entry.id).collect();
        assert_eq!(
            filled(ProjectMenuSpot::Phone, &every),
            [
                "Actions…",
                "Computers",
                "Edit Project",
                "Copy Path",
                "Folders",
                "Project Group",
                "Files",
                "Mute",
                "More › (Details, Move Project Up, Move Project Down, Refresh Sessions, -, Sleep Inactive, Full Reload)",
                "-",
                "Close Inactive",
                "Close Project",
            ]
        );
    }

    #[test]
    fn every_project_place_has_an_entry() {
        for spot in ProjectMenuSpot::ALL {
            fn walk(nodes: &[LayoutNode]) {
                for node in nodes {
                    match node {
                        LayoutNode::Row(id) => assert!(entry(id).is_some(), "{id}"),
                        LayoutNode::Tiles(ids) => ids
                            .iter()
                            .for_each(|id| assert!(entry(id).is_some(), "{id}")),
                        LayoutNode::More(children) | LayoutNode::Group(_, children) => {
                            walk(children)
                        }
                        LayoutNode::Submenu(id, children) => {
                            assert!(entry(id).is_some(), "{id}");
                            walk(children);
                        }
                        LayoutNode::Separator => {}
                    }
                }
            }
            walk(&project_menu_layout(spot));
        }
    }
}
