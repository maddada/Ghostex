// C1 wave-4 deferred split: apps/desktop/src/app/titlebar.rs (~3.9k lines)
// further divided into responsibility-scoped submodules, pure move (the
// only edit from the original app/titlebar.rs body is wrapping each group
// of `impl GhostexGpuiApp` methods in its own impl block; multiple impl
// blocks for the same type across files is the established pattern used by
// every sibling file in apps/desktop/src/app/). This file holds the native resources snapshot sampling used by the titlebar resources popover.
// See docs/2026-08-22/repo-restructure/SPLITS.md C1.

// C1 wave-4 extraction: `impl GhostexGpuiApp` methods moved verbatim out of
// main.rs (pure move; the only edit is the `pub(crate) ` visibility prefix the
// cross-module split requires). See docs/2026-08-22/repo-restructure/SPLITS.md C1.
//
// Cluster: titlebar menus, popups, actions, and titlebar render_* builders

use super::resources_session_inventory::read_resource_session_owners;
use std::collections::{HashMap, HashSet};

// RefCell backs cross-platform runtime state (window frame persistence), not
// just the macOS-only shims that first introduced the import.

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::os_cli::process_and_constants::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::project::project_settings::*;
use crate::app::helpers::sidebar::native_action_types::*;
use crate::app::helpers::titlebar::resource_monitor::*;
use crate::app::model::browser_tabs::runtime_policy::*;
use crate::app::model::command_pane_ids::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::titlebar_panels::*;
#[cfg(target_os = "windows")]
use crate::windows_terminal_backend;

impl GhostexGpuiApp {
    pub(crate) fn gpui_native_resources_snapshot(
        &self,
        cx: &mut gpui::Context<Self>,
    ) -> GpuiNativeResourcesSnapshot {
        /*
        GPUI owns this process snapshot directly. The native popup samples only
        when opened, so Tips/Resources no longer create a CEF browser, wait for
        React readiness, or run hidden web polling after dismissal.
        */
        let processes = gpui_read_native_resource_processes();
        let servers = gpui_read_native_resource_servers();
        self.gpui_native_resources_snapshot_from_samples(processes, servers, cx)
    }

