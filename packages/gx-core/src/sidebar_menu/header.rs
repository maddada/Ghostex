//! The buttons on a project header row, and the agent launcher behind the last one.
//!
//! Ported from the TypeScript sidebar page's project actions and agent launcher (frozen in the
//! deleted `tooling/gx-core/sidebar-page-frozen/project-actions.ts` and `agent-launcher.ts`; see
//! git history).

use ghostex_gx_protocol::coordinator_icon::COORDINATOR_ICON;

use crate::sidebar_accounts::AccountsState;
use crate::sidebar_view::SidebarSettings;

use super::agent_logos::colored_agent_logo;
use super::commands::{message, MenuCommand};
use super::group::MenuGroup;
use super::host::MenuHost;
use super::item::{MenuItem, MenuSplit};
use super::text::transcript_agent;

/// The project's pinned Actions (the ones shown on the project row), as header rows.
fn pinned_actions(
    group_id: &str,
    project: &crate::sidebar_view::view::ProjectContextView,
    settings: &SidebarSettings,
    host: &MenuHost,
) -> Vec<MenuItem> {
    let mut pinned = Vec::new();
    let project_commands = host
        .project_commands
        .get(project.project_id.as_str())
        .map(Vec::as_slice)
        .unwrap_or_default();
    for (scope, commands) in [
        ("global", host.global_commands.as_slice()),
        ("project", project_commands),
    ]
    .into_iter()
    .filter(|_| settings.actions_enabled)
    {
        for command in commands
            .iter()
            .filter(|command| command.show_on_project_row)
        {
            let label = command.name.trim();
            pinned.push(MenuItem::row(
                if label.is_empty() {
                    "Run Action"
                } else {
                    label
                },
                command.icon.as_deref().unwrap_or("bolt"),
                MenuCommand::command(message::run_sidebar_command(
                    &command.command_id,
                    scope,
                    group_id,
                )),
            ));
        }
    }
    pinned
}

/// `createNativeProjectHeaderActions`.
///
/// CDXC:AgentLauncher 2026-09-18 DECISION:
/// User: remove the gap between the last-used agent button and the Select agent button in the
/// project header. Both halves render as the one split button the React header shows.
///
/// CDXC:Bots 2026-09-27 DECISION:
/// User: a bot row shows its pinned Actions, Edit SOUL, Edit config and one "+", because a bot is not a repo: no worktree, PR, history, browser or terminal button, and no agent split with its picker.
/// Edit SOUL and Edit config always open that bot's own `SOUL.md` and `config.yaml`, in Ghostex's built-in Code view under the bot.
/// They are fixed buttons on every bot row on this computer, not editable or deletable Actions; a remote computer's bot has none, because its file would open on this computer.
/// Supersedes the 2026-09-26 decision (pinned Actions and "+" only, with seeded `code <file>` Actions).
pub fn project_header_actions(
    group: &MenuGroup<'_>,
    settings: &SidebarSettings,
    host: &MenuHost,
) -> Vec<MenuItem> {
    let group_id = group.group_id;
    let host = &*host.for_group(group_id);
    let Some(project) = group.project else {
        return vec![MenuItem::row(
            "Create a Terminal",
            "plus",
            MenuCommand::command(message::create_session_in_group(group_id)),
        )
        .starting_session()];
    };
    let mut pinned = pinned_actions(group_id, project, settings, host);
    if project.bot_profile.is_some() {
        let edit_files: &[_] = if group.is_remote {
            &[]
        } else {
            &[
                ("Edit SOUL", "brain", "SOUL.md"),
                ("Edit config", "settings", "config.yaml"),
            ]
        };
        for &(label, icon, file) in edit_files {
            let file_path = std::path::Path::new(&project.path).join(file);
            pinned.push(MenuItem::row(
                label,
                icon,
                MenuCommand::command(message::open_bot_file(
                    group_id,
                    &project.path,
                    &file_path.to_string_lossy(),
                )),
            ));
        }
        pinned.push(
            MenuItem::row(
                &format!("New {} session", group.title),
                "plus",
                MenuCommand::project_action(group_id, "bot", None),
            )
            .starting_session(),
        );
        return pinned;
    }
    // CDXC:Projects 2026-11-27 DECISION:
    // User (Q5282 A): No project holds chats only, so its header has one New Chat button and no
    // menu of other session kinds (terminals, coordinators and browsers start in a real project, or
    // without one from New session and the CLI).
    if project.is_no_project {
        return vec![MenuItem::row(
            "New Chat",
            "message",
            MenuCommand::agent_run_primary(group_id, &group.agent_place, host),
        )
        .with_hotkey("createAgentSession")
        .starting_session()];
    }
    // CDXC:Chief 2026-11-27 DECISION:
    // User (Q5299): the Ghostex AI header (the home project's) keeps only what belongs to Ghostex AI
    // itself: no New chat, Terminal or Coordinator, nor any other row that starts work in the home
    // folder (Browser, Add Worktree, a ticket, pinned Actions). No project's menu stays New Chat and
    // Hide; it gets none of these either.
    if project.is_home {
        return Vec::new();
    }
    // Merged project header button: one split button with an outlined chat bubble icon.
    // Primary click starts a new chat draft in this project; the chevron opens the menu with
    // New chat, Terminal, Coordinator, Browser, Run in a Box, the configured agents, and Configure.
    vec![
        MenuItem {
            label: Some("New chat".to_string()),
            icon: Some("message".to_string()),
            command: Some(MenuCommand::agent_run_primary(
                group_id,
                &group.agent_place,
                host,
            )),
            split: Some(MenuSplit::Start),
            hotkey: Some("createAgentSession".to_string()),
            starts_session: true,
            ..MenuItem::default()
        },
        MenuItem {
            label: Some("More new session options".to_string()),
            icon: Some("chevron-down".to_string()),
            children: Some(agent_launcher_items(group_id, &group.agent_place, host)),
            split: Some(MenuSplit::End),
            starts_session: true,
            ..MenuItem::default()
        },
    ]
}

