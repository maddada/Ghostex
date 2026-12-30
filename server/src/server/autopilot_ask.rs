//! `ghostex autopilot decide … --ask`: what only the user can decide goes from Autopilot's
//! supervisor to the chat it is about. A coordinator's thread: to its coordinator, which decides it
//! or asks the user itself. Any other chat: one card in the Inbox under that chat's name, whose
//! answer goes to that chat.
//!
//! CDXC:Autopilot 2026-12-30 WHY:
//! The supervisor can already tell a session how to carry on (`--message`), so this must not become a way to give orders in the user's name. Only its own session (or the user) may ask; it is a short question with its answers, wrapped in fixed words that say Autopilot asks and not the user; and a card made from it is answered by the user alone (`NeedsYouItem::from_autopilot`), never by Autopilot or an agent. A finished or closed chat, one that already waits for the user, and a question asked before get none, so the Inbox holds only what someone waits for.

use super::*;

use crate::autopilot::{self, Asked};
use crate::coordinators::SessionKey;

/// With the longest answers this still fits a coordinator's note
/// (`COORDINATOR_THREAD_NOTE_MAX_CHARS`).
const LONGEST_QUESTION: usize = 200;
const LONGEST_CHOICE: usize = 50;
const MOST_CHOICES: usize = 4;
/// A coordinator can't say here that it settled a question, so it gets at most one per thread in
/// this time.
const COORDINATOR_GAP_MS: i64 = 6 * 60 * 60 * 1000;

/// Why a `--leave` was not taken: the chat has no card or question open for the user.
pub(super) const NOTHING_WAITS_THERE: &str = "Nothing in that chat waits for the user, so nobody would read this note. If only the user can decide or do it: --ask \"<question>\" with its --choice answers and --recommended, which reaches them. If it needs nothing: --fine \"<why>\".";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Question {
    text: String,
    choices: Vec<String>,
    recommended: String,
}

/// Where a question went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Handed {
    Card,
    Coordinator,
}

impl Handed {
    pub(super) fn did(&self, question: &Question) -> String {
        match self {
            Self::Card => format!("Asked you in its chat: \"{}\"", question.text),
            Self::Coordinator => {
                format!(
                    "Handed a question to its coordinator: \"{}\"",
                    question.text
                )
            }
        }
    }
}

