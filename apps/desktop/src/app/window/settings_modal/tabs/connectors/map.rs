//! The Map tab: per workspace, which services each agent account reaches and how (through the hub,
//! as a Claude login's own claude.ai connector, or from the agent's own MCP settings), the ones
//! reached two ways, and "Found in your agents" with Move to hub. gxserver computes it
//! (`/api/readConnectorsMap`, server/src/connectors/map/), so every client draws the same map; this
//! file only lays it out.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, ROW_PADDING_X, ROW_PADDING_Y, settings_button,
    settings_list_item_wrapped_with_status, settings_section,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{store_copy_to_clipboard, store_gxserver_rpc};
use super::ConnectorsTab;
use super::data::{flag, list, text};
use super::page_tabs::PageTab;
use super::widgets::detail;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use serde_json::Value;
use std::time::Duration;

/// The map reads every agent's settings file and the Executor CLI's state.
const MAP_TIMEOUT: Duration = Duration::from_secs(30);
const CELL_WIDTH: f32 = 96.0;

/// How a cell reads: its label and colour.
fn cell_look(cell: &Value) -> (&'static str, Option<u32>) {
    let ways: Vec<String> = list(cell, "ways")
        .iter()
        .filter_map(|way| way.as_str().map(str::to_string))
        .collect();
    if flag(cell, "twoWays") {
        return ("2 ways", Some(0xfbbf24));
    }
    match ways.first().map(String::as_str) {
        Some("hub") => ("Hub", Some(0x34d399)),
        Some("claudeAi") => ("claude.ai", Some(0x60a5fa)),
        Some("own") => ("Own settings", Some(0xa78bfa)),
        _ => ("—", None),
    }
}

