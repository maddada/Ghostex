use super::*;

fn stopped(turn: bool, commands: &[(&str, bool)]) -> Stopped {
    let job = |(command, by_itself): &(&str, bool)| Job {
        id: command.to_string(),
        title: "a title".to_string(),
        command: Some(command.to_string()),
        said: Some("listening on 5173".to_string()),
        by_itself: *by_itself,
    };
    Stopped {
        turn,
        jobs: commands.iter().map(job).collect(),
    }
}

fn news<'a>(stopped: &'a Stopped, branch: &'a str, left: Vec<String>) -> News<'a> {
    News {
        from: "Laptop",
        to: "Studio PC",
        works_in: "/new/shop-door",
        folders: vec![Folder {
            there: "/old/shop-door",
            here: "/new/shop-door",
            branch,
            branch_there: "fix/door",
            instead: "",
        }],
        left,
        stopped,
    }
}

#[test]
fn a_worker_in_a_turn_is_told_where_it_is_and_what_ended() {
    let stopped = stopped(
        true,
        &[("npm run dev", false), ("cargo test -p shop", true)],
    );
    assert_eq!(stopped.ends(), ["npm run dev", "cargo test -p shop"]);
    let left = vec![".env (private)".to_string()];
    let told = news(&stopped, "fix/door", left).message().expect("told");
    for part in [
        "from Laptop to Studio PC",
        "/old/shop-door is /new/shop-door here (branch fix/door)",
        "look first",
        "`npm run dev` (it still ran). Its last words: listening on 5173",
        "`cargo test -p shop` (it was over by itself just before)",
        ".env (private)",
    ] {
        assert!(told.contains(part), "{part} is missing in: {told}");
    }
}

#[test]
fn a_worker_with_nothing_to_do_is_not_started() {
    let idle = Stopped::default();
    let news = news(&idle, "fix/door-from-laptop", Vec::new());
    assert_eq!(news.message(), None);
    // It reads this with its next message.
    assert!(news.place().contains("fix/door is here already"));
    let mut news = news;
    news.folders[0].instead = "shop-door was changed here since";
    let told = news.place();
    assert!(
        told.contains("a new folder: shop-door was changed here since)"),
        "{told}"
    );
    assert!(!news.place().contains("didn't come along"));
    // One that waited for its command only is started: no notice of it would come any more.
    assert!(stopped(false, &[("npm run dev", false)]).goes_on());
}

#[test]
fn long_words_are_cut_at_a_letter() {
    assert_eq!(short("a  b\n c", 10), "a b c");
    assert_eq!(short("äöüäöü", 3), "äöü…");
}

#[test]
fn the_coordinator_reads_who_follows_and_later_who_came() {
    let worker = |title: &str, state: &str, about: &str| Follower {
        title: title.into(),
        state: state.into(),
        about: about.into(),
        ..Follower::default()
    };
    let on_the_way = Crew::new("S1a", "Laptop", vec![worker("Paint", "", "")]);
    let line = on_the_way.line().expect("says so");
    assert!(
        line.contains("“Paint”") && line.contains("Start no others"),
        "{line}"
    );
    assert_eq!(Crew::new("S1a", "Laptop", Vec::new()).line(), None);
    let done = Crew::new(
        "S1a",
        "Laptop",
        vec![
            worker("Paint", "came", "S2b:P1:G7"),
            worker("Glue", "stayed", "a rebase is open"),
        ],
    );
    let result = done.result();
    assert!(result.contains("“Paint” (S2b:P1:G7)"), "{result}");
    assert!(result.contains("Stayed on Laptop"), "{result}");
    assert!(result.contains("“Glue” (a rebase is open)"), "{result}");
}
