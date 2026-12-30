//! How long the toasts stay: each toast's time, which stands still while the pointer is on one.
//! The desktop and the web build both keep one [`ToastTimes`] beside their toasts.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::EntityId;
use web_time::Instant;

use super::*;

/// The least a toast stays once the pointer leaves the stack.
const LEAST_REST: Duration = Duration::from_secs(3);

/// A timer to start: the toast, its epoch, and how long it still has.
pub(crate) type ToastTimer = (String, u64, u64);

/// CDXC:AppModal 2026-12-30 DECISION:
/// User: "let's not let the toast go away when I'm hovering over it." While the pointer is on any toast, none leaves by itself: one alone that waited let the others go, and the stack slid under the pointer. When the pointer leaves, each has the rest of its time, 3 seconds at least. One opened to its whole text stays until it is closed. A toast that comes meanwhile goes on top of the stack, and the oldest over the limit leaves only once the pointer did, so nothing moves under it. The countdown of an Undo stops meanwhile and goes on from the same second. What goes out on time (`UndoClock::on_time`) still does: that toast stays too, with its Undo grey.
#[derive(Default)]
pub(crate) struct ToastTimes {
    /// Each toast's epoch, when its timer started and how long that was for.
    started: HashMap<String, (u64, Instant, Duration)>,
    /// The stack the pointer is on, and since when.
    held: Option<(EntityId, Instant)>,
    /// The toasts opened to their whole text, and since when: they stay until they are closed.
    open: HashMap<String, Instant>,
    /// Which toast came after which: a toast's epoch also changes with its timer.
    came: HashMap<String, u64>,
    last_came: u64,
}

impl ToastTimes {
    pub(crate) fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The timer of `toast` starts.
    pub(crate) fn start(&mut self, (id, epoch, ms): &ToastTimer) {
        let own = Duration::from_millis(*ms);
        self.started
            .insert(id.clone(), (*epoch, Instant::now(), own));
    }

    /// The pointer came onto `stack`: whether it was on none before.
    pub(crate) fn hold(&mut self, stack: EntityId) -> bool {
        let since = self.held.map(|(_, since)| since);
        self.held = Some((stack, since.unwrap_or_else(Instant::now)));
        since.is_none()
    }

    /// The pointer left `stack`: the timers to start for `toasts`.
    pub(crate) fn release(
        &mut self,
        stack: EntityId,
        toasts: &mut Vec<GpuiAppToast>,
        sidebar: &HashSet<String>,
        last_epoch: &mut u64,
    ) -> Vec<ToastTimer> {
        let Some((_, since)) = self.held.take_if(|(held, _)| *held == stack) else {
            return Vec::new();
        };
        self.trim(toasts, sidebar);
        self.set_clocks(toasts);
        // Oldest first, so the new epochs keep the toasts' ages.
        let mut by_age: Vec<_> = toasts.iter_mut().collect();
        by_age.sort_by_key(|toast| self.came(toast));
        (by_age.into_iter())
            .filter(|toast| !self.open.contains_key(&toast.id))
            .filter_map(|toast| self.rest(toast, since, last_epoch))
            .collect()
    }

    /// The toast `id` was opened or closed: the timer to start.
    pub(crate) fn set_open(
        &mut self,
        id: &str,
        open: bool,
        toasts: &mut [GpuiAppToast],
        last_epoch: &mut u64,
    ) -> Option<ToastTimer> {
        if open {
            self.open.entry(id.to_string()).or_insert_with(Instant::now);
            self.set_clocks(toasts);
            return None;
        }
        let since = self.open.remove(id)?;
        self.set_clocks(toasts);
        // The pointer still holds it.
        if self.is_held() {
            return None;
        }
        let toast = toasts.iter_mut().find(|toast| toast.id == id)?;
        self.rest(toast, since, last_epoch)
    }

    /// The countdown of an Undo stands still for as long as its toast stays.
    fn set_clocks(&self, toasts: &[GpuiAppToast]) {
        for toast in toasts {
            if let Some(clock) = toast.undo_clock() {
                clock.hold(self.is_held() || self.open.contains_key(&toast.id));
            }
        }
    }