impl ConnectorsTab {
    /// Reads the map; a failure shows on the Map tab only.
    pub(super) fn read_map(&mut self, cx: &mut Context<Self>) {
        if !self.rpc_available(cx) {
            return;
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readConnectorsMap",
            serde_json::json!({}),
            MAP_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    match result {
                        Ok(map) => {
                            page.map = Some(map);
                            page.map_error = None;
                        }
                        Err(error) => page.map_error = Some(error),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// Services reached two ways, over every workspace: the Map tab's count.
    pub(super) fn map_needs_you(&self) -> usize {
        super::data::workspaces(self.map.as_ref())
            .iter()
            .map(|workspace| {
                list(workspace, "rows")
                    .iter()
                    .filter(|row| flag(row, "twoWays"))
                    .count()
            })
            .sum()
    }

    fn map_cell(&self, p: &SettingsPalette, cell: Option<&Value>) -> AnyElement {
        let (label, color) = cell.map(cell_look).unwrap_or(("—", None));
        let left_out = cell.is_some_and(|cell| flag(cell, "leftOut"));
        let pill = match color {
            Some(color) => div()
                .px(px(8.0))
                .py(px(2.0))
                .rounded_full()
                .bg(hsla(modal_rgba(color, 0.16)))
                .text_color(hsla(modal_rgba(color, 1.0)))
                .text_size(px(12.0))
                .child(label),
            None => div()
                .text_color(hsla(p.muted))
                .text_size(px(13.0))
                .child(label),
        };
        div()
            .w(px(CELL_WIDTH))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(2.0))
            .child(pill)
            .when(left_out, |this| {
                this.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(hsla(p.muted))
                        .child("hub's left out"),
                )
            })
            .into_any_element()
    }

    fn map_grid(&self, p: &SettingsPalette, workspace: &Value) -> Vec<AnyElement> {
        let agents = list(workspace, "agents");
        let rows = list(workspace, "rows");
        let mut elements: Vec<AnyElement> = Vec::new();
        let header = h_flex()
            .w_full()
            .px(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y))
            .gap(px(4.0))
            .items_end()
            .child(
                div()
                    .flex_1()
                    .min_w(px(140.0))
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child("Service"),
            )
            .children(agents.iter().map(|agent| {
                let detail_text = text(agent, "detail");
                div()
                    .w(px(CELL_WIDTH))
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .overflow_hidden()
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .truncate()
                            .child(crate::app::screenshot_mode::masked_string(text(
                                agent, "label",
                            ))),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(11.0))
                            .text_color(hsla(p.muted))
                            .truncate()
                            .child(
                                match (flag(agent, "getsHub"), text(agent, "hubIn").as_str()) {
                                    (false, _) => "no hub".to_string(),
                                    (true, "native") => "hub in Native chats".to_string(),
                                    (true, _) if detail_text.is_empty() => {
                                        "gets the hub".to_string()
                                    }
                                    (true, _) => {
                                        crate::app::screenshot_mode::masked_string(detail_text)
                                    }
                                },
                            ),
                    )
            }));
        elements.push(header.into_any_element());
        if rows.is_empty() {
            elements.push(
                div()
                    .px(px(ROW_PADDING_X))
                    .py(px(ROW_PADDING_Y))
                    .text_size(px(14.0))
                    .text_color(hsla(p.muted))
                    .child("No apps yet. Choose Add app or open Sign-ins.")
                    .into_any_element(),
            );
            return elements;
        }
        for row in &rows {
            let sources: Vec<String> = list(row, "sources")
                .iter()
                .filter_map(|source| source.as_str().map(str::to_string))
                .collect();
            let line = if sources.is_empty() {
                "Not in the hub".to_string()
            } else {
                format!("Hub: {}", sources.join(", "))
            };
            let cells = row.get("cells");
            elements.push(
                h_flex()
                    .w_full()
                    .px(px(ROW_PADDING_X))
                    .py(px(ROW_PADDING_Y))
                    .gap(px(4.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(140.0))
                            .overflow_hidden()
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .text_color(hsla(p.foreground))
                                    .truncate()
                                    .child(crate::app::screenshot_mode::masked_string(text(
                                        row, "name",
                                    ))),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(hsla(p.muted))
                                    .truncate()
                                    .child(line),
                            ),
                    )
                    .children(agents.iter().map(|agent| {
                        let id = text(agent, "id");
                        self.map_cell(p, cells.and_then(|cells| cells.get(&id)))
                    }))
                    .into_any_element(),
            );
        }
        elements
    }

    fn map_legend(&self, p: &SettingsPalette) -> AnyElement {
        let item = |label: &'static str, color: u32, meaning: &'static str| {
            h_flex()
                .gap(px(6.0))
                .items_center()
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded_full()
                        .bg(hsla(modal_rgba(color, 0.16)))
                        .text_color(hsla(modal_rgba(color, 1.0)))
                        .text_size(px(12.0))
                        .child(label),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(hsla(p.muted))
                        .child(meaning),
                )
        };
        h_flex()
            .w_full()
            .flex_wrap()
            .px(px(ROW_PADDING_X))
            .py(px(ROW_PADDING_Y))
            .gap(px(14.0))
            .child(item("Hub", 0x34d399, "through Ghostex"))
            .child(item(
                "claude.ai",
                0x60a5fa,
                "the Claude login's own connector, which wins over the hub's",
            ))
            .child(item(
                "Own settings",
                0xa78bfa,
                "the agent's own MCP settings",
            ))
            .child(item("2 ways", 0xfbbf24, "loaded twice"))
            .into_any_element()
    }

    pub(super) fn found_rows(
        &mut self,
        p: &SettingsPalette,
        workspace: &Value,
        service_key: &str,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let workspace_id = text(workspace, "workspaceId");
        let offline = !self.rpc_available(cx);
        let mut rows = Vec::new();
        for (index, found) in list(workspace, "found").into_iter().enumerate() {
            if text(&found, "service") != service_key {
                continue;
            }
            let service = text(&found, "serviceName");
            let agent = text(&found, "agentLabel");
            let mut line = format!(
                "{} · {} · {}",
                text(&found, "server"),
                text(&found, "address"),
                text(&found, "path")
            );
            if flag(&found, "secretsInline") {
                line.push_str(" · a key is written in this file and stays there");
            }
            if found["moveToHub"].is_object() {
                line.push_str(" · Move to hub starts a shared connection and copies the command to remove this copy yourself.");
            }
            let hint = text(&found, "removeHint");
            let server_move = found
                .get("moveToHub")
                .filter(|m| text(m, "source") == "server")
                .map(|m| text(m, "server"));
            let control = if let Some(server) = server_move {
                let (workspace_id, hint) = (workspace_id.clone(), hint.clone());
                Some(settings_button(
                    p,
                    SharedString::from(format!("connectors-map-{workspace_id}-move-{index}")),
                    "Move to hub",
                    None,
                    ButtonVariant::Outline,
                    offline,
                    None,
                    move |page: &mut Self, window, cx| {
                        page.move_server_to_hub(&workspace_id, &server, &hint, window, cx)
                    },
                    cx,
                ))
            } else if let Some(move_to) = found.get("moveToHub").filter(|m| m.is_object()) {
                let app = text(move_to, "app");
                let needs_sign_in = flag(move_to, "needsSignIn");
                let busy = self.is_busy(&workspace_id, &format!("composio-connect-{app}"));
                let (workspace_id, service) = (workspace_id.clone(), service.clone());
                Some(settings_button(
                    p,
                    SharedString::from(format!("connectors-map-{workspace_id}-move-{index}")),
                    if busy { "Opening…" } else { "Move to hub" },
                    None,
                    ButtonVariant::Outline,
                    offline || busy,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.move_to_hub(&workspace_id, &app, &service, &hint, needs_sign_in, cx)
                    },
                    cx,
                ))
            } else if flag(&found, "inHub") {
                let hint = hint.clone();
                Some(settings_button(
                    p,
                    SharedString::from(format!("connectors-map-{workspace_id}-copy-{index}")),
                    "Copy remove command",
                    Some("modals/settings/copy.svg"),
                    ButtonVariant::Outline,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        store_copy_to_clipboard(&page.store, hint.clone(), cx);
                        page.store.update(cx, |store, cx| {
                            store.toast(
                                "success",
                                "Remove command copied",
                                "Run it in a terminal; the hub already has this service.",
                                cx,
                            )
                        });
                    },
                    cx,
                ))
            } else {
                None
            };
            let status = if flag(&found, "twoWays") {
                ListItemStatus::Warning
            } else {
                ListItemStatus::Neutral
            };
            let title = crate::app::screenshot_mode::masked_string(if flag(&found, "twoWays") {
                format!("{service} · {agent} · 2 ways")
            } else {
                format!("{service} · {agent}")
            });
            rows.push(settings_list_item_wrapped_with_status(
                p,
                status,
                title,
                detail(line),
                control,
            ));
        }
        rows
    }

    /// Move to hub: connects the service in the workspace's Composio and copies the command that
    /// removes the agent's own copy (Ghostex never edits an agent's settings).
    fn move_to_hub(
        &mut self,
        workspace: &str,
        app: &str,
        service: &str,
        hint: &str,
        needs_sign_in: bool,
        cx: &mut Context<Self>,
    ) {
        if needs_sign_in {
            self.set_page_tab(PageTab::Sources, cx);
            self.store.update(cx, |store, cx| {
                store.toast(
                    "error",
                    "Sign in to Composio first",
                    &format!("Then Move to hub connects {service} for this workspace."),
                    cx,
                )
            });
            return;
        }
        store_copy_to_clipboard(&self.store, hint.to_string(), cx);
        self.notes.insert(
            super::data::busy_key(workspace, "composio-apps"),
            format!(
                "Once {service} is connected, remove the agent's own copy so it doesn't load twice. The command is copied: {hint}"
            ),
        );
        self.set_page_tab(PageTab::Services, cx);
        self.composio_connect(workspace, app, cx);
    }

    /// Move to hub for a service with its own server: opens the Connect dialog on it and copies
    /// the command that removes the agent's own copy.
    fn move_server_to_hub(
        &mut self,
        workspace: &str,
        service: &str,
        hint: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        store_copy_to_clipboard(&self.store, hint.to_string(), cx);
        self.notes.insert(
            super::data::busy_key(workspace, "servers"),
            format!(
                "Once it is connected, remove the agent's own copy so it doesn't load twice. The command is copied: {hint}"
            ),
        );
        self.set_page_tab(PageTab::Services, cx);
        self.open_connect_dialog(workspace, Some(service), window, cx);
    }

    /// Each workspace keeps its own account selection.
    pub(super) fn map_sections(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(String, Div)> {
        let mut sections = Vec::new();
        let Some(map) = self.map.clone() else {
            let line = self
                .map_error
                .clone()
                .unwrap_or_else(|| "Reading the map…".to_string());
            if let Some(section) = settings_section(
                p,
                "Apps",
                None,
                None,
                vec![
                    div()
                        .px(px(ROW_PADDING_X))
                        .py(px(ROW_PADDING_Y))
                        .text_size(px(14.0))
                        .text_color(hsla(p.muted))
                        .child(crate::app::screenshot_mode::masked_string(line))
                        .into_any_element(),
                ],
            ) {
                sections.push(("map".to_string(), section));
            }
            return sections;
        };
        let workspaces_enabled = flag(&map, "workspacesEnabled");
        let sign_ins_readable = map
            .get("signInsReadable")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        for workspace in super::data::workspaces(Some(&map)) {
            let id = text(&workspace, "workspaceId");
            let title = if workspaces_enabled {
                crate::app::screenshot_mode::masked_string(text(&workspace, "name"))
            } else {
                "Apps".to_string()
            };
            let mut rows = self.app_rows(p, &workspace, window, cx);
            if self.compare.as_ref() == Some(&id) {
                let count = list(&workspace, "agents").len();
                let width = 2. * ROW_PADDING_X + 140. + count as f32 * (CELL_WIDTH + 4.);
                let grid = div()
                    .min_w(px(width))
                    .flex()
                    .flex_col()
                    .children(self.map_grid(p, &workspace));
                rows.push(
                    div()
                        .id(SharedString::from(format!("compare-{id}")))
                        .w_full()
                        .overflow_x_scroll()
                        .child(grid)
                        .into_any_element(),
                );
                rows.push(self.map_legend(p));
            }
            let description = (!sign_ins_readable).then(|| {
                "Claude accounts are hidden because Ghostex cannot read agent sign-ins.".into()
            });
            if let Some(section) = settings_section(p, title, description, None, rows) {
                sections.push((format!("{id}-map"), section));
            }
        }
        sections
    }
}
