//! What the user did to the rules and notes of a Control panel and isn't saved yet, for when another
//! device changed the same one a moment before.

use super::{found_in, place_of, rows, words_of};
use serde_json::{Value, json};

/// A rule or a note and the list of the draft it is in.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Place {
    pub(super) list: &'static str,
    pub(super) row: Value,
}

/// What the user did to one: `from` as gxserver has it, `to` as the draft has it now (in the other
/// list once it was moved, `None` once it was removed), and `sent` as the save on its way has it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct RowChange {
    from: Place,
    to: Option<Place>,
    sent: Option<Option<Place>>,
}

/// What was typed in a row that says something else by now, for the user to decide about; `was` as
/// it was before.
#[derive(Debug, PartialEq)]
pub(super) struct Overtaken {
    pub(super) list: &'static str,
    pub(super) was: Value,
    pub(super) text: String,
}

/// Whether `there` is still what the user did that with. A time set elsewhere goes well with words
/// typed here, but removing or moving the rule would undo it.
fn as_it_was(old: &Value, there: &Value, edited: bool) -> bool {
    edited || (there["when"] == old["when"] && there["confirmed"] == old["confirmed"])
}

/// Notes that the row at `from` in the draft is at `to` now, or is gone.
pub(super) fn note(changes: &mut Vec<RowChange>, from: Place, to: Option<Place>) {
    // By its id: another device's change of its time may have come in since.
    let is_it = |now: &Place| {
        now.list == from.list && place_of(std::slice::from_ref(&now.row), &from.row).is_some()
    };
    if let Some(change) = changes
        .iter_mut()
        .find(|change| change.to.as_ref().is_some_and(is_it))
    {
        change.to = to;
        return;
    }
    let same = to
        .as_ref()
        .is_some_and(|to| to.list == from.list && words_of(&to.row) == words_of(&from.row));
    if !same {
        changes.push(RowChange {
            from,
            to,
            sent: None,
        });
    }
}

/// A save goes out with all of it.
pub(super) fn sending(changes: &mut [RowChange]) {
    for change in changes {
        change.sent = Some(change.to.clone());
    }
}

/// The save on its way worked.
pub(super) fn after_save(changes: &mut Vec<RowChange>) {
    changes.retain_mut(|change| match change.sent.take() {
        None => true,
        Some(None) => false,
        Some(Some(sent)) => {
            let more = change.to.as_ref() != Some(&sent);
            change.from = sent;
            more
        }
    });
}

/// Gives the rules of `draft` that were just added the ids they have in `latest`.
fn with_new_ids(draft: &mut Value, latest: &Value) {
    for list in ["standingRules", "sharedStandingRules"] {
        let Some(rules) = draft[list].as_array_mut() else {
            continue;
        };
        for at in 0..rules.len() {
            if !is_new(&rules[at]) {
                continue;
            }
            let added = rows(&latest[list]).iter().find(|other| {
                !is_new(other)
                    && words_of(other) == words_of(&rules[at])
                    && rules.iter().all(|rule| rule["id"] != other["id"])
            });
            if let Some(added) = added {
                rules[at]["id"] = added["id"].clone();
            }
        }
    }
}
fn is_new(rule: &Value) -> bool {
    rule["id"].as_str().is_none_or(|id| id.trim().is_empty())
}

/// What [`without_overtaken`] leaves, ready to be put on top of the latest answer.
pub(super) struct Mine {
    pub(super) base: Value,
    pub(super) draft: Value,
    pub(super) overtaken: Vec<Overtaken>,
    /// A removal or a move wasn't done and is the user's to repeat.
    pub(super) withheld: bool,
}

