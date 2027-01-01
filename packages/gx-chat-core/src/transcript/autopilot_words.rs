//! What a row of the Autopilot card says (transcript/autopilot_runs.rs), each thing once: a short
//! title with what Autopilot did, then only what the title leaves out.
//!
//! CDXC:Autopilot 2026-12-26 WHY: The words are worked out here, from the title, asked, answer and why gxserver has always sent, and not in gxserver: the log keeps 30 days of lines written the old way, and a computer on an older gxserver sends the same four texts.

use crate::extras::autopilot_card::AutopilotAction;

/// The longest answer or command a one-line title shows on a wide chat.
const TITLE_CHARS: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It told the agent to carry on.
    CarryOn,
    Answered,
    Approved,
    Declined,
    /// It left it for the user.
    Left,
    Failed,
    Other,
}

/// What [`Words::detail`] holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Detail {
    Command,
    Message,
    Answer,
}

/// One action in words. `title` follows "Autopilot": "sent \"carry on\"".
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub kind: Kind,
    pub title: String,
    /// The whole command, message or answer, when the title leaves it out or may cut it.
    pub detail: Option<(Detail, String)>,
    pub why: String,
    /// What went wrong, for an action that failed.
    pub error: String,
}

fn squeeze(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        format!("{}{}", first.to_lowercase(), chars.as_str())
    })
}

/// What a card asked for, whole, out of what Autopilot saw.
fn request(asked: &str) -> Option<String> {
    if asked == "It asked to trust its project folder." {
        return Some("trusting its project folder".to_string());
    }
    if asked.starts_with("It asked to run ExitPlanMode:")
        || asked.starts_with("It asked to leave plan mode")
    {
        return Some("its plan".to_string());
    }
    let text = if let Some(rest) = asked.strip_prefix("It asked to run ") {
        // A command of several steps starts on a line of its own.
        rest.split_once(':').map_or(rest, |(_, command)| command)
    } else {
        [
            "It asked on screen to run: ",
            "A Connectors call waits for approval: ",
            "A Ghostex command waits for approval: ",
            "Claude's safety check called this removal dangerous: ",
            "It is a GitHub command, which the supervisor checks first: ",
            "It is a delete command in a chat on Skip permissions, which the supervisor checks first: ",
        ]
        .iter()
        .find_map(|start| asked.strip_prefix(start))?
    };
    // "Allow this agent to run SLACK_SEND_MESSAGE through Composio? { … }"
    let text = text
        .strip_prefix("Allow this agent to run ")
        .map_or(text, |rest| {
            rest.split_once(" through ").map_or(rest, |(tool, _)| tool)
        });
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// What the command does, when gxserver named it ("Approved: delete a folder outside the project").
fn plain(title: &str) -> Option<&str> {
    ["Approved: ", "Declined: ", "Held: ", "Left for you: "]
        .iter()
        .find_map(|start| title.strip_prefix(start))
}

fn cut(text: &str) -> String {
    if text.chars().count() <= 72 {
        text.to_string()
    } else {
        format!("{}…", text.chars().take(72).collect::<String>().trim_end())
    }
}

/// The reason in "Declined it: <reason>. Told it to …" and "Declined it and told the agent to carry
/// on without it.".
fn decline_reason(answer: &str) -> String {
    answer
        .strip_prefix("Declined it: ")
        .or_else(|| answer.strip_prefix("Kept it in plan mode: "))
        .map(sentence)
        .unwrap_or_default()
}

/// `text` as a sentence of its own.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        format!("{}{}", first.to_uppercase(), chars.as_str())
    })
}

fn long(kind: Detail, text: &str) -> Option<(Detail, String)> {
    (text.chars().count() > TITLE_CHARS).then(|| (kind, text.to_string()))
}

