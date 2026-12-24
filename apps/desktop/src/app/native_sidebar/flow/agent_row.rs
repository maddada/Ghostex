//! The chat with Flow, the agent that keeps the lanes organized: a row of its own on top of the
//! list, which never scrolls away. It is in no lane and in none of Ghostex Classic's lists.

use std::sync::Arc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, ClickEvent, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::ElementExt as _;
use serde_json::{Value, json};

use ghostex_gx_core::FoldedStatus;
use ghostex_gx_core::flow_lanes::{FlowChat, FlowList};

use super::lane_header::flow_row_button;
use super::menus::{TYPE, page, row};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::native_sidebar::appearance::{
    SIDEBAR_NOTE_TEXT_SIZE, SIDEBAR_ROW_RADIUS, SidebarAppearance,
};
use crate::app::native_sidebar::focus_order::SidebarStopPlace;
use crate::app::native_sidebar::session_list::{SESSION_HEIGHT, SESSION_INSET_X, SESSION_SPACING};
use crate::app::native_sidebar::{decorations, menus, status};

const NAME: &str = "Flow";
const ICON: &str = "titlebar/wand.svg";
const STOP: &str = "flow-agent";
/// What the menus' commands do.
pub(super) const NEW_CHAT: &str = "newChatWithFlow";
pub(super) const OPEN_CHAT: &str = "openChatWithFlow";
/// Earlier chats the menu lists.
const MOST_EARLIER: usize = 12;

/// What the row shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AgentRow {
    /// The chat's session; `None` until there is one.
    session: Option<String>,
    status: FoldedStatus,
}

impl AgentRow {
    /// `None` while there is nothing to organize: a new person sees just a message box.
    pub(crate) fn of(list: &FlowList) -> Option<Self> {
        let session = session_of(list.flow.as_ref());
        let empty = list.lanes().next().is_none() && list.recent.is_empty() && list.more.is_empty();
        (session.is_some() || !empty).then(|| Self {
            session,
            status: list.flow_status(),
        })
    }
}

fn session_of(chat: Option<&FlowChat>) -> Option<String> {
    Some(chat?.row.as_ref()?.sidebar_session_id.clone())
}