/// CDXC:CoordinatorControl 2027-01-02 WHY:
/// `base` and `draft`, ready to be put on top of `latest`, without what the user did to a rule or note that `latest` has changed or removed since. Put on top as everything else is, an edit took the place of what another device had written there a moment before, a removal took that away, and a move put the old words in the other list, all without a trace.
/// SEE-ALSO: apps/mobile/app/src/coordinators/rowChanges.ts (the same).
pub(super) fn without_overtaken(
    changes: &mut Vec<RowChange>,
    base: &Value,
    draft: &Value,
    latest: &Value,
) -> Mine {
    let mut mine = Mine {
        base: base.clone(),
        draft: draft.clone(),
        overtaken: Vec::new(),
        withheld: false,
    };
    changes.retain_mut(|change| {
        change.sent = None;
        let list = change.from.list;
        let at = match &change.to {
            None => None,
            Some(to) => match place_of(rows(&mine.draft[to.list]), &to.row) {
                None => return false,
                at => at,
            },
        };
        let before = rows(&base[list]);
        let Some(stood) = found_in(before, &change.from.row) else {
            // One that was added a moment ago and isn't there yet.
            return change.to.is_some();
        };
        let old = &before[stood];
        let there = rows(&latest[list]);
        let there = found_in(there, &change.from.row).map(|at| &there[at]);
        if let Some(there) = there
            && words_of(there) == words_of(&change.from.row)
            && as_it_was(
                old,
                there,
                change.to.as_ref().is_some_and(|to| to.list == list),
            )
        {
            if let (Some(to), Some(at)) = (&mut change.to, at)
                && to.list == list
                && to.row.is_object()
                && to.row["id"] != there["id"]
            {
                to.row["id"] = there["id"].clone();
                mine.draft[list][at] = to.row.clone();
            }
            change.from.row = there.clone();
            return true;
        }
        // As it was before, so that what is there now comes in its place.
        if let (Some(to), Some(at)) = (&change.to, at)
            && let Some(all) = mine.draft[to.list].as_array_mut()
        {
            all.remove(at);
        }
        let to = change.to.as_ref();
        let mut was = old.clone();
        if let Some(to) = to.filter(|to| to.row.is_object() && old.is_object()) {
            // A time set here still counts, for the rule as it is there or for the words once they
            // are added again.
            was["when"] = to.row["when"].clone();
        }
        if !mine.draft[list].is_array() {
            mine.draft[list] = json!([]);
        }
        if let Some(all) = mine.draft[list].as_array_mut() {
            let place = at
                .filter(|_| to.is_some_and(|to| to.list == list))
                .unwrap_or(stood)
                .min(all.len());
            all.insert(place, if there.is_some() { &was } else { old }.clone());
        }
        // Gone on both sides, or saved after all though no answer came.
        let saved = match to {
            None => there.is_none(),
            Some(to) => {
                let all = rows(&latest[to.list]);
                found_in(all, &to.row).is_some_and(|at| words_of(&all[at]) == words_of(&to.row))
                    && (to.list == list || there.is_none())
            }
        };
        if saved {
            return false;
        }
        match to
            .map(|to| words_of(&to.row))
            .filter(|words| *words != words_of(old))
        {
            Some(text) => mine.overtaken.push(Overtaken { list, was, text }),
            None => mine.withheld = true,
        }
        false
    });
    with_new_ids(&mut mine.base, latest);
    with_new_ids(&mut mine.draft, latest);
    mine
}

#[cfg(test)]
mod tests {
    use super::super::rebase;
    use super::*;

    fn rule(id: &str, text: &str) -> Value {
        json!({ "id": id, "when": "always", "text": text, "confirmed": true })
    }
    fn own(row: Value) -> Place {
        let list = if row.is_string() {
            "memory"
        } else {
            "standingRules"
        };
        Place { list, row }
    }
    fn shared(row: Value) -> Place {
        let list = if row.is_string() {
            "sharedMemory"
        } else {
            "sharedStandingRules"
        };
        Place { list, row }
    }
    fn draft(places: &[Option<&Place>]) -> Value {
        let of = |list: &str| -> Vec<Value> {
            let here = places.iter().flatten().filter(|place| place.list == list);
            here.map(|place| place.row.clone()).collect()
        };
        json!({
            "standingRules": of("standingRules"),
            "sharedStandingRules": of("sharedStandingRules"),
            "memory": of("memory"),
            "sharedMemory": of("sharedMemory"),
        })
    }
    /// What comes out when the user did `to` with `from` while another device put `there` in its
    /// place: whether that is all there is, and what is left.
    fn meet(
        from: &Place,
        to: Option<&Place>,
        there: Option<&Place>,
    ) -> (bool, Mine, Vec<RowChange>) {
        let beside = own(json!("Beside"));
        let latest = draft(&[there, Some(&beside)]);
        let mut changes = Vec::new();
        note(&mut changes, from.clone(), to.cloned());
        let mine = without_overtaken(
            &mut changes,
            &draft(&[Some(from), Some(&beside)]),
            &draft(&[to, Some(&beside)]),
            &latest,
        );
        let theirs = rebase(&mine.base, &mine.draft, &latest) == latest;
        (theirs, mine, changes)
    }

