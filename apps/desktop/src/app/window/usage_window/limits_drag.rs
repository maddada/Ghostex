//! Moving a Limits card: drag it onto another card and it takes that card's place, the way the
//! board's cards and the rail's pins move (an `on_drag` ghost, the target marked while the pointer
//! is over it). The new order is saved on this computer's gxserver (mod.rs `save_limits_order`),
//! which keeps it for every client (server/src/accounts/limits_order.rs, the user's decision).

use std::rc::Rc;

use gpui::{
    AnyElement, AppContext as _, Context, InteractiveElement as _, IntoElement, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, px,
};

use super::UsageWindowRoot;
use super::render::Ink;

/// The card being dragged: its key in the saved order and the name its ghost shows.
#[derive(Clone)]
pub(crate) struct DraggedLimitsCard {
    key: String,
    name: SharedString,
}

impl Render for DraggedLimitsCard {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        crate::app::helpers::drag_ghost(self.name.clone(), None, Some(px(240.0)), 1.0)
    }
}

/// `shown` (the cards' keys as drawn) with `dragged` moved into `target`'s place; None when the
/// drop moves nothing.
pub(crate) fn order_after_drop(
    shown: &[String],
    dragged: &str,
    target: &str,
) -> Option<Vec<String>> {
    if dragged == target {
        return None;
    }
    let from = shown.iter().position(|key| key == dragged)?;
    let to = shown.iter().position(|key| key == target)?;
    let mut order = shown.to_vec();
    let key = order.remove(from);
    order.insert(to, key);
    Some(order)
}

/// `shown` in its order, then the saved keys it leaves out in theirs, each once: what gxserver
/// saves for `setLimitsOrder` (limits_order.rs `merged`), drawn before it answers.
pub(crate) fn merged_order(saved: &[String], shown: &[String]) -> Vec<String> {
    let mut order: Vec<String> = Vec::with_capacity(saved.len() + shown.len());
    for key in shown.iter().chain(saved) {
        if !order.contains(key) {
            order.push(key.clone());
        }
    }
    order
}

impl UsageWindowRoot {
    /// `card` made movable: it drags as a ghost with its account's name, and a card dropped on it
    /// takes its place. `shown` is every card's key as drawn. Left as it is while this computer
    /// can't save an order (`limits_order` None) or the card has no key.
    pub(super) fn movable_limits_card(
        &self,
        card: gpui::Div,
        key: String,
        name: SharedString,
        shown: Rc<Vec<String>>,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.limits_order.is_none() || key.is_empty() {
            return card.into_any_element();
        }
        let target = key.clone();
        card.id(SharedString::from(format!("usage-limits-card-{key}")))
            .on_drag(DraggedLimitsCard { key, name }, |dragged, _, _, cx| {
                cx.new(|_| dragged.clone())
            })
            .drag_over::<DraggedLimitsCard>(move |style, _, _, _| {
                style.bg(p.raised).border_color(p.muted)
            })
            .on_drop(
                cx.listener(move |this, dragged: &DraggedLimitsCard, _, cx| {
                    if let Some(order) = order_after_drop(&shown, &dragged.key, &target) {
                        this.save_limits_order(order, cx);
                    }
                }),
            )
            .into_any_element()
    }
}