    /// The timer for what is left of the time of `toast`, which stood still from `since` on.
    fn rest(
        &self,
        toast: &mut GpuiAppToast,
        since: Instant,
        last_epoch: &mut u64,
    ) -> Option<ToastTimer> {
        // One that ends on time still has its own timer. The switch request keeps its time itself
        // (`resume_gpui_switch_request_toast`).
        let clock = toast.undo_clock().filter(|clock| !clock.is_over());
        if clock.is_some_and(UndoClock::runs_on) || toast.id == GPUI_SWITCH_REQUEST_TOAST_ID {
            return None;
        }
        // An Undo goes on from the second its countdown stopped at (window/toast/undo_clock.rs).
        let left = clock.map(|clock| clock.left().max(Duration::from_millis(50)));
        let (epoch, started, own) = self.started.get(&toast.id)?;
        if *epoch != toast.epoch {
            return None;
        }
        let rest = own.saturating_sub(since.saturating_duration_since(*started));
        let rest = left.unwrap_or(rest.max(LEAST_REST));
        *last_epoch = last_epoch.wrapping_add(1);
        toast.epoch = *last_epoch;
        let ms = rest.as_millis() as u64;
        Some((toast.id.clone(), toast.epoch, ms))
    }

    /// The time of the toast `id` is over: whether it leaves now.
    pub(crate) fn leaves(&self, toasts: &[GpuiAppToast], id: &str, epoch: u64) -> bool {
        // The epoch guard keeps an update-in-place (same id) from being dismissed by the
        // superseded toast's timer.
        let there = (toasts.iter()).any(|toast| toast.id == id && toast.epoch == epoch);
        there && !self.is_held() && !self.open.contains_key(id)
    }

    /// Puts the new `toast` in its stack. `sidebar` has the ids of the sidebar's.
    pub(crate) fn insert(
        &mut self,
        toasts: &mut Vec<GpuiAppToast>,
        toast: GpuiAppToast,
        sidebar: &HashSet<String>,
    ) {
        self.note_came(&toast);
        if self.is_held() {
            toasts.insert(0, toast);
        } else {
            toasts.push(toast);
            self.trim(toasts, sidebar);
        }
    }

    /// Puts `toast` in the place of the one with its id. One that says something else starts closed:
    /// the sidebar's Undo is a new one each time.
    pub(crate) fn replace(&mut self, shown: &mut GpuiAppToast, toast: GpuiAppToast) {
        if shown.title != toast.title {
            self.open.remove(&toast.id);
        }
        self.note_came(&toast);
        *shown = toast;
    }

    fn note_came(&mut self, toast: &GpuiAppToast) {
        self.last_came += 1;
        self.came.insert(toast.id.clone(), self.last_came);
    }

    fn came(&self, toast: &GpuiAppToast) -> u64 {
        self.came.get(&toast.id).copied().unwrap_or_default()
    }

    /// Forgets the times of toasts that are gone. Answers the stack the pointer was on when it is
    /// no longer one of `stacks`: a stack that is gone says no goodbye.
    pub(crate) fn sync(
        &mut self,
        toasts: &[GpuiAppToast],
        stacks: &[Option<EntityId>],
    ) -> Option<EntityId> {
        self.started
            .retain(|id, _| toasts.iter().any(|toast| toast.id == *id));
        self.open
            .retain(|id, _| toasts.iter().any(|toast| toast.id == *id));
        self.came
            .retain(|id, _| toasts.iter().any(|toast| toast.id == *id));
        self.set_clocks(toasts);
        let (stack, _) = self.held?;
        (!stacks.contains(&Some(stack))).then_some(stack)
    }

