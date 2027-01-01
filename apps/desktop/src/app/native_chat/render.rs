use super::edit_shortcuts::ChatEditMenuActions as _;
use super::glide::FlowCard;
use super::keyboard::ComposerInputActions as _;
use super::transcript_stage::{StagePart, TranscriptStage};
use super::{appearance::ChatAppearance, indicator_overlay, state::NativeChatView};
use gpui::StatefulInteractiveElement as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Window,
    div, px,
};
use serde_json::json;

/// The room the notice with Undo takes over the chat box, with a gap above it.
const UNDO_NOTICE_ROOM: f32 = crate::app::window::toast::TOAST_CARD_HEIGHT + 10.0;

/// `art_reading_panel` for a pane whose chat is not there yet (session_chat_skeleton.rs).
pub(crate) fn art_reading_panel_before_chat(p: &ChatAppearance) -> Option<gpui::AnyElement> {
    let solid = crate::app::helpers::art_reading_wash()?;
    let column = (768.0 + 2.0 * READING_MARGIN) * p.scale;
    Some(reading_panel(column, solid, p.scale))
}

/// What a chat lies on, without one: its colour in an opaque window, and its calm panel where an
/// artwork is behind it. `zoom` times its size, as a chat in Flow's overview is.
///
/// CDXC:Islands 2026-12-28 DECISION:
/// User, of a project in Flow with nothing open: "the actual background of it has to be just like the chat one. It can't be different from chat, please." So it is drawn here, with the chat's own colours and panel, and lies in the same card (`IslandsStage::card`).
#[cfg(not(ghostex_web))]
pub(crate) fn chat_ground(zoom: f32, window: &Window) -> gpui::Div {
    let p = ChatAppearance::current(&serde_json::Value::Null);
    let solid = crate::app::helpers::art_reading_wash();
    let column = p.transcript_column_cap(window.viewport_size().width.as_f32());
    let column = column + 2.0 * READING_MARGIN * p.scale;
    div()
        .absolute()
        .size_full()
        .when(!crate::app::helpers::window_glass_active_in(window), |it| {
            it.bg(p.background)
        })
        .children(solid.map(|solid| reading_panel(column * zoom, solid, p.scale * zoom)))
}

fn reading_panel(column: f32, solid: gpui::Hsla, s: f32) -> gpui::AnyElement {
    const FADE: f32 = 160.0;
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
        .into_any_element()
}