    #[test]
    fn what_is_there_stays_and_the_user_is_asked() {
        let old = rule("r1", "Ask first");
        let newer = rule("r1", "Never ask");
        let mut later = old.clone();
        later["when"] = json!("after-approval");
        let mut heard = old.clone();
        heard["confirmed"] = json!(false);
        for (name, from, to, there, typed) in [
            (
                "typed",
                own(old.clone()),
                Some(own(rule("r1", "Ask twice"))),
                Some(own(newer.clone())),
                Some("Ask twice"),
            ),
            (
                "typed, and removed there",
                own(old.clone()),
                Some(own(rule("r1", "Ask twice"))),
                None,
                Some("Ask twice"),
            ),
            (
                "removed",
                own(old.clone()),
                None,
                Some(own(newer.clone())),
                None,
            ),
            (
                "moved",
                own(old.clone()),
                Some(shared(rule("", "Ask first"))),
                Some(own(newer.clone())),
                None,
            ),
            (
                "moved, and removed there",
                own(old.clone()),
                Some(shared(rule("", "Ask first"))),
                None,
                None,
            ),
            (
                "typed and moved",
                own(old.clone()),
                Some(shared(rule("", "Ask twice"))),
                Some(own(newer.clone())),
                Some("Ask twice"),
            ),
            (
                "moved back",
                shared(old.clone()),
                Some(own(rule("", "Ask first"))),
                Some(shared(newer.clone())),
                None,
            ),
            (
                "removed, and its time changed there",
                own(old.clone()),
                None,
                Some(own(later.clone())),
                None,
            ),
            (
                "moved, and its time changed there",
                own(old.clone()),
                Some(shared(rule("", "Ask first"))),
                Some(own(later.clone())),
                None,
            ),
            (
                "moved, and kept there",
                own(heard.clone()),
                Some(shared(rule("", "Ask first"))),
                Some(own(old.clone())),
                None,
            ),
            (
                "typed and moved, and its time changed there",
                own(old.clone()),
                Some(shared(rule("", "Ask twice"))),
                Some(own(later.clone())),
                Some("Ask twice"),
            ),
            (
                "a note typed",
                own(json!("Mondays")),
                Some(own(json!("Tuesdays"))),
                Some(own(json!("Fridays"))),
                Some("Tuesdays"),
            ),
            (
                "a note moved",
                own(json!("Mondays")),
                Some(shared(json!("Mondays"))),
                Some(own(json!("Fridays"))),
                None,
            ),
            (
                "a note typed and moved",
                own(json!("Mondays")),
                Some(shared(json!("Tuesdays"))),
                Some(own(json!("Fridays"))),
                Some("Tuesdays"),
            ),
        ] {
            let (theirs, mine, changes) = meet(&from, to.as_ref(), there.as_ref());
            assert!(theirs && changes.is_empty(), "{name}");
            let asked: Vec<_> = mine
                .overtaken
                .iter()
                .map(|row| (row.list, row.text.as_str()))
                .collect();
            let wanted: Vec<_> = typed.iter().map(|text| (from.list, *text)).collect();
            assert_eq!(asked, wanted, "{name}");
            assert_eq!(mine.withheld, typed.is_none(), "{name}");
        }
    }

