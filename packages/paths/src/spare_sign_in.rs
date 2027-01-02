//! One ssh sign-in to a connected computer that is kept ready for the next terminal there.
//!
//! CDXC:RemoteMachines 2026-12-31 DECISION:
//! User, on terminals of other computers opening slowly: "Keep one ready". Two thirds of the time
//! from the click to the terminal went to its ssh signing in (1.2 of 1.78 s at 100 ms). So one
//! sign-in per connected computer waits, and the next terminal takes it for itself. It is never
//! shared by two: a terminal with much output raised the echo of another on the same sign-in from
//! 0.11 to 0.44 s on a 20 Mbit line, an sshd takes 10 sessions on one, and all would end together.
//!
//! What the user was promised with it, and where that is kept:
//! - Only this account can open it: the app puts its socket into a folder of mode 0700
//!   (`gpui_remote_ssh_new_control_path`). Whoever can open the socket needs no key or password.
//! - It is checked before a terminal takes it, over the connection itself ([`hand_over`]). A
//!   missing one, or one that doesn't answer, never holds the click up: that signs in at once.
//! - It is thrown away after sleep, on another network, after any change of the ssh keys, the ssh
//!   config, the password or the computer's settings, when the link beside it falls silent, and
//!   after [`Times::unused_for`] without use ([`keeper`]). Should Ghostex be killed, ssh ends it
//!   within a minute.
//! - Nothing is kept for a computer that isn't connected: every connection holds a [`SpareSignIn`],
//!   and the last one that goes takes the spare with it.
//! - No prompt comes up for it, and none stands in for one: where a sign-in may ask the user for
//!   something, none is made without a click and none is kept. That is so where the user confirms
//!   each one, for every computer behind a jump host or a proxy program, and while the ssh agent
//!   has a key, as nothing tells one that is confirmed each time from the others ([`sign_ins`]).
//! SEE-ALSO: apps/desktop/src/app/helpers/remote/terminal_sign_in.rs (the app's side).

mod hand_over;
mod keeper;
mod master;
mod sign_ins;
#[cfg(all(test, unix))]
mod tests;

pub use hand_over::HandOver;
pub use keeper::{Computer, Keeper, Refused, Times};
#[cfg(unix)]
pub use master::clear_leftovers;
pub use master::Master;
pub use sign_ins::Login;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, Weak},
};

static KEEPERS: Mutex<BTreeMap<String, Weak<Keeper>>> = Mutex::new(BTreeMap::new());

fn keepers() -> MutexGuard<'static, BTreeMap<String, Weak<Keeper>>> {
    KEEPERS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A connection's hold on the spare of its computer. Every window has a connection of its own, and
/// they all share one spare.
pub struct SpareSignIn {
    keeper: Arc<Keeper>,
    link: u16,
}

impl SpareSignIn {
    /// For the connection that listens on `link` here. `computer` is asked only by the first one.
    pub fn beside(id: &str, link: u16, computer: impl FnOnce() -> Box<dyn Computer>) -> Self {
        let mut keepers = keepers();
        let keeper = keepers.get(id).and_then(Weak::upgrade).unwrap_or_else(|| {
            let keeper = Keeper::new(computer(), Times::default());
            keepers.insert(id.to_string(), Arc::downgrade(&keeper));
            keeper
        });
        keeper.link_is_up(link);
        Self { keeper, link }
    }

    pub fn keeper(&self) -> &Arc<Keeper> {
        &self.keeper
    }
}

impl Drop for SpareSignIn {
    fn drop(&mut self) {
        // Under the lock, so that a new connection finds either this keeper with a link or none.
        let mut keepers = keepers();
        let gone = self.keeper.link_is_gone(self.link);
        if gone.is_some() {
            keepers.retain(|_, keeper| {
                keeper
                    .upgrade()
                    .is_some_and(|one| !Arc::ptr_eq(&one, &self.keeper))
            });
        }
        drop(keepers);
        drop(gone);
    }
}

/// The keeper of a computer's spare, while the computer is connected.
pub fn of(id: &str) -> Option<Arc<Keeper>> {
    keepers().get(id).and_then(Weak::upgrade)
}
