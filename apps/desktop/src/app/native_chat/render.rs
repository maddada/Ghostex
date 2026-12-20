use super::edit_shortcuts::ChatEditMenuActions as _;
use super::keyboard::ComposerInputActions as _;
use super::{appearance::ChatAppearance, indicator_overlay, state::NativeChatView};
use gpui::StatefulInteractiveElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, px,
};
use serde_json::json;

/// CDXC:SessionChat 2026-12-21 WHY: The list reserves the expanded composer's extra
/// height as end padding. While reading earlier lines, that padding scrolls away
/// (#1919). Mask the same strip for hit testing and paint, including cached rows.
/// During motion the mask stays fixed and the glass clip follows the moving edge.
struct TranscriptGlassClip {
    child: gpui::AnyElement,
    composer_outer_bounds: std::rc::Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    active: bool,
    settled_inset: gpui::Pixels,
}

impl gpui::IntoElement for TranscriptGlassClip {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for TranscriptGlassClip {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ContentMask<gpui::Pixels>>;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) -> Self::PrepaintState {
        let mask = (self.settled_inset > px(0.)).then(|| {
            let mut visible = bounds;
            visible.size.height = (bounds.size.height - self.settled_inset).max(px(0.));
            gpui::ContentMask { bounds: visible }
        });
        window.with_content_mask(mask, |window| self.child.prepaint(window, cx));
        mask
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        mask: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        window.with_content_mask(*mask, |window| self.paint_transcript(bounds, window, cx));
    }
}

