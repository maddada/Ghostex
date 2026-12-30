//! What is being done to a session right now, said on its row until it is done or failed.
//!
//! CDXC:SessionStatus 2026-12-24 DECISION:
//! User, on the page "What else can feel instant", picked "Move a chat, put one to sleep": the row says "Moving…" or "Going to sleep…" at once and never claims more than that; when it fails the words go away and a notice says why. This does not bring back the optimistic sleep the KeepAwake fix of 2026-08-19 removed (apps/desktop/src/app/gx_store/sidebar_lifecycle.rs): the row is drawn asleep only when gxserver says so.
//! User, 2026-12-28: "pls do optimistic updates and speed this kind of stuff up!!!!" Waking up and Full Reload, which said nothing until gxserver was done, say it the same way.
//! User, 2026-12-29, of what was still slow after that: "can we speed up the slow ones too?" A chat being moved stands under its new project at once, still saying "Moving…", and is back under its old one with a notice when it could not go (the host's chat_places.rs); a switch of accounts from the row's menu says "Switching…", short enough to leave the chat its name (sidebar_accounts/session.rs).
//! User, same page, picked "Fork": the copy's row shows at once, marked as being made.

/// The work, in the words its row shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RowWork {
    GoingToSleep,
    WakingUp,
    /// Full Reload: asleep and awake again.
    Reloading,
    Moving,
    SwitchingAccount,
    BeingMade,
    /// A closed chat on its way back.
    Reopening,
}

impl RowWork {
    pub fn label(self) -> &'static str {
        match self {
            Self::GoingToSleep => ghostex_i18n::tr("Going to sleep…"),
            Self::WakingUp => ghostex_i18n::tr("Waking up…"),
            Self::Reloading => ghostex_i18n::tr("Reloading…"),
            Self::Moving => ghostex_i18n::tr("Moving…"),
            Self::SwitchingAccount => ghostex_i18n::tr("Switching…"),
            Self::BeingMade => ghostex_i18n::tr("Being made…"),
            Self::Reopening => ghostex_i18n::tr("Opening…"),
        }
    }

    /// Whether a row in this state is already what the work makes of it. It says so itself, a
    /// moment before the call that did it answers.
    pub fn is_done(self, lifecycle_state: &str) -> bool {
        match self {
            Self::GoingToSleep => lifecycle_state == "sleeping",
            Self::WakingUp => lifecycle_state == "running",
            _ => false,
        }
    }
}
