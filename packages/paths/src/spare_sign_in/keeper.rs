//! Keeps the spare sign-in of one computer: makes it, watches it, and hands it to one terminal.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant, SystemTime},
};

use super::{
    master::Master,
    sign_ins::{Login, MadeWith, SignIns},
};
use crate::network_change::NetworkWatch;

/// Why a sign-in brought nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The computer said no. Asking again could lock the account there.
    ForGood,
    ThisTime,
}

/// The app's side of one computer.
pub trait Computer: Send + Sync {
    /// How the app would sign in at this moment, or `None` when it may not.
    fn login(&self) -> Option<Login>;
    /// A socket nothing has used yet, in a folder only this account can open.
    fn new_socket(&self) -> Option<PathBuf>;
    /// Signs in as `login` says, with a master at `socket` that ends by itself soon after nobody
    /// uses it any more.
    fn sign_in(&self, login: &Login, socket: &Path) -> Result<Master, Refused>;
    /// Whether a sign-in could ask the user for something that ssh's own config doesn't show.
    fn may_ask(&self, login: &Login) -> bool;
    /// Whether that computer answers over the connection that listens on `link` here.
    fn answers(&self, link: u16) -> bool;
    /// gxserver's port on that computer.
    fn gxserver_port(&self) -> u16;
    /// Whether this computer slept or changed its network since the last call.
    fn moved(&self, watch: &mut NetworkWatch, every: Duration) -> bool {
        watch.look(every).is_some()
    }
}

#[derive(Clone, Copy)]
pub struct Times {
    /// How long a spare waits for a terminal after the user was last seen at that computer.
    pub unused_for: Duration,
    pub look_every: Duration,
    /// How often the spare itself is asked. Shorter than ssh keeps a master nobody uses.
    pub ask_every: Duration,
    /// The connect has a sign-in of its own, which becomes the spare if it comes by then.
    pub after_connect: Duration,
    /// The terminal that took it comes first.
    pub after_taken: Duration,
    /// Twice as long after each one that had to be thrown away before anybody took it.
    pub after_made: Duration,
    pub after_failure: Duration,
    /// How long the spare may take to answer.
    pub answers_within: Duration,
}

impl Default for Times {
    fn default() -> Self {
        Self {
            unused_for: Duration::from_secs(5 * 60),
            look_every: Duration::from_secs(1),
            ask_every: Duration::from_secs(40),
            after_connect: Duration::from_secs(10),
            after_taken: Duration::from_secs(2),
            after_made: Duration::from_secs(30),
            after_failure: Duration::from_secs(60),
            answers_within: Duration::from_secs(5),
        }
    }
}

/// After so many failures in a row none is made any more, until the computer is connected anew or
/// something about the sign-in changes.
const FAILURES: u32 = 3;

pub(super) struct Spare {
    pub(super) made_with: MadeWith,
    watch: NetworkWatch,
    pub(super) master: Master,
    asked: Instant,
    /// `State::thrown_away` when it was begun.
    begun_at: u64,
    /// What its last answer took.
    pub(super) answered_in: Duration,
}

/// The sign-in a connect did its work with, not looked at yet.
struct Offer {
    login: Login,
    /// When it began.
    since: SystemTime,
    master: Master,
}

#[derive(Default)]
struct State {
    links: BTreeSet<u16>,
    wanted_until: Option<Instant>,
    /// No sign-in is made for a spare before.
    not_before: Option<Instant>,
    failed: Option<(MadeWith, u32)>,
    offered: Option<Offer>,
    spare: Option<Spare>,
    /// The spares since the last one a terminal took that had to be thrown away.
    in_vain: u32,
    /// Goes up whenever a spare that is being made must not be kept.
    thrown_away: u64,
    running: bool,
}