pub fn words(action: &AutopilotAction) -> Words {
    let (asked, answer) = (action.asked.trim(), action.answer.trim());
    let request = request(asked);
    let plain = plain(&action.title);
    let subject = match plain {
        Some(plain) => Some(plain.to_string()),
        None => request.as_deref().map(|text| cut(&squeeze(text))),
    };
    // In plain words the title never shows the command itself.
    let detail = request.as_deref().and_then(|text| {
        if plain.is_some() {
            Some((Detail::Command, text.to_string()))
        } else {
            long(Detail::Command, &squeeze(text))
        }
    });
    let did = |did: &str, subject: &str| match plain {
        Some(_) => format!("{did}: {subject}"),
        None => format!("{did} {subject}"),
    };
    let new = |kind, title: String, detail, why: &str| Words {
        kind,
        title,
        detail,
        why: why.trim().to_string(),
        error: String::new(),
    };

    if let Some(error) = answer
        .strip_prefix("Tried, but it failed: ")
        .or_else(|| answer.strip_prefix("Tried to decline it, but it failed: "))
    {
        let title = match &subject {
            Some(subject) => format!("couldn't answer {subject}"),
            None if asked.contains(" questions ") => "couldn't answer the questions".to_string(),
            None if asked.contains("question") => "couldn't answer a question".to_string(),
            None => "couldn't get it going again".to_string(),
        };
        // "Why" says why it tried; a command is the title's.
        let why = if request.is_some() { "" } else { asked };
        let mut words = new(Kind::Failed, title, detail, why);
        // An error that lists the open questions and has none to list.
        words.error = sentence(error.trim_end_matches(" Open questions: ."));
        return words;
    }
    if answer.contains("sent \"carry on\"") || answer.starts_with("Sent \"carry on\"") {
        let title = lower_first(answer.trim_end_matches('.'));
        return new(Kind::CarryOn, title, None, asked);
    }
    if let Some(message) = answer.strip_prefix("Told it: ") {
        let message = message.trim_matches('"');
        return new(
            Kind::CarryOn,
            "sent a message".to_string(),
            Some((Detail::Message, message.to_string())),
            &action.why,
        );
    }
    if let Some(picked) = [
        "Answered with its recommended choice: ",
        "Answered with the recommended choices: ",
        "Answered its questions: ",
        "Answered: ",
    ]
    .iter()
    .find_map(|start| answer.strip_prefix(start))
    {
        let picked = squeeze(&picked.trim_end_matches('.').replace(" (Recommended)", ""));
        let why = if action.why.is_empty() && asked != "The supervisor looked at it." {
            asked
        } else {
            &action.why
        };
        let detail = long(Detail::Answer, &picked);
        let title = match &detail {
            None => format!("answered: {picked}"),
            Some(_) if asked.contains(" questions ") => "answered the questions".to_string(),
            Some(_) => "answered a question".to_string(),
        };
        return new(Kind::Answered, title, detail, why);
    }
    if let Some(subject) = &subject {
        // The supervisor's checks name the command in both texts.
        if answer.starts_with("The supervisor checked ") {
            return new(
                Kind::Approved,
                did("approved", subject),
                detail,
                "Its supervisor checked it first.",
            );
        }
        if answer.starts_with("The supervisor declined ") {
            let said = answer
                .rsplit_once(": \"")
                .map(|(_, said)| sentence(said.trim_end_matches('"')))
                .unwrap_or_default();
            return new(Kind::Declined, did("declined", subject), detail, &said);
        }
        if answer.starts_with("Approved") {
            let why = match answer.split_once(", because ") {
                Some((_, because)) if action.why.is_empty() => sentence(because),
                _ => action.why.clone(),
            };
            return new(Kind::Approved, did("approved", subject), detail, &why);
        }
        if answer.starts_with("Declined") || answer.starts_with("Kept it in plan mode") {
            let reason = decline_reason(answer);
            let why = if reason.is_empty() {
                action.why.clone()
            } else {
                // The log's why is the rule for approving, which is not why it declined.
                reason
            };
            let title = if answer.starts_with("Kept") {
                "kept it in plan mode".to_string()
            } else {
                did("declined", subject)
            };
            return new(Kind::Declined, title, detail, &why);
        }
        if answer.starts_with("Left it for you") {
            return new(
                Kind::Left,
                match plain {
                    Some(plain) => format!("left for you: {plain}"),
                    None => format!("left {subject} for you"),
                },
                detail,
                &action.why,
            );
        }
    }
    if answer.starts_with("Left it for you") {
        let why = if action.why.is_empty() {
            asked
        } else {
            &action.why
        };
        return new(Kind::Left, "left it for you".to_string(), None, why);
    }
    // "Moved it to Work and sent …" is titled "Switched to Work at the usage limit", which says why.
    if action.title.ends_with(" at the usage limit") {
        return new(Kind::Other, lower_first(&action.title), None, "");
    }
    let kind = if action.icon == "block" {
        Kind::Left
    } else {
        Kind::Other
    };
    let title = lower_first(&action.title);
    // What the title's first sentence leaves out of the answer.
    let rest = answer
        .strip_prefix(action.title.as_str())
        .map(|rest| rest.trim_start_matches('.').trim())
        .unwrap_or_default();
    let why = if action.why.is_empty() {
        asked
    } else {
        &action.why
    };
    let why = if rest.is_empty() {
        why.to_string()
    } else {
        format!("{why} {rest}")
    };
    new(kind, title, detail.filter(|_| plain.is_some()), &why)
}

/// "sent \"carry on\" 3 times", "answered 3 times", "left 3 things for you", "did 3 things".
pub fn run_title(run: &[Words]) -> String {
    let count = run.len();
    let same = run
        .first()
        .filter(|first| run.iter().all(|words| words.kind == first.kind));
    let did = match same.map(|first| first.kind) {
        _ if count == 1 => run[0].title.clone(),
        Some(Kind::CarryOn) if run.iter().all(|words| words.title == "sent \"carry on\"") => {
            format!("sent \"carry on\" {count} times")
        }
        Some(Kind::Answered) => format!("answered {count} times"),
        Some(Kind::Approved) => format!("approved {count} times"),
        Some(Kind::Declined) => format!("declined {count} times"),
        Some(Kind::Left) => format!("left {count} things for you"),
        _ => format!("did {count} things"),
    };
    format!("Autopilot {did}")
}