/// How far the chat's calm panel reaches past its text on each side.
const READING_MARGIN: f32 = 40.0;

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
        let panel = self.art_reading_column(p);
        self.art_panel.set(panel);
        let (column, solid) = panel?;
        Some(reading_panel(column, solid, p.scale))
    }

    /// How wide that panel is without its faded sides, and its colour.
    fn art_reading_column(&self, p: &ChatAppearance) -> Option<(f32, gpui::Hsla)> {
        let solid = crate::app::helpers::art_reading_wash()?;
        let pane = self.bounds.get().size.width.as_f32();
        let column = self.transcript_column_cap(p).min(pane) + 2.0 * READING_MARGIN * p.scale;
        Some((column, solid))
    }

    /// Decides this frame's `held_text_width`: while a window panel slides
    /// (`terminal_element::grid_resize_held`) and the pane's width would change the transcript's text
    /// width, the rows have the width they come to rest at from the start, centred. While the docked
    /// Session details column or the board slides, and where nobody says what is to come, they keep
    /// the width they had, and the settling frame gives them the new one.
    ///
    /// CDXC:SessionChat 2026-12-24 WHY: a slide that squeezed or freed the chat (the side panel
    /// opening beside it) re-wrapped and re-measured every visible message on every frame; a long
    /// thread on a 4K 240 Hz screen drew it at ~30 ms a frame. Keeping the old width to the end (until
    /// 2026-12-24) made the text jump in the frame the panel came to rest. A pane that only re-centres
    /// a capped transcript keeps sliding live. Terminals hold their old grid, which their program
    /// has to redraw.
    fn hold_text_width_while_sliding(&mut self, p: &ChatAppearance) {
        /// A split pane's share of what is to come is off by a part of the dividers' width.
        const SLACK: f32 = 4.0;
        let pane = self.pane_width();
        let natural = self.transcript_text_width(pane, p);
        self.frame_text_width = natural;
        // A card that moves has the chat at the width it comes to rest at from the start, whatever is
        // docked. Said here, since the list its rows lie in is wider on the way (`Run::reach`).
        if self.glide.card_move().is_some() {
            self.settled_text_width = Some(natural);
            self.held_text_width = Some(natural);
            return;
        }
        let inside =
            self.session_details.motion.frame().animating || self.board.motion.frame().animating;
        let beside = crate::terminal_element::grid_resize_held();
        if let Some(to_come) = self.width_to_come.filter(|_| beside && !inside) {
            let rest = self.transcript_text_width((pane + to_come).max(0.0), p);
            let held = self.held_text_width;
            let held = held.filter(|held| (held - rest).abs() <= SLACK);
            self.held_text_width = Some(held.unwrap_or(rest));
        } else if beside || inside {
            self.held_text_width = self
                .settled_text_width
                .filter(|settled| (settled - natural).abs() > 0.5);
        } else {
            self.settled_text_width = (pane > 0.0).then_some(natural);
            self.held_text_width = None;
        }
    }

    /// Set by the app each frame: what the panes are yet to get in width together after this frame
    /// (below 0: to give), and the width they share in it. The pane's own width is known from the
    /// frame before, so what was said then goes with it.
    pub(crate) fn set_shared_width_to_come(&mut self, next: (f32, f32)) {
        let (to_come, shared) = std::mem::replace(&mut self.shared_width_to_come, next);
        let pane = self.bounds.get().size.width.as_f32();
        let share = if shared > 0.0 { pane / shared } else { 1.0 };
        // A pane alone gets all of it.
        let share = if share > 0.9 { 1.0 } else { share };
        self.width_to_come = Some(to_come * share);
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

    /// CDXC:GxAir 2026-12-26 DECISION:
    /// User: "main thing is the pills bar above the chat box we'll need to move the stuff there to be in the sidebar instead". The chat and its box are otherwise Gx Max's own.
    pub(crate) fn set_in_gx_air(&mut self, on: bool, cx: &mut Context<Self>) {
        self.in_gx_air = on;
        // The header over the first row is taller in one than in the other.
        if self.under_workarea_header {
            self.remeasure_first_row();
        }
        cx.notify();
    }

    /// The header the chat passes under, which is window chrome and does not zoom with it.
    pub(super) fn header_over_chat(&self) -> f32 {
        match (self.under_workarea_header, self.in_gx_air) {
            (false, _) => 0.0,
            (true, false) => crate::app::consts::WORKAREA_HEADER_HEIGHT,
            (true, true) => crate::app::consts::GX_AIR_HEADER_HEIGHT,
        }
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
        self.remeasure_first_row();
        cx.notify();
    }

    fn remeasure_first_row(&mut self) {
        if self.list.item_count() > 0 {
            self.spliced_height
                .splice(&self.list, || self.list.splice(0..1, 1));
        }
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
        let away =
            super::scroll_bottom::transcript_distance_to_end(&self.list, &self.spliced_height)
                > super::status_row::status_height(scale);
        let ring = self.status_out_of_sight.replace(away) != away;
        if self.scroll_bottom_drawn.replace(left_bottom) != left_bottom || ring {
            self.notify_scroll_bottom_changed(cx);
        }
    }

    /// How wide the columns docked at the chat's right edge (the coordinator board and Session
    /// details) were last drawn, sliding included. The header's fade over the transcript stops at
    /// their left edge (`render_workarea_header_content_fade`).
    pub(crate) fn docked_columns_width(&self) -> f32 {
        self.board.dock_drawn_width + self.session_details.dock_width
    }

    /// While the chat's card goes to another width with something docked beside the chat: the card,
    /// and what of it is the chat's. Without a dock the chat in the middle of the card is all there is.
    fn card_on_its_way(&self) -> Option<(FlowCard, FlowCard)> {
        let way = self.glide.card_move()?;
        let docks = [&self.board.motion, &self.session_details.motion];
        let docked = docks.iter().any(|dock| {
            let frame = dock.frame();
            frame.extent > 0.0 || frame.remaining > 0.0
        });
        Some((way.card, self.glide.chat_card()?)).filter(|_| docked)
    }
}