/// The project header buttons that live in the project's menu, each in its place: the project
/// menu's layout (layout.rs `project_menu_layout`) puts them, and a worktree's menu starts with
/// them in [`ProjectHeaderRows::in_order`].
#[derive(Default)]
pub struct ProjectHeaderRows {
    /// Add Worktree, or Create PR on a worktree.
    pub worktree: Option<MenuItem>,
    /// Create Linear Ticket… or Create GitHub Issue….
    pub create_ticket: Option<MenuItem>,
    pub history: Option<MenuItem>,
    pub new_terminal: Option<MenuItem>,
    pub pinned_actions: Vec<MenuItem>,
    /// No project's New Chat, the first row of its short menu (project.rs).
    pub new_chat: Option<MenuItem>,
}

impl ProjectHeaderRows {
    /// The rows in the order a worktree's menu starts with.
    pub fn in_order(&self) -> Vec<MenuItem> {
        let mut rows: Vec<MenuItem> = [
            &self.create_ticket,
            &self.worktree,
            &self.history,
            &self.new_terminal,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
        rows.extend(self.pinned_actions.iter().cloned());
        rows
    }

    /// The rows for a place of the project menu's layout (`addWorktree`, `createTicket`,
    /// `history`, `newTerminal`, `pinnedActions`), `None` for any other place.
    pub fn place(&self, place: &str) -> Option<Vec<MenuItem>> {
        let one = |row: &Option<MenuItem>| row.iter().cloned().collect();
        Some(match place {
            "addWorktree" => one(&self.worktree),
            "createTicket" => one(&self.create_ticket),
            "history" => one(&self.history),
            "newTerminal" => one(&self.new_terminal),
            "pinnedActions" => self.pinned_actions.clone(),
            _ => return None,
        })
    }
}

/// The project header buttons that live in the project's ⋯ menu: Add Worktree or Create PR, History, New Terminal and the pinned Actions. Empty for a bot or a sessions group.
///
/// CDXC:Sidebar 2026-10-08 DECISION:
/// User (for the phone, applied to the desktop header too): move most per-project buttons into the 3-dots menu, keeping only the agent picker and New agent (New Terminal came back to the header on 2026-10-20, see `project_header_actions`). A header that shows six buttons on hover pushed the project name out of a 200px sidebar. A bot row keeps its own few buttons.
/// SEE-ALSO: `SidebarMenus::header_actions` puts the ⋯ button in front of the agent split; `project_menu` places these rows by the layout (CDXC:ContextMenus 2026-11-20 in layout.rs).
pub fn project_header_rows(
    group: &MenuGroup<'_>,
    settings: &SidebarSettings,
    host: &MenuHost,
) -> ProjectHeaderRows {
    use super::layout::entry_row;
    let group_id = group.group_id;
    let Some(project) = group.project else {
        return ProjectHeaderRows::default();
    };
    if project.bot_profile.is_some() {
        return ProjectHeaderRows::default();
    }
    if project.is_no_project {
        return ProjectHeaderRows {
            new_chat: project_header_actions(group, settings, host)
                .into_iter()
                .next(),
            ..ProjectHeaderRows::default()
        };
    }
    // Ghostex AI's header starts no work in the home folder (Q5299, `project_header_actions`); the
    // project's History stays.
    if project.is_home {
        return ProjectHeaderRows {
            history: Some(entry_row(
                "history",
                false,
                MenuCommand::project_action(group_id, "history", None),
            )),
            ..ProjectHeaderRows::default()
        };
    }
    let worktree = if project.worktree.is_some() {
        // gxserver's `gitProvider` decides (it knows self-hosted GitLab hosts); the URL is read
        // only for an older gxserver that does not send it.
        let provider = project
            .git_provider
            .or_else(|| {
                group
                    .git_remote_origin_url
                    .and_then(ghostex_gx_protocol::git_provider::detect_provider_from_remote_url)
            })
            .unwrap_or_default();
        MenuItem::row(
            provider.terms().create_short_label,
            "git-pull-request",
            MenuCommand::command(message::run_sidebar_git_action(group_id, "pr")),
        )
    } else {
        entry_row(
            "addWorktree",
            false,
            MenuCommand::project_action(group_id, "worktree", None),
        )
    };
    // The session menu's New Terminal row has no key of its own; here it is the header's.
    let new_terminal = entry_row(
        "newTerminal",
        false,
        MenuCommand::command(message::create_project_terminal(group_id)),
    )
    .with_hotkey("createSession");
    // CDXC:WorkMode 2026-10-09 DECISION:
    // User: "We need a button to create a linear ticket to start work in the ... dropdown in the project header" (also from the Work page). Only a project of this computer with a Linear key has it (with GitHub as the tracker, one where `gh` is signed in); New session itself stays on main with no worktree.
    // CDXC:WorkMode 2026-10-09 DECISION:
    // User: the workspace's primary tracker is "Linear Tickets & Projects or Github Issues & Projects"; with GitHub the same item and dialog create a GitHub issue in the project's repo instead.
    let create_ticket = if project.work_github {
        Some(("Create GitHub Issue…", "brand-github"))
    } else if project.work_linear_create && !project.work_tracker_github {
        Some(("Create Linear Ticket…", "brand-linear"))
    } else {
        None
    };
    let create_ticket = create_ticket
        .filter(|_| !group.is_remote && !group.is_stale)
        .map(|(label, icon)| {
            MenuItem::row(
                label,
                icon,
                MenuCommand::project_action(group_id, "createLinearTicket", None),
            )
        })
        // CDXC:WorkMode 2026-11-28 DECISION: with Jira as the tracker, Create ticket opens Jira's own Create page (the repository owner's pick on the Jira mock), not a Ghostex dialog.
        .or_else(|| {
            project
                .work_jira_create_url
                .as_deref()
                .filter(|_| !group.is_stale)
                .map(|url| {
                    MenuItem::row(
                        "Create Jira Issue…",
                        "external-link",
                        MenuCommand::command(message::open_external_url(url)),
                    )
                })
        });
    ProjectHeaderRows {
        worktree: Some(worktree),
        create_ticket,
        history: Some(entry_row(
            "history",
            false,
            MenuCommand::project_action(group_id, "history", None),
        )),
        new_terminal: Some(new_terminal),
        pinned_actions: pinned_actions(group_id, project, settings, host),
        new_chat: None,
    }
}

/// [`project_header_rows`] in the order a worktree's menu starts with.
pub fn project_header_menu_rows(
    group: &MenuGroup<'_>,
    settings: &SidebarSettings,
    host: &MenuHost,
) -> Vec<MenuItem> {
    project_header_rows(group, settings, host).in_order()
}

/// `nativeAgentLauncherItems(groupId)`, the state before any account list has been read. The
/// ticked row is the agent the group's `place` starts.
pub fn agent_launcher_items(
    group_id: &str,
    place: &super::AgentChoicePlace,
    host: &MenuHost,
) -> Vec<MenuItem> {
    agent_launcher_items_with_accounts(group_id, place, host, None)
}

/// `nativeAgentLauncherItems(groupId, data)`: with an account list read, each account button
/// carries how many registered accounts its provider has. The pages behind the buttons are
/// `sidebar_accounts/`.
pub fn agent_launcher_items_with_accounts(
    group_id: &str,
    place: &super::AgentChoicePlace,
    host: &MenuHost,
    accounts: Option<&AccountsState>,
) -> Vec<MenuItem> {
    let host = &*host.for_group(group_id);
    let primary_id = host
        .primary_agent_at(place)
        .map(|agent| agent.agent_id.as_str());
    let mut items = vec![
        MenuItem::row(
            "New chat",
            "message",
            MenuCommand::agent_run_primary(group_id, place, host),
        )
        .with_hotkey("createAgentSession"),
        MenuItem::row(
            "Terminal",
            "terminal-2",
            MenuCommand::command(message::create_project_terminal(group_id)),
        )
        .with_hotkey("createSession"),
        new_coordinator_row(group_id),
    ];
    if !host.browser_view_tab_hidden {
        items.push(
            MenuItem::row(
                "Browser",
                "world",
                MenuCommand::command(message::open_browser_pane_in_group(group_id)),
            )
            .with_hotkey("openBrowserPane"),
        );
    }
    items.extend(super::run_in_box::run_in_box_row(group_id, host));
    let agent_rows: Vec<MenuItem> = host
        .agents
        .iter()
        .map(|agent| {
            let icon = agent.icon.as_deref();
            MenuItem {
                primary: Some(agent.agent_id.as_str()) == primary_id,
                supports_chat: transcript_agent(Some(&agent.agent_id), icon).is_some(),
                label: Some(agent.name.clone()),
                agent_icon: icon.map(str::to_string),
                image_data_url: icon.and_then(colored_agent_logo).map(str::to_string),
                icon: icon.is_none().then(|| "code".to_string()),
                keep_open: true,
                command: Some(MenuCommand::agent_accounts(
                    group_id,
                    "launch",
                    Some(&agent.agent_id),
                )),
                secondary: agent.account_provider().map(|provider| {
                    super::item::MenuSecondary {
                        icon: "user".to_string(),
                        // The count arrives with the account list; until then the pill is blank.
                        label: accounts
                            .map(|accounts| {
                                accounts.registered_for(Some(provider)).count().to_string()
                            })
                            .unwrap_or_default(),
                        command: MenuCommand::agent_accounts(
                            group_id,
                            "accounts",
                            Some(&agent.agent_id),
                        ),
                    }
                }),
                ..MenuItem::default()
            }
        })
        .collect();
    if !agent_rows.is_empty() {
        items.push(MenuItem::separator());
        items.extend(agent_rows);
    }
    items.push(MenuItem::separator());
    items.push(MenuItem::row(
        "Configure",
        "settings",
        MenuCommand::project_action(group_id, "agent", None),
    ));
    if let Some(first) = items.first_mut() {
        first.agent_launcher = true;
        first.menu_owner = Some(format!("group:{group_id}"));
        first.on_open = Some(MenuCommand::agent_accounts(group_id, "load", None));
    }
    items
}

/// The launcher's "Coordinator" row.
fn new_coordinator_row(group_id: &str) -> MenuItem {
    MenuItem {
        info: Some(NEW_ORCHESTRATOR_BENEFITS.to_string()),
        ..MenuItem::row(
            "Coordinator",
            COORDINATOR_ICON,
            MenuCommand::project_action(group_id, "coordinator", None),
        )
    }
}

/// The tooltip behind the (i) beside "New Orchestrator…".
///
/// CDXC:Coordinators 2026-10-17 DECISION:
/// User: "please add an i icon next to the "New Orchestrator..." menu item that can be hovered to explain the benefits of using it, in short bullet points. Say it's recommended, and it's the main way Ghostex is built, and you need to use a very good model for it (ex. Opus 5.5 high or xhigh), you just talk to 1 agent and work gets done, and it keeps improving as it saves more memories about your project". The phone shows the same text when its (i) is tapped.
/// SEE-ALSO: apps/desktop/src/app/native_sidebar/agent_launcher_menu.rs (the icon and tooltip), apps/mobile/app/src/screens/sessions-screen/use-sessions-screen-menus.tsx (the phone's copy).
pub const NEW_ORCHESTRATOR_BENEFITS: &str = "Recommended
• The main way Ghostex itself is built
• You talk to one agent and the work gets done
• It keeps improving as it saves memories about your project
• Needs a very good model, e.g. Opus 5.6 at high or xhigh";

/// `providerFor`: the agents with an account switcher.
pub(crate) fn account_provider(agent_id: &str, icon: Option<&str>) -> Option<&'static str> {
    match icon.unwrap_or(agent_id) {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "grok" | "grok-build" => Some("grok"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidebar_view::ProjectContextView;

    fn create_ticket_label(project: &ProjectContextView) -> Option<String> {
        let group = MenuGroup {
            group_id: "project:a",
            storage_id: "a",
            title: "a",
            is_remote: false,
            remote_machine_name: None,
            is_stale: false,
            can_create_session_group: false,
            can_focus_mode: false,
            project: Some(project),
            can_remove_project: false,
            git_remote_origin_url: None,
            server_id: None,
            agent_place: Default::default(),
        };
        project_header_menu_rows(&group, &SidebarSettings::default(), &MenuHost::default())
            .into_iter()
            .filter_map(|item| item.label)
            .find(|label| label.starts_with("Create Linear") || label.starts_with("Create GitHub"))
    }

    #[test]
    fn grok_build_offers_accounts_only_where_it_has_several() {
        let agent = |id: &str, icon: &str, grok_accounts| crate::sidebar_menu::LauncherAgent {
            agent_id: id.into(),
            icon: Some(icon.into()),
            grok_accounts,
            ..Default::default()
        };
        assert_eq!(agent("grok", "grok-build", false).account_provider(), None);
        assert_eq!(
            agent("grok", "grok-build", true).account_provider(),
            Some("grok")
        );
        assert_eq!(
            agent("codex", "codex", false).account_provider(),
            Some("codex")
        );
        let host = crate::sidebar_menu::MenuHost {
            agents: vec![agent("grok", "grok-build", true)],
            ..Default::default()
        };
        assert!(host.grok_accounts("project-1"));
    }

    #[test]
    fn create_linear_ticket_needs_linear_create_not_only_a_linear_key() {
        let with_key_only = ProjectContextView {
            work_mode: true,
            work_linear: true,
            ..ProjectContextView::default()
        };
        assert_eq!(create_ticket_label(&with_key_only), None);
        let set_up = ProjectContextView {
            work_linear_create: true,
            ..with_key_only
        };
        assert_eq!(
            create_ticket_label(&set_up).as_deref(),
            Some("Create Linear Ticket…")
        );
    }

    #[test]
    fn a_github_tracker_never_offers_create_linear_ticket() {
        let project = ProjectContextView {
            work_mode: true,
            work_linear: true,
            work_linear_create: true,
            work_tracker_github: true,
            ..ProjectContextView::default()
        };
        assert_eq!(create_ticket_label(&project), None);
        let with_github = ProjectContextView {
            work_pull_requests: true,
            work_github: true,
            ..project
        };
        assert_eq!(
            create_ticket_label(&with_github).as_deref(),
            Some("Create GitHub Issue…")
        );
    }
}
