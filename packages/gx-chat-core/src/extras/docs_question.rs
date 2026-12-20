//! A question asked in the Docs window's box, as Ghostex AI gets it: the user's words, then a
//! `<ghostex-system>` block every chat hides (`session::appended_notes::without_notes`) that says
//! to answer from the docs and to show the part that answers it.
//!
//! CDXC:GhostexDocs 2026-12-18 DECISION:
//! User: "i want to have a way to ask an agent inside this pop up to answer me or take me to a
//! specific piece of info", agent "Ghostex AI", "we show it popped out in this case (when u ask
//! question to docs)". The question goes to Ghostex AI's chat, which opens in a popup window, and
//! Ghostex AI answers from `ghostex docs` and opens the section that answers it in the Docs window.
//! SEE-ALSO: server/src/docs_site/mod.rs, apps/desktop/src/app/window/docs_window/ask.rs.

use crate::session::appended_notes::{SYSTEM_CLOSE, SYSTEM_OPEN};

const NOTE: &str = "The user asked this in Ghostex's Docs window. Answer from the Ghostex docs: run `ghostex docs search <words>` and `ghostex docs read <page>#<section>` (`ghostex docs --help`), and reply in a few plain sentences that name where things are in the app. When one part of the docs answers it, also run `ghostex docs open <page>#<section>` so the Docs window shows it, and say so. If the docs don't cover it, say that, then answer from `ghostex guide` as usual.";

/// `question` as Ghostex AI gets it from the Docs window.
pub fn docs_question_message(question: &str) -> String {
    format!(
        "{}\n\n{SYSTEM_OPEN}\n{NOTE}\n{SYSTEM_CLOSE}",
        question.trim()
    )
}
