//! Whether anybody is watching: the number of open viewer sockets, and a hook the embedding
//! program sets to act when the first viewer arrives and the last one leaves.
//!
//! Only viewer sockets count (`server::handle_socket`). Recorders, snapshots and other HTTP
//! callers add hub clients too, but nobody is looking at the screen through them.

use std::sync::{Mutex, OnceLock};

type Hook = Box<dyn Fn(bool) + Send + Sync>;

static HOOK: OnceLock<Hook> = OnceLock::new();
static VIEWERS: Mutex<usize> = Mutex::new(0);

/// Calls `hook(true)` when the first viewer socket opens and `hook(false)` when the last one
/// closes, however it closes. Set once, before the server starts; later calls are ignored. The hook
/// runs while the count is locked, so it must return at once.
pub fn on_viewers_present(hook: impl Fn(bool) + Send + Sync + 'static) {
    let _ = HOOK.set(Box::new(hook));
}

/// Held for as long as one viewer socket is open.
pub(crate) struct ViewerPresence(());

impl ViewerPresence {
    pub(crate) fn enter() -> Self {
        change(true);
        Self(())
    }
}

impl Drop for ViewerPresence {
    fn drop(&mut self) {
        change(false);
    }
}

fn change(joined: bool) {
    let mut viewers = VIEWERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (next, present) = step(*viewers, joined);
    *viewers = next;
    if let (Some(present), Some(hook)) = (present, HOOK.get()) {
        hook(present);
    }
}

/// The count after a viewer joined or left, and `Some(present)` when that crossed zero.
fn step(viewers: usize, joined: bool) -> (usize, Option<bool>) {
    match (viewers, joined) {
        (0, true) => (1, Some(true)),
        (n, true) => (n + 1, None),
        (0, false) => (0, None),
        (1, false) => (0, Some(false)),
        (n, false) => (n - 1, None),
    }
}

#[cfg(test)]
mod tests {
    use super::step;

    #[test]
    fn only_the_first_arrival_and_the_last_departure_are_reported() {
        let (one, first) = step(0, true);
        assert_eq!((one, first), (1, Some(true)));
        let (two, second) = step(one, true);
        assert_eq!((two, second), (2, None));
        let (back_to_one, one_left) = step(two, false);
        assert_eq!((back_to_one, one_left), (1, None));
        assert_eq!(step(back_to_one, false), (0, Some(false)));
    }

    #[test]
    fn a_departure_without_an_arrival_reports_nothing() {
        assert_eq!(step(0, false), (0, None));
    }
}