    pub(crate) fn gpui_native_resources_snapshot_from_samples(
        &self,
        processes: Vec<GpuiNativeResourceProcess>,
        servers: Vec<GpuiNativeResourceServer>,
        cx: &mut gpui::Context<Self>,
    ) -> GpuiNativeResourcesSnapshot {
        let children_by_parent = gpui_native_resource_children_by_parent(&processes);
        let mut claimed_pids = HashSet::new();
        let mut session_rows = Vec::new();
        let mut other_project_groups: Vec<GpuiNativeResourceProjectGroup> = Vec::new();
        let mut inactive_terminal_sleep_count = 0;
        let mut sleep_all_session_count = 0;

        /*
        CDXC:Browser 2026-08-26:
        The Sleep All count accounts for every page this shell keeps loaded,
        not just the mounted project's. Inactive projects now park their browser
        pages instead of losing them on a project switch, so those pages are
        real sleep candidates here. (Since 2026-09-04 the Sleep Inactive count
        is zmx-only and no longer includes browser pages; see the Resources
        DECISION below.)
        */
        let parked_browser_surface_count = self.parked_browser_surface_count();
        sleep_all_session_count += self.browser_surfaces.len() + parked_browser_surface_count;

        /*
        CDXC:Resources 2026-09-04 DECISION:
        User: "sleep inactive should act on the zmx part not based on the
        session panes part". Idle means a live zmx daemon whose agent the
        sidebar reports as available, across every project, whether or not a
        pane is mounted for it. The count therefore comes from the sidebar's
        session inventory matched against running zmx processes, and the
        button's action (the store's inactive sweep, gx_store/terminal_lifecycle/runtime_actions.rs) already covers
        every project the same way.
        */
        let indicator_sessions = self
            .sidebar_session_status_indicators
            .projects
            .iter()
            .flat_map(|project| {
                project.sessions.iter().filter_map(move |session| {
                    // CDXC:Resources 2026-09-06 WHY:
                    // The bridge carries combined-session:<project>:<session>, not a raw daemon ID; concatenating it made live sessions look orphaned and disabled Sleep Inactive.
                    let key = gpui_combined_presentation_session_key(&session.session_id)?;
                    Some((
                        format!("-{}-{}", key.project_id, key.session_id),
                        project.title.clone(),
                        session.clone(),
                    ))
                })
            })
            .collect::<Vec<_>>();
        let zmx_session_is_idle =
            |project_id: &str, session_id: &str, processes: &[GpuiNativeResourceProcess]| {
                let suffix = format!("-{project_id}-{session_id}");
                indicator_sessions
                    .iter()
                    .any(|(candidate_suffix, _, session)| {
                        *candidate_suffix == suffix
                            && session.status == GpuiStatusIndicatorStatus::Available
                    })
                    && processes.iter().any(|process| {
                        gpui_native_resource_process_is_zmx_session(process, &suffix)
                    })
            };
        for (suffix, _, session) in &indicator_sessions {
            if session.status == GpuiStatusIndicatorStatus::Available
                && processes
                    .iter()
                    .any(|process| gpui_native_resource_process_is_zmx_session(process, suffix))
            {
                inactive_terminal_sleep_count += 1;
            }
        }

        for session in &self.agents_workspace.terminal_sessions {
            let title = self.agents_workspace_tab_display_title(session.id);
            let mapped_key =
                self.local_workspace_session_mappings
                    .iter()
                    .find_map(|(key, shell_session_id)| {
                        (*shell_session_id == session.id).then_some(key)
                    });
            let session_id = mapped_key
                .map(|key| gpui_combined_presentation_session_id(&key.project_id, &key.session_id))
                .unwrap_or_else(|| gpui_agents_session_external_id(session.id));
            /*
            CDXC:Resources 2026-09-04 WHY:
            Only the zmx session name identifies a session's processes. The
            row used to also search every command line on the machine for the
            session title and the GW/combined presentation id: a session
            titled "Start" matched the Chromium flag
            `TimeoutHangingVideoCaptureStarts` in Slack, Notion, Discord,
            1Password and Grok and reported 4 GB per row, and neither id ever
            appears in a real command. Processes another session row already
            owns are skipped too, so no pid is summed into two session rows.
            */
            let zmx_session_name = session
                .zmx_session_name
                .as_deref()
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let seeds = processes
                .iter()
                .filter(|process| {
                    !claimed_pids.contains(&process.pid)
                        && zmx_session_name.is_some_and(|name| {
                            gpui_native_resource_zmx_session_name(process) == Some(name)
                        })
                })
                .cloned()
                .collect::<Vec<_>>();
            let tree = gpui_collect_native_resource_process_tree_bounded(
                &seeds,
                &children_by_parent,
                &|candidate| claimed_pids.contains(&candidate.pid),
            );
            if tree.is_empty()
                && (session.presentation_state == TerminalSessionPresentationState::Sleeping
                    || session.presentation_state
                        == TerminalSessionPresentationState::StartupFailed
                    || session.zmx_session_name.is_none())
            {
                continue;
            }
            claimed_pids.extend(tree.iter().map(|process| process.pid));
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&tree);
            sleep_all_session_count += 1;
            let sleep_candidate = mapped_key.is_some_and(|key| {
                zmx_session_is_idle(&key.project_id, &key.session_id, &processes)
            });
            // CDXC:SessionSleep 2026-11-27 DECISION: User: "don't show sleep as an option if a chat is a native chat please". A Native chat's row keeps its CPU and memory but has no Sleep button; Ghostex stops its idle agent by itself.
            let native_chat = mapped_key.is_some_and(|key| {
                self.gx_store
                    .core
                    .presentation()
                    .is_native_chat_local_session(&key.project_id, &key.session_id)
            });
            session_rows.push(GpuiNativeResourceRow {
                action: if native_chat {
                    GpuiNativeResourceAction::None
                } else {
                    GpuiNativeResourceAction::Session
                },
                agent_icon: session.agent_icon,
                children: gpui_native_resource_child_rows(&tree, seeds.first().map(|row| row.pid)),
                cpu,
                detail: match seeds.first() {
                    Some(process) => format!(
                        "{} terminal pid {}",
                        gpui_native_resource_process_name(process),
                        process.system_pid
                    ),
                    None => "Active, not loaded".to_string(),
                },
                icon_path: "titlebar/terminal-2.svg",
                label: title,
                memory_mb,
                pids: tree.iter().map(|process| process.system_pid).collect(),
                termination_targets: Vec::new(),
                session_id: Some(session_id),
                sleep_candidate,
                url: None,
            });
        }

