//! How long the toasts stay: each toast's time, which stands still while the pointer is on one.
//! The desktop and the web build both keep one [`ToastTimes`] beside their toasts.

use std::collections::HashMap;
use std::time::Duration;

use gpui::EntityId;
use web_time::Instant;

use super::*;

/// The least a toast stays once the pointer leaves the stack.
const LEAST_REST: Duration = Duration::from_secs(3);

/// A timer to start: the toast, its epoch, and how long it still has.
pub(crate) type ToastTimer = (String, u64, u64);

/// CDXC:AppModal 2026-12-30 DECISION:
/// User: "let's not let the toast go away when I'm hovering over it." While the pointer is on any toast, none leaves by itself: one alone that waited let the others go, and the stack slid under the pointer. When the pointer leaves, each has the rest of its time, 3 seconds at least. One opened to its whole text stays until it is closed. A toast that comes meanwhile goes on top of the stack, and the oldest over the limit leaves only once the pointer did, so nothing moves under it. What an Undo takes back still goes out on time (`GpuiChatUndoToast::ends_on_time`): that toast stays too, with its Undo grey.
#[derive(Default)]
pub(crate) struct ToastTimes {
    /// Each toast's epoch, when its timer started and how long that was for.
    started: HashMap<String, (u64, Instant, Duration)>,
    /// The stack the pointer is on, and since when.
    held: Option<(EntityId, Instant)>,
    /// The toasts opened to their whole text, and since when: they stay until they are closed.
    open: HashMap<String, Instant>,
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

    /// The pointer came onto `stack`.
    pub(crate) fn hold(&mut self, stack: EntityId) {
        let since = self.held.map_or_else(Instant::now, |(_, since)| since);
        self.held = Some((stack, since));
    }