    /// The oldest toasts over the limit of their stack leave, but none that is open and not
    /// the one that just came.
    fn trim(&self, toasts: &mut Vec<GpuiAppToast>, sidebar: &HashSet<String>) {
        for (in_sidebar, most) in [
            (false, GPUI_APP_TOAST_MAX_VISIBLE),
            (true, GPUI_SIDEBAR_TOAST_MAX_VISIBLE),
        ] {
            loop {
                let stack: Vec<_> = (0..toasts.len())
                    .filter(|at| sidebar.contains(&toasts[*at].id) == in_sidebar)
                    .collect();
                let newest = (stack.iter().copied()).max_by_key(|at| self.came(&toasts[*at]));
                let oldest = (stack.iter().copied())
                    .filter(|at| Some(*at) != newest)
                    .filter(|at| !self.open.contains_key(&toasts[*at].id))
                    .min_by_key(|at| self.came(&toasts[*at]));
                match oldest {
                    Some(oldest) if stack.len() > most => toasts.remove(oldest),
                    _ => break,
                };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn toast(id: &str, epoch: u64) -> GpuiAppToast {
        GpuiAppToast {
            id: id.to_string(),
            level: GpuiAppToastLevel::Info,
            title: id.to_string(),
            description: None,
            copy_text: None,
            action: None,
            loading: false,
            persistent: false,
            duration_ms: 8_000,
            epoch,
        }
    }

    fn undo(id: &str, epoch: u64, clock: UndoClock) -> GpuiAppToast {
        GpuiAppToast {
            action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: gpui::WeakEntity::new_invalid(),
                command: serde_json::json!({ "undo": id }),
                label: None,
                run: None,
                clock,
            }))),
            ..toast(id, epoch)
        }
    }

    fn stack() -> EntityId {
        EntityId::from(1)
    }

    /// `toasts`, their timers started `ago` seconds ago.
    fn started(toasts: &[GpuiAppToast], ago: u64) -> ToastTimes {
        let mut times = ToastTimes::default();
        let at = Instant::now() - Duration::from_secs(ago);
        for toast in toasts {
            let own = Duration::from_millis(toast.duration_ms);
            times
                .started
                .insert(toast.id.clone(), (toast.epoch, at, own));
        }
        times
    }

    #[test]
    fn the_pointer_holds_every_toast_and_each_has_the_rest_of_its_time() {
        let mut toasts = vec![toast("a", 1), toast("b", 2)];
        let mut times = started(&toasts, 2);
        times.hold(stack());
        assert!(!times.leaves(&toasts, "a", 1));
        assert!(!times.leaves(&toasts, "b", 2));
        let mut epoch = 2;
        let timers = times.release(stack(), &mut toasts, &HashSet::new(), &mut epoch);
        assert_eq!(timers.len(), 2);
        assert!(timers.iter().all(|(_, _, ms)| (5_900..=6_000).contains(ms)));
        // The old timers no longer count, the new ones do.
        assert!(!times.leaves(&toasts, "a", 1));
        assert!(times.leaves(&toasts, "a", 3));
    }

    #[test]
    fn a_toast_whose_time_was_over_still_gets_three_seconds() {
        let mut toasts = vec![toast("a", 1)];
        let mut times = started(&toasts, 60);
        times.hold(stack());
        let timers = times.release(stack(), &mut toasts, &HashSet::new(), &mut 1);
        assert_eq!(timers, [("a".to_string(), 2, 3_000)]);
    }

    #[test]
    fn a_new_toast_goes_on_top_and_nothing_is_pushed_out_under_the_pointer() {
        let mut toasts: Vec<_> = (1..=4).map(|at| toast(&at.to_string(), at)).collect();
        let mut times = started(&toasts, 0);
        times.hold(stack());
        times.insert(&mut toasts, toast("new", 5), &HashSet::new());
        let ids = |toasts: &[GpuiAppToast]| {
            let ids: Vec<_> = toasts.iter().map(|toast| toast.id.clone()).collect();
            ids.join(" ")
        };
        assert_eq!(ids(&toasts), "new 1 2 3 4");
        times.release(stack(), &mut toasts, &HashSet::new(), &mut 5);
        assert_eq!(ids(&toasts), "new 2 3 4");
    }

    #[test]
    fn an_undo_that_ends_on_time_stays_grey_under_the_pointer() {
        let second = Duration::from_secs(1);
        let sent = |id: &str, epoch, left| undo(id, epoch, UndoClock::running(second * 8, left));
        let mut toasts = vec![sent("over", 1, Duration::ZERO), sent("runs", 2, second * 5)];
        let mut times = started(&toasts, 1);
        times.hold(stack());
        times.sync(&toasts, &[Some(stack())]);
        assert!(!times.leaves(&toasts, "over", 1));
        let clock = |toast: &GpuiAppToast| toast.undo_clock().cloned().expect("an Undo");
        assert!(clock(&toasts[0]).is_over());
        assert!(clock(&toasts[1]).runs_on());
        // The first then leaves like any other, and the second still has its own timer.
        let timers = times.release(stack(), &mut toasts, &HashSet::new(), &mut 2);
        assert_eq!(timers.len(), 1);
        assert_eq!(timers[0].0, "over");
    }

    #[test]
    fn an_undos_countdown_stands_still_while_its_toast_stays() {
        let clock = UndoClock::default();
        clock.start(Duration::from_millis(400));
        let mut toasts = vec![undo("a", 1, clock.clone()), toast("b", 2)];
        let mut times = started(&toasts, 0);
        let mut epoch = 2;
        assert!(times.hold(stack()));
        times.sync(&toasts, &[Some(stack())]);
        let left = clock.left();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(clock.left(), left);
        // It goes on from there, without the three seconds.
        let timers = times.release(stack(), &mut toasts, &HashSet::new(), &mut epoch);
        assert_eq!((timers[0].0.as_str(), timers[0].2 <= 400), ("a", true));
        std::thread::sleep(Duration::from_millis(5));
        assert!(clock.left() < left);
        times.set_open("a", true, &mut toasts, &mut epoch);
        let left = clock.left();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(clock.left(), left);
    }

    #[test]
    fn each_stack_has_its_own_limit() {
        let mut toasts: Vec<_> = (1..=7).map(|at| toast(&at.to_string(), at)).collect();
        let sidebar: HashSet<_> = ["1", "3", "5"].map(String::from).into();
        let mut times = started(&toasts, 0);
        times.insert(&mut toasts, toast("new", 8), &sidebar);
        let ids: Vec<_> = toasts.iter().map(|toast| toast.id.as_str()).collect();
        assert_eq!(ids, ["1", "3", "4", "5", "6", "7", "new"]);
        let sidebar: HashSet<_> = ["1", "3", "5", "side"].map(String::from).into();
        times.insert(&mut toasts, toast("side", 9), &sidebar);
        let ids: Vec<_> = toasts.iter().map(|toast| toast.id.as_str()).collect();
        assert_eq!(ids, ["3", "4", "5", "6", "7", "new", "side"]);
    }

    #[test]
    fn the_newest_toast_and_a_running_undo_are_not_the_first_to_go() {
        let none = HashSet::new();
        let mut toasts = Vec::new();
        let mut times = ToastTimes::default();
        for at in 1..=3 {
            times.insert(&mut toasts, toast(&at.to_string(), at), &none);
        }
        let second = Duration::from_secs(1);
        let sent = undo("sent", 4, UndoClock::running(second * 8, second * 5));
        times.insert(&mut toasts, sent, &none);
        for toast in &toasts {
            times.start(&(toast.id.clone(), toast.epoch, 8_000));
        }
        // The others get new epochs, the Undo keeps its own timer.
        times.hold(stack());
        times.release(stack(), &mut toasts, &none, &mut 4);
        times.insert(&mut toasts, toast("new", 9), &none);
        let ids = |toasts: &[GpuiAppToast]| {
            let ids: Vec<_> = toasts.iter().map(|toast| toast.id.clone()).collect();
            ids.join(" ")
        };
        assert_eq!(ids(&toasts), "2 3 sent new");
        for id in ["2", "3", "sent", "new"] {
            times.set_open(id, true, &mut toasts, &mut 9);
        }
        times.insert(&mut toasts, toast("newest", 10), &none);
        assert_eq!(ids(&toasts), "2 3 sent new newest");
    }

    #[test]
    fn a_toast_that_says_something_else_starts_closed() {
        let mut toasts = vec![toast("a", 1)];
        let mut times = started(&toasts, 0);
        times.set_open("a", true, &mut toasts, &mut 1);
        times.replace(&mut toasts[0], toast("a", 2));
        assert!(!times.leaves(&toasts, "a", 2));
        let other = GpuiAppToast {
            title: "Other".to_string(),
            ..toast("a", 3)
        };
        times.replace(&mut toasts[0], other);
        assert!(times.leaves(&toasts, "a", 3));
    }

    #[test]
    fn an_open_toast_stays_until_it_is_closed() {
        let mut toasts = vec![toast("a", 1), toast("b", 2)];
        let mut times = started(&toasts, 60);
        let mut epoch = 2;
        assert_eq!(times.set_open("a", true, &mut toasts, &mut epoch), None);
        assert!(!times.leaves(&toasts, "a", 1));
        assert!(times.leaves(&toasts, "b", 2));
        // The pointer came and went: the open one still has no timer.
        times.hold(stack());
        let timers = times.release(stack(), &mut toasts, &HashSet::new(), &mut epoch);
        assert_eq!(timers, [("b".to_string(), 3, 3_000)]);
        let closed = times.set_open("a", false, &mut toasts, &mut epoch);
        assert_eq!(closed, Some(("a".to_string(), 4, 3_000)));
        assert!(times.leaves(&toasts, "a", 4));
    }

    #[test]
    fn a_stack_that_is_gone_lets_go() {
        let toasts = [toast("a", 1)];
        let mut times = started(&toasts, 0);
        times.hold(stack());
        assert_eq!(times.sync(&toasts, &[Some(stack())]), None);
        assert_eq!(times.sync(&toasts, &[None, None]), Some(stack()));
    }
}
