//! Connect a computer's two failures where the other computer couldn't be reached to finish ("Can't
//! reach" after signing in failed, "Lost touch" when gxserver heard nothing while waiting), and the
//! failure card's buttons, which add Use SSH details to those two.
//!
//! CDXC:RemotePairing 2026-12-06 WHY:
//! GitHub #1271: after "Approved" on the other computer this window could wait with no end and no word (on "Waiting for you to approve" while the approved answer never arrived, and on "Signing in" while the connection only waited). A pairing that was approved but can't be finished now says so plainly: when signing in can't reach it, or only waits for 90 s (installing gxserver there is not cut short), and, worded as "if it was approved", when gxserver heard nothing for a minute while waiting (`unreachable`, server/src/remote_access/computer_pairing.rs). SSH details reaches a computer over its own SSH, which works where the Easy Connect link doesn't (a gxserver in WSL2 behind Windows, in the report).
//!
//! CDXC:RemotePairing 2026-12-06 DECISION:
//! User approved (Q612) a Use SSH details button on the "Can't reach" and "Lost touch" cards that opens the SSH details tab directly, on the computer and on the phone. The card's own fix (Reconnect, Try another code) stays beside it, and the message drops its "Try Add a computer > SSH details" sentence so the way out is shown once. This extends the 2026-11-14 rule of one button per failure (computer_way.rs) for these two cards only.
//! SEE-ALSO: apps/mobile/app/src/screens/scan-code/pairingFailure.ts (the phone's cards).
use super::computer_way::{ComputerTab, JoinFailure, JoinFix};
use super::*;

/// An approved pairing whose computer can't be reached to sign in.
pub(super) fn approved_unreachable(name: &str, remote_machine_id: String) -> JoinFailure {
    JoinFailure {
        title: format!("Can't reach {name}"),
        message: format!("Approved, but {name} couldn't be reached to finish."),
        fix: JoinFix::Reconnect(remote_machine_id),
        ssh_details: true,
    }
}

/// gxserver asked the other computer again for a minute and heard nothing; it may have approved.
pub(super) fn lost_touch_unreachable(name: &str) -> JoinFailure {
    JoinFailure {
        title: format!("Lost touch with {name}"),
        message: format!("If it was approved there, {name} couldn't be reached to finish."),
        fix: JoinFix::NewCode,
        ssh_details: true,
    }
}

impl GpuiConnectDeviceWindow {
    /// The failure card's buttons: Use SSH details where it offers it, then its own fix.
    pub(super) fn failure_footer(
        &self,
        failure: &JoinFailure,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let ssh_details = failure.ssh_details.then(|| {
            modal_action_button(
                &p,
                "connect-computer-ssh-details",
                "Use SSH details",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, window, cx| this.use_ssh_details(window, cx),
                cx,
            )
        });
        let fix = modal_action_button(
            &p,
            "connect-computer-fix",
            match failure.fix {
                JoinFix::NewCode => "Try another code",
                JoinFix::Reconnect(_) => "Reconnect",
                JoinFix::ConnectBackAgain(_) => "Try again",
            },
            None,
            ModalButtonTone::Primary,
            false,
            |this: &mut Self, window, cx| this.apply_fix(window, cx),
            cx,
        );
        modal_footer(ssh_details.into_iter().chain([fix]).collect())
    }

    /// Use SSH details: leaves the failed pairing for the SSH details tab, with the code box empty.
    fn use_ssh_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.join = None;
        self.join_polling = None;
        self.computer_inputs
            .code
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.set_computer_tab(ComputerTab::Ssh, window, cx);
    }
}