/// The line under a title: the message it sent or the long answer it gave, then what went wrong or
/// why. A long command is the title's own (`full_title`), so it is not said again here.
pub fn under(words: &Words) -> String {
    let said = words
        .detail
        .as_ref()
        .filter(|(kind, _)| *kind != Detail::Command)
        .map_or("", |(_, text)| text);
    let reason = if words.error.is_empty() {
        &words.why
    } else {
        &words.error
    };
    match (said, reason.as_str()) {
        ("", reason) => reason.to_string(),
        (said, "") => said.to_string(),
        (said, reason) => {
            let stop = if said.ends_with(['.', '!', '?', '\u{2026}']) {
                ""
            } else {
                "."
            };
            format!("{said}{stop} {reason}")
        }
    }
}

/// The whole command, for a tooltip on a title that cuts it.
pub fn full_title(words: &Words) -> Option<&str> {
    words
        .detail
        .as_ref()
        .filter(|(kind, _)| *kind == Detail::Command)
        .map(|(_, text)| text.as_str())
}

/// The closed line of a run of several: what each did, once each.
pub fn list_line(rows: &[Words]) -> String {
    let mut said: Vec<&str> = Vec::new();
    for row in rows {
        if !said.contains(&row.title.as_str()) {
            said.push(&row.title);
        }
    }
    let whole_sentences = said.iter().any(|title| title.ends_with('.'));
    said.join(if whole_sentences { " " } else { ", " })
}

/// The rows of an opened run: each title on its own, without "Autopilot" before it, and without
/// what the run's title already says ("Autopilot answered 3 times" lists the answers alone).
pub fn rows(run: &[Words]) -> Vec<Words> {
    let same = run.len() > 1 && run.iter().all(|words| words.kind == run[0].kind);
    run.iter()
        .map(|words| {
            let mut row = words.clone();
            row.title = sentence(&words.title);
            if !same {
                return row;
            }
            let said = match words.kind {
                Kind::Answered => words.title.strip_prefix("answered: "),
                Kind::Approved => (words.title.strip_prefix("approved: "))
                    .or_else(|| words.title.strip_prefix("approved ")),
                Kind::Declined => (words.title.strip_prefix("declined: "))
                    .or_else(|| words.title.strip_prefix("declined ")),
                Kind::Left => ["held: ", "left for you: "]
                    .iter()
                    .find_map(|start| words.title.strip_prefix(start))
                    .or_else(|| {
                        (words.title.strip_prefix("left "))
                            .and_then(|title| title.strip_suffix(" for you"))
                            .filter(|title| *title != "it")
                    }),
                _ => None,
            };
            let nothing_else = match words.kind {
                Kind::CarryOn => {
                    words.detail.is_none() && run.iter().all(|other| other.title == words.title)
                }
                Kind::Left => said.is_none(),
                _ => false,
            };
            if let Some(said) = said {
                row.title = said.to_string();
            } else if nothing_else && !words.why.is_empty() {
                // Its reason is all there is to say.
                row.title = std::mem::take(&mut row.why);
            }
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(title: &str, asked: &str, answer: &str) -> Words {
        words(&AutopilotAction {
            id: "1".to_string(),
            at_ms: 0,
            icon: "block".to_string(),
            title: title.to_string(),
            asked: asked.to_string(),
            answer: answer.to_string(),
            why: "It is outside the project.".to_string(),
        })
    }

    #[test]
    fn a_step_in_plain_words_keeps_its_command_with_its_lines_for_the_tooltip() {
        let asked = "It asked to run Bash:\ncd web\nrm -rf ~/old-builds";
        let command = Some("cd web\nrm -rf ~/old-builds");
        for (did, answer) in [
            ("Held", "Held it and told the agent to carry on without it."),
            ("Approved", "Approved it."),
            (
                "Declined",
                "Declined it and told the agent to carry on without it.",
            ),
        ] {
            let title = format!("{did}: delete a folder outside the project");
            let words = said(&title, asked, answer);
            assert_eq!(words.title, lower_first(&title));
            assert_eq!(full_title(&words), command, "{did}");
            let twice = rows(&[words.clone(), words]);
            assert_eq!(twice[0].title, "delete a folder outside the project");
        }
    }

    #[test]
    fn a_step_without_plain_words_is_titled_with_its_command() {
        let words = said(
            "Approved npm test",
            "It asked to run Bash: npm test",
            "Approved it.",
        );
        assert_eq!(words.title, "approved npm test");
        assert_eq!(full_title(&words), None);
    }
}