impl TranscriptGlassClip {
    fn paint_transcript(
        &mut self,
        bounds: gpui::Bounds<gpui::Pixels>,
        window: &mut Window,
        cx: &mut gpui::App,
    ) {
        if !self.active {
            self.child.paint(window, cx);
            return;
        }
        let composer = self.composer_outer_bounds.get();
        if composer.size.height <= px(0.0) {
            self.child.paint(window, cx);
            return;
        }
        let clip_bottom = composer.top().clamp(bounds.top(), bounds.bottom());
        if clip_bottom >= bounds.bottom() - px(0.5) {
            self.child.paint(window, cx);
            return;
        }
        let clipped_height = clip_bottom - bounds.top();
        if clipped_height <= px(0.5) {
            return;
        }
        let clipped_bounds = gpui::Bounds {
            origin: bounds.origin,
            size: gpui::size(bounds.size.width, clipped_height),
        };
        let radius: gpui::AbsoluteLength = px(0.01).into();
        let clip_style = gpui::Style {
            overflow: gpui::Point::new(gpui::Overflow::Hidden, gpui::Overflow::Hidden),
            corner_radii: gpui::Corners {
                top_left: radius,
                top_right: radius,
                bottom_right: radius,
                bottom_left: radius,
            },
            ..Default::default()
        };
        clip_style.paint(clipped_bounds, window, cx, |window, cx| {
            self.child.paint(window, cx);
        });
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
#[gpui::test]
fn transcript_mask_stops_at_the_expanded_composer(cx: &mut gpui::TestAppContext) {
    use gpui::{Bounds, canvas, point, size};

    let cx = cx.add_empty_window();
    // The collapsed composer reserves 66px. The expanded stack starts 93px higher.
    let viewport = size(px(874.), px(782.));
    let composer = Bounds::new(point(px(0.), px(689.)), size(px(874.), px(159.)));
    cx.draw(point(px(0.), px(0.)), viewport, |_, _| {
        TranscriptGlassClip {
            child: gpui::div()
                .size_full()
                .overflow_hidden()
                .child(
                    canvas(
                        |_, window, _| window.content_mask().bounds.bottom(),
                        |bounds, prepaint_bottom, window, _| {
                            assert_eq!(bounds.bottom(), px(837.), "keep the entire row");
                            assert_eq!(prepaint_bottom, px(689.), "hit testing");
                            assert_eq!(window.content_mask().bounds.bottom(), px(689.), "painting");
                        },
                    )
                    .w_full()
                    .h(px(837.)),
                )
                .into_any_element(),
            composer_outer_bounds: std::rc::Rc::new(std::cell::Cell::new(composer)),
            active: false,
            settled_inset: px(93.),
        }
    });
}

impl NativeChatView {
    /// Takes this frame's window width, which a Transcript width percentage is a share of. The
    /// list only remeasures its rows when its own width changes, so a percentage column that
    /// changed with the window while the pane kept its width remeasures them here.
    fn sync_window_width(&mut self, p: &ChatAppearance, window: &Window) {
        let width = window.viewport_size().width.as_f32();
        if (self.window_width - width).abs() < 0.5 {
            return;
        }
        let before = self.transcript_column_cap(p);
        self.window_width = width;
        if p.transcript_width.is_some() && (self.transcript_column_cap(p) - before).abs() > 0.5 {
            self.list.remeasure();
            self.subagent_list.remeasure();
        }
    }

    /// A soft panel of the work area colour behind the transcript's reading column while an art
    /// theme's artwork shows behind the window: solid across the column (plus a margin), fading out
    /// to clear over `FADE` on each side, so the artwork stays sharp beside the chat and the text
    /// sits on a calm ground. `None` without an ASCII or Dither artwork (a Picture keeps the chat as
    /// it was, CDXC:Theming 2026-11-25 DECISION on `stylise_artwork` in helpers/window_art.rs).
    ///
    /// CDXC:Theming 2026-11-25 DECISION:
    /// User, of the ASCII artwork showing through behind the chat's text and tables: "it is looking quite good actually ... do something to improve the visibility of this chat window". The chat keeps the artwork around it and draws its reading column on a panel of the theme's work area colour that fades out at its sides: 70% over a 160-point fade, after "the fede in the middle make it a little reansparent" (82%, then 60%) and "a litttle more fade for the chat".
    pub(super) fn art_reading_panel(&self, p: &ChatAppearance) -> Option<gpui::AnyElement> {
        const MARGIN: f32 = 40.0;
        const FADE: f32 = 160.0;
        const STRENGTH: f32 = 0.7;
        if !crate::app::helpers::window_art_stylised() {
            return None;
        }
        let s = p.scale;
        let pane = self.bounds.get().size.width.as_f32();
        let column = self.transcript_column_cap(p).min(pane) + 2.0 * MARGIN * s;
        let solid = crate::app::helpers::workspace_background_color().opacity(STRENGTH);
        let clear = solid.opacity(0.0);
        let fade = |angle: f32| {
            div()
                .flex_shrink_0()
                .w(px(FADE * s))
                .h_full()
                .bg(gpui::linear_gradient(
                    angle,
                    gpui::linear_color_stop(clear, 0.0),
                    gpui::linear_color_stop(solid, 1.0),
                ))
        };
        Some(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .justify_center()
                .child(fade(90.0))
                .child(div().flex_shrink_0().w(px(column)).h_full().bg(solid))
                .child(fade(270.0))
                .into_any_element(),
        )
    }

    /// Decides this frame's `held_text_width`: while a window panel or the docked Session details
    /// column slides (`terminal_element::grid_resize_held`, `session_details.motion`) and the pane's width would change the transcript's
    /// text width, the rows keep the width they had before the slide, centred; the settling frame
    /// gives them the new one.
    ///
    /// CDXC:SessionChat 2026-10-10 WHY: a slide that squeezed or freed the chat (the side panel
    /// opening beside it) re-wrapped and re-measured every visible message on every frame; a long
    /// thread on a 4K 240 Hz screen drew it at ~30 ms a frame. A pane that only re-centres a
    /// capped transcript keeps sliding live, so nothing holds then. Terminals hold their grid the
    /// same way.
    fn hold_text_width_while_sliding(&mut self, p: &ChatAppearance) {
        let pane = self.bounds.get().size.width.as_f32();
        let natural = self.transcript_text_width(p);
        self.frame_text_width = natural;
        if crate::terminal_element::grid_resize_held()
            || self.session_details.motion.frame().animating
            || self.board.motion.frame().animating
        {
            self.held_text_width = self
                .settled_text_width
                .filter(|settled| (settled - natural).abs() > 0.5);
        } else {
            self.settled_text_width = (pane > 0.0).then_some(natural);
            self.held_text_width = None;
        }
    }

    /*
    CDXC:SessionChat 2026-09-20 WHY:
    The desktop shell lets this pane's transcript pass under the floating workarea header, and that
    is only safe while the transcript really is the first thing in the pane. Everything this render
    can put above it (the error banner, the "load earlier turns" button, the search bar, the fork
    branch button, and the maximized window's bare background) is chrome the header would hide, so
    the shell asks here first and keeps its old top edge instead. A new region above the transcript
    belongs in this list. The fork button is in it even though it costs the transcript no row: it is
    still drawn in the pane's top-right corner, which is exactly where the header would cover it.
    */
    pub(crate) fn renders_region_above_transcript(&self) -> bool {
        if self.maximized_window.is_some() {
            return true;
        }
        self.error.is_some()
            || (self.snapshot["hasMore"] == true && self.list.item_count() == 0)
            || self.search_open()
            || self.snapshot["forkBranches"]["count"].as_u64().is_some()
    }

    /// True while the transcript shows its first row from its very top, so nothing sits above the
    /// header to fade out.
    /// Set by the app each frame from `agents_column_flows_under_workarea_header`; the first row is
    /// remeasured when it changes so its top padding follows.
    pub(crate) fn set_under_workarea_header(&mut self, under: bool, cx: &mut Context<Self>) {
        if self.under_workarea_header == under {
            return;
        }
        self.under_workarea_header = under;
        if self.list.item_count() > 0 {
            self.spliced_height
                .splice(&self.list, || self.list.splice(0..1, 1));
        }
        cx.notify();
    }

    /// Set by the app each frame from the pane's rails (`render_workspace_leaf`).
    pub(crate) fn set_right_rail_reach(&mut self, reach: f32, cx: &mut Context<Self>) {
        if self.right_rail_reach != reach {
            self.right_rail_reach = reach;
            cx.notify();
        }
    }

    /// Whether the transcript list sits at its very top; cached outside render so reading this
    /// from `GhostexGpuiApp::render` never registers a GPUI Fast scroll-offset dependency on the
    /// root window.
    pub(crate) fn transcript_scrolled_to_top(&self) -> bool {
        self.transcript_at_top.get()
    }

    pub(super) fn list_is_at_top(&self) -> bool {
        let top = self.list.logical_scroll_top();
        top.item_ix == 0 && top.offset_in_item <= px(0.0)
    }

    /// Re-checks the top/bottom edge booleans outside render and notifies only on transitions.
    pub(super) fn sync_scroll_edge_flags(&mut self, cx: &mut Context<Self>) {
        let now_top = self.list_is_at_top();
        if self.transcript_at_top.replace(now_top) != now_top
            && let Some(app) = self.config.app.as_ref().and_then(|app| app.upgrade())
        {
            app.update(cx, |_, cx| cx.notify());
        }
        let scale = super::appearance::ChatAppearance::current(&self.snapshot).scale;
        let left_bottom =
            super::scroll_bottom::transcript_left_bottom(&self.list, &self.spliced_height, scale);
        if self.scroll_bottom_drawn.replace(left_bottom) != left_bottom {
            self.notify_scroll_bottom_changed(cx);
        }
        if self.composer_scroll_collapsed() {
            let past_rows = -self.list.scroll_px_offset_for_scrollbar().y.as_f32()
                - (self.list.max_offset_for_scrollbar().y.as_f32() - self.transcript_inset);
            if past_rows > 1.0 {
                self.expand_composer(false, cx);
            }
        }
    }

    /// How wide the columns docked at the chat's right edge (the coordinator board and Session
    /// details) were last drawn, sliding included. The header's fade over the transcript stops at
    /// their left edge (`render_workarea_header_content_fade`).
    pub(crate) fn docked_columns_width(&self) -> f32 {
        self.board.dock_drawn_width + self.session_details.dock_width
    }
}

impl Render for NativeChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::scroll_bottom::register(cx);
        super::tray_hotkeys::register(cx);
        super::search::register(cx);
        super::zoom::register(cx);
        super::composer_references::nudge_chats_on_mask_change();
        let first_render = self.last_render.is_none();
        self.last_render = Some(web_time::Instant::now());
        if first_render || window.view_was_notified(cx.entity_id()) {
            self.refresh_issue_links(cx);
            self.refresh_links_pill(cx);
            self.refresh_minimized_pages(cx);
        }
        self.note_drawn_in(window, cx);
        if self.maximized_window.is_none() {
            self.ensure_input_in_render(window, cx);
        }
        self.release_held_send(window, cx);
        self.sync_form_inputs(window, cx);
        self.sync_catch_up_find(window, cx);
        self.sync_chat_zoom();
        let p = ChatAppearance::current_with_glass(
            &self.snapshot,
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let s = p.scale;
        // Docked, floating or none: decided before anything measures the transcript's width, and
        // before the hold below reads whether the docked column is sliding.
        self.sync_session_details(&p, window, cx);
        self.sync_coordinator_board(&p, window, cx);
        self.sync_window_width(&p, window);
        self.hold_text_width_while_sliding(&p);
        self.sync_search_scroll();
        self.sync_files_links_jump();
        self.sync_sent_history_jump();
        self.sync_open_question_jump(window);
        // A card above the composer that is opening or closing needs the next frame; the
        // transcript's rows ask for theirs as they are drawn.
        if self.disclosure_motion.borrow().running() {
            window.request_animation_frame();
        }
        self.sync_disclosure_anchor(window);
        self.sync_reply_arrival(cx);
        self.sync_transcript_focus_anchor(window, cx);
        /*
        CDXC:SessionChat 2026-09-18 WHY:
        React's maximized composer is a fixed overlay across the whole chat pane, so nothing of the
        conversation is left around it. The native one is a pane-sized child window over a
        translucent scrim, which leaves this pane painting underneath it: the transcript's rails and
        minimap showed through the margins. While it is up, the pane behind renders
        its background only.
        */
        let maximized = self.maximized_window.is_some();
        let glass = crate::app::helpers::window_glass_active_in(window);
        // Under glass the subagent viewer sits straight on the pane's glass, so the chat behind it
        // is not painted (subagent_view.rs, `render_subagent_viewer`).
        let covered = maximized || (glass && self.snapshot["subagent"].is_object());
        self.sync_search_folds(&p, cx);
        let search_bar = if covered {
            None
        } else {
            self.render_search_bar(&p, window, cx)
        };
        let state = self.snapshot.clone();
        // The chat's own failure (it could not load or start) is the same card as the chat box's.
        let error_card = self.error.clone().map(|error| {
            let card = ghostex_gx_chat_core::session::error_card::error_card(&error, None);
            self.error_card("chat-load-error", &card, Vec::new(), &p, cx)
        });
        let rows = self.list.item_count();
        // Overlay `ComposerHost` over full-height `TranscriptHost` in all window modes (opaque,
        // art-themed, and translucent window glass without artwork via paint-time clipping in
        // `TranscriptGlassClip`). That keeps `TranscriptHost`'s bounds, content mask and list
        // padding stable during motion. The mask changes only at the expanded endpoint,
        // so intermediate frames can replay cached rows.
        let can_overlay = !covered
            && !maximized
            && rows > 0
            && !super::composer_scroll::keep_composer_expanded()
            && self.composer_expanded_outer_height.get() > 0.0;
        self.composer_overlay_active = can_overlay;
        crate::app::helpers::indicator_animation::render_indicator_frames_animation_only(
            cx.entity_id(),
        );
        let animation_only =
            crate::app::helpers::indicator_animation::take_animation_only_render(cx.entity_id());
        if maximized {
            self.pending_composer_frame = None;
            self.transcript_inset = 0.0;
            self.current_transcript_inset.set(0.0);
        } else if !can_overlay
            || self.composer_host_needs_render(animation_only, &p, glass, window, cx)
        {
            let frame = self.composer_frame(cx);
            let effective_inset = if can_overlay && frame.collapsed && !frame.running {
                self.transcript_bottom_pad()
            } else {
                frame.transcript_inset
            };
            self.transcript_inset = effective_inset;
            self.current_transcript_inset.set(effective_inset);
            self.pending_composer_frame = Some(frame);
        } else if can_overlay
            && self.composer_animation.shown_collapsed()
            && !self.composer_animation.is_animating()
        {
            let pad = self.transcript_bottom_pad();
            self.transcript_inset = pad;
            self.current_transcript_inset.set(pad);
        }
        // A view shown another session holds no rows for the last one's sent messages
        // (send_watch.rs); a no-op otherwise, since the watch keeps the list in step itself.
        if self.sync_sent_rows()
            && let Some(host) = &self.transcript_host
        {
            window.render_view_this_frame(host.entity_id());
        }
        // Where the rows' moving parts are drawn this frame, decided before the rows are.
        let rows_in_place = self.sync_motion_in_place(window);
        let transcript = self.render_transcript_host(animation_only, window, cx);
        // The repeating indicators over the rows and in the composer's stack are drawn by the pane
        // over the chat when it can, so their ticks leave the chat cached (indicator_overlay.rs).
        let lifted = self.indicators_lifted(cx.entity_id());
        let overlay = self.indicator_overlay.clone();
        if covered {
            if !maximized {
                self.composer_painted_focused.set(false);
            }
            // The composer is not drawn, so neither is its working card, nor its where pill.
            self.set_where_pill_shows_project(false, cx);
            overlay.set(indicator_overlay::WORKING_LEAD, None);
            overlay.set(indicator_overlay::WORKING_TRACK, None);
            overlay.set(indicator_overlay::SEND_TIP, None);
        }
        let composer = if !covered {
            self.render_composer_host(animation_only, &p, glass, window, cx)
        } else if maximized {
            div().h(px(148.0 * s)).into_any_element()
        } else {
            div().into_any_element()
        };
        let (body, sibling_composer) = if covered {
            overlay.set(indicator_overlay::ROW_MOTION, None);
            (None, Some(composer))
        } else {
            let content = transcript;
            // The ↓ button floats in the pane; it moved there from a frosted window of its own
            // (helpers/floating_glass.rs, `frosted_hosting_active`).
            let hosted = glass && crate::app::window::frosted_host::frosted_hosting_active();
            let jump_down_in_pane = !hosted && rows > 0 && self.scroll_bottom_drawn.get();
            // The ↓ drawn in the pane sits over the rows, so the pane must not draw above it.
            let lift_rows = lifted && !jump_down_in_pane;
            // The rows draw their moving parts themselves (`sync_motion_in_place`): no layer.
            let in_place = |key: &'static str, layer: Option<indicator_overlay::Layer>| {
                let layer = layer.filter(|_| !rows_in_place);
                overlay.set(key, layer.clone().filter(|_| lift_rows));
                layer.filter(|_| !lift_rows).map(|layer| layer())
            };
            let row_motion = in_place(indicator_overlay::ROW_MOTION, self.row_motion_layer());
            if can_overlay {
                let clip_glass_transcript = glass && !crate::app::helpers::window_art_active();
                let transcript_box = div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .mb(px(self.transcript_overlay_margin_bottom()))
                    .child(content)
                    // The running tool calls' shimmer and spinner, over their rows (row_motion.rs).
                    .children(row_motion);
                let clipped_transcript = TranscriptGlassClip {
                    child: transcript_box.into_any_element(),
                    composer_outer_bounds: self.composer_outer_bounds.clone(),
                    active: clip_glass_transcript,
                    settled_inset: if self.composer_animation.is_animating()
                        || self.composer_animation.shown_collapsed()
                    {
                        px(0.)
                    } else {
                        px(self.transcript_bottom_pad())
                    },
                };
                let stage = div()
                    .id("chat-transcript")
                    .role(gpui::Role::Document)
                    .aria_label("Conversation")
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .child(clipped_transcript)
                    .child(composer)
                    .child(self.transcript_scrollbar())
                    .into_any_element();
                (Some(stage), None)
            } else {
                let stage = div()
                    .id("chat-transcript")
                    .role(gpui::Role::Document)
                    .aria_label("Conversation")
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .w_full()
                    .child(content)
                    // The running tool calls' shimmer and spinner, over their rows (row_motion.rs).
                    .children(row_motion)
                    .child(self.render_jump_down_host())
                    .into_any_element();
                (Some(stage), Some(composer))
            }
        };
        let bounds = self.bounds.clone();
        let picker_chat = cx.weak_entity();
        // Whatever a pane-frame change has to act on: the windows that cover the pane, and any open menu.
        let pane_frame_watched = self.pane_windows_open() || self.option_menu.is_some();
        let suggestion_shadow = self.render_suggestion_shadow(&p);
        let content_ready = self.error.is_none()
            && (rows > 0
                || matches!(
                    state["status"].as_str(),
                    Some("ready" | "working" | "empty")
                ));
        let session_id = self.config.sidebar_session_id.clone();
        let shell_session_id = self.config.shell_session_id;
        let app = self.config.app.clone();
        let pane_focused = self.pane_focused;
        let composer_ready = self.composer_ready;
        let account_switch_card = self.render_account_switch_card(&p, cx);
        // The transcript that places the floating controls' own windows is not drawn while
        // covered, and outside window glass the scroll-bottom pill is drawn in the pane
        // (scroll_bottom.rs). The Boost callout has no in-window fallback, so it stays owned by
        // its own overlay window regardless of glass.
        if covered {
            self.hide_frosted_overlays(cx);
        } else if !(glass && crate::app::window::frosted_host::frosted_hosting_active()) {
            self.hide_frosted_overlay(
                super::frosted_overlay_window::FrostedOverlay::ScrollBottom,
                cx,
            );
            self.hide_frosted_overlay(super::frosted_overlay_window::FrostedOverlay::JumpDown, cx);
        }
        let subagent_viewer = self.render_subagent_viewer(&p, window, cx);
        let edit_menu = self.edit_menu(window, cx);
        let session_details_dock = self.render_session_details_dock(&p, window, cx);
        // A coordinator's board docks between the chat and Session details (coordinator_board.rs).
        let board_dock = self.render_coordinator_board_dock(&p, cx);
        // A side chat says whose it is, with Bring back and Delete (side_chats.rs).
        let side_chat_bar = self.side_chat_bar(&p, cx);
        // A GBot's chat shows its desk above the transcript (gbot_desk.rs).
        let gbot_desk = self.gbot_desk(&p, cx);
        // Copy, Add to Chat and Reply by a transcript selection (selection_bar.rs).
        let selection_bar = if covered {
            self.close_selection_bar(cx);
            None
        } else {
            self.render_selection_bar(&p, window, cx)
        };
        let selection_bar_listeners = self.selection_bar_listeners(cx);
        let pane_bounds = self.session_details_pane_bounds();
        let art_reading_panel = self.art_reading_panel(&p);
        let chat = div()
            .id("native-session-chat")
            .role(gpui::Role::Group)
            .aria_label("Session chat")
            /*
            CDXC:SessionChat 2026-09-28 WHY:
            User: clicking the chat transcript and then typing must send the keys to the chat box (the 2026-09-22 background typing decision in edit_shortcuts.rs). A press on empty transcript space hit nothing focusable, so focus stayed wherever it was and the keys never passed this view's capture listener, which is what hands them to the composer. The view takes focus itself; GPUI gives a press to the innermost focusable element, so the composer, the answer fields and the transcript text keep their own clicks.
            */
            .track_focus(&self.surface_focus)
            .tab_stop(false)
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .on_action(cx.listener(Self::handle_action))
            .font_family(p.font.clone())
            .text_size(px(14.0 * s))
            .line_height(px(22.75 * s))
            // Under window glass the transcript sits on the frosted column like the terminals do.
            .bg(if crate::app::helpers::window_glass_active_in(window) {
                gpui::transparent_black()
            } else {
                p.background
            })
            .text_color(p.primary)
            .capture_any_mouse_down(cx.listener(
                |chat, event: &gpui::MouseDownEvent, window, cx| {
                    super::focus::reclaim_keyboard_focus(window);
                    chat.note_short_pane_composer_press(event.position, cx);
                },
            ))
            .capture_action(cx.listener(Self::scroll_bottom_action))
            .capture_action(cx.listener(Self::tray_hotkey_action))
            .capture_action(cx.listener(Self::open_search_action))
            .capture_action(cx.listener(Self::chat_zoom_in_action))
            .capture_action(cx.listener(Self::chat_zoom_out_action))
            .capture_action(cx.listener(Self::chat_zoom_reset_action))
            .capture_key_down(cx.listener(|chat, event: &gpui::KeyDownEvent, _, cx| {
                chat.selection_bar_key_down(event, cx)
            }))
            .capture_key_down(cx.listener(Self::composer_key_down))
            .composer_input_actions(cx)
            .capture_key_up(cx.listener(|chat, _, _, _| chat.composer_held_key = None))
            .capture_action(cx.listener(Self::composer_copy))
            .capture_action(cx.listener(Self::composer_cut))
            .capture_action(cx.listener(Self::composer_undo))
            .capture_action(cx.listener(Self::composer_redo))
            .capture_action(cx.listener(Self::note_paste_started))
            .chat_edit_menu_actions(edit_menu)
            .on_drop(cx.listener(Self::drop_composer_files))
            // First, so the transcript and everything else draw over it.
            .children(art_reading_panel)
            .when_some(error_card, |this, card| {
                this.child(div().p(px(16.0 * s)).child(card))
            })
            // Only React's one manual case: a transcript with no rows yet. A filled
            // one pages itself near the top and keeps its anchor (pagination.rs).
            .when(
                !covered && state["hasMore"] == true && self.list.item_count() == 0,
                |this| {
                    this.child(
                        div().flex().justify_center().child(
                            self.chat_button(
                                "load-earlier".into(),
                                if state["loadingEarlier"] == true {
                                    "Loading earlier turns…"
                                } else {
                                    "Load earlier turns"
                                }
                                .into(),
                                json!({"type":"loadEarlier"}),
                                &p,
                                cx,
                            ),
                        ),
                    )
                },
            )
            .children(gbot_desk)
            .children(side_chat_bar)
            // The search bar is a sibling region above the list, never an overlay on it.
            .when_some(search_bar, |this, bar| this.child(bar))
            // The transcript (or the welcome that stands in for an empty one), carrying the fork
            // button in its own top-right corner.
            .children(body)
            .children(sibling_composer)
            .children(suggestion_shadow)
            .child(selection_bar_listeners)
            .children(selection_bar)
            .child(
                gpui::canvas(
                    move |rect, window, cx| {
                        if bounds.replace(rect) != rect && pane_frame_watched {
                            let chat = picker_chat.clone();
                            window.defer(cx, move |_, cx| {
                                let _ = chat.update(cx, |chat, cx| {
                                    chat.pane_frame_changed(cx);
                                });
                            });
                        }
                    },
                    move |rect, _, _, cx| {
                        if rect.size.width > px(0.0) && rect.size.height > px(0.0) {
                            super::diagnostics::content_frame_painted(
                                &session_id,
                                rows,
                                content_ready,
                                composer_ready,
                                pane_focused,
                                || {
                                    app.as_ref()
                                        .and_then(|app| app.upgrade())
                                        .is_some_and(|app| {
                                            app.read(cx)
                                                .focused_agents_or_companion_shell_session_id()
                                                == Some(shell_session_id)
                                        })
                                },
                            );
                        }
                    },
                )
                .absolute()
                .size_full(),
            )
            .when_some(account_switch_card, |this, card| this.child(card))
            // The subagent transcript is a modal over the whole pane, like the account-switch card.
            .when_some(subagent_viewer, |this, viewer| this.child(viewer))
            .child(self.render_live_announcement());
        // The Session details panel docks beside the chat as its own column (session_details/).
        let rail_reach = self.right_rail_reach;
        div()
            .id("native-session-chat-pane")
            .relative()
            .size_full()
            .min_w_0()
            .min_h_0()
            .flex()
            // Room for a resize rail's grab strip on the pane's right, in the chat's own colour, so
            // the strip and the scrollbar are side by side instead of one over the other.
            .when(rail_reach > 0.0, |pane| {
                pane.pr(px(rail_reach))
                    .when(!glass, |pane| pane.bg(p.background))
            })
            .child(chat)
            .children(board_dock)
            .children(session_details_dock)
            .child(
                gpui::canvas(move |rect, _, _| pane_bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
    }
}
