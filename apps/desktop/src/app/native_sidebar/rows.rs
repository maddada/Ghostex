use super::drag::SidebarDropTarget;
use super::{appearance::SidebarAppearance, model::NativeSidebarGroup};
use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

impl GhostexGpuiApp {
    /// CDXC:Bots 2026-09-27 DECISION:
    /// User: New Session under a bot starts a session with that bot, the same launch as its "+", so it opens in chat or terminal per the agent-interface setting instead of a plain terminal.
    ///
    /// The "New Session" row of a group with no sessions: a project's opens a terminal.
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
            self.dispatch_native_sidebar_command(
                json!({"type": "createProjectTerminal", "groupId": group_id}),
                cx,
            );
        }
    }

    /// No project's quiet "New Chat" row at the end of Chats. Clicking it starts a new chat in
    /// No project through the shared `start_new_agent_session_in_group` entry point.
    ///
    /// CDXC:Projects 2026-11-27 DECISION:
    /// User (Q5260 C, Q5263 A, Q5283 A): the row moved with the chats from Main Hub to No
    /// project, reads "New Chat" like the phone's sheet entry, and shows even while No project
    /// has no chats (it stands in for the empty project's "New Session" row).
    ///
    /// CDXC:Chief 2026-11-26 DECISION:
    /// User picked Part 2 option A (2026-11-24): rename Main Hub's "Sessions" section to "Chats"
    /// and end it with a quiet "New chat" row (chat-bubble outline icon, muted text). User
    /// (2026-11-26): remove the "Anything, no project needed" line that sat under it, so the row
    /// is one line.
    fn render_native_no_project_new_chat_row(
        &self,
        group: &NativeSidebarGroup,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let group_id = group.group_id.clone();
        h_flex()
            .id(format!("native-no-project-new-chat-{}", group.group_id))
            .role(gpui::Role::Button)
            .aria_label("New Chat in No project")
            .h(px(super::session_list::SESSION_HEIGHT * scale))
            .flex_shrink_0()
            .mx(px(super::session_list::SESSION_INSET_X * scale))
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(5.0 * scale))
            .cursor_pointer()
            .hover(|row| row.bg(appearance.session_hover))
            .child(
                div()
                    .size(px(15.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(titlebar_svg_icon(
                        "titlebar/message-plus.svg",
                        14.0 * scale,
                        appearance.muted,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(appearance.muted)
                    .child(ghostex_i18n::tr("New Chat")),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                app.start_new_agent_session_in_group(group_id.clone(), cx);
            }))
            .map(|row| {
                self.sidebar_focus_stop(
                    row,
                    format!("no-project-new-chat:{}", group.group_id),
                    super::focus_order::SidebarStopPlace::List,
                    appearance,
                    cx,
                )
            })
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
        // Main Hub's GBots, drawn after its Pinned section (Chief of Staff) and before its loose
        // sessions (native_sidebar/gbots_rows.rs).
        let snapshot = self.native_sidebar.snapshot.clone();
        let mut gbots = snapshot
            .as_deref()
            .and_then(|snapshot| self.render_native_gbots_section(group, snapshot, appearance, cx));
        let gbots_after = group
            .sections
            .iter()
            .position(|section| section.id == "pinned");
        let has_sessions_section = group
            .sections
            .iter()
            .any(|section| section.id == "sessions");
        let hide_lone_sessions_heading =
            gbots.is_none() && matches!(group.sections.as_slice(), [only] if only.id == "sessions");
        // CDXC:Autopilot 2026-12-05 DECISION in gx-core sidebar_view/chief.rs
        // `split_autopilot_rows`: in Autopilot's list the Ghostex AI entry holds only Autopilot's
        // rows, drawn bare (no header, heading or fold), the way the Bots list draws only bots.
        let autopilot_list = group.is_home
            && snapshot
                .as_deref()
                .is_some_and(|snapshot| snapshot.autopilot_mode);
        let body = self
            .native_sidebar
            .disclosures
            .present(&key, group.collapsed && !autopilot_list)
            .then(|| {
                let content = v_flex()
                    .w_full()
                    .pb(px(3.0 * scale))
                    // Main Hub before Chief of Staff's first open: its row's place (chief.rs).
                    .when(!autopilot_list, |column| {
                        column.children(
                            self.render_native_sidebar_chief_placeholder(group, appearance, cx),
                        )
                    })
                    .when(gbots_after.is_none(), |column| {
                        column.children(gbots.take())
                    })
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
                                    .rounded(px(5.0 * scale))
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
                        // Ghostex AI's computer rows have no heading to unfold them by, so they
                        // never stay folded (a fold saved before 2026-11-27 included).
                        let collapsed = section.collapsed
                            && !(group.is_home && section.id == "pinned")
                            && !autopilot_list;
                        let ids = self.native_sidebar.disclosures.section_ids(
                            &key,
                            &section.session_ids,
                            collapsed,
                        );
                        let append_new_chat_row = group.is_no_project && section.id == "sessions";
                        let body = self
                            .native_sidebar
                            .disclosures
                            .present(&key, collapsed)
                            .then(|| {
                                let sessions = group
                                    .sessions
                                    .iter()
                                    .map(|session| (session.session_id.as_str(), session))
                                    .collect::<std::collections::HashMap<_, _>>();
                                let rows = self.render_native_session_rows(
                                    group,
                                    ids.iter()
                                        .filter_map(|id| {
                                            sessions
                                                .get(id.as_str())
                                                .map(|session| (*session).clone())
                                        })
                                        .collect(),
                                    appearance,
                                    cx,
                                );
                                let section_content = if append_new_chat_row {
                                    v_flex()
                                        .w_full()
                                        .flex_shrink_0()
                                        .child(rows)
                                        .child(self.render_native_no_project_new_chat_row(
                                            group, appearance, cx,
                                        ))
                                        .into_any_element()
                                } else {
                                    rows
                                };
                                self.render_native_disclosure(key, section_content, cx)
                            });
                        // CDXC:Chief 2026-11-27 DECISION: User (Q5287 B): the Ghostex AI header
                        // is followed straight by one row per computer, with no "Pinned" heading
                        // above them (they are pinned only to stay first).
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
                            .when(gbots_after == Some(index), |column| {
                                column.children(gbots.take())
                            })
                            .into_any_element()
                    }))
                    .when(group.is_no_project && !has_sessions_section, |column| {
                        column
                            .when(!group.sections.is_empty(), |column| {
                                column
                                    .child(div().h(px(super::sections::SECTION_GAP_ABOVE * scale)))
                            })
                            .child(
                                self.render_native_no_project_new_chat_row(group, appearance, cx),
                            )
                    });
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
        let drop_line = self.native_sidebar_project_drop_line("group", &group.group_id);
        let block = v_flex()
            .when(
                self.native_sidebar.is_dragging("group", &group.group_id),
                |row| row.opacity(0.18),
            )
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
            .when(!autopilot_list, |block| {
                block.child(self.render_native_project_header(group, hud, appearance, false, cx))
            })
            .children(body);
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .child(block)
            .when_some(drop_line, |row, position| {
                // The project header's box reaches left over its chevron slot, so the line spans the box.
                row.child(super::drag::drop_line_spanning(
                    position,
                    scale,
                    px(-super::project_header::PROJECT_HEADER_CHEVRON_INSET * scale),
                    px(3.0 * scale),
                ))
            })
            .into_any_element()
    }
}
