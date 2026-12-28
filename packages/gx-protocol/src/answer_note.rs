//! A question answered with a pick and the user's own words beside it, as an agent reads it.

/// What the line of a note starts with.
pub const NOTE_LEAD: &str = "Note: ";
const PICKED_LEAD: &str = "Picked: ";

/// `answer`, then the user's `note` on a line of its own ("macOS, Windows\nNote: Linux later"), so
/// what they picked and what they wrote stay apart. `answer` alone when there is no note.
pub fn answer_with_note(answer: &str, note: &str) -> String {
    let note = note.trim();
    if note.is_empty() {
        answer.to_string()
    } else {
        format!("{answer}\n{NOTE_LEAD}{note}")
    }
}

/// Both as one text for a gxserver from before notes, which takes it as the user's own words. It
/// opens with no answer, because that gxserver would start approved work on "Yes" whatever follows.
pub fn answer_in_words(answer: &str, note: &str) -> String {
    answer_with_note(&format!("{PICKED_LEAD}{answer}"), note)
}

/// The answer and the note [`answer_in_words`] joined in `words`, to give both back to the user;
/// `None` for words of their own.
pub fn out_of_words(words: &str) -> Option<(&str, &str)> {
    let (answer, note) = split_note(words.strip_prefix(PICKED_LEAD)?);
    (!note.is_empty()).then_some((answer, note))
}

/// [`answer_with_note`] for a chat box the user goes on writing in: with no `note` yet, its line is
/// open for it.
pub fn answer_to_note(answer: &str, note: &str) -> String {
    if note.trim().is_empty() {
        format!("{answer}\n{NOTE_LEAD}")
    } else {
        answer_with_note(answer, note)
    }
}

/// The answer and the note that [`answer_with_note`] joined in `words`, "" for no note.
pub fn split_note(words: &str) -> (&str, &str) {
    words
        .split_once(&format!("\n{}", NOTE_LEAD.trim_end()))
        .map_or((words, ""), |(answer, note)| (answer.trim(), note.trim()))
}

/// The note [`answer_with_note`] put beside `answer` in `words`.
pub fn note_beside<'a>(words: &'a str, answer: &str) -> Option<&'a str> {
    let (_, note) = words.split_once(&format!("{answer}\n{NOTE_LEAD}"))?;
    Some(note)
}
