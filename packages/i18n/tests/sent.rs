//! Sentences gxserver sends finished, read in German with the real language file.

use ghostex_i18n::{install_table, set_language, string_key, tr_sent, Language};
use std::collections::BTreeMap;

fn german() -> BTreeMap<String, String> {
    let words: BTreeMap<String, String> =
        serde_json::from_str(include_str!("../locales/de.json")).expect("the German words");
    let table: BTreeMap<String, &String> = words
        .iter()
        .map(|(english, own)| (string_key(english), own))
        .collect();
    let table = serde_json::to_string(&table).expect("the table");
    install_table(Language::German, "test", &table).expect("the German table");
    set_language(Language::German);
    words
}

#[test]
fn a_sentence_with_names_in_it_is_said_in_german() {
    let words = german();
    // Sentence as sent, its entry in the word list, what stands in it.
    for (sent, english, filled) in [
        (
            "Its updater stops running Codex sessions, so it waits until they're idle.",
            "Its updater stops running {name} sessions, so it waits until they're idle.",
            vec![("{name}", "Codex")],
        ),
        (
            "Update asks for your password, then pacman installs codex 1.2.0 from the extra repository.",
            "Update asks for your password, then {manager} installs {package} from the {repository} repository.",
            vec![("{manager}", "pacman"), ("{package}", "codex 1.2.0"), ("{repository}", "extra")],
        ),
        (
            "mise holds back 2.1.301 until 2027-01-03 because of your mise minimum_release_age setting (7d). Update again after that; Ghostex does not change this setting.",
            "mise holds back {release} until {date} because of your mise minimum_release_age setting ({age}). Update again after that; Ghostex does not change this setting.",
            vec![("{release}", "2.1.301"), ("{date}", "2027-01-03"), ("{age}", "7d")],
        ),
        (
            "Theme is on from Studio, replacing off from Laptop.",
            "{what} is {value} from {computer}, replacing {old} from {other}.",
            vec![
                ("{what}", "Theme"),
                ("{value}", "on"),
                ("{computer}", "Studio"),
                ("{old}", "off"),
                ("{other}", "Laptop"),
            ],
        ),
        (
            "Studio now manages Laptop",
            "{name} now manages {computer}",
            vec![("{name}", "Studio"), ("{computer}", "Laptop")],
        ),
    ] {
        let mut expected = words[english].clone();
        for (place, value) in filled {
            expected = expected.replace(place, value);
        }
        assert_eq!(tr_sent(sent), expected, "{sent}");
        assert_ne!(tr_sent(sent), sent);
    }
    // A message that is on no list, as an error can be, shows as it came.
    assert_eq!(
        tr_sent("fatal: not a git repository"),
        "fatal: not a git repository"
    );
}

#[test]
fn a_reason_with_a_second_sentence_behind_it_is_said_whole() {
    let words = german();
    let first = "A session on this account reported that its one-year sign-in no longer works. Approve it again on {computer}.";
    let second = "Ghostex found no copy of this login on this computer to restore.";
    let sent = format!("{} {second}", first.replace("{computer}", "Studio"));
    let said = format!(
        "{} {}",
        words[first].replace("{computer}", "Studio"),
        words[second]
    );
    assert_eq!(tr_sent(&sent), said);
    assert_eq!(tr_sent(second), words[second]);
}

#[test]
fn a_sentence_inside_another_one_is_said_in_german_too() {
    let words = german();
    let expected = words["{sentence} (heard from {name})"]
        .replace(
            "{sentence}",
            &words["{phone} can use this computer, too"].replace("{phone}", "Pixel"),
        )
        .replace("{name}", "Studio");
    assert_eq!(
        tr_sent("Pixel can use this computer, too (heard from Studio)"),
        expected
    );
}

#[test]
fn a_rule_someone_wrote_stays_as_it_is_when_it_ends_like_another_sentence() {
    let words = german();
    assert_eq!(
        tr_sent("Rule added: Work items turned off"),
        words["Rule added: {text}"].replace("{text}", "Work items turned off")
    );
    assert_eq!(
        tr_sent("Work items turned off"),
        words["{sentence} turned off"].replace("{sentence}", &words["Work items"])
    );
}

#[test]
fn a_sentence_before_fixed_words_keeps_its_own_when_it_also_looks_like_another() {
    let words = german();
    let asked = "It asked to run Bash: echo ok";
    assert_eq!(
        tr_sent(&format!(
            "{asked} Autopilot already did this 12 times in the last hour."
        )),
        words["{sentence} Autopilot already did this {count} times in the last hour."]
            .replace("{sentence}", &tr_sent(asked))
            .replace("{count}", "12")
    );
}
