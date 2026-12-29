//! The questions Autopilot's supervisor handed over (`ghostex autopilot decide … --ask`), so the
//! same one is never asked twice and only the user answers the ones that became a card.

use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;

const FILE: &str = "autopilot-asked.json";
const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const KEEP_COUNT: usize = 500;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    pub project_id: String,
    pub session_id: String,
    pub question: String,
    pub at_ms: i64,
    /// The card's question tag in that chat; empty when its coordinator got the question.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
}

impl Asked {
    fn is_in(&self, project_id: &str, session_id: &str) -> bool {
        self.project_id == project_id && self.session_id == session_id
    }
}

fn lock() -> &'static Mutex<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    &LOCK
}

fn read(paths: &GxserverPaths) -> Vec<Asked> {
    std::fs::read_to_string(paths.app_state_dir.join(FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write(paths: &GxserverPaths, asked: &[Asked]) -> std::io::Result<()> {
    std::fs::create_dir_all(&paths.app_state_dir)?;
    let path = paths.app_state_dir.join(FILE);
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_string(asked)?)?;
    std::fs::rename(&temp, &path)
}

/// The words alone: another capital, space or question mark makes no new question.
fn words(question: &str) -> String {
    question
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// What was handed over about this chat, newest first.
pub fn asked_about(paths: &GxserverPaths, project_id: &str, session_id: &str) -> Vec<Asked> {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let mut asked = read(paths);
    asked.retain(|asked| asked.is_in(project_id, session_id));
    asked.reverse();
    asked
}

/// Whether `tag` in this chat is a card of a question handed over, which only the user answers.
pub fn is_handed_question(
    paths: &GxserverPaths,
    project_id: &str,
    session_id: &str,
    tag: &str,
) -> bool {
    !tag.is_empty()
        && asked_about(paths, project_id, session_id)
            .iter()
            .any(|asked| asked.tag.eq_ignore_ascii_case(tag))
}

/// Keeps `asked` before it is handed over, so two calls at once can't both ask it. `Ok(false)`:
/// the chat was asked this already.
pub fn keep(paths: &GxserverPaths, new: &Asked) -> std::io::Result<bool> {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = read(paths);
    if all.iter().any(|asked| {
        asked.is_in(&new.project_id, &new.session_id)
            && words(&asked.question) == words(&new.question)
    }) {
        return Ok(false);
    }
    all.retain(|asked| new.at_ms - asked.at_ms < KEEP_MS);
    all.push(new.clone());
    let excess = all.len().saturating_sub(KEEP_COUNT);
    all.drain(..excess);
    write(paths, &all)?;
    Ok(true)
}

/// The kept question became the card `tag`, or (`None`) never went out and may be asked again.
pub fn settle(paths: &GxserverPaths, kept: &Asked, tag: Option<&str>) -> std::io::Result<()> {
    let _guard = lock().lock().unwrap_or_else(PoisonError::into_inner);
    let mut all = read(paths);
    match tag {
        Some(tag) => {
            for asked in all.iter_mut().filter(|asked| *asked == kept) {
                asked.tag = tag.to_string();
            }
        }
        None => all.retain(|asked| asked != kept),
    }
    write(paths, &all)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_question_is_kept_once_per_chat() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        let asked = |session: &str, question: &str| Asked {
            project_id: "P1".into(),
            session_id: session.into(),
            question: question.into(),
            at_ms: 1,
            tag: String::new(),
        };
        let first = asked("G1", "Keep the old export?");
        assert!(keep(&paths, &first).unwrap());
        assert!(!keep(&paths, &asked("G1", "keep the OLD  export ?")).unwrap());
        assert!(keep(&paths, &asked("G2", "Keep the old export?")).unwrap());
        // One that never went out may be asked again; one that did is the user's to answer.
        settle(&paths, &first, None).unwrap();
        assert!(keep(&paths, &first).unwrap());
        settle(&paths, &first, Some("Q4")).unwrap();
        assert!(is_handed_question(&paths, "P1", "G1", "q4"));
        assert!(!is_handed_question(&paths, "P1", "G2", "Q4"));
    }
}
