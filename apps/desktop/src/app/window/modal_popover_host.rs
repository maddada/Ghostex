//! The frosted window a native app modal's open dropdown draws in while the window is glass.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! On the floating-windows survey (2026-11-29) the user picked "blurred art" (Q228), "picture" (Q229) and "inside" (Q230), after: "in terms of transparency im fine if we jus show the art blurred in the bg of those modals/tooltips instead of showing them as separte windows". A dialog's open dropdown draws inside the dialog in its solid colour on every platform (`frosted_hosting_active` is off); this host stays until the move of the remaining menus deletes it. Supersedes the 2026-09-27 rule that drew it in a frosted window of its own under glass.
//!
//! CDXC:Theming 2026-09-27 WHY:
//! The searchable dropdowns (Create Worktree's branch search, the space editor's icon search) stay inside the dialog: their filter field needs keyboard focus, and a list in another window would take it from the dialog.

use std::cell::Cell;
use std::rc::Rc;

use gpui::AnyWindowHandle;

use super::frosted_host::{
    FrostedHostKind, frosted_hosting_active, hide_frosted_host, show_frosted_host,
};
use super::native_modal_kit::{ModalPopoverHost, install_modal_popover_host};

thread_local! {
    /// The dropdown the host shows: its dialog's window and its id.
    static SHOWING: Cell<Option<(AnyWindowHandle, &'static str)>> = const { Cell::new(None) };
}

/// Installs the host the native modal kit hands open dropdowns to.
pub(crate) fn install_frosted_modal_popover_host() {
    install_modal_popover_host(ModalPopoverHost {
        active: Rc::new(frosted_hosting_active),
        show: Rc::new(|request, cx| {
            SHOWING.with(|showing| showing.set(Some((request.owner, request.id))));
            show_frosted_host(
                FrostedHostKind::ModalPopover,
                request.owner,
                request.frame,
                None,
                request.content,
                None,
                cx,
            );
        }),
        hide: Rc::new(|owner, id, cx| {
            let shown = SHOWING.with(|showing| {
                let shown = showing.get() == Some((owner, id));
                if shown {
                    showing.set(None);
                }
                shown
            });
            if shown {
                hide_frosted_host(FrostedHostKind::ModalPopover, cx);
            }
        }),
    });
}

/// Forgets the dropdown of a dialog window that closed with it open, and hides it.
pub(crate) fn forget_modal_popover_over(owner: AnyWindowHandle, cx: &mut gpui::App) {
    let shown = SHOWING.with(|showing| {
        let shown = showing.get().is_some_and(|(window, _)| window == owner);
        if shown {
            showing.set(None);
        }
        shown
    });
    if shown {
        hide_frosted_host(FrostedHostKind::ModalPopover, cx);
    }
}
