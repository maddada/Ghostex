//! The Overview's "Your computers" card (the mesh) among search results on several pages: the app
//! draws that card on the Overview only, so its result is a line that opens it there.
use super::super::super::super::native_modal_kit::*;
use super::super::super::store::post_store_message;
use super::style::*;
use super::{RemoteTab, YOUR_COMPUTERS};
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div, px};
use gpui_component::h_flex;
use serde_json::json;

pub(super) fn your_computers_line(t: &RemoteTokens, cx: &mut Context<RemoteTab>) -> AnyElement {
    let p = t.p;
    h_flex()
        .w_full()
        .items_center()
        .gap(px(12.0))
        .px(px(14.0))
        .py(px(10.0))
        .rounded(px(MODAL_RADIUS_SECTION))
        .bg(hsla(p.raised))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(19.5))
                .text_color(hsla(t.foreground))
                .child(ghostex_i18n::tr("Your mesh")),
        )
        .child(compact_button(
            &p,
            "remote-your-computers",
            "Show",
            None,
            Look::Filled,
            28.0,
            14.0,
            None,
            false,
            None,
            |tab: &mut RemoteTab, _window, cx| {
                post_store_message(
                    &tab.store,
                    json!({
                        "type": "openRemoteGraph", "initialTab": "remote",
                        "initialRemoteSection": YOUR_COMPUTERS,
                    }),
                    cx,
                );
            },
            cx,
        ))
        .into_any_element()
}
