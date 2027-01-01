use super::drag::SidebarDropTarget;
use super::drop_lines::LineRow;
use super::{appearance::SidebarAppearance, model::NativeSidebarGroup};
use crate::GhostexGpuiApp;
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use gpui_component::v_flex;
use serde_json::{Value, json};

impl GhostexGpuiApp {
    /// CDXC:Bots 2026-09-27 DECISION:
    /// User: New Session under a bot starts a session with that bot, the same launch as its "+", so it opens in chat or terminal per the agent-interface setting instead of a plain terminal.
    ///
    /// The "New Session" row of a group with no sessions: a project's starts the agent remembered
    /// for it, the same one-click start as the New session button and its hotkey.
    ///
    /// CDXC:AgentLauncher 2026-12-08 WHY: the row opened a plain terminal, so with "Remember the
    /// agent you pick" set it ignored the remembered agent every other start in the project used
    /// (GitHub #1426). The phone's row matches (ProjectList.tsx, its `empty` row).
    fn start_native_sidebar_empty_group_session(
        &mut self,
        group_id: &str,
        is_bot: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if is_bot {
            self.dispatch_native_sidebar_ui(
                json!({"type": "projectAction", "action": "bot", "groupId": group_id}),
                cx,
            );
        } else {
            self.start_new_agent_session_in_group(group_id.to_string(), cx);
        }
    }

    fn is_dragging_native_group(&self, group: &NativeSidebarGroup) -> bool {
        let group_id = &group.group_id;
        if let Some(lead) = group.lane.as_ref().and_then(|lane| lane.lead.as_ref()) {
            let chat = &lead.row.sidebar_session_id;
            return self.native_sidebar.is_dragging("session", chat);
        }
        self.native_sidebar.is_dragging("group", group_id)
    }

    /// `rows` of a lane's section with what comes after them there: the older threads of the
    /// coordinator its header stands for.
    fn render_lane_section(
        &self,
        lane: &ghostex_gx_core::LaneView,
        section: &str,
        rows: AnyElement,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let after = match section {
            "threads" => lane
                .lead
                .as_ref()
                .and_then(super::threads::OlderThreadsRow::of_lane_lead)
                .map(|row| self.render_older_threads_row(row, appearance, cx))
                .into_iter()
                .collect(),
            _ => Vec::new(),
        };
        if after.is_empty() {
            return rows;
        }
        v_flex()
            .w_full()
            .flex_shrink_0()
            .child(rows)
            .children(after)
            .into_any_element()
    }