/// What is thrown away ends where this is dropped, which starts a program: not under a lock.
#[must_use]
pub(super) struct Gone(#[expect(dead_code)] (Option<Spare>, Option<Offer>));

pub struct Keeper {
    pub(super) computer: Box<dyn Computer>,
    times: Times,
    state: Mutex<State>,
    changed: Condvar,
}

impl Keeper {
    pub fn new(computer: Box<dyn Computer>, times: Times) -> Arc<Self> {
        Arc::new(Self {
            computer,
            times,
            state: Mutex::default(),
            changed: Condvar::new(),
        })
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn link_is_up(self: &Arc<Self>, link: u16) {
        let mut state = self.state();
        state.links.insert(link);
        state.failed = None;
        state.not_before = Some(Instant::now() + self.times.after_connect);
        self.keep_on(state);
    }

    /// `None` when there are others.
    pub(super) fn link_is_gone(&self, link: u16) -> Option<Gone> {
        let mut state = self.state();
        state.links.remove(&link);
        state.links.is_empty().then(|| {
            state.wanted_until = None;
            self.throw_away_from(state)
        })
    }

    /// The user turned to that computer: a terminal there may be opened next.
    pub fn want(self: &Arc<Self>) {
        self.keep_on(self.state());
    }

    /// The sign-in a connect has done its work with, which began at `since`. It ends here if there
    /// is no use for it.
    pub fn offer(self: &Arc<Self>, login: Login, since: SystemTime, master: Master) {
        let mut state = self.state();
        if !state.links.is_empty() && state.spare.is_none() && state.offered.is_none() {
            state.offered = Some(Offer {
                login,
                since,
                master,
            });
            self.keep_on(state);
        }
    }

    /// The link beside it fell silent.
    pub fn throw_away(&self) {
        drop(self.throw_away_from(self.state()));
    }

    fn throw_away_from(&self, mut state: MutexGuard<'_, State>) -> Gone {
        state.thrown_away += 1;
        let gone = Gone((state.spare.take(), state.offered.take()));
        drop(state);
        self.changed.notify_all();
        gone
    }

    fn keep_on(self: &Arc<Self>, mut state: MutexGuard<'_, State>) {
        if state.links.is_empty() {
            return;
        }
        state.wanted_until = Some(Instant::now() + self.times.unused_for);
        if !state.running {
            let keeper = self.clone();
            state.running = thread::Builder::new()
                .name("ghostex-spare-sign-in".into())
                .spawn(move || keeper.keep())
                .is_ok();
        }
        drop(state);
        self.changed.notify_all();
    }

    #[cfg(test)]
    pub(super) fn has_spare(&self) -> bool {
        self.state().spare.is_some()
    }

    /// The spare, for one terminal whose ssh would sign in with `made_with`. It still has to be
    /// asked whether it answers.
    pub(super) fn take(self: &Arc<Self>, made_with: &MadeWith) -> Option<Spare> {
        let mut state = self.state();
        let spare = state.spare.take();
        let soon = Instant::now() + self.times.after_taken;
        state.not_before = match (&spare, state.not_before) {
            (Some(_), _) | (None, None) => Some(soon),
            // One is being made, or that went wrong a moment ago.
            (None, Some(at)) => Some(at.max(soon)),
        };
        self.keep_on(state);
        let mut spare = spare.filter(|spare| spare.made_with == *made_with)?;
        if self.computer.moved(&mut spare.watch, self.times.look_every) {
            return None;
        }
        self.state().in_vain = 0;
        Some(spare)
    }

    /// Whether the last sign-in like this one went wrong. The terminal's own ssh says why then.
    pub(super) fn failed_with(&self, made_with: &MadeWith) -> bool {
        self.failures(made_with) > 0
    }

    fn failures(&self, made_with: &MadeWith) -> u32 {
        match &self.state().failed {
            Some((with, times)) if with == made_with => *times,
            _ => 0,
        }
    }

    fn note_failure(&self, made_with: &MadeWith, before: u32, refused: Refused) {
        let times = match refused {
            Refused::ForGood => FAILURES,
            Refused::ThisTime => before + 1,
        };
        self.state().failed = Some((made_with.clone(), times));
    }

    pub(super) fn sign_in(&self, made_with: &MadeWith) -> Option<Master> {
        let socket = self.computer.new_socket()?;
        let before = self.failures(made_with);
        match self.computer.sign_in(&made_with.login, &socket) {
            Ok(master) => {
                self.state().failed = None;
                Some(master)
            }
            Err(refused) => {
                self.note_failure(made_with, before, refused);
                None
            }
        }
    }

    /// Runs as long as a spare is wanted.
    fn keep(self: Arc<Self>) {
        loop {
            let mut state = self.state();
            let now = Instant::now();
            if state.wanted_until.is_none_or(|until| now >= until) {
                state.running = false;
                drop(self.throw_away_from(state));
                return;
            }
            if let Some(mut spare) = state.spare.take() {
                drop(state);
                // Looked at beside the lock, as the user may click now. That one signs in by itself.
                let good = self.still_good(&mut spare) && self.answers_still(&mut spare);
                if !good {
                    self.state().in_vain += 1;
                }
                if good && self.store(spare) {
                    self.wait(self.state(), self.times.look_every);
                }
                continue;
            }
            let begun_at = state.thrown_away;
            if let Some(offer) = state.offered.take() {
                drop(state);
                self.admit(offer, begun_at);
                continue;
            }
            let wait = state
                .not_before
                .map_or(Duration::ZERO, |at| at.saturating_duration_since(now));
            if !wait.is_zero() {
                self.wait(state, wait.min(self.times.look_every));
                continue;
            }
            let links = state.links.clone();
            drop(state);
            let pause = if links.iter().any(|link| self.computer.answers(*link)) {
                self.make(begun_at)
            } else {
                self.times.look_every
            };
            let mut state = self.state();
            let next = Instant::now() + pause;
            state.not_before = Some(state.not_before.map_or(next, |at| at.max(next)));
        }
    }

    fn wait(&self, state: MutexGuard<'_, State>, at_most: Duration) {
        drop(self.changed.wait_timeout(state, at_most));
    }

    /// Whether it is kept: not if it was thrown away while it was out of here.
    pub(super) fn store(&self, spare: Spare) -> bool {
        let mut state = self.state();
        let kept = state.thrown_away == spare.begun_at && !state.links.is_empty();
        // One that was offered meanwhile is one too many.
        let ends = if kept {
            let offered = state.offered.take().map(|offer| offer.master);
            offered.or(state.spare.replace(spare).map(|other| other.master))
        } else {
            Some(spare.master)
        };
        drop(state);
        drop(ends);
        kept
    }

    fn still_good(&self, spare: &mut Spare) -> bool {
        !self.computer.moved(&mut spare.watch, self.times.look_every)
            && self.computer.login().as_ref() == Some(&spare.made_with.login)
            && spare.made_with.files_are_the_same()
    }

    fn answers_still(&self, spare: &mut Spare) -> bool {
        if spare.asked.elapsed() < self.times.ask_every {
            return true;
        }
        let port = self.computer.gxserver_port();
        let answered = spare.master.answers(port, self.times.answers_within);
        spare.asked = Instant::now();
        spare.answered_in = answered.unwrap_or(spare.answered_in);
        answered.is_some()
    }

    /// Takes the connect's own sign-in as the spare.
    fn admit(&self, offer: Offer, begun_at: u64) {
        let mut watch = NetworkWatch::default();
        self.computer.moved(&mut watch, self.times.look_every);
        let Some((made_with, sign_ins)) = offer.login.made_with() else {
            return;
        };
        let may_wait = matches!(sign_ins, SignIns::Quiet | SignIns::MayAsk);
        if !may_wait || !made_with.files_are_older_than(offer.since) {
            return;
        }
        let port = self.computer.gxserver_port();
        let answered = offer.master.answers(port, self.times.answers_within);
        if let Some(answered_in) = answered {
            let spare = Spare {
                made_with,
                watch,
                master: offer.master,
                asked: Instant::now(),
                begun_at,
                answered_in,
            };
            self.store(spare);
        }
    }

    /// Makes a spare, and says how long to wait before the next one is made.
    fn make(&self, begun_at: u64) -> Duration {
        let started = Instant::now();
        // From before the sign-in, so that a change during it counts too.
        let mut watch = NetworkWatch::default();
        self.computer.moved(&mut watch, self.times.look_every);
        let after_failure = self.times.after_failure;
        let Some((made_with, sign_ins)) = self.computer.login().and_then(|one| one.made_with())
        else {
            return after_failure;
        };
        let before = self.failures(&made_with);
        // Left to the click.
        if sign_ins != SignIns::Quiet
            || self.computer.may_ask(&made_with.login)
            || before >= FAILURES
        {
            return after_failure;
        }
        let Some(master) = self.sign_in(&made_with) else {
            return after_failure;
        };
        let port = self.computer.gxserver_port();
        let Some(answered_in) = master.answers(port, self.times.answers_within) else {
            // The link beside it did a moment ago. It counts like a sign-in that failed, or there
            // would be one more in that computer's log every minute.
            self.note_failure(&made_with, before, Refused::ThisTime);
            return after_failure;
        };
        let in_vain = self.state().in_vain;
        let mut spare = Spare {
            made_with,
            watch,
            master,
            asked: Instant::now(),
            begun_at,
            answered_in,
        };
        // The time it took is no sleep.
        let took = self.times.look_every + started.elapsed();
        if self.computer.moved(&mut spare.watch, took) {
            self.state().in_vain += 1;
        } else {
            self.store(spare);
        }
        self.times.after_made * (1 << in_vain.min(4))
    }
}