impl Render for NativeChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_page_box() {
            return self.render_page_box(window, cx);
        }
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
        self.note_catch_up_window(window);
        self.settle_catch_up_keys(window, cx);
        self.note_relayed_answers(window, cx);
        if self.maximized_window.is_none() {
            self.ensure_input_in_render(window, cx);
        }
        self.release_held_send(window, cx);
        self.sync_form_inputs(window, cx);
        self.sync_catch_up_find(window, cx);
        super::card_deck::CardDeck::sync_catch_up_look(self, window, cx);
        self.sync_chat_zoom();
        self.sync_drawings();
        let p = ChatAppearance::current_with_glass(
            &self.snapshot,
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        let s = p.scale;
        self.note_whole_pane_width();
        // Docked, floating or none: decided before anything measures the transcript's width, and
        // before the hold below reads whether the docked column is sliding.
        self.sync_board_width(&p);
        self.sync_session_details(&p, window, cx);
        self.sync_coordinator_board(&p, window, cx);
        self.sync_window_width(&p, window);
        // The rows' width in the frame before.
        let before = (self.frame_text_width > 0.0)
            .then(|| self.held_text_width.unwrap_or(self.frame_text_width));
        self.note_pane_width();
        self.hold_text_width_while_sliding(&p);
        self.sync_glide(before, &p, window);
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
        self.sync_draft_coordinator(cx);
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
        // and window glass, with or without artwork). That keeps `TranscriptHost`'s bounds,
        // content mask and list position stable while only the box changes
        // (transcript_stage.rs lays both out).
        let can_overlay = !covered && !maximized && rows > 0;
        self.composer_overlay_active = can_overlay;
        self.first_rows = !std::mem::replace(&mut self.rows_drawn, rows > 0 && !covered);
        crate::app::helpers::indicator_animation::render_indicator_frames_animation_only(
            cx.entity_id(),
        );
        let animation_only =
            crate::app::helpers::indicator_animation::take_animation_only_render(cx.entity_id());
        // A view shown another session holds no rows for the last one's sent messages
        // (send_watch.rs); a no-op otherwise, since the watch keeps the list in step itself.
        let sent_changed = self.sync_sent_rows();
        if (self.sync_status_row() || sent_changed)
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
            overlay.set(indicator_overlay::JUMP_RING, None);
            overlay.set(indicator_overlay::SEND_TIP, None);
        }
        let composer: StagePart = if !covered {
            self.render_composer_host(animation_only, &p, glass, window, cx)
        } else if maximized {
            Box::new(move || div().h(px(148.0 * s)).into_any_element())
        } else {
            Box::new(|| div().into_any_element())
        };
        let (body, sibling_composer) = if covered {
            overlay.set(indicator_overlay::ROW_MOTION, None);
            (None, Some(composer()))
        } else {
            let content = transcript;
            // The ↓ button floats in the pane; it moved there from a frosted window of its own
            // (helpers/floating_glass.rs, `frosted_hosting_active`).
            let hosted = glass && crate::app::window::frosted_host::frosted_hosting_active();
            let jump_down_in_pane = !hosted && rows > 0 && self.scroll_bottom_drawn.get();
            // The ↓ drawn in the pane sits over the rows, so the pane must not draw above it, nor
            // above the saved copy's pill (saved_copy_line.rs).
            let lift_rows = lifted && !jump_down_in_pane && !self.snapshot["savedCopy"].is_object();
            // The rows draw their moving parts themselves (`sync_motion_in_place`): no layer.
            let in_place = |key: &'static str, layer: Option<indicator_overlay::Layer>| {
                let layer = layer.filter(|_| !rows_in_place);
                overlay.set(key, layer.clone().filter(|_| lift_rows));
                layer.filter(|_| !lift_rows)
            };
            let row_motion = in_place(indicator_overlay::ROW_MOTION, self.row_motion_layer());
            if can_overlay {
                // A chat box with a width of its own goes along with the pane, and in Flow every one
                // goes with its card (`Glide::box_width`).
                let glides = p.composer_matches_transcript && !self.config.in_flow;
                let glide = glides.then(|| self.glide.clone());
                // The notice with Undo stands over the end of the messages (window/toast), so while
                // it is up the last one ends above it. The room is the rows' alone.
                let has_undo = self.snapshot["workDock"]["undoToast"].is_object()
                    || crate::app::gx_store::inbox_answer_can_be_undone(&self.config, cx);
                let notice_room = if has_undo { UNDO_NOTICE_ROOM } else { 0.0 };
                let rows_and_stack = TranscriptStage {
                    rows: Box::new(move |stack_height| {
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .flex()
                            .flex_col()
                            .size_full()
                            .pb(px(stack_height + notice_room))
                            .child(content())
                            // The running tool calls' shimmer and spinner, over their rows
                            // (row_motion.rs).
                            .children(row_motion.as_ref().map(|layer| layer()))
                            .into_any_element()
                    }),
                    stack: match glide {
                        Some(glide) => Box::new(move || glide.chat_box(composer())),
                        None => composer,
                    },
                    stack_height: self.composer_outer_height.clone(),
                    rows_end: self.rows_end.clone(),
                    stack_room: self.stack_room.clone(),
                    place_rows: self.place_unseen_reply(),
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
                    .child(self.stack_room.measure(self.header_over_chat()))
                    .child(rows_and_stack)
                    .child(self.transcript_scrollbar())
                    .children(self.last_picture_cover())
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
                    .min_h(px(self.header_over_chat()))
                    .w_full()
                    .child(self.stack_room.measure(self.header_over_chat()))
                    .child(content())
                    // The running tool calls' shimmer and spinner, over their rows (row_motion.rs).
                    .children(row_motion.map(|layer| layer()))
                    .child(self.render_jump_down_host())
                    .into_any_element();
                (Some(stage), Some(composer()))
            }
        };
        // A chat that did not start has nothing to read but why.
        let body = match self.start_failure.clone().filter(|_| !covered) {
            Some(card) => Some(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(card)
                    .into_any_element(),
            ),
            None => body,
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
        // (scroll_bottom.rs).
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
        // A coordinator's board docks between the chat and Session details (coordinator_board/).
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
            .child(crate::app::window::menu_press::watch_presses())
            .child(self.watch_composer_menu_presses(cx))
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
            // What is on its way may reach over the pane in Flow, whose card ends it (glide.rs).
            .when(!self.glide.reaches_over(self.pane_width()), |chat| {
                chat.overflow_hidden()
            })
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
            .capture_any_mouse_down(|_, window, _| super::focus::reclaim_keyboard_focus(window))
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
            .on_modifiers_changed(cx.listener(|chat, _, _, _| chat.composer_chord_let_go = true))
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
            .map(|pane| match self.card_on_its_way() {
                Some((card, own)) => pane.child(
                    // The card as it is in this frame: the pane lies in its middle (islands/element.rs).
                    div()
                        .absolute()
                        .top_0()
                        .left(px((card.pane - card.width) * 0.5))
                        .w(px(card.width))
                        .h_full()
                        .flex()
                        .child(
                            div()
                                .relative()
                                .flex_none()
                                .w(px(own.width))
                                .h_full()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left(px((own.width - own.pane) * 0.5))
                                        .w(px(own.pane))
                                        .h_full()
                                        .child(chat),
                                ),
                        )
                        .children(board_dock)
                        .children(session_details_dock),
                ),
                None => pane
                    .child(chat)
                    .children(board_dock)
                    .children(session_details_dock),
            })
            .child(
                gpui::canvas(move |rect, _, _| pane_bounds.set(rect), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .into_any_element()
    }
}