    /// A project's block: its header and, while it is open or folding, its rows and then its
    /// `session_groups` (session_group_tree.rs), which fold with it.
    pub(crate) fn render_native_sidebar_group(
        &self,
        group: &NativeSidebarGroup,
        session_groups: &[&NativeSidebarGroup],
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let view = cx.entity().clone();
        let group_id = group.group_id.clone();
        let key = format!("group:{}", group.group_id);
        let scale = appearance.scale;
        // CDXC:Sidebar 2026-09-24 DECISION:
        // User: don't show the Sessions label under a project or worktree when it's the only label there (no pinned, drafts or parked sessions). Superseded 2026-10-04: it no longer comes back while a session is dragged, because a drag must never change the sidebar's layout.
        let snapshot = self.native_sidebar.listed().cloned();
        let hide_lone_sessions_heading = matches!(group.sections.as_slice(), [only] if matches!(only.id.as_str(), "sessions" | "threads"));
        // CDXC:Autopilot 2026-12-05 DECISION in gx-core sidebar_view/chief.rs
        // `split_autopilot_rows`: in Autopilot's list the Ghostex AI entry holds only Autopilot's
        // rows, drawn bare (no header, heading or fold), the way the Bots list draws only bots.
        let autopilot_list = group.is_home
            && snapshot
                .as_deref()
                .is_some_and(|snapshot| snapshot.autopilot_mode);
        // Ghostex AI is its one row, with no header over it and nothing to fold (CDXC:Chief
        // 2026-12-28 in gx-core sidebar_view/chief.rs `one_ghostex_ai_row`).
        let ghostex_ai = group.is_home && !autopilot_list;
        let body = self
            .native_sidebar
            .disclosures
            .present(&key, group.collapsed && !autopilot_list && !ghostex_ai)
            .then(|| {
                let content = v_flex()
                    .w_full()
                    .pb(px(3.0 * scale))
                    // Before Ghostex AI's first open: its row's place (chief.rs).
                    .when(!autopilot_list, |column| {
                        column.children(
                            self.render_native_sidebar_chief_placeholder(group, appearance, cx),
                        )
                    })
                    // CDXC:Projects 2026-12-05 DECISION: User, of the quiet "New Chat" row that ended No project's Chats: "remove this please from the sidebar". No project draws no start row of its own, and the whole section is left out while it has no chats (2026-12-27, gx-core `is_empty_no_project`); its header's New Chat button and menu, the sidebar menu's New Chat and the New session button start one. Supersedes the 2026-11-26 and 2026-11-27 decisions that added the row (Q5260 C, Q5263 A, Q5283 A).
                    .when(
                        !group.is_home
                            && !group.is_no_project
                            && group.sessions.is_empty()
                            && group.project_context.is_some(),
                        |column| {
                            let id = group.group_id.clone();
                            let is_bot = group.bot_status().is_some();
                            let label = "New Session";
                            column.child(
                                div()
                                    .id(format!("native-empty-project-{id}"))
                                    .h(px(super::session_list::SESSION_HEIGHT * scale))
                                    .mx(px(3.0 * scale))
                                    .pl(px(26.0 * scale))
                                    .flex()
                                    .items_center()
                                    .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                                    .hover(|row| row.bg(appearance.hover))
                                    .relative()
                                    .child(label)
                                    .sidebar_drop_target("session-group", id.clone(), None, cx)
                                    .on_click(cx.listener(move |app, _, _, cx| {
                                        cx.stop_propagation();
                                        app.start_native_sidebar_empty_group_session(
                                            &id, is_bot, cx,
                                        );
                                    }))
                                    .map(|row| {
                                        self.sidebar_focus_stop(
                                            row,
                                            format!("empty-project:{}", group.group_id),
                                            super::focus_order::SidebarStopPlace::List,
                                            appearance,
                                            cx,
                                        )
                                    }),
                            )
                        },
                    )
                    .children(group.sections.iter().enumerate().map(|(index, section)| {
                        let key = format!("section:{}:{}", group.group_id, section.id);
                        // Ghostex AI's row has no heading to unfold it by, so it never stays
                        // folded (a fold saved before 2026-11-27 included).
                        let collapsed = section.collapsed
                            && !(group.is_home && section.id == "pinned")
                            && !autopilot_list;
                        let ids = self.native_sidebar.disclosures.section_ids(
                            &key,
                            &section.session_ids,
                            collapsed,
                        );
                        let body = self
                            .native_sidebar
                            .disclosures
                            .present(&key, collapsed)
                            .then(|| {
                                let rows = self.render_native_section_parts(
                                    group,
                                    self.native_section_parts(group, section, ids),
                                    appearance,
                                    cx,
                                );
                                let rows = match &group.lane {
                                    Some(lane) => self.render_lane_section(
                                        lane,
                                        &section.id,
                                        rows,
                                        appearance,
                                        cx,
                                    ),
                                    None => rows,
                                };
                                self.render_native_disclosure(key, rows, cx)
                            });
                        // Ghostex AI's row is pinned only to stay first, so it has no "Pinned"
                        // heading above it.
                        let hide_heading = hide_lone_sessions_heading
                            || autopilot_list
                            || (group.is_home && section.id == "pinned");
                        // The gap of the 2026-11-21 spacing (sections.rs).
                        let gap_above = if index > 0 && !hide_heading {
                            super::sections::SECTION_GAP_ABOVE
                        } else {
                            0.0
                        };
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .mt(px(gap_above * scale))
                            .when(!hide_heading, |column| {
                                column.child(
                                    self.render_native_section_header(
                                        group, section, appearance, cx,
                                    ),
                                )
                            })
                            .when(!hide_heading && body.is_some(), |column| {
                                column.child(
                                    div().h(px(super::sections::SECTION_HEADING_GAP_BELOW * scale)),
                                )
                            })
                            .children(body)
                            .into_any_element()
                    }));
                self.render_native_project_fold(
                    key,
                    content.into_any_element(),
                    session_groups,
                    hud,
                    appearance,
                    cx,
                )
            });
        // The line of a project drop is drawn on the project's whole block, header and sessions,
        // because a project dropped after an expanded one lands after its sessions too.
        let line_row = LineRow::Block("group", group.group_id.clone());
        let block = v_flex()
            .when(self.is_dragging_native_group(group), |row| {
                row.opacity(0.18)
            })
            .on_children_prepainted(move |bounds, _, cx| {
                if let (Some(first), Some(last)) = (bounds.first(), bounds.last()) {
                    let bounds = gpui::Bounds {
                        origin: first.origin,
                        size: gpui::size(first.size.width, last.bottom() - first.top()),
                    };
                    view.update(cx, |app, cx| {
                        app.record_native_project_bounds(&group_id, bounds, cx)
                    });
                }
            })
            .w_full()
            .flex_shrink_0()
            .when(!group.is_home, |block| {
                block.child(self.render_native_project_header(group, hud, appearance, false, cx))
            })
            // The folder rows the header's folder count chip unfolds (project_folders.rs).
            .when(!group.is_home, |block| {
                block.children(self.render_project_folder_rows(group, appearance, cx))
            })
            .children(body);
        let block = match ghostex_ai {
            true => self.with_main_hub_card(&group.group_id, block, cx),
            false => block.into_any_element(),
        };
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .child(block)
            .when(cx.has_active_drag(), |row| {
                // The project header's box reaches left over its chevron slot, so the line spans the box.
                row.child(self.native_sidebar.drop_lines.note(
                    line_row,
                    scale,
                    -super::project_header::PROJECT_HEADER_CHEVRON_INSET,
                    3.0,
                ))
            })
            .into_any_element()
    }
}