        let represented_session_ids = session_rows
            .iter()
            .filter_map(|row| row.session_id.clone())
            .collect::<HashSet<_>>();
        let active_project_id =
            gpui_active_project_id_from_snapshot(self.latest_sidebar_project_snapshot.as_ref())
                .map(str::to_string);
        let inventory = read_resource_session_owners(&processes);
        let session_inventory_error = inventory.as_ref().err().cloned();
        for owner in inventory.into_iter().flatten() {
            let session_id =
                gpui_combined_presentation_session_id(&owner.project_id, &owner.session_id);
            if represented_session_ids.contains(&session_id) {
                continue;
            }
            let seeds = processes
                .iter()
                .filter(|process| {
                    !claimed_pids.contains(&process.pid)
                        && gpui_native_resource_zmx_session_name(process)
                            == Some(owner.zmx_name.as_str())
                })
                .cloned()
                .collect::<Vec<_>>();
            let tree = gpui_collect_native_resource_process_tree_bounded(
                &seeds,
                &children_by_parent,
                &|candidate| claimed_pids.contains(&candidate.pid),
            );
            if tree.is_empty() {
                continue;
            }
            claimed_pids.extend(tree.iter().map(|process| process.pid));
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&tree);
            sleep_all_session_count += 1;
            let sleep_candidate =
                zmx_session_is_idle(&owner.project_id, &owner.session_id, &processes);
            let is_active_project = active_project_id.as_deref() == Some(owner.project_id.as_str());
            let rows = if is_active_project {
                &mut session_rows
            } else {
                // CDXC:Resources 2026-09-08 DECISION:
                // User: show each project by itself in Resources instead of collecting sessions under "Other projects".
                let group_index = other_project_groups
                    .iter()
                    .position(|group| group.project_id == owner.project_id)
                    .unwrap_or_else(|| {
                        other_project_groups.push(GpuiNativeResourceProjectGroup {
                            project_id: owner.project_id.clone(),
                            title: owner.project_title.clone(),
                            rows: Vec::new(),
                        });
                        other_project_groups.len() - 1
                    });
                &mut other_project_groups[group_index].rows
            };
            let native_chat = self
                .gx_store
                .core
                .presentation()
                .is_native_chat_local_session(&owner.project_id, &owner.session_id);
            rows.push(GpuiNativeResourceRow {
                action: if native_chat {
                    GpuiNativeResourceAction::None
                } else {
                    GpuiNativeResourceAction::Session
                },
                agent_icon: None,
                children: gpui_native_resource_child_rows(&tree, seeds.first().map(|row| row.pid)),
                cpu,
                detail: format!("{} • zmx", owner.project_title),
                icon_path: "titlebar/terminal-2.svg",
                label: owner.title,
                memory_mb,
                pids: tree.iter().map(|process| process.system_pid).collect(),
                termination_targets: Vec::new(),
                session_id: Some(session_id),
                sleep_candidate,
                url: None,
            });
        }
        other_project_groups
            .sort_by_cached_key(|group| (group.title.to_lowercase(), group.project_id.clone()));

        let mut browser_rows = Vec::new();
        for tab in &self.browser_tabs.tabs {
            if tab.state != BrowserTabState::Loaded {
                continue;
            }
            let Some(surface) = self.browser_surfaces.get(&tab.id) else {
                continue;
            };
            let browser_id = surface.read(cx).browser_identifier().to_string();
            let browser_processes = processes
                .iter()
                .filter(|process| {
                    !claimed_pids.contains(&process.pid)
                        && gpui_native_resource_is_ghostex_browser_process(process)
                        && (process
                            .command
                            .contains(&format!("--client-id={browser_id}"))
                            || process
                                .command
                                .contains(&format!("--renderer-client-id={browser_id}")))
                })
                .cloned()
                .collect::<Vec<_>>();
            if browser_processes.is_empty() {
                continue;
            }
            claimed_pids.extend(browser_processes.iter().map(|process| process.pid));
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&browser_processes);
            session_rows.push(GpuiNativeResourceRow {
                action: GpuiNativeResourceAction::Browser(tab.id),
                agent_icon: None,
                children: gpui_native_resource_child_rows(&browser_processes, None),
                cpu,
                detail: tab.url.clone(),
                icon_path: BROWSER_ICON_WORLD,
                label: tab.display_title(),
                memory_mb,
                termination_targets: Vec::new(),
                pids: browser_processes
                    .iter()
                    .map(|process| process.system_pid)
                    .collect(),
                session_id: None,
                sleep_candidate: false,
                url: Some(tab.url.clone()),
            });
        }

        let browser_runtime_processes = processes
            .iter()
            .filter(|process| {
                !claimed_pids.contains(&process.pid)
                    && gpui_native_resource_is_ghostex_browser_process(process)
            })
            .cloned()
            .collect::<Vec<_>>();
        if !browser_runtime_processes.is_empty() {
            claimed_pids.extend(browser_runtime_processes.iter().map(|process| process.pid));
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&browser_runtime_processes);
            browser_rows.push(GpuiNativeResourceRow {
                action: GpuiNativeResourceAction::None,
                agent_icon: None,
                children: gpui_native_resource_child_rows(&browser_runtime_processes, None),
                cpu,
                detail: "Shared GPU, network, and storage helpers".to_string(),
                icon_path: BROWSER_ICON_WORLD,
                label: "Browser runtime".to_string(),
                memory_mb,
                termination_targets: Vec::new(),
                pids: browser_runtime_processes
                    .iter()
                    .map(|process| process.system_pid)
                    .collect(),
                session_id: None,
                sleep_candidate: false,
                url: None,
            });
        }

        /*
        CDXC:Resources 2026-08-19-12:10:
        Dev Servers rows describe one listening *process*, not one listening
        socket, and never root at the app's own executables. The Ghostex shell
        listens on the CEF remote-debugging port, so rooting a row there walked
        the whole app process tree and reported every CEF helper as a single
        dev server; a process holding several ports repeated its whole tree in
        one row per port. Both inflated the row and the section total far past
        the app total. Keep the listener process plus its own descendants, stop
        at any other listener and at app executables, and fold a process's
        extra ports into its one row.
        */
        let listener_pids = servers
            .iter()
            .map(|server| server.pid)
            .collect::<HashSet<_>>();
        /*
        CDXC:Resources 2026-08-24:
        A dev server the user started for this project keeps listening after
        the shell that launched it is gone — `bun run storybook &`, a bundler
        that daemonises itself, a session that was slept or killed — so the
        listener re-parents to init and no session process tree claims it.
        Ownership by process tree alone therefore hid exactly the servers the
        user wants to reach from here. Accept a listener whose working
        directory is inside the active project root as well: Chrome, Discord,
        postgres, the ssh carriers, and every other loopback listener on the
        machine run from somewhere else, so they stay out of the section.
        */
        let active_project_label = self
            .latest_sidebar_project_snapshot
            .as_ref()
            .map(|snapshot| snapshot.display_name.clone())
            .unwrap_or_else(|| "Ghostex".to_string());
        let project_root = self
            .latest_sidebar_project_snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.in_memory_project_path.clone());
        #[cfg(target_os = "windows")]
        // Listeners are sampled inside the WSL distribution, so the project
        // root has to be compared in that distribution's path space.
        let project_root = project_root.and_then(|path| {
            if path.starts_with("/") {
                Some(path)
            } else {
                windows_terminal_backend::wsl_path_for_windows_path(&path)
                    .ok()
                    .map(std::path::PathBuf::from)
            }
        });
        /*
        The same working directory answers both questions a Dev Servers row
        needs: whether an unclaimed listener belongs here at all, and which
        project each row is serving. Sample every listener in one call rather
        than only the unclaimed ones, so a server started inside a live agent
        terminal is attributed to its project too.
        */
        let listener_cwds = match project_root.as_deref() {
            Some(_) => gpui_read_native_resource_process_cwds(
                &listener_pids.iter().copied().collect::<Vec<_>>(),
            ),
            None => HashMap::new(),
        };
        let mut grouped_servers: Vec<(GpuiNativeResourceServer, Vec<u16>)> = Vec::new();
        for server in servers {
            let Some(process) = processes.iter().find(|process| process.pid == server.pid) else {
                continue;
            };
            if gpui_native_resource_is_app_shell_process(process) {
                continue;
            }
            // Agent CLIs (such as `agy`) open internal loopback IPC sockets; never list an agent
            // itself as a Dev Server or let Stop Servers kill the agent.
            if matches!(
                gpui_native_resource_process_name(process)
                    .to_ascii_lowercase()
                    .as_str(),
                "agy"
                    | "antigravity"
                    | "claude"
                    | "codex"
                    | "opencode"
                    | "pi"
                    | "gemini"
                    | "copilot"
                    | "grok"
                    | "hermes"
            ) {
                continue;
            }
            let runs_in_active_project = project_root.as_deref().is_some_and(|root| {
                listener_cwds
                    .get(&server.pid)
                    .is_some_and(|cwd| cwd.starts_with(root))
            });
            if !claimed_pids.contains(&server.pid)
                && !gpui_native_resource_is_ghostex_owned_process(process)
                && !gpui_native_resource_is_ghostex_web_process(process)
                && !runs_in_active_project
            {
                continue;
            }
            match grouped_servers
                .iter_mut()
                .find(|(existing, _)| existing.pid == server.pid)
            {
                Some((existing, extra_ports)) => {
                    if server.port < existing.port {
                        extra_ports.push(existing.port);
                        *existing = server;
                    } else {
                        extra_ports.push(server.port);
                    }
                }
                None => grouped_servers.push((server, Vec::new())),
            }
        }

        grouped_servers.sort_by_key(|(server, _)| (server.port, server.pid));

        let mut server_rows = Vec::new();
        for (server, mut extra_ports) in grouped_servers {
            let Some(process) = processes.iter().find(|process| process.pid == server.pid) else {
                continue;
            };
            let owning_session = session_rows
                .iter()
                .chain(
                    other_project_groups
                        .iter()
                        .flat_map(|group| group.rows.iter()),
                )
                .find(|row| {
                    matches!(row.action, GpuiNativeResourceAction::Session)
                        && row.pids.contains(&server.pid)
                });
            let tree = gpui_collect_native_resource_process_tree_bounded(
                std::slice::from_ref(process),
                &children_by_parent,
                &|candidate| {
                    listener_pids.contains(&candidate.pid)
                        || gpui_native_resource_is_app_shell_process(candidate)
                },
            );
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&tree);
            extra_ports.sort_unstable();
            extra_ports.dedup();
            /*
            A port number alone does not say what the server is for, and a
            monorepo easily runs several at once. Name the project the listener
            is serving, plus the directory inside it when the server was
            started from a subfolder, so `localhost:6006` reads as the Ghostex
            Storybook rather than an anonymous port.
            */
            let project_detail = project_root.as_deref().and_then(|root| {
                let cwd = listener_cwds.get(&server.pid)?;
                let relative = cwd.strip_prefix(root).ok()?;
                Some(match relative.components().next() {
                    Some(_) => format!("{active_project_label}/{}", relative.display()),
                    None => active_project_label.clone(),
                })
            });
            let mut detail = format!(
                "{} pid {}",
                gpui_native_resource_process_name(process),
                process.system_pid
            );
            if let Some(project_detail) = project_detail {
                detail = format!("{project_detail} • {detail}");
            }
            if !extra_ports.is_empty() {
                detail.push_str(&format!(
                    " • also :{}",
                    extra_ports
                        .iter()
                        .map(|port| port.to_string())
                        .collect::<Vec<_>>()
                        .join(", :")
                ));
            }
            server_rows.push(GpuiNativeResourceRow {
                action: GpuiNativeResourceAction::Server,
                agent_icon: owning_session.and_then(|row| row.agent_icon),
                children: gpui_native_resource_child_rows(&tree, Some(server.pid)),
                cpu,
                detail,
                icon_path: BROWSER_ICON_WORLD,
                label: server.label,
                memory_mb,
                pids: tree.iter().map(|process| process.system_pid).collect(),
                termination_targets: tree.clone(),
                session_id: owning_session.and_then(|row| row.session_id.clone()),
                sleep_candidate: false,
                url: Some(server.url),
            });
        }

        let mut code_rows = Vec::new();
        /*
        CDXC:Resources 2026-09-04 WHY:
        The Code row is the code-server the app spawned (`node
        <root>/out/node/entry.js`, see source_code_server_spawn.rs), found by
        that entrypoint rather than by the substring "code-server": the
        substring picked the first process on the machine that merely
        mentioned it, such as a shell running `rg code-server`, and so
        charged an arbitrary process tree to the IDE while the real server
        was not running. Choosing the topmost match keeps the extension host
        and pty host as children instead of a second root, and claiming the
        tree stops the same pids from reappearing under Orphaned / Detached.
        */
        let is_code_server_entry =
            |process: &GpuiNativeResourceProcess| process.command.contains("/out/node/entry.js");
        if let Some(process) = processes.iter().find(|process| {
            is_code_server_entry(process)
                && !claimed_pids.contains(&process.pid)
                && !processes
                    .iter()
                    .any(|parent| parent.pid == process.ppid && is_code_server_entry(parent))
        }) {
            let tree = gpui_collect_native_resource_process_tree_bounded(
                std::slice::from_ref(process),
                &children_by_parent,
                &|candidate| claimed_pids.contains(&candidate.pid),
            );
            claimed_pids.extend(tree.iter().map(|process| process.pid));
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&tree);
            code_rows.push(GpuiNativeResourceRow {
                action: GpuiNativeResourceAction::Code,
                agent_icon: None,
                children: gpui_native_resource_child_rows(&tree, Some(process.pid)),
                cpu,
                detail: format!("pid {}", process.system_pid),
                icon_path: "titlebar/brand-vscode.svg",
                label: "VS Code".to_string(),
                memory_mb,
                pids: tree.iter().map(|process| process.system_pid).collect(),
                termination_targets: Vec::new(),
                session_id: None,
                sleep_candidate: false,
                url: None,
            });
        }

        let protected_pids = gpui_native_resource_protected_pids(&processes);
        let orphan_roots = processes
            .iter()
            .filter(|process| {
                !claimed_pids.contains(&process.pid)
                    && gpui_native_resource_is_ghostex_owned_process(process)
                    && gpui_native_resource_is_user_runtime_process(process)
                    && !protected_pids.contains(&process.pid)
                    && !gpui_native_resource_is_zmx_client(process)
                    && (session_inventory_error.is_none()
                        || gpui_native_resource_zmx_session_name(process).is_none())
            })
            .filter(|process| {
                !processes.iter().any(|parent| {
                    parent.pid == process.ppid
                        && !claimed_pids.contains(&parent.pid)
                        && gpui_native_resource_is_ghostex_owned_process(parent)
                        && gpui_native_resource_is_user_runtime_process(parent)
                })
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut orphan_rows = Vec::new();
        for root in orphan_roots {
            let tree = gpui_collect_native_resource_process_tree_bounded(
                std::slice::from_ref(&root),
                &children_by_parent,
                &|process| {
                    claimed_pids.contains(&process.pid) || protected_pids.contains(&process.pid)
                },
            );
            claimed_pids.extend(tree.iter().map(|process| process.pid));
            let (cpu, memory_mb) = gpui_sum_native_resource_processes(&tree);
            orphan_rows.push(GpuiNativeResourceRow {
                action: GpuiNativeResourceAction::Orphan,
                agent_icon: None,
                children: gpui_native_resource_child_rows(&tree, Some(root.pid)),
                cpu,
                detail: format!("pid {}", root.system_pid),
                icon_path: TITLEBAR_ICON_BOX,
                label: gpui_native_resource_process_name(&root),
                memory_mb,
                pids: tree.iter().map(|process| process.system_pid).collect(),
                termination_targets: tree.clone(),
                session_id: None,
                sleep_candidate: false,
                url: None,
            });
        }

        let app_roots = processes
            .iter()
            .filter(|process| {
                gpui_native_resource_is_app_bundle_process(process)
                    || (cfg!(target_os = "windows")
                        && gpui_native_resource_is_ghostex_owned_process(process))
            })
            .cloned()
            .collect::<Vec<_>>();
        let app_tree = gpui_collect_native_resource_process_tree(&app_roots, &children_by_parent);
        let (total_cpu, total_memory_mb) = gpui_sum_native_resource_processes(&app_tree);
        GpuiNativeResourcesSnapshot {
            browser_rows,
            code_rows,
            inactive_terminal_sleep_count,
            orphan_rows,
            other_project_groups,
            project_label: active_project_label,
            server_rows,
            session_rows,
            session_inventory_error,
            sleep_all_session_count,
            total_cpu,
            total_memory_mb,
        }
    }
}