impl GhostexGpuiApp {
    pub(super) fn render_flow_agent_row(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let view = self.native_sidebar.flow.view.as_ref()?;
        let agent = view.agent.clone()?;
        let scale = appearance.scale;
        let session = agent.session.as_deref();
        let (focused, visible) = session.map_or((false, false), |id| {
            self.gx_store_sidebar_row_focus(id, false, false, false)
        });
        let owner = menus::MenuOwner::default();
        let menu_owner = owner.clone();
        let state = [
            ("waiting for approval", agent.status.approval),
            ("needs an answer", agent.status.question),
            ("finished", agent.status.attention),
            ("working", agent.status.working),
        ];
        let state = state.into_iter().find(|(_, is)| *is);
        let row = div()
            .id("native-flow-agent")
            .group(STOP)
            .on_prepaint(menus::record_menu_owner(&owner))
            .role(gpui::Role::Button)
            .aria_label("Flow, the agent that keeps your lanes organized")
            .when_some(state, |row, (state, _)| row.aria_description(state))
            .aria_selected(focused)
            .relative()
            .h(px(SESSION_HEIGHT * scale))
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .pl(px(5.0 * scale))
            .pr(px(6.0 * scale))
            .gap(px(6.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .cursor_default()
            .text_color(chrome_color(0xd8d8d8, 0x292929))
            .when(visible && !focused, |row| row.bg(appearance.visible))
            .when(!focused, |row| {
                row.hover(|row| row.bg(appearance.session_hover))
            })
            .when(focused, |row| {
                row.bg(appearance.session_selected)
                    .child(decorations::session_outline(appearance))
            })
            .child(
                div()
                    .size(px(15.0 * scale))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(titlebar_svg_icon(ICON, 15.0 * scale, appearance.muted)),
            )
            .child(div().flex_shrink_0().child(NAME))
            .child(match session {
                Some(_) => {
                    self.render_flow_agent_end(&agent, &owner, focused, visible, appearance, cx)
                }
                // Until it has been talked to, it says what it is for.
                None => div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .text_size(px(SIDEBAR_NOTE_TEXT_SIZE * scale))
                    .text_color(appearance.muted)
                    .child(ghostex_i18n::tr("Keeps lanes tidy"))
                    .into_any_element(),
            })
            .on_click(cx.listener(|app, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                let modifiers = event.modifiers();
                if modifiers.shift || modifiers.platform || modifiers.control {
                    return;
                }
                app.close_sidebar_extension_view(window, cx);
                app.gx_store_open_flow_agent_chat(false, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    Self::show_native_sidebar_context_menu(
                        &app.flow_agent_menu(),
                        menu_owner.get(),
                        event.position,
                        scale,
                        window,
                        cx,
                    );
                }),
            )
            .map(|row| self.sidebar_focus_stop(row, STOP, SidebarStopPlace::Fixed, appearance, cx));
        let list = crate::app::native_sidebar::render::native_sidebar_list_insets(
            self.native_sidebar_side_insets(scale),
            false,
            scale,
        );
        let row = div()
            .w_full()
            .flex_shrink_0()
            .pb(px(SESSION_SPACING * scale))
            .pl(px(list.left + SESSION_INSET_X * scale))
            .pr(px(list.right + SESSION_INSET_X * scale))
            .child(row);
        Some(row.into_any_element())
    }

    /// How the chat is doing; on hover the button for its menu is there instead, as on a lane.
    fn render_flow_agent_end(
        &self,
        agent: &AgentRow,
        row: &menus::MenuOwner,
        focused: bool,
        visible: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let status = agent.status;
        let button_owner = menus::MenuOwner::default();
        let (owner, anchor) = (row.clone(), button_owner.clone());
        div()
            .relative()
            .ml_auto()
            .size(px(20.0 * scale))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(status.any(), |end| {
                let dots = status::folded_status_indicator(
                    status.working,
                    status.attention,
                    status.background_work,
                    status.question,
                    status.approval,
                    scale,
                    status::session_row_ring(appearance, focused, visible, None, false),
                );
                end.child(div().group_hover(STOP, |dots| dots.invisible()).child(dots))
            })
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .invisible()
                    .group_hover(STOP, |button| button.visible())
                    .child(
                        flow_row_button("More", "titlebar/dots.svg", STOP, appearance)
                            .on_prepaint(menus::record_menu_owner(&button_owner))
                            .on_click(cx.listener(move |app, event: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                Self::show_native_sidebar_menu_hung(
                                    &app.flow_agent_menu(),
                                    owner.get(),
                                    anchor.get(),
                                    Some((STOP.to_string(), menus::press_position(event))),
                                    event.position(),
                                    scale,
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }

    fn flow_agent_menu(&self) -> Value {
        let mut rows = vec![row(
            "New chat",
            "message-plus",
            json!({ "type": TYPE, "do": NEW_CHAT }),
        )];
        let list: Option<Arc<FlowList>> = self.gx_store_flow_list();
        let earlier = list.iter().flat_map(|list| &list.flow_earlier);
        let earlier: Vec<Value> = earlier
            .filter_map(|chat| {
                let session = session_of(Some(chat))?;
                let title = crate::app::screenshot_mode::masked_string(&chat.title);
                let open = json!({ "type": TYPE, "do": OPEN_CHAT, "session": session });
                Some(row(&title, "message-circle", open))
            })
            .take(MOST_EARLIER)
            .collect();
        if !earlier.is_empty() {
            rows.push(page("Earlier chats", "history", earlier));
        }
        Value::Array(rows)
    }
}
