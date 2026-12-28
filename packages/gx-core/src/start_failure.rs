//! What the card says that stands in the place of a chat or a terminal that did not start.
//!
//! CDXC:AgentLauncher 2026-12-28 DECISION:
//! User (Q3255, picture B): a chat or a terminal that can't start leaves a card in its place with Try again and Close, which "Stays until you press a button. In Flow it is a pane in the strip." The same in Classic, on macOS, Windows and Linux, and for one of another computer. An agent that isn't installed keeps its own card (user, 2026-12-09).
//! SEE-ALSO: apps/desktop/src/app/gx_store/create/failed_start.rs, server/src/session_chat_notice/ (the cards of a chat that does exist).

/// The words of one card. `details` is what Ghostex was told, for the Details toggle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartFailureWords {
    pub title: String,
    pub sentence: String,
    pub details: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub enum Starting<'a> {
    /// By the agent's name.
    Agent(&'a str),
    Terminal,
}

/// What is known of a start that failed.
#[derive(Clone, Copy, Debug)]
pub struct StartFailure<'a> {
    pub starting: Starting<'a>,
    pub project: Option<&'a str>,
    /// The other computer it was to run on.
    pub computer: Option<&'a str>,
    pub connected: bool,
    /// No answer came at all.
    pub unanswered: bool,
    pub code: Option<&'a str>,
    pub message: &'a str,
}

/// The name people call an agent by.
pub fn agent_short_name(name: &str) -> &str {
    let name = name.trim();
    match name.strip_suffix(" CLI").unwrap_or(name) {
        "Claude Code" => "Claude",
        name => name,
    }
}

/// gxserver's code for a project whose folder is not there.
pub const PROJECT_FOLDER_MISSING: &str = "projectPathUnavailable";

/// Longer than this is no sentence for a card.
const LONGEST_SENTENCE: usize = 280;

pub fn start_failure_words(failure: &StartFailure) -> StartFailureWords {
    let message = failure.message.trim();
    if let Some(computer) = failure.computer.filter(|_| !failure.connected) {
        return StartFailureWords {
            title: format!("{computer} isn't connected"),
            sentence: "Connect it, then try again.".to_string(),
            details: None,
        };
    }
    let title = match failure.starting {
        Starting::Agent(name) => format!("Couldn't start {}", agent_short_name(name)),
        Starting::Terminal => "Terminal didn't start".to_string(),
    };
    let timed_out =
        failure.code == Some("timeout") || message.to_ascii_lowercase().contains("timed out");
    // gxserver refuses an agent in a sentence for the user, as with an account that needs signing
    // in; a failure inside it is for Details. Another computer's answer comes without its code, and
    // then only the words tell the two apart.
    let refusal = matches!(failure.starting, Starting::Agent(_))
        && failure.code.is_some_and(|code| code != "internalError")
        && message.starts_with(|first: char| first.is_uppercase())
        && message.ends_with(['.', '!', '?'])
        && !message.contains('\n')
        && message.chars().count() <= LONGEST_SENTENCE;
    let sentence = if failure.code == Some(PROJECT_FOLDER_MISSING) {
        "The project's folder is missing. Locate it, then try again.".to_string()
    } else if failure.unanswered || timed_out {
        let who = failure.computer.unwrap_or("Ghostex");
        format!("{who} didn't answer. Try again in a moment.")
    } else if refusal {
        message.to_string()
    } else {
        match (failure.starting, failure.project) {
            (Starting::Agent(_), _) => "Ghostex couldn't start it. Try again.".to_string(),
            (Starting::Terminal, Some(project)) => {
                format!("Ghostex couldn't open it in {project}. Try again.")
            }
            (Starting::Terminal, None) => "Ghostex couldn't open it. Try again.".to_string(),
        }
    };
    // That nobody answered is all there is to know.
    let more = !failure.unanswered && !message.is_empty() && message != sentence;
    let details = more.then(|| message.to_string());
    StartFailureWords {
        title,
        sentence,
        details,
    }
}