    #[test]
    fn gone_on_both_sides_or_saved_after_all_is_nobodys_question() {
        let old = own(rule("r1", "Ask first"));
        for (from, to, there) in [
            (old.clone(), None, None),
            (own(json!("Mondays")), None, Some(own(json!("Fridays")))),
            (
                old.clone(),
                Some(own(rule("r1", "Ask twice"))),
                Some(own(rule("r1", "Ask twice"))),
            ),
            (
                old.clone(),
                Some(shared(rule("", "Ask first"))),
                Some(shared(rule("p4", "Ask first"))),
            ),
            (
                own(json!("Mondays")),
                Some(shared(json!("Mondays"))),
                Some(shared(json!("Mondays"))),
            ),
        ] {
            let (theirs, mine, changes) = meet(&from, to.as_ref(), there.as_ref());
            assert!(theirs && changes.is_empty(), "{to:?}");
            assert!(mine.overtaken.is_empty() && !mine.withheld, "{to:?}");
        }
        // What nobody else touched is still to be saved.
        for to in [
            None,
            Some(own(rule("r1", "Ask twice"))),
            Some(shared(rule("", "Ask first"))),
        ] {
            let (theirs, mine, changes) = meet(&old, to.as_ref(), Some(&old));
            assert!(!theirs && changes.len() == 1, "{to:?}");
            assert!(mine.overtaken.is_empty() && !mine.withheld, "{to:?}");
        }
    }

    #[test]
    fn words_typed_here_and_a_time_set_there_go_together() {
        let old = own(rule("r1", "Ask first"));
        let typed = own(rule("r1", "Ask twice"));
        let mut later = old.clone();
        later.row["when"] = json!("after-approval");
        let latest = draft(&[Some(&later)]);
        let mut changes = Vec::new();
        note(&mut changes, old.clone(), Some(typed.clone()));
        let mine = without_overtaken(
            &mut changes,
            &draft(&[Some(&old)]),
            &draft(&[Some(&typed)]),
            &latest,
        );
        let mut both = later.clone();
        both.row["text"] = json!("Ask twice");
        assert_eq!(
            rebase(&mine.base, &mine.draft, &latest),
            draft(&[Some(&both)])
        );
        assert!(mine.overtaken.is_empty() && !mine.withheld);
        // Moved after that, it takes both along.
        let mut moved = shared(both.row.clone());
        moved.row["id"] = json!("");
        note(&mut changes, both, Some(moved.clone()));
        assert_eq!(changes.len(), 1);
        let there = draft(&[Some(&moved)]);
        let mine = without_overtaken(&mut changes, &latest, &there, &latest);
        assert_eq!(rebase(&mine.base, &mine.draft, &latest), there);
        assert!(!mine.withheld);
    }

    #[test]
    fn what_is_done_while_a_save_is_on_its_way_goes_from_what_was_sent() {
        // A new rule gets its id with the answer; what was done to it meanwhile is done to that one.
        let added = own(rule("", "Run the tests"));
        let sent = draft(&[Some(&added)]);
        let latest = draft(&[Some(&own(rule("r9", "Run the tests")))]);
        let mut later = added.clone();
        later.row["when"] = json!("before-done");
        let mut saved = later.clone();
        saved.row["id"] = json!("r9");
        for (to, wanted) in [
            (None, None),
            (Some(later), Some(saved)),
            (
                Some(own(rule("", "Run them all"))),
                Some(own(rule("r9", "Run them all"))),
            ),
            (
                Some(shared(rule("", "Run the tests"))),
                Some(shared(rule("", "Run the tests"))),
            ),
        ] {
            let mut changes = Vec::new();
            sending(&mut changes);
            note(&mut changes, added.clone(), to.clone());
            after_save(&mut changes);
            let mine = without_overtaken(&mut changes, &sent, &draft(&[to.as_ref()]), &latest);
            assert!(mine.overtaken.is_empty() && !mine.withheld, "{to:?}");
            let next = rebase(&mine.base, &mine.draft, &latest);
            assert_eq!(next, draft(&[wanted.as_ref()]));
        }

        let (a, b, c) = (own(json!("A")), own(json!("B")), shared(json!("B")));
        let mut changes = Vec::new();
        note(&mut changes, a.clone(), Some(b.clone()));
        sending(&mut changes);
        let mut done = changes.clone();
        after_save(&mut done);
        assert!(done.is_empty());
        note(&mut changes, b.clone(), Some(c.clone()));
        after_save(&mut changes);
        let left = |to: Option<Place>| RowChange {
            from: b.clone(),
            to,
            sent: None,
        };
        assert_eq!(changes, [left(Some(c.clone()))]);
        note(&mut changes, c, None);
        assert_eq!(changes, [left(None)]);
    }
}