fn refused(message: impl Into<String>) -> DomainStateError {
    DomainStateError {
        code: "invalidState",
        message: message.into(),
    }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Question {
    /// The `ask` of a decide call, or `None` when it has none.
    pub(super) fn of(params: &Map<String, Value>) -> Result<Option<Self>, DomainStateError> {
        let Some(text) = params
            .get("ask")
            .and_then(Value::as_str)
            .map(one_line)
            .filter(|text| !text.is_empty())
        else {
            return Ok(None);
        };
        let bad = |message: String| Err(DomainStateError::bad_request(message));
        if !text.ends_with('?') {
            return bad(
                "--ask is one question for the user, so it ends with a question mark.".into(),
            );
        }
        if text.chars().count() > LONGEST_QUESTION {
            return bad(format!(
                "Keep the question under {LONGEST_QUESTION} characters."
            ));
        }
        let mut choices: Vec<String> = Vec::new();
        for choice in params
            .get("choices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(one_line)
            .filter(|choice| !choice.is_empty())
        {
            if !choices.contains(&choice) {
                choices.push(choice);
            }
        }
        if !(2..=MOST_CHOICES).contains(&choices.len()) {
            return bad(format!(
                "Give 2 to {MOST_CHOICES} different answers, each with its own --choice."
            ));
        }
        if choices
            .iter()
            .any(|choice| choice.chars().count() > LONGEST_CHOICE)
        {
            return bad(format!(
                "Keep each --choice under {LONGEST_CHOICE} characters."
            ));
        }
        let recommended = params
            .get("recommended")
            .and_then(Value::as_str)
            .map(one_line)
            .unwrap_or_default();
        if !choices.contains(&recommended) {
            return bad(
                "Say which --choice you recommend: --recommended \"<that answer>\".".into(),
            );
        }
        Ok(Some(Self {
            text,
            choices,
            recommended,
        }))
    }

    /// What the coordinator reads, in one line (a note to another computer is one line too).
    fn for_coordinator(&self) -> String {
        let answers = self
            .choices
            .iter()
            .map(|choice| match *choice == self.recommended {
                true => format!("{choice} (recommended)"),
                false => choice.clone(),
            })
            .collect::<Vec<_>>()
            .join(" / ");
        format!(
            "[Autopilot, not the user] It can't decide this for the thread: \"{}\" Answers: {answers}. Decide it, or ask the user yourself; skip it if you track it already. Don't answer as the user.",
            self.text
        )
    }
}

enum Target {
    Chat,
    /// A thread of a coordinator here, or of one on another computer.
    Coordinator,
}

/// BLOCKING. Whether this chat may get a question now, and who gets it.
fn target(
    state: &AppState,
    key: &SessionKey,
    session: &Value,
    now: i64,
) -> Result<Target, DomainStateError> {
    if autopilot::never_asks(session) {
        return Err(refused(autopilot::NOBODY_READS_THIS_CHAT));
    }
    if !autopilot::looks_after(&key.0, &key.1) {
        return Err(refused(
            "Autopilot doesn't look after that session now, so it asks nothing there.",
        ));
    }
    if !matches!(
        crate::presentation::effective_lifecycle_state(session).as_str(),
        "running" | "sleeping"
    ) {
        return Err(refused(
            "That chat is closed, so nothing waits for an answer. Say --fine.",
        ));
    }
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: error.to_string(),
    })?;
    if crate::coordinators::thread_work_is_closed(&db, &key.0, &key.1) {
        return Err(refused(
            "That thread's work is finished, so nothing waits for an answer. Say --fine.",
        ));
    }
    let now_iso = crate::coordinators::now_iso();
    if crate::session_approval::session_waits_on_user(session, &now_iso) {
        return Err(refused(
            "That chat already waits for the user. Say --leave.",
        ));
    }
    let asked = autopilot::asked_about(&state.paths, &key.0, &key.1);
    let waiting = crate::session_needs_you::open_tags(session);
    if let Some(open) = asked
        .iter()
        .find(|asked| !asked.tag.is_empty() && waiting.contains(&asked.tag))
    {
        return Err(refused(format!(
            "A question of yours still waits there: \"{}\". One at a time.",
            open.question
        )));
    }
    let has_coordinator = crate::coordinators::read_thread(&db, &key.0, &key.1)?.is_some()
        || crate::coordinators::remote_coordinator_of_session(session).is_some();
    if !has_coordinator {
        return Ok(Target::Chat);
    }
    if asked
        .iter()
        .any(|asked| asked.tag.is_empty() && now - asked.at_ms < COORDINATOR_GAP_MS)
    {
        return Err(refused(
            "Its coordinator got a question about this thread from you a short while ago. Say --fine.",
        ));
    }
    Ok(Target::Coordinator)
}

/// BLOCKING. The card under the chat's own name, with one alert. Returns its tag.
fn file_card(
    state: &AppState,
    key: &SessionKey,
    question: &Question,
) -> Result<String, DomainStateError> {
    let db = open_gxserver_database(&state.paths).map_err(|error| DomainStateError {
        code: "internalError",
        message: error.to_string(),
    })?;
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let tag = crate::session_needs_you::add_ghostex_question(
        state,
        &db,
        &repository,
        &key.0,
        &key.1,
        crate::session_needs_you::GhostexQuestion {
            title: question.text.clone(),
            detail: "Autopilot can't decide this for you. Your answer goes to this chat."
                .to_string(),
            answers: question.choices.clone(),
            recommended: question.recommended.clone(),
            answer_details: Default::default(),
            opens_chat: Vec::new(),
            from_autopilot: true,
        },
    )?;
    crate::notification_feed::notify_ghostex_questions(
        state,
        &db,
        &repository,
        key,
        &tag,
        &question.text,
        1,
        false,
    );
    Ok(tag)
}