    /// The pointer left `stack`: the timers to start for `toasts`.
    pub(crate) fn release(
        &mut self,
        stack: EntityId,
        toasts: &mut Vec<GpuiAppToast>,
        last_epoch: &mut u64,
    ) -> Vec<ToastTimer> {
        let Some((_, since)) = self.held.take_if(|(held, _)| *held == stack) else {
            return Vec::new();
        };
        self.trim(toasts);
        // Oldest first, so the new epochs keep the toasts' ages.
        let mut by_age: Vec<_> = toasts.iter_mut().collect();
        by_age.sort_by_key(|toast| toast.epoch);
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
            return None;
        }
        let since = self.open.remove(id)?;
        // The pointer still holds it.
        if self.is_held() {
            return None;
        }
        let toast = toasts.iter_mut().find(|toast| toast.id == id)?;
        self.rest(toast, since, last_epoch)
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
        if toast.ends_on_time() || toast.id == GPUI_SWITCH_REQUEST_TOAST_ID {
            return None;
        }
        let (epoch, started, own) = self.started.get(&toast.id)?;
        if *epoch != toast.epoch {
            return None;
        }
        let rest = own.saturating_sub(since.saturating_duration_since(*started));
        *last_epoch = last_epoch.wrapping_add(1);
        toast.epoch = *last_epoch;
        Some((
            toast.id.clone(),
            toast.epoch,
            rest.max(LEAST_REST).as_millis() as u64,
        ))
    }

    /// The time of the toast `id` is over: whether it leaves now.
    pub(crate) fn leaves(&self, toasts: &mut [GpuiAppToast], id: &str, epoch: u64) -> bool {
        // The epoch guard keeps an update-in-place (same id) from being dismissed by the
        // superseded toast's timer.
        let Some(toast) = toasts
            .iter_mut()
            .find(|toast| toast.id == id && toast.epoch == epoch)
        else {
            return false;
        };
        let stays = self.is_held() || self.open.contains_key(id);
        if stays
            && let Some(GpuiAppToastAction::ChatUndo(undo)) = &mut toast.action
            && undo.ends_on_time()
        {
            undo.close();
        }
        !stays
    }

    /// Puts the new `toast` in the stack.
    pub(crate) fn insert(&self, toasts: &mut Vec<GpuiAppToast>, toast: GpuiAppToast) {
        if self.is_held() {
            toasts.insert(0, toast);
        } else {
            toasts.push(toast);
            self.trim(toasts);
        }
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
        let (stack, _) = self.held?;
        (!stacks.contains(&Some(stack))).then_some(stack)
    }

    /// The oldest toasts over the limit leave, but none that is open.
    fn trim(&self, toasts: &mut Vec<GpuiAppToast>) {
        while toasts.len() > GPUI_APP_TOAST_MAX_VISIBLE {
            let oldest = (0..toasts.len())
                .filter(|at| !self.open.contains_key(&toasts[*at].id))
                .min_by_key(|at| toasts[*at].epoch);
            let Some(oldest) = oldest else { return };
            toasts.remove(oldest);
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

    fn undo(id: &str, epoch: u64, command: serde_json::Value) -> GpuiAppToast {
        GpuiAppToast {
            action: Some(GpuiAppToastAction::ChatUndo(Box::new(GpuiChatUndoToast {
                chat: gpui::WeakEntity::new_invalid(),
                command,
                label: None,
                run: None,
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
        assert!(!times.leaves(&mut toasts, "a", 1));
        assert!(!times.leaves(&mut toasts, "b", 2));
        let mut epoch = 2;
        let timers = times.release(stack(), &mut toasts, &mut epoch);
        assert_eq!(timers.len(), 2);
        assert!(timers.iter().all(|(_, _, ms)| (5_900..=6_000).contains(ms)));
        // The old timers no longer count, the new ones do.
        assert!(!times.leaves(&mut toasts, "a", 1));
        assert!(times.leaves(&mut toasts, "a", 3));
    }

    #[test]
    fn a_toast_whose_time_was_over_still_gets_three_seconds() {
        let mut toasts = vec![toast("a", 1)];
        let mut times = started(&toasts, 60);
        times.hold(stack());
        let timers = times.release(stack(), &mut toasts, &mut 1);
        assert_eq!(timers, [("a".to_string(), 2, 3_000)]);
    }

    #[test]
    fn a_new_toast_goes_on_top_and_nothing_is_pushed_out_under_the_pointer() {
        let mut toasts: Vec<_> = (1..=4).map(|at| toast(&at.to_string(), at)).collect();
        let mut times = started(&toasts, 0);
        times.hold(stack());
        times.insert(&mut toasts, toast("new", 5));
        let ids = |toasts: &[GpuiAppToast]| {
            let ids: Vec<_> = toasts.iter().map(|toast| toast.id.clone()).collect();
            ids.join(" ")
        };
        assert_eq!(ids(&toasts), "new 1 2 3 4");
        times.release(stack(), &mut toasts, &mut 5);
        assert_eq!(ids(&toasts), "new 2 3 4");
    }

    #[test]
    fn an_undo_that_ends_on_time_stays_grey_under_the_pointer() {
        let sent = serde_json::json!({"type": "undoPageSend"});
        let mut toasts = vec![undo("sent", 1, sent), toast("b", 2)];
        let mut times = started(&toasts, 1);
        times.hold(stack());
        assert!(!times.leaves(&mut toasts, "sent", 1));
        let Some(GpuiAppToastAction::ChatUndo(undo)) = &toasts[0].action else {
            panic!("the toast lost its button");
        };
        assert!(undo.is_over());
        // It then leaves like any other.
        let timers = times.release(stack(), &mut toasts, &mut 2);
        assert_eq!(timers.len(), 2);
    }

    #[test]
    fn an_open_toast_stays_until_it_is_closed() {
        let mut toasts = vec![toast("a", 1), toast("b", 2)];
        let mut times = started(&toasts, 60);
        let mut epoch = 2;
        assert_eq!(times.set_open("a", true, &mut toasts, &mut epoch), None);
        assert!(!times.leaves(&mut toasts, "a", 1));
        assert!(times.leaves(&mut toasts, "b", 2));
        // The pointer came and went: the open one still has no timer.
        times.hold(stack());
        let timers = times.release(stack(), &mut toasts, &mut epoch);
        assert_eq!(timers, [("b".to_string(), 3, 3_000)]);
        let closed = times.set_open("a", false, &mut toasts, &mut epoch);
        assert_eq!(closed, Some(("a".to_string(), 4, 3_000)));
        assert!(times.leaves(&mut toasts, "a", 4));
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
