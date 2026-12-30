//! When each part of the pushed sessions list last changed, so a phone that comes back gets what
//! changed since the list it holds instead of the whole list.
//!
//! CDXC:StateSync 2026-12-30 WHY:
//! Every new socket began with the whole list. With 3,000 sessions that is 376 KB deflated, 2.7 s
//! on a 1.6 Mbit/s link, each time the phone left Wi-Fi or came back to the app, mostly for rows it
//! already had. Per row only the version it last changed at is kept, so a phone may have been away
//! for any time; the rows themselves are the ones the list's own cache already holds.
//!
//! A position is `{epoch, version}`. The epoch is new for every start of gxserver and every list
//! shape, so a position from before a restart, or of another shape, is refused and the whole list
//! goes out as before.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use super::sessions_list_stream::{keyed, SessionKey};

type Summary = Arc<Map<String, Value>>;

/// The most removed rows remembered. Past it the oldest are forgotten, and a phone that has been
/// away since before then gets the whole list.
const MAX_GONE: usize = 5_000;

/// Where in the list's history a phone is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ListPosition {
    pub(crate) epoch: String,
    pub(crate) version: u64,
}

impl ListPosition {
    /// `<epoch>.<version>`, as the socket's query carries it.
    pub(crate) fn from_query(value: &str) -> Option<Self> {
        let (epoch, version) = value.rsplit_once('.')?;
        Some(Self {
            epoch: epoch.to_string(),
            version: version.parse().ok()?,
        })
    }

    pub(crate) fn to_value(&self) -> Value {
        json!({ "epoch": self.epoch, "version": self.version })
    }
}

/// The history of one list shape.
pub(crate) struct ListHistory {
    epoch: String,
    version: u64,
    latest: Option<Summary>,
    rows: HashMap<SessionKey, u64>,
    gone: HashMap<SessionKey, u64>,
    /// Removed rows from this version on are all in `gone`.
    gone_from: u64,
    /// The other fields of the list, the ones it no longer has included.
    fields: HashMap<String, u64>,
    /// When rows last came to stand somewhere a phone could not work out by itself.
    order: u64,
}

impl Default for ListHistory {
    fn default() -> Self {
        Self {
            epoch: uuid::Uuid::new_v4().simple().to_string(),
            version: 0,
            latest: None,
            rows: HashMap::new(),
            gone: HashMap::new(),
            gone_from: 0,
            fields: HashMap::new(),
            order: 0,
        }
    }
}

impl ListHistory {
    fn position(&self) -> ListPosition {
        ListPosition {
            epoch: self.epoch.clone(),
            version: self.version,
        }
    }

    /// Notes the list as it is now and gives its position. Lists must come in the order they were
    /// built. `None` for a list whose rows cannot be told apart, which is always sent whole.
    pub(crate) fn record(&mut self, next: &Summary) -> Option<ListPosition> {
        if self
            .latest
            .as_ref()
            .is_some_and(|latest| Arc::ptr_eq(latest, next))
        {
            return Some(self.position());
        }
        let Some(new_rows) = keyed(next.get("sessions")) else {
            *self = Self::default();
            return None;
        };
        let version = self.version + 1;
        let mut changed = false;
        let empty = Map::new();
        let latest = self.latest.take();
        let previous = latest.as_deref().unwrap_or(&empty);
        for (key, value) in next.iter() {
            if key != "sessions" && key != "revision" && previous.get(key) != Some(value) {
                self.fields.insert(key.clone(), version);
                changed = true;
            }
        }
        for key in previous.keys() {
            if key != "sessions" && key != "revision" && !next.contains_key(key) {
                self.fields.insert(key.clone(), version);
                changed = true;
            }
        }
        let old_rows = keyed(previous.get("sessions")).unwrap_or_default();
        let old: HashMap<&SessionKey, &Value> =
            old_rows.iter().map(|(key, value)| (key, *value)).collect();
        let mut kept = Vec::with_capacity(new_rows.len());
        let mut added = false;
        let mut in_place = true;
        for (key, value) in &new_rows {
            match old.get(key) {
                Some(before) => {
                    kept.push(key);
                    // A row that stayed after one that was added: only `order` can say so.
                    in_place &= !added;
                    if before != value {
                        self.rows.insert(key.clone(), version);
                        changed = true;
                    }
                }
                None => {
                    added = true;
                    self.rows.insert(key.clone(), version);
                    // A phone that never heard it was gone still has it where it stood.
                    in_place &= self.gone.remove(key).is_none();
                    changed = true;
                }
            }
        }
        let now: std::collections::HashSet<&SessionKey> =
            new_rows.iter().map(|(key, _)| key).collect();
        let mut stayed = Vec::with_capacity(kept.len());
        for (key, _) in &old_rows {
            if now.contains(key) {
                stayed.push(key);
            } else {
                self.rows.remove(key);
                self.gone.insert(key.clone(), version);
                changed = true;
            }
        }
        if !in_place || stayed != kept {
            self.order = version;
            changed = true;
        }
        self.forget_oldest_gone();
        if changed {
            self.version = version;
        }
        self.latest = Some(Arc::clone(next));
        Some(self.position())
    }

