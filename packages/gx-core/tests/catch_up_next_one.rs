//! Which item Catch up goes on to. The user, 2026-12-31: "ALWAYS take me to the next one after it in
//! the sidebar order and we don't go back to the start". The phone's twin of this test is
//! src/inbox/nextOne.test.ts in its own repository.

use ghostex_gx_core::{InboxList, InboxMark, InboxProject, InboxRun, InboxStepId, MachineId};
use serde_json::json;

const LIST: [&str; 7] = [
    "cakes a", "cakes b", "cakes c", "bikes d", "bikes e", "books ?s", "cakes ?t",
];

/// `rows` in the list's order: "cakes a", "cakes ?s" for a suggestion.
fn inbox(rows: &[&str]) -> InboxList {
    let project = |name: &str| {
        let own = |suggests: bool| {
            (rows.iter().enumerate())
                .filter_map(|(at, row)| {
                    let (project, id) = row.split_once(' ')?;
                    let kind = if suggests { "suggestion" } else { "todo" };
                    (project == name && id.starts_with('?') == suggests).then(|| {
                        let id = id.trim_start_matches('?');
                        json!({ "id": id, "title": id, "sessionId": "chat", "kind": kind, "at": 100 - at })
                    })
                })
                .collect::<Vec<_>>()
        };
        InboxProject {
            machine: MachineId::Local,
            computer: None,
            project_id: name.to_string(),
            name: name.to_string(),
            muted: false,
            muted_by_space: false,
            left_out: false,
            unread: 0,
            pings: own(false),
            review: Vec::new(),
            finished: Vec::new(),
            suggestions: own(true),
            snoozed: Vec::new(),
            marks_pings_read: true,
        }
    };
    InboxList {
        projects: ["cakes", "bikes", "books"].map(project).into(),
        loaded: true,
        ..InboxList::default()
    }
}

fn without(gone: &str) -> InboxList {
    let rows: Vec<&str> = LIST.into_iter().filter(|row| *row != gone).collect();
    inbox(&rows)
}

fn on(run: &InboxRun) -> String {
    run.step().map_or("end".to_string(), |step| {
        step.entry.row["title"].as_str().unwrap().to_string()
    })
}

/// A run over the whole list with the row `title` picked in it.
fn picked(title: &str) -> InboxRun {
    let mut run = InboxRun::new(&inbox(&LIST));
    let key = (run.sections().iter())
        .flat_map(|section| &section.entries)
        .find(|entry| entry.row["title"] == title)
        .map(|entry| entry.key.clone());
    run.open(InboxStepId(key.unwrap()));
    run
}

fn answer(run: &mut InboxRun) -> String {
    run.take(InboxMark::Answered, "Sent", Some("sent".to_string()));
    on(run)
}

fn skip(run: &mut InboxRun) -> String {
    run.take(InboxMark::Later, "Skipped", None);
    on(run)
}

#[test]
fn from_a_picked_row_it_goes_down_the_list_and_ends_there() {
    let mut run = picked("b");
    let went = [answer, skip, answer, skip, answer, skip].map(|press| press(&mut run));
    assert_eq!(went, ["c", "d", "e", "s", "t", "end"]);
    assert_eq!(run.left(), 1, "the one above waits, and the end says so");
}

#[test]
fn what_comes_in_moves_nothing_and_comes_after_the_last_one() {
    let mut run = picked("e");
    let mut rows = vec!["cakes new"];
    rows.extend(LIST);
    run.sync(&inbox(&rows));
    assert_eq!(on(&run), "e");
    let went = [answer; 4].map(|press| press(&mut run));
    assert_eq!(went, ["s", "t", "new", "end"]);
}

#[test]
fn one_that_was_gone_for_a_moment_is_back_in_its_place() {
    let mut run = picked("a");
    run.sync(&without("cakes b"));
    run.sync(&inbox(&LIST));
    assert_eq!([answer(&mut run), answer(&mut run)], ["b", "c"]);
}

#[test]
fn one_that_came_in_and_was_gone_before_it_was_shown_is_still_new() {
    let mut run = picked("t");
    let more: Vec<&str> = ["cakes new"].into_iter().chain(LIST).collect();
    run.sync(&inbox(&more));
    run.sync(&inbox(&LIST));
    run.sync(&inbox(&more));
    assert_eq!([answer(&mut run), answer(&mut run)], ["new", "end"]);
}

#[test]
fn leaving_out_the_project_of_a_suggestion_goes_on_below_it() {
    let mut run = picked("s");
    let skip_project = |run: &mut InboxRun| {
        let project = run.can_skip().unwrap().key.clone();
        run.skip(&project);
        on(run)
    };
    assert_eq!(skip_project(&mut run), "t");
    assert_eq!(skip_project(&mut run), "end");
}

#[test]
fn undo_is_back_on_its_item_or_stays_when_that_is_gone() {
    let mut run = picked("c");
    answer(&mut run);
    run.undo();
    assert_eq!(on(&run), "c");
    run.sync(&inbox(&LIST));
    assert_eq!(skip(&mut run), "d");
    run.sync(&without("cakes c"));
    run.undo();
    assert_eq!(on(&run), "d");
}

#[test]
fn it_goes_past_a_folded_section_and_the_end_says_so() {
    let mut run = picked("b");
    let bikes = run.projects()[1].key.clone();
    run.toggle_fold(&bikes);
    assert_eq!([answer(&mut run), answer(&mut run)], ["c", "s"]);
    // The section of what is on screen folds under it: it stays, and the next one is below.
    run.toggle_fold("suggestions");
    assert_eq!(on(&run), "s");
    let mut rows = vec!["bikes new"];
    rows.extend(LIST.iter().filter(|row| !row.ends_with(['b', 'c'])));
    run.sync(&inbox(&rows));
    assert_eq!(answer(&mut run), "end");
    assert_eq!(
        run.end_words().2,
        "5 more wait, 4 of them in folded sections"
    );
    run.go_on();
    assert_eq!([on(&run), answer(&mut run)], ["a", "end"]);
    assert!(run.waits_folded());
    run.go_on();
    assert_eq!(on(&run), "new");
}
