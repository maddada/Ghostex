//! The order of an unfolded coordinator's workers, and which of them it lists.
//!
//! CDXC:Coordinators 2026-12-31 DECISION:
//! User: "please i want the workers under the coordinator to update to show in the most recently active order but only do this resort once a minute and when they are expanded basically (once we expand we do it, then every minute please to avoid lag cuz there's a lot) also please let's hide more of them (just show first 10 max, if there's more than 10 that are active show all the ones that are active currently pls, this is when i uncollapse a coordinator)". So unfolding sorts a coordinator's workers, newest activity on top, and lists at most ten of those the two-hour and finished-thread rules let through (threads.rs `is_recent_thread`), or every active one when more than ten are; the rest wait behind the "N older threads" row until a click, and folding goes back to ten. Between two sorts no listed row moves or leaves. This supersedes "busy first" of the 2026-11-11 Unified decision (unified_sidebar/tree.rs) for a coordinator's workers.
//!
//! The build is a function of its inputs, so the order it keeps is one of them: a coordinator without a [`CrewOrder`] in [`WorkerOrder`] is sorted by the build, which hands the order back (`SidebarViewModel::worker_order`) for the host to pass in from then on. The host's minute tick only forgets the orders (apps/desktop/src/app/gx_store/worker_resort.rs).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use super::threads::{is_busy_thread, is_recent_thread};
use super::view::{NeedsYou, SessionRow};

/// The workers an unfolded coordinator lists at most, unless more are active.
pub(crate) const LISTED_WORKERS: usize = 10;
/// A worker made this shortly before a sort that did not see it is a new one all the same.
const NEW_SLACK_MS: i64 = 10_000;

/// One coordinator's workers as they were last sorted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CrewOrder {
    /// Each worker's place, by its sidebar row id; a smaller one is drawn higher.
    places: HashMap<String, i64>,
    /// The workers drawn without the "N older threads" row.
    listed: HashSet<String>,
    sorted_at_ms: i64,
}

impl CrewOrder {
    pub(crate) fn place(&self, sidebar_session_id: &str) -> i64 {
        self.places
            .get(sidebar_session_id)
            .copied()
            .unwrap_or(i64::MAX)
    }

    pub(crate) fn lists(&self, sidebar_session_id: &str) -> bool {
        self.listed.contains(sidebar_session_id)
    }
}

/// The kept orders, by the coordinator's sidebar row id. Never persisted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WorkerOrder {
    crews: BTreeMap<String, Arc<CrewOrder>>,
}

impl WorkerOrder {
    pub fn is_empty(&self) -> bool {
        self.crews.is_empty()
    }

    pub(crate) fn get(&self, coordinator: &str) -> Option<&Arc<CrewOrder>> {
        self.crews.get(coordinator)
    }

    pub(crate) fn keep(&mut self, coordinator: String, crew: Arc<CrewOrder>) {
        self.crews.insert(coordinator, crew);
    }

    pub(crate) fn extend(&mut self, other: &Self) {
        let crews = other.crews.iter();
        self.crews
            .extend(crews.map(|(id, crew)| (id.clone(), Arc::clone(crew))));
    }
}

/// What the sort reads about a worker and the threads under it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct WorkerFacts {
    works: bool,
    /// Works, or waits for an answer.
    active: bool,
    /// Waits on the user, or is the thread they have open: listed at once.
    held: bool,
    recent: bool,
    at_ms: i64,
    created_ms: i64,
}

impl WorkerFacts {
    /// `opened`: the user has it open.
    pub(crate) fn of(row: &SessionRow, opened: bool, now_ms: u64) -> Self {
        let done = row.thread_state.as_deref() == Some("done");
        let needs_user = !done
            && (row.needs_user_only
                || matches!(
                    row.needs_you(),
                    Some(NeedsYou::Approval | NeedsYou::Question)
                ));
        Self {
            works: row.activity == "working" || row.thread_state.as_deref() == Some("working"),
            active: is_busy_thread(row) || needs_user,
            held: needs_user || opened,
            recent: is_recent_thread(row, now_ms),
            // Another computer's clock can run ahead of this one's.
            at_ms: (row.timing.last_interaction_ms)
                .or(row.timing.created_ms)
                .unwrap_or(0)
                .min(now_ms as i64),
            created_ms: row.timing.created_ms.unwrap_or(0),
        }
    }

    /// Takes in a thread under it: they stay together, so its newest one counts.
    pub(crate) fn add(&mut self, below: Self) {
        self.works |= below.works;
        self.active |= below.active;
        self.held |= below.held;
        self.recent |= below.recent;
        self.at_ms = self.at_ms.max(below.at_ms);
    }
}

/// The order `workers` are drawn in: `kept`, with what cannot wait for the next sort taken in, or a
/// new sort without one. A worker the sort did not see and that is no new one (its computer came
/// back) waits at the end for the next sort.
pub(crate) fn crew_order(
    kept: Option<&Arc<CrewOrder>>,
    workers: &[(&str, WorkerFacts)],
    now_ms: u64,
) -> Arc<CrewOrder> {
    let Some(kept) = kept else {
        return Arc::new(sort(workers, now_ms as i64));
    };
    let is_new = |id: &str, facts: &WorkerFacts| {
        !kept.places.contains_key(id) && facts.created_ms + NEW_SLACK_MS > kept.sorted_at_ms
    };
    let mut late: Vec<&(&str, WorkerFacts)> = workers
        .iter()
        .filter(|(id, facts)| !kept.lists(id) && (facts.held || is_new(id, facts)))
        .collect();
    if late.is_empty() {
        return Arc::clone(kept);
    }
    let mut crew = CrewOrder::clone(kept);
    // One started since the sort goes on top, the newest of several first.
    late.sort_by_key(|(id, facts)| (facts.at_ms, Reverse(*id)));
    let mut top = crew.places.values().copied().min().unwrap_or(0);
    for (id, facts) in late {
        crew.listed.insert(id.to_string());
        if is_new(id, facts) {
            top -= 1;
            crew.places.insert(id.to_string(), top);
        }
    }
    Arc::new(crew)
}

fn sort(workers: &[(&str, WorkerFacts)], now_ms: i64) -> CrewOrder {
    let mut sorted: Vec<&(&str, WorkerFacts)> = workers.iter().collect();
    // One that works is active this moment, whatever its last message says.
    sorted.sort_by_key(|(id, facts)| (Reverse(facts.works), Reverse(facts.at_ms), *id));
    let mut listed: HashSet<String> = sorted
        .iter()
        .filter(|(_, facts)| facts.active || facts.held)
        .map(|(id, _)| id.to_string())
        .collect();
    for (id, facts) in &sorted {
        if listed.len() >= LISTED_WORKERS {
            break;
        }
        if facts.recent {
            listed.insert(id.to_string());
        }
    }
    CrewOrder {
        places: sorted
            .iter()
            .zip(0..)
            .map(|((id, _), place)| (id.to_string(), place))
            .collect(),
        listed,
        sorted_at_ms: now_ms,
    }
}
