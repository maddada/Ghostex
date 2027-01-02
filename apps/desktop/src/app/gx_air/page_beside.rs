//! A Live page beside the chat: the page popup's own view (window/visual_page_modal.rs) as a card of
//! the main window, right of the chat. It belongs to the chat it was opened in: with another chat
//! open, or in Gx Max, it waits as it was left.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Bounds, Context, Entity, Hsla, InteractiveElement as _, IntoElement as _,
    MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement as _, Styled as _, Window, canvas,
    div, px,
};
use serde_json::{Value, json};

use crate::GhostexGpuiApp;
use crate::app::helpers::{
    GpuiRemoteProjectReference, WORK_AREA_FRAME_BORDER, WORK_AREA_FRAME_MARGIN,
    WORK_AREA_FRAME_RADIUS, chrome_ink, work_area_frame_border_color, work_area_frame_shadow,
};
use crate::app::model::app_modal_kind::GpuiAppModalKind;
use crate::app::native_chat::minimized_pages::PageOwnerChat;
use crate::app::visual_page_hidden::same_page;
use crate::app::window::visual_page_modal::{GpuiVisualPageModalWindow, PageArea, PagePlace};

/// The page's part of the room beside the sidebar until the user drags its edge, and the least the
/// page and the chat keep.
const PAGE_SHARE: f32 = 0.44;
const LEAST_WIDTH: f32 = 360.0;
/// The gap between the two cards, which is the edge to drag.
const EDGE: f32 = 6.0;

pub(super) struct PageBeside {
    key: u64,
    view: Entity<GpuiVisualPageModalWindow>,
    /// The chat it stands beside.
    owner: Option<PageOwnerChat>,
    area: PageArea,
}

#[derive(Clone, Copy)]
pub(super) struct PageDrag {
    from: f32,
    width: f32,
}

impl GhostexGpuiApp {
    /// Where a page opens: where the message says (the button that moves it), else the setting. A
    /// window without room for both has it as a popup.
    pub(crate) fn gx_air_page_place(&self, message: &Value) -> PagePlace {
        if !self.gx_air_on() {
            return PagePlace::default();
        }
        let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
        let wanted = message["place"]
            .as_str()
            .or_else(|| settings.object().get("gxAirOpenPages")?.as_str());
        let room = f32::from(self.main_window_bounds.size.width) - self.gx_air.sidebar_width;
        let fits = room >= 2.0 * LEAST_WIDTH;
        PagePlace {
            beside: (wanted == Some("beside") && fits).then(PageArea::default),
            can_move: fits,
        }
    }

    pub(crate) fn gx_air_page_key(&self) -> Option<u64> {
        self.gx_air.page.as_ref().map(|page| page.key)
    }

    pub(crate) fn gx_air_page_view(&self) -> Option<Entity<GpuiVisualPageModalWindow>> {
        self.gx_air.page.as_ref().map(|page| page.view.clone())
    }

    pub(crate) fn gx_air_page_shown(&self, cx: &App) -> Option<Entity<GpuiVisualPageModalWindow>> {
        self.gx_air_page_view()
            .filter(|view| !view.read(cx).is_hidden())
    }

    fn gx_air_chat_on_screen(&self, cx: &App) -> Option<PageOwnerChat> {
        let session = self.session_details_target_session()?;
        let chat = self.native_chat_view_for_shell_session(session)?;
        PageOwnerChat::of_chat(&chat.read(cx).config)
    }

    /// The page at `url` is beside this chat already. One that is asked for in a popup, or by
    /// another chat, gives its place up.
    pub(crate) fn gx_air_page_already_beside(
        &mut self,
        url: &str,
        place: &PagePlace,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(page) = &self.gx_air.page else {
            return false;
        };
        if !same_page(page.view.read(cx).url(), url) {
            return false;
        }
        if place.beside.is_some() && page.owner == self.gx_air_chat_on_screen(cx) {
            return true;
        }
        self.gx_air_close_page(cx);
        false
    }

    pub(crate) fn gx_air_show_page_beside(
        &mut self,
        key: u64,
        owner: Option<PageOwnerChat>,
        area: PageArea,
        build: impl FnOnce(&mut Window, &mut App) -> Entity<GpuiVisualPageModalWindow> + 'static,
        cx: &mut Context<Self>,
    ) {
        let owner = owner.or_else(|| self.gx_air_chat_on_screen(cx));
        // The view needs the main window, which is busy with the click that asked for the page.
        self.defer_in_main_window(cx, move |app, window, cx| {
            app.gx_air_close_page(cx);
            app.gx_air.page = Some(PageBeside {
                key,
                view: build(window, cx),
                owner,
                area,
            });
            cx.notify();
        });
    }

    /// What was typed in it is saved as it goes.
    pub(crate) fn gx_air_close_page(&mut self, cx: &mut Context<Self>) {
        let Some(page) = self.gx_air.page.take() else {
            return;
        };
        page.view.update(cx, |view, cx| view.set_hidden(true, cx));
        self.gx_air.page_drag = None;
        self.restore_keyboard_focus_after_app_modal(cx);
        cx.notify();
    }

    pub(super) fn gx_air_put_page_aside(&mut self, cx: &mut Context<Self>) {
        self.gx_air.page_drag = None;
        if let Some(view) = self.gx_air_page_view()
            && !view.read(cx).is_hidden()
        {
            view.update(cx, |view, cx| view.set_hidden(true, cx));
        }
    }

    pub(crate) fn gx_air_page_web_runtime_changed(&mut self, cx: &mut Context<Self>) {
        let Some(view) = self.gx_air_page_view() else {
            return;
        };
        self.defer_in_main_window(cx, move |_, window, cx| {
            view.update(cx, |view, cx| view.web_runtime_changed(window, cx));
        });
    }

