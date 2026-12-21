//! Coordinator sends always have a visible destination, plain text and a Ghostex-owned
//! button. Pull them out of menus so a short extension-provided title can never send.

use ghostex_gx_protocol::extension_panel::{PanelAction, PanelMenuItem};
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::v_flex;

use super::PanelPlace;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::screenshot_mode::masked_string;

impl PanelPlace {
    pub(super) fn can_submit(&self) -> bool {
        self.granted_permissions
            .iter()
            .any(|p| p == "coordinators.message")
    }
}

pub(super) fn reviews<'a>(
    action: Option<&'a PanelAction>,
    menu: Option<&'a [PanelMenuItem]>,
) -> impl Iterator<Item = &'a PanelAction> {
    action
        .into_iter()
        .chain(menu.unwrap_or_default().iter().map(|item| &item.action))
        .filter(|action| action.coordinator_submit().is_some())
}

pub(super) fn without_reviews(
    action: &mut Option<PanelAction>,
    menu: &mut Option<Vec<PanelMenuItem>>,
) {
    if action
        .as_ref()
        .is_some_and(|a| a.coordinator_submit().is_some())
    {
        *action = None;
    }
    if let Some(entries) = menu {
        entries.retain(|item| item.action.coordinator_submit().is_none());
        if entries.is_empty() {
            *menu = None;
        }
    }
}

impl GhostexGpuiApp {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_panel_review(
        &self,
        id: String,
        place: &PanelPlace,
        block: &str,
        item: Option<&str>,
        action: &PanelAction,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let message = action.coordinator_submit().expect("review action");
        let label = if place.can_submit() {
            "Send review"
        } else {
            "Open draft"
        };
        let scale = appearance.scale;
        let click_place = place.clone();
        let click_block = block.to_string();
        let click_item = item.map(str::to_string);
        let action = action.clone();
        v_flex()
            .w_full()
            .min_w_0()
            .p(px(8.0 * scale))
            .gap(px(5.0 * scale))
            .text_size(px(12.0 * scale))
            .child(
                div()
                    .w_full()
                    .text_color(appearance.muted)
                    .child(masked_string(format!("Coordinator · {}", message.project))),
            )
            .child(div().w_full().child(masked_string(message.draft.clone())))
            .child(
                div()
                    .id(SharedString::from(id))
                    .role(gpui::Role::Button)
                    .aria_label(ghostex_i18n::tr(label))
                    .cursor_pointer()
                    .px(px(10.0 * scale))
                    .py(px(5.0 * scale))
                    .rounded(px(6.0 * scale))
                    .bg(appearance.selected)
                    .hover(|button| button.bg(appearance.hover))
                    .child(ghostex_i18n::tr(label))
                    .on_click(cx.listener(move |app, _, window, cx| {
                        cx.stop_propagation();
                        app.run_native_panel_action(
                            &click_place,
                            &click_block,
                            click_item.as_deref(),
                            &action,
                            window,
                            cx,
                        );
                    })),
            )
            .into_any_element()
    }
}