/// Hands `question` to the chat it is about, or says why not.
pub(super) async fn hand_over(
    state: &Arc<AppState>,
    caller: &crate::security::Principal,
    key: &SessionKey,
    session: Value,
    question: &Question,
) -> Result<Handed, DomainStateError> {
    let from_supervisor = matches!(
        caller,
        crate::security::Principal::Session { project_id, session_id, .. }
            if super::autopilot_judge::supervisor_key(&state.paths).as_ref()
                == Some(&(project_id.clone(), session_id.clone()))
    );
    if !from_supervisor
        && !super::autopilot_http::is_user(caller, crate::audit::token_file_names_session())
    {
        return Err(DomainStateError {
            code: "forbidden",
            message: "Only Autopilot's supervisor hands questions over. Ask in your own chat: ghostex needs-you add.".to_string(),
        });
    }
    let failed = |error: String| DomainStateError {
        code: "internalError",
        message: format!("The question was not asked: {error}"),
    };
    let asked = Asked {
        project_id: key.0.clone(),
        session_id: key.1.clone(),
        question: question.text.clone(),
        at_ms: chrono::Utc::now().timestamp_millis(),
        tag: String::new(),
    };
    let filing = {
        let (state, key, question, asked) =
            (state.clone(), key.clone(), question.clone(), asked.clone());
        move || -> Result<Handed, DomainStateError> {
            let target = target(&state, &key, &session, asked.at_ms)?;
            let keep = |error: std::io::Error| DomainStateError {
                code: "internalError",
                message: format!("The question was not asked: {error}"),
            };
            if !autopilot::keep_asked(&state.paths, &asked).map_err(keep)? {
                return Err(refused(
                    "You asked that there before. The same question never goes out twice. Say --fine.",
                ));
            }
            if matches!(target, Target::Coordinator) {
                return Ok(Handed::Coordinator);
            }
            match file_card(&state, &key, &question) {
                Ok(tag) => {
                    autopilot::settle_asked(&state.paths, &asked, Some(&tag)).map_err(keep)?;
                    Ok(Handed::Card)
                }
                Err(error) => {
                    let _ = autopilot::settle_asked(&state.paths, &asked, None);
                    Err(error)
                }
            }
        }
    };
    let handed = tokio::task::spawn_blocking(filing)
        .await
        .map_err(|error| failed(error.to_string()))??;
    if handed == Handed::Coordinator {
        let told = super::coordinator_runtime::ask_coordinator_about_thread(
            state,
            key,
            &question.for_coordinator(),
        )
        .await;
        if let Err(error) = told {
            let _ = autopilot::settle_asked(&state.paths, &asked, None);
            return Err(error);
        }
    }
    Ok(handed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(
        ask: &str,
        choices: &[&str],
        recommended: &str,
    ) -> Result<Option<Question>, String> {
        let params = json!({ "ask": ask, "choices": choices, "recommended": recommended });
        Question::of(params.as_object().unwrap()).map_err(|error| error.message)
    }

    #[test]
    fn a_hand_over_is_a_short_question_with_its_answers_and_no_order() {
        assert_eq!(question("", &[], "").unwrap(), None);
        let asked = question(
            "Keep the old\nexport?",
            &["Keep it", "Remove it"],
            "Keep it",
        )
        .unwrap()
        .unwrap();
        assert_eq!(asked.text, "Keep the old export?");
        assert!(question("Push main now.", &["Yes", "No"], "Yes").is_err());
        assert!(question("Keep it?", &["Yes"], "Yes").is_err());
        assert!(question("Keep it?", &["Yes", "Yes"], "Yes").is_err());
        assert!(question("Keep it?", &["Yes", "No"], "").is_err());
        assert!(question(&format!("{}?", "a".repeat(300)), &["Yes", "No"], "No").is_err());
    }

    /// The longest question still fits the note a coordinator on another computer takes.
    #[test]
    fn the_longest_question_fits_a_coordinator_note() {
        let choices: Vec<String> = ["a", "b", "c", "d"]
            .iter()
            .map(|letter| letter.repeat(LONGEST_CHOICE))
            .collect();
        let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
        let text = format!("{}?", "q".repeat(LONGEST_QUESTION - 1));
        let asked = question(&text, &choices, choices[0]).unwrap().unwrap();
        assert!(
            asked.for_coordinator().chars().count()
                <= crate::coordinators::COORDINATOR_THREAD_NOTE_MAX_CHARS
        );
    }

    /// Only the user answers a card from it, also after an Undo and in another chat.
    #[test]
    fn its_card_stays_marked() {
        use crate::session_needs_you::{NeedsYouItem, NeedsYouRecord};
        let mut record = NeedsYouRecord {
            open: vec![NeedsYouItem {
                tag: "Q4".into(),
                from_autopilot: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(record.is_from_autopilot("q4") && !record.is_from_autopilot("Q5"));
        record.settle("Q4", "dismissed", "", "2026-12-30T00:00:00Z");
        assert!(record.is_from_autopilot("Q4"));
        assert!(record.restore("Q4") && record.open[0].from_autopilot);
        let moved = serde_json::to_value(&record.open[0]).unwrap();
        let moved: NeedsYouItem = serde_json::from_value(moved).unwrap();
        assert!(moved.from_autopilot);
        let older: NeedsYouItem = serde_json::from_str(r#"{"tag":"Q4"}"#).unwrap();
        assert!(!older.from_autopilot);
    }
}