    /// The page moves to the other place, opened there again: its draft and its scroll place are
    /// kept with the page.
    pub(crate) fn gx_air_move_page(
        &mut self,
        remote: Option<GpuiRemoteProjectReference>,
        cx: &mut Context<Self>,
    ) {
        let beside = self.gx_air.page.is_some() && self.shown_visual_page_key(cx).is_none();
        let view = match beside {
            true => self.gx_air_page_view(),
            false => self
                .native_app_modal
                .as_ref()
                .filter(|modal| modal.kind == GpuiAppModalKind::VisualPage)
                .and_then(|modal| modal.view.clone().downcast().ok()),
        };
        let Some(view) = view else {
            return;
        };
        let page = view.read(cx);
        let mut message = json!({
            "type": "open",
            "modal": "visualPage",
            "url": page.url(),
            "title": page.title(),
            "place": if beside { "popup" } else { "beside" },
            "step": page.step(),
        });
        if let Some(owner) = page.owner_chat() {
            message["ownerMachineId"] = owner.machine_id.clone().into();
            message["ownerProjectId"] = owner.project_id.clone().into();
            message["ownerSessionId"] = owner.session_id.clone().into();
        }
        if let Some(remote) = remote {
            message["remoteMachineId"] = remote.remote_machine_id.into();
            message["remoteProjectId"] = remote.project_id.into();
        }
        // The button's click is still being handled by the view that goes away.
        self.defer_in_main_window(cx, move |app, _, cx| {
            if beside {
                app.gx_air_close_page(cx);
            } else {
                app.remove_native_app_modal_window(cx);
            }
            app.open_gpui_visual_page_modal(&message, cx);
        });
    }

    fn gx_air_page_width(&self, window: &Window) -> f32 {
        let room = f32::from(window.viewport_size().width)
            - self.gx_air.sidebar_width
            - 2.0 * WORK_AREA_FRAME_MARGIN;
        let widest = (room - LEAST_WIDTH).max(LEAST_WIDTH);
        self.gx_air
            .page_width
            .unwrap_or(room * PAGE_SHARE)
            .clamp(LEAST_WIDTH, widest)
    }

    /// The page's card, right of the chat's.
    pub(crate) fn render_gx_air_page(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let page = self.gx_air.page.as_ref()?;
        let shown = self.gx_air.on()
            && self.takeover_page_on().is_none()
            && page.owner == self.gx_air_chat_on_screen(cx);
        let (view, area) = (page.view.clone(), page.area.clone());
        if view.read(cx).is_hidden() == shown {
            view.update(cx, |view, cx| {
                view.set_hidden(!shown, cx);
                if shown {
                    view.refresh_page_glass(window, cx);
                }
            });
        }
        if !shown {
            return None;
        }
        let placed = view.clone();
        let card = div()
            .id("gx-air-page")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .border(px(WORK_AREA_FRAME_BORDER))
            .border_color(work_area_frame_border_color())
            .rounded(px(WORK_AREA_FRAME_RADIUS))
            .shadow(work_area_frame_shadow())
            .child(view)
            .child(
                canvas(
                    move |bounds: Bounds<_>, window, _| {
                        if area.get() != bounds {
                            area.set(bounds);
                            window.on_next_frame(move |window, cx| {
                                placed.update(cx, |view, cx| view.placed(window, cx));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        Some(
            div()
                .id("gx-air-page-place")
                .flex_shrink_0()
                .flex()
                .w(px(self.gx_air_page_width(window) + EDGE))
                .h_full()
                .child(self.render_gx_air_page_edge(window, cx))
                .child(card)
                .into_any_element(),
        )
    }

    fn render_gx_air_page_edge(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let width = self.gx_air_page_width(window);
        let dragging = self.gx_air.page_drag;
        let app = cx.weak_entity();
        let ink = Hsla::from(chrome_ink());
        div()
            .id("gx-air-page-edge")
            .group("gx-air-page-edge")
            .flex_shrink_0()
            .w(px(EDGE))
            .h_full()
            .flex()
            .justify_center()
            .cursor_col_resize()
            .child(
                div()
                    .w(px(2.0))
                    .h_full()
                    .rounded_full()
                    .when(dragging.is_some(), |line| line.bg(ink.opacity(0.3)))
                    .group_hover("gx-air-page-edge", |line| line.bg(ink.opacity(0.2))),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, event: &gpui::MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    if event.click_count >= 2 {
                        app.gx_air.page_width = None;
                        app.persist_shell_layout_state();
                    } else {
                        app.gx_air.page_drag = Some(PageDrag {
                            from: event.position.x.as_f32(),
                            width,
                        });
                    }
                    cx.notify();
                }),
            )
            // The pointer leaves the edge while it is dragged, so the moves are the window's.
            .children(dragging.map(|drag| {
                let done = app.clone();
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                            if !phase.capture() {
                                return;
                            }
                            let _ = app.update(cx, |app, cx| {
                                if event.dragging() {
                                    let moved = drag.from - event.position.x.as_f32();
                                    app.gx_air.page_width = Some(drag.width + moved);
                                    cx.notify();
                                } else {
                                    app.gx_air_page_drag_ended(cx);
                                }
                            });
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() {
                                let _ = done.update(cx, |app, cx| app.gx_air_page_drag_ended(cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_0()
            }))
            .into_any_element()
    }

    fn gx_air_page_drag_ended(&mut self, cx: &mut Context<Self>) {
        if self.gx_air.page_drag.take().is_some() {
            self.persist_shell_layout_state();
            cx.notify();
        }
    }
}
