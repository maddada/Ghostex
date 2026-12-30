//! "Fall back to Easy Connect": the one switch for whether the user's computers reach each other
//! through Easy Connect while Tailscale is off, as every screen that connects computers draws it.
//!
//! CDXC:RemotePairing 2026-12-26 DECISION:
//! User (W928, answer "Yes, with a switch"): "let people turn it off when connecting (call it fall
//! back to easy pass with i icon explaining what is easy connect)". "Easy pass" is Easy Connect.
//! The switch is on by default, shows wherever computers are connected (the "Pick your main
//! computer" card, Connect a computer, connecting one in Settings › Devices), and is one setting
//! for all of the user's computers, changed later in Settings › Devices.
use super::{native_modal_kit::*, settings_modal::fields::wrapped_tooltip_text};
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, px,
};
use gpui_component::h_flex;

pub(crate) const EASY_FALLBACK: &str = "Fall back to Easy Connect";
pub(crate) const EASY_FALLBACK_INFO: &str = "When Tailscale is off, your computers reach each other through Easy Connect: an encrypted link over the internet that only your own computers can use. If your computers can't reach each other directly, a relay passes it on. It can't read it.";
/// The second paragraph of the (i).
///
/// CDXC:RemotePairing 2026-12-26 DECISION:
/// User, of this (i): "we have to say in 2nd paragraph that Easy Connect uses Tailscale's official Tailcat package and relays, and that we host a relay to help people get better connections when using ghostex in case the official free tailcat relays are congested." and "please say we have our own relay because the tailscale relays were sometimes under load or not as fast". It also says which relay is used, because Ghostex's is the default and not only a stand-in (`TailcatRelayMode`).
/// SEE-ALSO: `easyInfoMore` in apps/mobile/app/src/copy/mesh.ts says the same.
const EASY_FALLBACK_INFO_MORE: &str = "Easy Connect uses Tailscale's official Tailcat package. We host our own relay because Tailscale's free relays were sometimes under load or not as fast. Ghostex uses ours first unless you pick another one in Settings on your computer.";

/// What the switch says on a screen, and how it is on the user's computers now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EasyPick {
    pub(crate) on: bool,
    now: bool,
    moved: bool,
    /// The off this screen showed ([`OffThere::said`]).
    pub(crate) seen: Option<u64>,
}

/// A computer that is about to come in has it off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OffThere {
    /// When the user turned it off there, while that computer's group doesn't know it yet.
    pub(crate) said: Option<u64>,
}

impl EasyPick {
    pub(crate) fn new(on: bool) -> Self {
        Self {
            on,
            now: on,
            moved: false,
            seen: None,
        }
    }

    /// The switch starts off: a computer that is about to come in had it off. An off the user
    /// said there and hasn't seen here yet also takes back an on from before it.
    pub(crate) fn starts_off(mut self, off: OffThere) -> Self {
        if off.said.is_some() && off.said != self.seen {
            (self.moved, self.seen) = (false, off.said);
        }
        self.on &= self.moved;
        self
    }

    pub(crate) fn flip(&mut self) {
        (self.on, self.moved) = (!self.on, true);
    }

    /// The user turned it on here, so an off from before was on their screen.
    pub(crate) fn chosen_on(&self) -> bool {
        self.on && self.moved
    }

    /// The click asks for something else than there is. If not, it changes nothing, whatever
    /// happened on the other computers meanwhile.
    pub(crate) fn changes(&self) -> bool {
        self.on != self.now
    }

    /// The screen was read again. What the user picked stays.
    pub(crate) fn read_again(&mut self, new: Self) {
        if new.seen.is_some() && new.seen != self.seen {
            (self.moved, self.seen) = (false, new.seen);
        }
        let on = if self.moved { self.on } else { new.on };
        (self.on, self.now) = (on, new.now);
    }
}

impl Default for EasyPick {
    fn default() -> Self {
        Self::new(true)
    }
}

/// The (i) that says what Easy Connect is.
pub(crate) fn easy_fallback_info(p: &ModalPalette, id: &'static str) -> AnyElement {
    div()
        .id(id)
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .aria_label(SharedString::from("What is Easy Connect?"))
        .child(modal_icon("titlebar/info-circle.svg", 14.0, p.muted))
        .tooltip_stays_on_press()
        .tooltip(wrapped_tooltip_text(format!(
            "{}\n\n{}",
            ghostex_i18n::tr(EASY_FALLBACK_INFO),
            ghostex_i18n::tr(EASY_FALLBACK_INFO_MORE)
        )))
        .into_any_element()
}

/// The switch as a dialog's row: a press anywhere on it calls `flip`.
pub(crate) fn easy_fallback_row<V: 'static>(
    p: &ModalPalette,
    id: &'static str,
    on: bool,
    disabled: bool,
    flip: impl Fn(&mut V, &mut Context<V>) + 'static,
    cx: &Context<V>,
) -> AnyElement {
    h_flex()
        .id(id)
        .min_h(px(36.0))
        .px(px(8.0))
        .mx(px(-8.0))
        .items_center()
        .gap(px(4.0))
        .rounded(px(MODAL_RADIUS_CONTROL))
        .switch_row_press(
            switch_row_wash(p.foreground),
            disabled,
            RowToggle {
                press: bind_press(cx, move |this: &mut V, _, cx| {
                    flip(this, cx);
                    cx.notify();
                }),
                switch: Some(RowSwitchA11y {
                    label: SharedString::from(ghostex_i18n::tr(EASY_FALLBACK)),
                    checked: on,
                    accessibility_id: None,
                }),
            },
        )
        .child(div().min_w_0().child(ghostex_i18n::tr(EASY_FALLBACK)))
        .child(easy_fallback_info(p, "easy-fallback-info"))
        .child(div().flex_1())
        .child(modal_switch(p, on, disabled))
        .into_any_element()
}