    fn forget_oldest_gone(&mut self) {
        if self.gone.len() <= MAX_GONE {
            return;
        }
        let mut versions: Vec<u64> = self.gone.values().copied().collect();
        versions.sort_unstable();
        // Everything up to here goes, so one pass makes room for many more.
        let last = versions[versions.len() - MAX_GONE / 2];
        self.gone.retain(|_, version| *version > last);
        self.gone_from = last;
    }

    /// What a phone at `from` has to change to hold the newest list, with that list and its
    /// position. `None` when it cannot be told: the phone gets the whole list.
    pub(crate) fn since(
        &self,
        from: &ListPosition,
    ) -> Option<(Map<String, Value>, Summary, ListPosition)> {
        if from.epoch != self.epoch || from.version > self.version || from.version < self.gone_from
        {
            return None;
        }
        let latest = self.latest.as_ref()?;
        let since = from.version;
        let mut patch = Map::new();
        let mut set = Map::new();
        let mut unset = Vec::new();
        for (key, version) in &self.fields {
            if *version <= since {
                continue;
            }
            match latest.get(key) {
                Some(value) => {
                    set.insert(key.clone(), value.clone());
                }
                None => unset.push(json!(key)),
            }
        }
        let rows = keyed(latest.get("sessions"))?;
        let upsert: Vec<Value> = rows
            .iter()
            .filter(|(key, _)| self.rows.get(key).is_some_and(|version| *version > since))
            .map(|(_, value)| (*value).clone())
            .collect();
        let remove: Vec<Value> = self
            .gone
            .iter()
            .filter(|(_, version)| **version > since)
            .map(|((project, id), _)| json!([project, id]))
            .collect();
        if !set.is_empty() {
            patch.insert("set".into(), Value::Object(set));
        }
        if !unset.is_empty() {
            patch.insert("unset".into(), Value::Array(unset));
        }
        if !upsert.is_empty() {
            patch.insert("upsert".into(), Value::Array(upsert));
        }
        if !remove.is_empty() {
            patch.insert("remove".into(), Value::Array(remove));
        }
        if self.order > since {
            let order = rows
                .iter()
                .map(|((project, id), _)| json!([project, id]))
                .collect();
            patch.insert("order".into(), Value::Array(order));
        }
        Some((patch, Arc::clone(latest), self.position()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(rows: &[(&str, u64)], extra: Value) -> Summary {
        let mut map = extra.as_object().cloned().unwrap();
        map.insert(
            "sessions".into(),
            rows.iter()
                .map(|(id, value)| json!({ "projectId": "P", "sessionId": id, "value": value }))
                .collect(),
        );
        map.insert("revision".into(), json!(uuid::Uuid::new_v4().to_string()));
        Arc::new(map)
    }

    /// `summaryPatch.ts` `applyPatch`, the phone's side.
    fn apply(held: &Map<String, Value>, patch: &Map<String, Value>) -> Map<String, Value> {
        let mut next = held.clone();
        for (key, value) in patch
            .get("set")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            next.insert(key.clone(), value.clone());
        }
        for key in patch
            .get("unset")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            next.remove(key.as_str().unwrap());
        }
        let key = |row: &Value| row["sessionId"].as_str().unwrap().to_string();
        let mut order: Vec<String> = Vec::new();
        let mut rows: HashMap<String, Value> = HashMap::new();
        for row in held["sessions"].as_array().unwrap() {
            order.push(key(row));
            rows.insert(key(row), row.clone());
        }
        for gone in patch
            .get("remove")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            rows.remove(gone[1].as_str().unwrap());
        }
        for row in patch
            .get("upsert")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if !rows.contains_key(&key(row)) {
                order.push(key(row));
            }
            rows.insert(key(row), row.clone());
        }
        let mut seen = std::collections::HashSet::new();
        order.retain(|id| rows.contains_key(id) && seen.insert(id.clone()));
        if let Some(given) = patch.get("order").and_then(Value::as_array) {
            order = given
                .iter()
                .map(|pair| pair[1].as_str().unwrap().to_string())
                .collect();
            assert_eq!(order.len(), rows.len());
        }
        next.insert(
            "sessions".into(),
            order.iter().map(|id| rows[id].clone()).collect(),
        );
        next
    }

    fn same(left: &Map<String, Value>, right: &Map<String, Value>) {
        let without = |map: &Map<String, Value>| {
            let mut map = map.clone();
            map.remove("revision");
            map
        };
        assert_eq!(without(left), without(right));
    }

    #[test]
    fn a_phone_at_any_earlier_list_ends_with_the_newest_one() {
        // A small fixed-seed generator: rows change, come, go, come back and move.
        let mut seed = 0x9e37_79b9_u64;
        let mut random = move |below: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            (seed >> 33) % below
        };
        for _ in 0..60 {
            let names: Vec<String> = (0..8).map(|index| format!("S{index}")).collect();
            let mut history = ListHistory::default();
            let mut held: Vec<(ListPosition, Summary)> = Vec::new();
            let mut rows: Vec<(&str, u64)> = Vec::new();
            for step in 0..25 {
                match random(5) {
                    0 | 1 => {
                        let name = names[random(8) as usize].as_str();
                        match rows.iter().position(|(id, _)| *id == name) {
                            Some(at) => {
                                rows.remove(at);
                            }
                            None => {
                                let at = random(rows.len() as u64 + 1) as usize;
                                rows.insert(at, (name, step));
                            }
                        }
                    }
                    2 if !rows.is_empty() => {
                        let at = random(rows.len() as u64) as usize;
                        rows[at].1 = step + 100;
                    }
                    3 if rows.len() > 1 => {
                        let last = rows.len() - 1;
                        rows.swap(0, last);
                    }
                    _ => {}
                }
                let extra = match random(3) {
                    0 => json!({ "hud": step / 4 }),
                    1 => json!({ "hud": step / 4, "actions": true }),
                    _ => json!({}),
                };
                let next = list(&rows, extra);
                let position = history.record(&next).expect("rows with ids");
                held.push((position, next));
                for (position, from) in &held {
                    let (patch, latest, at) = history.since(position).expect("a known position");
                    same(&apply(from, &patch), &latest);
                    assert_eq!(at, history.position());
                }
            }
        }
    }

    #[test]
    fn an_unchanged_list_keeps_its_position_and_costs_nothing() {
        let mut history = ListHistory::default();
        let first = history
            .record(&list(&[("A", 1)], json!({ "hud": 1 })))
            .unwrap();
        let again = history
            .record(&list(&[("A", 1)], json!({ "hud": 1 })))
            .unwrap();
        assert_eq!(first, again);
        assert!(history.since(&first).unwrap().0.is_empty());
    }

    #[test]
    fn a_position_that_cannot_be_bridged_is_refused() {
        let mut history = ListHistory::default();
        let position = history.record(&list(&[("A", 1)], json!({}))).unwrap();
        let other_run = ListPosition {
            epoch: "before-the-restart".into(),
            ..position.clone()
        };
        assert!(history.since(&other_run).is_none());
        let ahead = ListPosition {
            version: position.version + 1,
            ..position.clone()
        };
        assert!(history.since(&ahead).is_none());
        // Two rows with the same ids: this list is sent whole, and what came before is forgotten.
        assert!(history
            .record(&list(&[("A", 1), ("A", 2)], json!({})))
            .is_none());
        history.record(&list(&[("A", 1)], json!({}))).unwrap();
        assert!(history.since(&position).is_none());
    }

    #[test]
    fn a_phone_away_longer_than_removed_rows_are_kept_gets_the_whole_list() {
        let mut history = ListHistory::default();
        let names: Vec<String> = (0..MAX_GONE + 10)
            .map(|index| format!("S{index}"))
            .collect();
        let rows: Vec<(&str, u64)> = names.iter().map(|name| (name.as_str(), 1)).collect();
        let long_ago = history.record(&list(&rows, json!({}))).unwrap();
        let position = history.record(&list(&rows[..5], json!({}))).unwrap();
        assert!(history.gone.len() <= MAX_GONE);
        assert!(history.since(&long_ago).is_none());
        assert!(history.since(&position).is_some());
    }

    #[test]
    fn the_query_form_reads_back() {
        let position = ListPosition::from_query("0a1b.17").unwrap();
        assert_eq!((position.epoch.as_str(), position.version), ("0a1b", 17));
        assert!(ListPosition::from_query("0a1b").is_none());
        assert!(ListPosition::from_query("0a1b.x").is_none());
    }
}
