//! What a settings sync changed, in the app's language. gxserver sends each change as one finished
//! English sentence with names and values in it (packages/gx-core/src/settings_sync/), so the
//! sentence is found by its shape (packages/i18n/src/sent.rs) and what stands in it is said here.
use ghostex_i18n::{tr, tr_args, tr_sent, tr_sent_with};

/// "Theme is on from Studio, replacing off from Laptop."
pub(super) fn change_words(text: &str) -> String {
    tr_sent_with(text, |place, words| match place {
        "what" => subject(words),
        "value" | "old" => value(words),
        _ => words.to_owned(),
    })
}

/// What was changed: "The skill notes", "The colour of Space “Work”", or a setting's title.
fn subject(words: &str) -> String {
    // Looked for here and not in `tr_sent`, where they would fit too many other messages.
    let named = |start: &str| {
        let (found, name) = words.split_at_checked(start.len())?;
        found.eq_ignore_ascii_case(start).then_some(name)
    };
    if let Some(name) = named("the account ") {
        return tr_args("The account {name}", &[("name", name)]);
    }
    if let Some(name) = named("the agent ") {
        return tr_args("The agent {name}", &[("name", name)]);
    }
    if let Some(name) = named("the skill ") {
        return tr_args("The skill {name}", &[("name", name)]);
    }
    if let Some(name) = named("your boost ") {
        return tr_args("Your Boost {name}", &[("name", name)]);
    }
    if let Some(name) = named("the prompt of the boost ") {
        return tr_args("The prompt of the Boost {name}", &[("name", name)]);
    }
    let said = tr_sent_with(words, |place, words| match place {
        "part" => value(words),
        _ => words.to_owned(),
    });
    if said == words {
        return tr(words).to_owned();
    }
    said
}

/// A value in Ghostex's own words. A name, a number or a “text” stays as it is.
fn value(words: &str) -> String {
    match words {
        "on" => tr("on"),
        "off" => tr("off"),
        "none" => tr("none"),
        "the default" => tr("the default"),
        "a different set" => tr("a different set"),
        "deleted" => tr("deleted"),
        "kept" => tr("kept"),
        "hidden" => tr("hidden"),
        "shown" => tr("shown"),
        "muted" => tr("muted"),
        "not muted" => tr("not muted"),
        "a logo" => tr("a logo"),
        "no logo" => tr("no logo"),
        "its color only" => tr("its color only"),
        "its uploaded logo" => tr("its uploaded logo"),
        "its first project's icon" => tr("its first project's icon"),
        "its own icon" => tr("its own icon"),
        "colour" => tr("colour"),
        "icon" => tr("icon"),
        _ => return tr_sent(words),
    }
    .to_owned()
}

/// Projects one sync moved: "a, b and 3 more to Product; c out of Research to Work".
pub(super) fn moves_words(text: &str) -> String {
    if let Some((file, moved)) = text
        .split_once("'s sync moved them (from backups/")
        .and_then(|(_, rest)| rest.split_once("): "))
    {
        return tr_args(
            "Put back where they were before Ghostex 11.0.0's sync moved them (from backups/{file}): {moved}",
            &[("file", file), ("moved", &each_move(moved))],
        );
    }
    each_move(text)
}

fn each_move(text: &str) -> String {
    let moves: Vec<String> = text.split("; ").map(one_move).collect();
    moves.join("; ")
}

fn one_move(text: &str) -> String {
    if let Some((projects, places)) = text.rsplit_once(" out of ") {
        let projects = project_names(projects);
        return match places.rsplit_once(" to ") {
            Some((from, to)) => tr_args(
                "{projects} out of {from} to {to}",
                &[("projects", &projects), ("from", from), ("to", to)],
            ),
            None => tr_args(
                "{projects} out of {from}",
                &[("projects", &projects), ("from", places)],
            ),
        };
    }
    match text.rsplit_once(" to ") {
        Some((projects, to)) => tr_args(
            "{projects} to {to}",
            &[("projects", &project_names(projects)), ("to", to)],
        ),
        None => text.to_owned(),
    }
}

/// "a, b and c", "a, b, c and 3 more".
fn project_names(names: &str) -> String {
    let Some((first, last)) = names.rsplit_once(" and ") else {
        return names.to_owned();
    };
    match last.strip_suffix(" more") {
        Some(count) if count.parse::<u32>().is_ok() => tr_args(
            "{names} and {count} more",
            &[("names", first), ("count", count)],
        ),
        _ => tr_args("{names} and {last}", &[("names", first), ("last", last)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_reads_the_same_in_english() {
        for text in [
            "Theme is “Dark” from Studio, replacing the default from Laptop.",
            "The skill notes is the edit from Studio, replacing the edit from Laptop.",
            "Space “Work” is hidden, as on Studio; Laptop had it shown.",
        ] {
            assert_eq!(change_words(text), text);
        }
    }

    #[test]
    fn moved_projects_read_the_same_in_english() {
        for text in [
            "product-x, ai and 3 more to Product; trading out of Research",
            "a and b out of Research to Work",
            "Put back where they were before Ghostex 11.0.0's sync moved them (from backups/s.json): a to Work",
        ] {
            assert_eq!(moves_words(text), text);
        }
    }
}
