//! Coordinator sends always have a visible destination, plain text and a Ghostex-owned
//! button. Pull them out of menus so a short extension-provided title can never send.

use std::hash::{DefaultHasher, Hash, Hasher};

use crate::app::gx_store::gx_rpc;
use ghostex_gx_protocol::extension_panel::{MessageCoordinatorAction, PanelAction, PanelMenuItem};
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::v_flex;
use serde_json::json;

use super::PanelPlace;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::screenshot_mode::masked_string;

// The same item can occur in two places (a panel and its Projects section). Both
// copies share a receipt. A new revision or changed message gets a fresh button.
fn review_key(
    place: &PanelPlace,
    block: &str,
    item: Option<&str>,
    message: &MessageCoordinatorAction,
) -> u64 {
    let mut hash = DefaultHasher::new();
    (
        &place.extension_id,
        place.surface,
        &place.session,
        place.revision,
        block,
        item,
        &message.project,
        &message.draft,
    )
        .hash(&mut hash);
    hash.finish()
}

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
    pub(super) fn submit_panel_review(
        &mut self,
        place: &PanelPlace,
        block: &str,
        item: Option<&str>,
        message: &MessageCoordinatorAction,
        cx: &mut gpui::Context<Self>,
    ) {
        let key = review_key(place, block, item, message);
        let reviews = &mut self.native_sidebar.panel_reviews;
        if reviews.iter().any(|(id, _)| *id == key) {
            return;
        }
        reviews.push_back((key, "Sending…"));
        if reviews.len() > 256 {
            reviews.pop_front();
        }
        cx.notify();
        let mut params = place.wire();
        params["baseRevision"] = json!(place.revision);
        params["blockId"] = json!(block);
        params["itemId"] = json!(item);
        params["messageCoordinator"] = json!(message);
        params["sendRequestId"] = json!(uuid::Uuid::new_v4().to_string());
        cx.spawn(async move |app, cx| {
            let answer = gx_rpc(None, "/api/extensionPanelAction", params).await;
            let _ = app.update(cx, |app, cx| {
                let reviews = &mut app.native_sidebar.panel_reviews;
                if let Err(error) = answer {
                    reviews.retain(|(id, _)| *id != key);
                    app.dispatch_gpui_app_modal_toast(
                        "warning",
                        "Review couldn't be sent",
                        &error.message,
                        cx,
                    );
                } else if let Some((_, status)) = reviews.iter_mut().find(|(id, _)| *id == key) {
                    *status = "Sent";
                }
                cx.notify();
            });
        })
        .detach();
    }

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
        let key = review_key(place, block, item, message);
        let status = self
            .native_sidebar
            .panel_reviews
            .iter()
            .find(|(id, _)| *id == key)
            .map(|(_, status)| *status);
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
        let preview = v_flex()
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
            .child(div().w_full().child(masked_string(message.draft.clone())));
        if let Some(status) = status {
            return preview
                .child(
                    div()
                        .text_color(appearance.muted)
                        .child(ghostex_i18n::tr(status)),
                )
                .into_any_element();
        }
        preview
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
