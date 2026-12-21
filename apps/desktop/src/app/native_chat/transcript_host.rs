//! The transcript as its own cached view, so a chat frame that only moved an indicator or the
//! composer reuses the rows instead of laying every visible one out again.

use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, list, px,
};

use super::appearance::ChatAppearance;
use super::state::NativeChatView;

/// CDXC:SessionChat 2026-09-23 WHY:
/// gpui renders a notified view whole, and a view's redraw dirties its ancestors, so the working strip's pulse, the compaction bar, the composer tween and every spinner in the chat chrome re-laid out the whole transcript per frame; that is what kept the indicators throttled to seven frames per second and made them step.
/// The rows now live in this view, drawn cached inside the chat. Its own state stays on `NativeChatView`; this view only draws.
///
/// CDXC:SessionChat 2026-10-01 WHY:
/// Marking it for drawing again on every chat render (the 2026-09-23 rule) kept the rows cheap only while the chat itself drew rarely. The chat also draws when a view inside it is notified (the composer's caret blinks twice a second, every keystroke) and, in the GPUI web build, on every redraw of the page root that holds it uncached, so an open row thousands of pixels tall (an expanded "Worked for" group) was laid out whole two to six times a second while nothing changed, 7 to 16ms each time in the web build. It is now drawn again only when the chat itself was notified for the frame (`Window::view_was_notified`; everything the rows read from the chat changes behind a notify) or the composer's inset under the rows moved; scrolling, hover and anything inside the rows notify this view directly.
pub(crate) struct TranscriptHost {
    chat: WeakEntity<NativeChatView>,
    /// The composer inset the rows were last drawn with; the chat computes it in its own render.
    drawn_inset: f32,
}

impl Render for TranscriptHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.chat.upgrade() {
            Some(chat) => chat.update(cx, |chat, cx| {
                self.drawn_inset = chat.transcript_bottom_pad();
                chat.render_transcript_body(window, cx)
            }),
            None => div().into_any_element(),
        }
    }
}

impl NativeChatView {
    /// The transcript region's content: the row list, or the welcome that stands in for an empty one.
    fn render_transcript_body(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.images.note_transcript_rows_drawn();
        if !self.closing_rail.is_empty() {
            let count = self.list.item_count();
            self.closing_rail.retain_rows(|row| {
                row < count
                    && self.list.item_is_above_viewport(row) != Some(true)
                    && self.list.item_is_below_viewport(row) != Some(true)
            });
        }
        let p = ChatAppearance::current_with_glass(
            &self.snapshot,
            crate::app::helpers::window_glass_active_for(self.main_window),
        );
        self.transcript_appearance = Some(p.clone());
        let content = if self.list.item_count() == 0 {
            let state = self.snapshot.clone();
            if self.transcript_loading_stage(&state).is_some() {
                return self.render_loading_hold(&state, &p, cx);
            }
            /*
            CDXC:SessionChat 2026-12-09 WHY:
            The welcome (Ask Ghostex AI's card, a new chat's tips) is centred in the room above the chat box and never shrinks, and nothing clipped it: when the box's stack grew (an error card, the chat extension slot strip) or the pane was short, its prompt cards drew down over the stack, which looked like the chat box and its cards left over from another chat. It scrolls in its own room instead, centred while it fits.
            */
            div()
                .id("chat-empty-transcript")
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .child(self.render_empty_transcript_region(&state, &p, cx))
                .into_any_element()
        } else {
            let transcript = list(
                self.list.clone(),
                cx.processor(|this, index, window, cx| this.transcript_row(index, window, cx)),
            )
            .flex_1()
            .min_h_0()
            .w_full()
            .pb(px(self.transcript_bottom_pad()));
            self.scrollable_transcript(transcript, cx)
        };
        self.reveal_transcript(
            div()
                .size_full()
                .min_w_0()
                .min_h_0()
                .flex()
                .flex_col()
                .child(content)
                .child(self.row_detail_sync(cx))
                .child(self.answer_hold_sync())
                .child(self.reply_hold_sync()),
            window,
        )
    }

    /// Bottom padding on the transcript `List`: the difference between expanded and collapsed
    /// composer outer heights when overlaid (so `margin_bottom + pb == expanded_outer_height`,
    /// keeping zero hidden rows behind a collapsed composer and invariant layout across
    /// collapse/expand tweens), or the legacy tween inset when drawn as a flex sibling.
    pub(super) fn transcript_bottom_pad(&self) -> f32 {
        if self.composer_overlay_active {
            (self.composer_expanded_outer_height.get() - self.transcript_overlay_margin_bottom())
                .max(0.0)
        } else {
            self.transcript_inset
        }
    }

    /// Bottom margin below `TranscriptHost` when overlaid: the collapsed composer's measured outer
    /// height (falling back to `expanded_outer - collapse_travel` before the first collapse),
    /// constant across collapse/expand animations.
    pub(super) fn transcript_overlay_margin_bottom(&self) -> f32 {
        if self.composer_overlay_active {
            let expanded = self.composer_expanded_outer_height.get();
            let collapsed = self.composer_collapsed_outer_height.get();
            if collapsed > 0.0 {
                collapsed.min(expanded).max(0.0)
            } else {
                (expanded - self.composer_overlay_travel.get()).max(0.0)
            }
        } else {
            0.0
        }
    }

    /// The cached transcript view, created on the first draw, marked for drawing again when the
    /// chat was notified for this frame by something other than an indicator frame alone, or when
    /// the transcript's bottom padding changed.
    pub(super) fn render_transcript_host(
        &mut self,
        animation_only: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let chat = cx.weak_entity();
        let host = self
            .transcript_host
            .get_or_insert_with(|| {
                cx.new(|_| TranscriptHost {
                    chat,
                    drawn_inset: 0.0,
                })
            })
            .clone();
        let bottom_pad = self.transcript_bottom_pad();
        if !animation_only
            && (window.view_was_notified(cx.entity_id())
                || (host.read(cx).drawn_inset - bottom_pad).abs() >= 0.5)
        {
            window.render_view_this_frame(host.entity_id());
        }
        gpui::AnyView::from(host)
            .cached(gpui::StyleRefinement::default().flex_1().min_h_0().w_full())
            .into_any_element()
    }
}
