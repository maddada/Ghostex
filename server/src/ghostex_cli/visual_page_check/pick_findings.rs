//! Choices the reader cannot pick, or finds twice.

use super::*;

/// The questions that sit under mockups although none of the mockups got a Pick button, from the
/// kit's report (`window.__ghostexKit.untied`, visual_pages/kit.rs `autoTie`): the author ties them
/// before sending, since the reader would have to scroll down to the question to pick.
///
/// CDXC:SessionChat 2026-10-30 DECISION:
/// User: "PLEASE for inline htmls we must show the pick button on the top right so i can pick one easily instead of having to pick below". The kit ties untied variants itself where it can; when it cannot, `ghostex show` and `ghostex visual check` say so plainly, naming the question.
///
/// CDXC:SessionChat 2026-12-06 DECISION:
/// User picked "Built-in builder + stricter checker" (Q641) after a page asked A/B choices under one stacked picture: `ghostex visual check` now fails (no longer warns) on a question left without Pick buttons, including lettered choices under one combined picture (`combined` in the kit's report), and points at `ghostex visual build`, which writes option pages that always have them. Supersedes "a warning, never a refusal" above for the check.
pub(crate) fn pick_findings(report: &Value) -> Vec<String> {
    report
        .pointer("/kit/untied")
        .and_then(Value::as_array)
        .map(|questions| {
            questions
                .iter()
                .map(|question| {
                    let text = |key: &str| {
                        question
                            .get(key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                    };
                    let title = text("title");
                    let tag = text("tag");
                    let key = text("question").unwrap_or("a question");
                    let name = match (tag, title) {
                        (Some(tag), Some(title)) => format!("{tag} \"{title}\""),
                        (None, Some(title)) => format!("\"{title}\""),
                        (Some(tag), None) => tag.to_string(),
                        (None, None) => format!("\"{key}\""),
                    };
                    let asked = tag.unwrap_or(key);
                    if question.get("combined").and_then(Value::as_bool) == Some(true) {
                        return format!(
                            "{name} asks between lettered options under one combined picture, so the reader can't pick an option where it is drawn. Draw each option in its own card in a .gx-options row: <section data-question=\"{asked}\" data-choice=\"<the choice's value>\"> holding its heading and its own picture, a <span class=\"gx-ribbon\">Recommended</span> on the recommended one, and the <gx-question> right below the row. `ghostex visual build` writes this for you from a short spec."
                        );
                    }
                    format!(
                        "{name} sits under mockups but none of them got a Pick button, so the reader has to scroll down to the question to choose. Put data-question=\"{asked}\" and data-choice=\"<the choice's letter or label>\" on each variant's section (the element holding its heading and mockup), or start each variant's heading with its choice's letter (\"A. Tabs\") or exactly its label. If those pictures only show context (such as finished work or a before-and-after pair) and are not designs to choose between, put data-gx-no-pick on each figure or on the element around them — never tie one picture to a single choice, and never use data-gx-no-pick on options the reader chooses between."
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The questions that list again, as their choices, the items the page shows above them, from the
/// kit's report (`window.__ghostexKit.repeated`, visual_pages/kit.rs `repeatedLists`): the reader
/// would read a row, scroll down to find it in the question, pick, and scroll back. `ghostex visual
/// check` fails on them; `ghostex show` warns.
///
/// CDXC:SessionChat 2026-11-20 DECISION:
/// User: "I want ALWAYS to add the pick buttons there on the same row instead of having to scroll down to pick from there, that makes no sense at all." So the check refuses a page whose question repeats its rows, and says how to put the picks on them (`data-pick`, `<gx-pick>`; the kit's `bindRows`).
pub(crate) fn repeated_findings(report: &Value) -> Vec<String> {
    report
        .pointer("/kit/repeated")
        .and_then(Value::as_array)
        .map(|questions| {
            questions
                .iter()
                .map(|question| {
                    let text = |key: &str| {
                        question
                            .get(key)
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|text| !text.is_empty())
                    };
                    let tag = text("tag");
                    let asked = tag.or(text("question")).unwrap_or("Q1");
                    let name = match (tag, text("title")) {
                        (Some(tag), Some(title)) => format!("{tag} \"{title}\""),
                        (_, Some(title)) => format!("\"{title}\""),
                        (Some(tag), None) => tag.to_string(),
                        (None, None) => "A question".to_string(),
                    };
                    let items: Vec<&str> = question
                        .get("items")
                        .and_then(Value::as_array)
                        .map(|items| items.iter().filter_map(Value::as_str).collect())
                        .unwrap_or_default();
                    let first = items.first().copied().unwrap_or("FB-1");
                    format!(
                        "{name} repeats {} items listed above it ({}), so the reader scrolls between a row and its pick. Put the picks on the rows: data-question=\"{asked}\" on the list and data-pick=\"{first}\" on each row (or write each item as <gx-pick value=\"{first}\"> with Markdown inside), and drop the question's <gx-choice> lines: the kit makes them from the rows.",
                        items.len(),
                        items.join(", ")
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The questions and option cards a reader could not pick from, from the kit's report
/// (`window.__ghostexKit`, visual_pages/kit.rs `addCardChoices`, `bindOptions`, `looseCards`): a
/// question with no `<gx-choice>` (`made` when the kit made its choices from the cards tied to it,
/// `empty` when it was left with only "Other"), a tied card whose question or choice does not exist
/// (`orphans`), and an option card with no Pick button (`loose`). Each line says the markup that
/// fixes it. `ghostex visual check` fails on them; `ghostex show` warns.
///
/// CDXC:SessionChat 2026-11-26 DECISION:
/// User, on a page whose two option cards sat above a question that listed no choice, so the cards had no Pick button and the question offered only "Other / none of these" (and `ghostex visual check` had passed it): "You sent me this question with 2 choices but without the ability to pick :( please fix this so it never happens again". The kit now makes such a question's choices from its cards, and the check refuses the page anyway, since older Ghostex versions make no choices from cards and only the written `<gx-choice>` lines are the documented way.
pub(crate) fn card_findings(report: &Value) -> Vec<String> {
    let list = |key: &str| {
        report
            .pointer(&format!("/kit/{key}"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let text = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_string)
    };
    let name = |item: &Value| match (text(item, "tag"), text(item, "title")) {
        (Some(tag), Some(title)) => format!("{tag} \"{title}\""),
        (None, Some(title)) => format!("\"{title}\""),
        (Some(tag), None) => tag,
        (None, None) => format!(
            "\"{}\"",
            text(item, "question").unwrap_or_else(|| "a question".to_string())
        ),
    };
    let mut findings = Vec::new();
    for question in list("made") {
        let choices: Vec<String> = question
            .get("choices")
            .and_then(Value::as_array)
            .map(|choices| {
                choices
                    .iter()
                    .map(|choice| {
                        let value = text(choice, "value").unwrap_or_default();
                        let label = text(choice, "label").unwrap_or_else(|| value.clone());
                        let recommended = if choice
                            .get("recommended")
                            .and_then(Value::as_bool)
                            .unwrap_or(false)
                        {
                            " recommended"
                        } else {
                            ""
                        };
                        format!(
                            "<gx-choice value=\"{}\"{recommended}>{}<small>its trade-off in one line</small></gx-choice>",
                            attr(&value),
                            html(&label)
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        findings.push(format!(
            "{} lists no <gx-choice>, so older Ghostex versions show its {} cards with no Pick button and the question with no choices. Write one <gx-choice> per card inside the <gx-question>, in the cards' order, its value exactly the card's data-choice: {}",
            name(&question),
            choices.len(),
            choices.join(" ")
        ));
    }
    for question in list("empty") {
        let asked = text(&question, "tag")
            .or_else(|| text(&question, "question"))
            .unwrap_or_else(|| "Q1".to_string());
        findings.push(format!(
            "{} has no choices of its own, so the reader sees no options to pick. Write one <gx-choice value=\"…\">Label<small>one line</small></gx-choice> per option inside the <gx-question>; for option cards above it, also put data-question=\"{asked}\" and data-choice=\"<that choice's value>\" on each card (the element holding its heading). If it asks for words, not a pick, give it type=\"text\".",
            name(&question)
        ));
    }
    for card in list("orphans") {
        let asked = text(&card, "question").unwrap_or_default();
        let wanted = text(&card, "choice").unwrap_or_default();
        let label = text(&card, "label").unwrap_or_else(|| wanted.clone());
        let found = card.get("found").and_then(Value::as_bool).unwrap_or(false);
        if found {
            let choices: Vec<String> = card
                .get("choices")
                .and_then(Value::as_array)
                .map(|choices| {
                    choices
                        .iter()
                        .filter_map(Value::as_str)
                        .map(|value| format!("\"{value}\""))
                        .collect()
                })
                .unwrap_or_default();
            findings.push(format!(
                "The card \"{label}\" has data-choice=\"{wanted}\", but {} has no such choice (its choices: {}), so the card got no Pick button. Set data-choice to one of those values, or add <gx-choice value=\"{}\">{}</gx-choice> to the question.",
                name(&card),
                if choices.is_empty() { "none".to_string() } else { choices.join(", ") },
                attr(&wanted),
                html(&label)
            ));
        } else {
            findings.push(format!(
                "The card \"{label}\" has data-question=\"{asked}\", but no <gx-question> has that tag, name or title, so the card got no Pick button. Set data-question to the tag of the question it answers (for example data-question=\"Q1\" for <gx-question tag=\"Q1\">), or write that question under the cards."
            ));
        }
    }
    for item in list("badTies") {
        let verdict = item
            .get("verdict")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if verdict {
            findings.push(format!(
                "{} is a yes/change question, not designs to choose between, so its pictures must not carry data-question / data-choice (or \"pick\" in a spec). Leave them as plain sections or figures.",
                name(&item)
            ));
        } else {
            findings.push(format!(
                "{} has pictures tied to only one choice, which shows a stray Pick button on older Ghostex versions. Tie every competing option to its choice, or remove data-question / data-choice (and \"pick\") if the pictures are only context.",
                name(&item)
            ));
        }
    }
    for card in list("loose") {
        let label = text(&card, "label").unwrap_or_else(|| "an option card".to_string());
        let ribbon = card.get("ribbon").and_then(Value::as_bool).unwrap_or(false);
        findings.push(format!(
            "The option card \"{label}\"{} looks pickable but has no Pick button, because no question is tied to it. Put data-question=\"<the question's tag>\" and data-choice=\"<its choice's value>\" on the card and list that <gx-choice> in the question under it; if the cards are not options to pick from, use a .gx-grid of .gx-card instead of .gx-options{}.",
            if ribbon { " (marked Recommended)" } else { "" },
            if ribbon { " and drop the .gx-ribbon" } else { "" }
        ));
    }
    findings
}

/// `text` safe inside a double-quoted HTML attribute.
fn attr(text: &str) -> String {
    html(text).replace('"', "&quot;")
}

/// `text` safe as HTML text.
pub(super) fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
