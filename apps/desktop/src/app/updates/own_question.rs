//! Where this computer's own update window stands after Update all opened it in place of the update (`take_app_update_that_ends_sessions`), for the row in Settings > Updates.
//!
//! CDXC:Updates 2026-12-31 WHY:
//! The row reads an update that is still available as one that runs, so a window closed without updating, a failed check or a failed download left it on "Updating…" for good.
//! SEE-ALSO: remote_conn/app_update_question.rs (the same for another computer), window/settings_modal/tabs/updates/mod.rs (`run_line`).
use std::sync::Mutex;
use std::time::Duration;

use crate::GhostexGpuiApp;
use crate::app::model::GpuiAppModalKind;
use crate::app::remote_conn::app_update::UpdateQuestion;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OwnUpdate {
    /// Nobody was asked, or the check or the download runs that ends in the window.
    Runs,
    Asked(UpdateQuestion),
}

static OWN_UPDATE: Mutex<OwnUpdate> = Mutex::new(OwnUpdate::Runs);

fn set(own: OwnUpdate) {
    *OWN_UPDATE.lock().unwrap_or_else(|e| e.into_inner()) = own;
}

/// `Declined` instead of `from`; anything else stays.
fn declined_from(from: OwnUpdate) {
    let mut own = OWN_UPDATE.lock().unwrap_or_else(|e| e.into_inner());
    if *own == from {
        *own = OwnUpdate::Asked(UpdateQuestion::Declined);
    }
}

pub(super) fn own_update_question() -> Option<UpdateQuestion> {
    match *OWN_UPDATE.lock().unwrap_or_else(|e| e.into_inner()) {
        OwnUpdate::Runs => None,
        OwnUpdate::Asked(question) => Some(question),
    }
}

/// A check or a download ended. The window that follows one that went well says `Open` right after, and keeps that: the other workspace windows repeat the end a moment later, and a background check can end while it is open.
pub(crate) fn note_own_update_step_ended() {
    declined_from(OwnUpdate::Runs);
}

impl GhostexGpuiApp {
    /// The check before the window, or the download it started, runs: the row follows until that ends.
    pub(crate) fn own_update_runs(&mut self, cx: &mut gpui::Context<Self>) {
        set(OwnUpdate::Runs);
        cx.spawn(async move |this, cx| {
            while own_update_question().is_none() {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
            }
            let _ = this.update(cx, |app, cx| app.publish_updates(cx));
        })
        .detach();
    }

    /// The window is open. When its workspace window closes, nobody answers it any more.
    pub(crate) fn own_update_window_opened(&mut self, cx: &mut gpui::Context<Self>) {
        self.set_own_update_question(UpdateQuestion::Open, cx);
        cx.on_release(|app, _| {
            if app.native_app_modal_kind() == Some(GpuiAppModalKind::UpdateAvailable) {
                declined_from(OwnUpdate::Asked(UpdateQuestion::Open));
            }
        })
        .detach();
    }

    /// The window opened (`Open`), or went away without a yes (`Declined`).
    pub(crate) fn set_own_update_question(
        &mut self,
        question: UpdateQuestion,
        cx: &mut gpui::Context<Self>,
    ) {
        set(OwnUpdate::Asked(question));
        let app = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| app.publish_updates(cx));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_end_of_a_check_leaves_an_open_window_alone() {
        set(OwnUpdate::Runs);
        assert_eq!(own_update_question(), None);
        note_own_update_step_ended();
        assert_eq!(own_update_question(), Some(UpdateQuestion::Declined));
        set(OwnUpdate::Asked(UpdateQuestion::Open));
        note_own_update_step_ended();
        assert_eq!(own_update_question(), Some(UpdateQuestion::Open));
        declined_from(OwnUpdate::Asked(UpdateQuestion::Open));
        assert_eq!(own_update_question(), Some(UpdateQuestion::Declined));
    }
}
