//! What the transcript says: whether it starts with the name, whether it ended with "over" or
//! "cancel", and where the drawings go in it. The app (live words) and gxserver (the check of the
//! name) use the same rules.

/// A word of `text`: its letters in lower case, and where it lies.
struct Word {
    letters: String,
    start: usize,
    end: usize,
}

fn words(text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut start = None;
    for (at, char) in text.char_indices().chain([(text.len(), ' ')]) {
        let inside = char.is_alphanumeric() || (char == '\'' && start.is_some());
        match (inside, start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                words.push(Word {
                    letters: text[from..at].to_lowercase().replace('\'', ""),
                    start: from,
                    end: at,
                });
                start = None;
            }
            _ => {}
        }
    }
    words
}

/// The consonants of `letters` as they sound: "ghostex", "ghost x", "go stacks" and "gostax" are
/// all `GSTKS`.
fn sounds(letters: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = letters.chars().collect();
    for (index, char) in chars.iter().enumerate() {
        let sound = match char {
            'x' => "KS",
            'c' if matches!(chars.get(index + 1), Some('e' | 'i' | 'y')) => "S",
            'g' if out.is_empty() => "G",
            'c' | 'k' | 'q' if out.is_empty() => "G",
            'c' | 'k' | 'q' | 'g' => "K",
            's' | 'z' => "S",
            't' | 'd' => "T",
            'a' | 'e' | 'i' | 'o' | 'u' | 'y' | 'h' | 'w' => "",
            other => {
                out.push(other.to_ascii_uppercase());
                continue;
            }
        };
        for sound in sound.chars() {
            if !out.ends_with(sound) {
                out.push(sound);
            }
        }
    }
    out
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, left) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, right) in b.iter().enumerate() {
            let next = (corner + usize::from(left != *right))
                .min(row[j] + 1)
                .min(row[j + 1] + 1);
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

const NAME: &str = "GSTKS";
const GREETINGS: [&str; 6] = ["hey", "hay", "hei", "hej", "hi", "he"];
/// The name has to come this early in what was heard.
const NAME_WITHIN: usize = 6;

/// What was said after "Hey Ghostex" at the start of `text`, or `None` when the name isn't there.
///
/// Speech to text has never met the name and writes it as "Hey GhostX", "Hey go stacks" or "Hego
/// sex", so it is the sounds that are compared. Only for words the listener already picked out.
pub fn after_name(text: &str) -> Option<&str> {
    after(text, |letters| after_greeting(letters, 1))
}

/// [`after_name`] for a voice speech to text writes another way. `like` is how it wrote the name when
/// the user said it in setup. `sure`: the listener has no doubt, so the sounds may be further off.
///
/// CDXC:HeyGhostex 2026-12-24 WHY: with a strong accent the listener is sure of the name and Hex
/// writes "Hago sticks" or "Hey Ghost" (half of 110 test voices), so its text alone turned down
/// people the listener had understood.
pub fn after_name_as<'a>(text: &'a str, like: &[String], sure: bool) -> Option<&'a str> {
    let like: Vec<(String, String)> = like
        .iter()
        .map(|text| {
            words(text)
                .iter()
                .map(|word| word.letters.as_str())
                .collect()
        })
        .filter(|letters: &String| !letters.is_empty())
        .map(|letters| (sounds(&letters), letters))
        .collect();
    after_name(text)
        .or_else(|| {
            after(text, |letters| {
                let said = sounds(letters);
                let known = |(as_said, as_written): &(String, String)| {
                    as_written == letters || (as_said.len() >= 3 && *as_said == said)
                };
                like.iter().any(known).then_some(0)
            })
        })
        .or_else(|| {
            after(text, |letters| {
                let off = distance(&sounds(letters), NAME);
                (sure && off <= 1).then_some(off)
            })
        })
        .or_else(|| {
            after(text, |letters| {
                sure.then(|| after_greeting(letters, 2)).flatten()
            })
        })
}

/// How far the sounds behind a greeting are from the name's.
fn after_greeting(letters: &str, most: usize) -> Option<usize> {
    let name = GREETINGS.iter().find_map(|hey| letters.strip_prefix(hey))?;
    let sounds = sounds(name);
    let off = distance(&sounds, NAME);
    (sounds.starts_with("GS") && off <= most).then_some(off)
}

/// The text behind the first words, up to five of them read as one, that `off` finds to be the name.
fn after(text: &str, off: impl Fn(&str) -> Option<usize>) -> Option<&str> {
    let words = words(text);
    for first in 0..words.len().min(NAME_WITHIN) {
        let mut best: Option<(usize, usize)> = None;
        let mut letters = String::new();
        for word in &words[first..words.len().min(first + 5)] {
            letters.push_str(&word.letters);
            match off(&letters) {
                Some(off) if best.is_none_or(|(least, _)| off < least) => {
                    best = Some((off, word.end));
                }
                _ => {}
            }
        }
        if let Some((_, end)) = best {
            return Some(text[end..].trim_start_matches(|char: char| !char.is_alphanumeric()));
        }
    }
    None
}

/// How the words said so far end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ending<'a> {
    /// Still talking.
    Open,
    /// "over" is the last word; what was said before it.
    Over(&'a str),
    /// "Cancel" on its own at the end.
    Cancel,
}

/// "Over" counts as the last word only, so "move it over there" is safe. "Cancel" has to be a
/// sentence of its own, so "the button says cancel" is.
pub fn ending(text: &str) -> Ending<'_> {
    ending_with(text, false)
}

/// [`ending`], where `alone` tells that the last word was said on its own, after a pause.
pub fn ending_with(text: &str, alone: bool) -> Ending<'_> {
    let words = words(text);
    let end = words.len() - after_over(&words);
    let Some(last) = words[..end].last() else {
        return Ending::Open;
    };
    let before = text[..last.start].trim_end();
    match last.letters.as_str() {
        "over" => Ending::Over(
            before
                .trim_end_matches([',', ';', ':', '-', '–', '—'])
                .trim_end(),
        ),
        "cancel" if alone || before.is_empty() || before.ends_with(['.', '!', '?', '…']) => {
            Ending::Cancel
        }
        _ => Ending::Open,
    }
}

/// `text` without a sentence that only says to send it to `target` ("Send this to Ghostex PM."): the
/// chat that gets it doesn't need to read that. Its last sentence, and with `lead` its first one. In
/// doubt it stays, and so does a text that is nothing else.
pub fn without_address<'a>(text: &'a str, target: &Target, lead: bool) -> &'a str {
    const ENDS: [char; 5] = ['.', '!', '?', '\u{2026}', '\n'];
    let text = text.trim();
    let body = text.trim_end_matches(ENDS);
    if let Some(end) = body.rfind(ENDS) {
        let last = body[end..].trim_start_matches(ENDS);
        if only_addresses(last, target) {
            return body[..body.len() - last.len()].trim();
        }
    }
    if let Some(end) = body.find(ENDS).filter(|_| lead) {
        let rest = text[end..].trim_start_matches(ENDS).trim_start();
        if !rest.is_empty() && only_addresses(&body[..end], target) {
            return rest;
        }
    }
    text
}

/// "Please send this to the …", and then `target`'s name and nothing more.
fn only_addresses(sentence: &str, target: &Target) -> bool {
    const FIRST: [&str; 8] = ["please", "so", "and", "ok", "okay", "uh", "um", "just"];
    const BETWEEN: [&str; 6] = ["the", "uh", "um", "please", "thanks", "now"];
    let said: Vec<String> = heard(sentence, false)
        .into_iter()
        .map(|word| word.letters)
        .collect();
    let mut said = said
        .iter()
        .map(String::as_str)
        .skip_while(|word| FIRST.contains(word))
        .peekable();
    if !matches!(said.next(), Some("send" | "sent" | "forward")) {
        return false;
    }
    if matches!(said.peek(), Some(&("this" | "it" | "that" | "these"))) {
        said.next();
    }
    if said.next() != Some("to") {
        return false;
    }
    let name: Vec<&str> = said.filter(|word| !BETWEEN.contains(word)).collect();
    let core = |words: &[&str]| -> String {
        let core = words.iter().filter(|word| !FILLER.contains(word));
        core.copied().collect()
    };
    let same = |said: &str, name: &str| {
        let (heard, sounded) = (sounds(said), sounds(name));
        !said.is_empty()
            && (said == name
                || sounded.len() >= LEAST_SOUNDS
                    && distance(&heard, &sounded) <= usize::from(sounded.len() > 6))
    };
    let whole = name.concat();
    let led = format!("{} pm", target.project);
    let mut names = [&target.title, &target.project, &led]
        .into_iter()
        .chain(&target.workers);
    names.any(|title| {
        let title = letters(title);
        let title: Vec<&str> = title.iter().map(String::as_str).collect();
        same(&whole, &title.concat()) || same(&core(&name), &core(&title))
    })
}

/// Whether `text` says yes to the chat that is picked, and nothing else.
///
/// CDXC:HeyGhostex 2026-12-26 DECISION: User: "if I see it's the correct one, I just say send it and it will send it to the correct one automatically".
pub fn goes_ahead(text: &str) -> bool {
    // Hex writes "send it" as "sent it" now and then.
    const YES: [&str; 7] = ["send", "sent", "over", "yes", "yeah", "ok", "okay"];
    const WITH: [&str; 7] = ["it", "that", "this", "now", "please", "there", "go"];
    let said = words(text);
    said.iter().any(|word| YES.contains(&word.letters.as_str()))
        && said.iter().all(|word| {
            let word = word.letters.as_str();
            YES.contains(&word) || WITH.contains(&word)
        })
}

/// Whether `text` says not to send the message, or not to the chat that is picked, and nothing else.
pub fn wants_change(text: &str) -> bool {
    const NO: [&str; 10] = [
        "change", "wrong", "no", "nope", "not", "dont", "stop", "hold", "wait", "undo",
    ];
    const WITH: [&str; 15] = [
        "it", "that", "the", "one", "chat", "thats", "this", "there", "please", "do", "send",
        "yet", "now", "on", "a",
    ];
    let said = words(text);
    said.iter().any(|word| NO.contains(&word.letters.as_str()))
        && said.iter().all(|word| {
            let word = word.letters.as_str();
            NO.contains(&word) || WITH.contains(&word)
        })
}

/// Whether a [`wants_change`] only holds the message back: its chat may be the right one.
pub fn only_waits(text: &str) -> bool {
    let said = words(text);
    let has = |some: &[&str]| {
        said.iter()
            .any(|word| some.contains(&word.letters.as_str()))
    };
    wants_change(text)
        && has(&["wait", "stop", "hold", "dont", "yet"])
        && !has(&["change", "wrong", "undo", "one", "chat"])
}

/// What follows a "no" or "wait" at the start of `text`: "No, the Website Coordinator."
pub fn after_no(text: &str) -> &str {
    let words = words(text);
    let no = |word: &&Word| matches!(word.letters.as_str(), "no" | "nope" | "wait");
    match words.iter().take_while(no).last() {
        Some(last) => text[last.end..].trim_start_matches(|char: char| !char.is_alphanumeric()),
        None => text,
    }
}

/// Whether `text` begins with a "not" or "don't". A chat's name after it is the wrong one: "Not the
/// Website Coordinator."
pub fn refuses(text: &str) -> bool {
    let words = words(after_no(text));
    let mut said = words.iter().map(|word| word.letters.as_str());
    match said.next() {
        Some("not" | "dont" | "never") => true,
        Some("do") => said.next() == Some("not"),
        _ => false,
    }
}

/// Whether `text` is short enough to be an answer to "who is this for?", and doesn't begin like the
/// rest of a sentence.
pub fn is_short_answer(text: &str) -> bool {
    const GOES_ON: [&str; 7] = ["and", "also", "but", "so", "then", "or", "because"];
    let said = words(text);
    said.len() <= 3
        && said
            .first()
            .is_some_and(|word| !GOES_ON.contains(&word.letters.as_str()))
}

/// Whether `text` stops where more has to come: "Don't", and then "send it".
pub fn stops_short(text: &str) -> bool {
    words(text)
        .last()
        .is_some_and(|word| matches!(word.letters.as_str(), "dont" | "not" | "do" | "never"))
}

/// `text` without the words of `answered` at its start. Speech to text can write those anew ("No."
/// becomes "Don't send it."): then all of it counts again.
pub fn after_answered<'a>(text: &'a str, answered: &str) -> &'a str {
    let (said, done) = (words(text), letters(answered));
    let same = said.len() >= done.len()
        && said
            .iter()
            .zip(&done)
            .all(|(word, done)| word.letters == *done);
    match done.len().checked_sub(1).filter(|_| same) {
        Some(last) => {
            text[said[last].end..].trim_start_matches(|char: char| !char.is_alphanumeric())
        }
        None => text,
    }
}

/// Whether "cancel" is the last word of `text`. Without a pause before it that is no command, and
/// yet such a message shouldn't go by itself.
pub fn ends_in_cancel(text: &str) -> bool {
    words(text)
        .last()
        .is_some_and(|word| word.letters == "cancel")
}

/// The chat that `text` names and nothing else: by its whole name, or "send it to" that name. For when
/// the user may just as well be going on with the message.
pub fn names_only<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    called(text, targets).or_else(|| {
        let said = words(text);
        let yes = |word: &&Word| matches!(word.letters.as_str(), "yes" | "yeah" | "ok" | "okay");
        let from = said
            .iter()
            .take_while(yes)
            .last()
            .map_or(0, |last| last.end);
        let text = text[from..].trim_start_matches(|char: char| !char.is_alphanumeric());
        let sent = targets.iter().any(|target| only_addresses(text, target));
        sent.then(|| named(text, targets)).flatten()
    })
}

/// [`names_only`], or a place in the list on screen. [`chosen`] takes any word of a name.
pub fn answers<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    names_only(text, targets).or_else(|| {
        let said = heard(text, true);
        (!said.is_empty()).then(|| place(&said, targets)).flatten()
    })
}

/// Whether `text` has a word that means something. Speech to text makes an "um" or a "[noise]" of a
/// cough or a chair, and those send nothing by themselves.
pub fn says_something(text: &str) -> bool {
    const NOTHING: [&str; 14] = [
        "um", "uh", "uhm", "hm", "hmm", "mm", "mhm", "mmhmm", "ah", "eh", "er", "oh", "huh", "ugh",
    ];
    let mut inside = 0_i32;
    let spoken: String = text
        .chars()
        .filter(|char| {
            inside += match char {
                '[' | '(' => 1,
                ']' | ')' => -1,
                _ => 0,
            };
            inside <= 0
        })
        .collect();
    words(&spoken)
        .iter()
        .any(|word| !NOTHING.contains(&word.letters.as_str()))
}

/// How many words at the end say "send it" to what "over" ended: "…over. Send it."
fn after_over(words: &[Word]) -> usize {
    let over = words.iter().rposition(|word| word.letters == "over");
    let Some(over) = over else {
        return 0;
    };
    let said: Vec<&str> = words[over + 1..]
        .iter()
        .map(|word| word.letters.as_str())
        .collect();
    let yes = matches!(
        said.as_slice(),
        ["send"]
            | ["send" | "sent", "it"]
            | ["send" | "sent", "it", "now"]
            | ["yes", "send" | "sent", "it"]
    );
    if yes {
        said.len()
    } else {
        0
    }
}

/// "Over", and then "send it": the user doesn't want to wait.
pub fn over_and_send(text: &str) -> bool {
    after_over(&words(text)) > 0
}

/// Whether both say the same: in noise speech to text adds and drops full stops and capitals.
pub fn same(one: &str, other: &str) -> bool {
    let letters = |text: &str| -> String {
        let text = text.chars().filter(|char| char.is_alphanumeric());
        text.flat_map(char::to_lowercase).collect()
    };
    letters(one) == letters(other)
}

/// How many words `text` has: a drawing remembers this many words had been said when it was drawn.
pub fn count(text: &str) -> usize {
    words(text).len()
}

/// How many words of `text` had been said when speech to text wrote `said` from the sound up to a
/// moment: the end of the words in `text` that `said` is closest to, letter by letter, since the same
/// words are written a little differently each time. `whole`: `said` goes back to the first word of
/// `text`, else only some way. `None` when it isn't in there.
pub fn said_by(said: &str, text: &str, whole: bool) -> Option<usize> {
    let said: Vec<char> = words(said)
        .iter()
        .flat_map(|word| word.letters.chars().collect::<Vec<_>>())
        .collect();
    if said.is_empty() {
        return whole.then_some(0);
    }
    let mut row: Vec<usize> = (0..=said.len()).collect();
    let mut best = (said.len(), 0);
    let mut read = 0;
    for (index, word) in words(text).iter().enumerate() {
        for letter in word.letters.chars() {
            read += 1;
            let mut corner = row[0];
            row[0] = if whole { read } else { 0 };
            for (at, said) in said.iter().enumerate() {
                let next = (corner + usize::from(letter != *said))
                    .min(row[at] + 1)
                    .min(row[at + 1] + 1);
                corner = std::mem::replace(&mut row[at + 1], next);
            }
        }
        best = best.min((row[said.len()], index + 1));
    }
    (best.0 * 2 <= said.len()).then_some(best.1)
}

/// `text` as a sentence of its own: what follows the name begins in lower case.
pub fn sentence(text: &str) -> String {
    let first = text.split_whitespace().next().unwrap_or_default();
    let mut letters = text.chars();
    match letters.next() {
        // "iPhone" stays as it is.
        Some(letter) if !first.chars().any(char::is_uppercase) => {
            letter.to_uppercase().chain(letters).collect()
        }
        _ => text.to_string(),
    }
}

/// `text` with each of `pieces` after the word it belongs to: `(piece, words said before it)`, in the
/// order they were drawn.
pub fn with_pieces(text: &str, pieces: &[(String, usize)]) -> String {
    // After the full stop or comma behind the word.
    let ends: Vec<usize> = words(text)
        .iter()
        .map(|word| {
            let rest = &text[word.end..];
            word.end + rest.find(char::is_whitespace).unwrap_or(rest.len())
        })
        .collect();
    let mut out = String::with_capacity(text.len() + pieces.len() * 12);
    let mut from = 0;
    let mut pieces: Vec<&(String, usize)> = pieces.iter().collect();
    pieces.sort_by_key(|(_, after)| *after);
    for (piece, after) in pieces {
        let at = match after {
            0 => 0,
            after => ends.get(after - 1).copied().unwrap_or(text.len()),
        };
        // One can end inside what was said last.
        let at = at.max(from);
        out.push_str(&text[from..at]);
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(piece);
        if at == 0 && !text.is_empty() {
            out.push(' ');
        }
        from = at;
    }
    out.push_str(&text[from..]);
    out.trim().to_string()
}

/// `text` without `piece`, and without the space before it.
pub fn without_piece(text: &str, piece: &str) -> String {
    match text.find(piece) {
        Some(at) => {
            let before = text[..at].trim_end_matches(' ');
            let after = &text[at + piece.len()..];
            let after = if before.is_empty() {
                after.trim_start_matches(' ')
            } else {
                after
            };
            format!("{before}{after}")
        }
        None => text.to_string(),
    }
}

/// Where something with this number was drawn, in the words while the user still talks or types.
pub fn mark_piece(number: u32) -> String {
    format!("[{number}]")
}

/// The same for the area the picture at `index` shows.
pub fn area_piece(index: usize) -> String {
    format!("[area{index}]")
}

/// `text`, with the pieces above, as an agent reads it. `pictures` has the numbers drawn on each
/// picture. The first thing said about a picture names it, `[Image #1]`, and every number is
/// `(mark 2)`, as it is on the picture. A picture nothing was said about comes last.
pub fn name_pictures(text: &str, pictures: &[Vec<u32>]) -> String {
    let mut pieces: Vec<(usize, usize, String, Option<u32>)> = Vec::new();
    let mut silent = String::new();
    for (index, marks) in pictures.iter().enumerate() {
        let marks = marks.iter().map(|mark| (mark_piece(*mark), Some(*mark)));
        let all = std::iter::once((area_piece(index), None)).chain(marks);
        let found = pieces.len();
        pieces
            .extend(all.filter_map(|(piece, mark)| Some((text.find(&piece)?, index, piece, mark))));
        if pieces.len() == found {
            silent.push_str(&format!(" [Image #{}]", index + 1));
        }
    }
    pieces.sort();
    let mut text = text.to_string();
    let mut named = vec![false; pictures.len()];
    let mut last = None;
    for (_, index, piece, mark) in pieces {
        let image = format!("[Image #{}]", index + 1);
        // A number belongs to the picture named last before it.
        let name = match mark {
            Some(mark) if last == Some(index) => format!("(mark {mark})"),
            Some(mark) => format!("{image} (mark {mark})"),
            None if named[index] => String::new(),
            None => image,
        };
        if name.is_empty() {
            text = without_piece(&text, &piece);
            continue;
        }
        text = text.replacen(&piece, &name, 1);
        named[index] = true;
        last = Some(index);
    }
    format!("{text}{silent}").trim().to_string()
}

/// A part of the words as the card shows them, from either form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Word(String),
    Mark(u32),
    /// A picture of an area without a number.
    Picture,
}

/// The parts of one line, and which marks are on which picture (`[Image #n]`).
pub fn parts(line: &str) -> Vec<Part> {
    read_parts(line).0
}

pub fn marks_on_pictures(text: &str) -> Vec<(u32, Vec<u32>)> {
    read_parts(text).1
}

fn read_parts(line: &str) -> (Vec<Part>, Vec<(u32, Vec<u32>)>) {
    fn number<'a>(word: &'a str, open: &str, close: char) -> Option<(u32, &'a str)> {
        let (number, rest) = word.strip_prefix(open)?.split_once(close)?;
        Some((number.parse().ok()?, rest))
    }
    let words: Vec<&str> = line.split_whitespace().collect();
    let (mut parts, mut pictures) = (Vec::new(), Vec::<(u32, Vec<u32>)>::new());
    let mut at = 0;
    while let Some(word) = words.get(at) {
        let next = words.get(at + 1).copied().unwrap_or_default();
        let mut rest = "";
        let image = number(next, "#", ']').filter(|_| *word == "[Image");
        let mark = number(next, "", ')').filter(|_| *word == "(mark");
        if let Some((image, more)) = image {
            at += 1;
            rest = more;
            pictures.push((image, Vec::new()));
            // Its first mark stands for both.
            if words.get(at + 1) != Some(&"(mark") {
                parts.push(Part::Picture);
            }
        } else if let Some((mark, more)) = mark {
            at += 1;
            rest = more;
            parts.push(Part::Mark(mark));
            if let Some((_, marks)) = pictures.last_mut() {
                marks.push(mark);
            }
        } else if let Some((mark, more)) = number(word, "[", ']') {
            rest = more;
            parts.push(Part::Mark(mark));
        } else if let Some((_, more)) = number(word, "[area", ']') {
            rest = more;
            parts.push(Part::Picture);
        } else {
            parts.push(Part::Word(word.to_string()));
        }
        if !rest.is_empty() {
            parts.push(Part::Word(rest.to_string()));
        }
        at += 1;
    }
    (parts, pictures)
}

/// A chat the words can go to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub title: String,
    pub project: String,
    /// The computer's name, for one on another computer.
    pub computer: Option<String>,
    pub coordinator: bool,
    /// Its project's main coordinator, which gets what is said about the project.
    pub main: bool,
    /// The Ghostex Flow lane it is in, when lanes are known.
    pub lane: Option<String>,
    /// It leads that lane, so it gets what is said about the lane.
    pub leads: bool,
    /// The titles of its workers, which nobody talks to: it gets what is said to them.
    pub workers: Vec<String>,
}

/// Words in a coordinator's title that nobody says to name it.
const FILLER: [&str; 9] = [
    "coordinator",
    "pm",
    "the",
    "main",
    "v1",
    "v2",
    "v3",
    "v4",
    "chat",
];
/// "In Maestro", "for the website": a project's name after one of these names the project.
const BEFORE_PROJECT: [&str; 10] = [
    "in", "for", "on", "to", "at", "about", "from", "inside", "project", "ask",
];
/// "The Maestro coordinator": so does a project's or a lane's name before one of these.
const AFTER_PROJECT: [&str; 4] = ["project", "lane", "coordinator", "pm"];

/// Whether `name`'s words come right after each other in `text`; answers where they start.
fn find(text: &[Word], name: &[String]) -> Option<usize> {
    finds(text, name).next()
}

fn finds<'a>(text: &'a [Word], name: &'a [String]) -> impl Iterator<Item = usize> + 'a {
    let last = (text.len() + 1).saturating_sub(name.len().max(1));
    (0..last).filter(move |at| {
        !name.is_empty()
            && text[*at..]
                .iter()
                .zip(name)
                .all(|(word, name)| word.letters == *name)
    })
}

/// Whether what follows `before` is who the words are for: "send this to…", "tell the…".
fn addressed(before: &[Word]) -> bool {
    let mut before = before.iter().rev().map(|word| word.letters.as_str());
    let mut last = before.next();
    if last == Some("the") {
        last = before.next();
    }
    match last {
        Some("tell" | "ask") => true,
        Some("to") => before
            .take(4)
            .any(|word| matches!(word, "send" | "sent" | "sending" | "forward")),
        _ => false,
    }
}

/// The words of `text`, with Ghostex's own name as it is written: speech to text makes "Ghost Text"
/// of it. That is also a thing people talk about, so unless `alone` (the words are only a name) it
/// counts where a name has to stand: "send it to Ghost Text", "the Ghost Text coordinator".
///
/// CDXC:HeyGhostex 2026-12-24 WHY: "send this to the Ghostex coordinator" was written as "the Ghost Text coordinator", matched nothing, and the message went to another chat.
fn heard(text: &str, alone: bool) -> Vec<Word> {
    let mut all = Vec::new();
    for word in words(text) {
        // "GhostXPM": the name and the word after it, written as one.
        let glued = ["ghostex", "ghostx"]
            .iter()
            .find_map(|name| Some((name.len(), word.letters.strip_prefix(name)?)))
            .filter(|(_, rest)| !rest.is_empty() && *rest != "s")
            .map(|(length, rest)| (length, rest.to_string()));
        if let Some((length, rest)) = glued {
            let end = word.start + length;
            all.push(Word {
                letters: "ghostex".to_string(),
                start: word.start,
                end,
            });
            all.push(Word {
                letters: rest,
                start: end,
                end: word.end,
            });
        } else {
            all.push(word);
        }
    }
    let mut out: Vec<Word> = Vec::new();
    let mut at = 0;
    while at < all.len() {
        let name = (1..=3.min(all.len() - at))
            .filter_map(|count| {
                let letters: String = all[at..at + count]
                    .iter()
                    .map(|word| word.letters.as_str())
                    .collect();
                let sounds = sounds(&letters);
                let off = distance(&sounds, NAME);
                let near = letters.starts_with('g') && sounds.starts_with("GSTK") && off <= 1;
                near.then_some((off, count))
            })
            .min();
        let count = name.map_or(1, |(_, count)| count);
        let named = name.is_some_and(|(off, count)| {
            let next = all.get(at + count).map(|word| word.letters.as_str());
            off == 0
                || alone
                || addressed(&out)
                || next.is_some_and(|next| AFTER_PROJECT.contains(&next))
        });
        let count = if named { count } else { 1 };
        out.push(Word {
            letters: if named {
                "ghostex".to_string()
            } else {
                all[at].letters.clone()
            },
            start: all[at].start,
            end: all[at + count - 1].end,
        });
        at += count;
    }
    out
}

fn letters(name: &str) -> Vec<String> {
    words(name).into_iter().map(|word| word.letters).collect()
}

/// The chat `text` names outright, if it names exactly one: by its title ("tell the Feedback
/// Coordinator to…"), else the one that leads the lane or the project it names ("in Maestro…").
/// Anything less plain is for the small agent.
///
/// Threads have titles like "Fix the toast", which are also things to say: only "send this to…" and
/// "tell…" name one.
pub fn named<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    let said = heard(text, false);
    let mut best: Vec<&Target> = Vec::new();
    let mut length = 0;
    for target in targets {
        let title = letters(&target.title);
        let core: Vec<String> = title
            .iter()
            .filter(|word| !FILLER.contains(&word.as_str()))
            .cloned()
            .collect();
        let whole = title.len() > 1 && find(&said, &title).is_some();
        let called = finds(&said, &core).any(|at| {
            said.get(at + core.len())
                .is_some_and(|next| next.letters == "coordinator")
        });
        let told = |name: &[String]| finds(&said, name).any(|at| addressed(&said[..at]));
        if !(target.coordinator && (whole || called) || told(&title)) {
            continue;
        }
        // "The Ghostex coordinator" leads that lane; a title that only begins with it is longer.
        match core.len().max(1).cmp(&length) {
            std::cmp::Ordering::Greater => (best, length) = (vec![target], core.len().max(1)),
            std::cmp::Ordering::Equal => best.push(target),
            std::cmp::Ordering::Less => {}
        }
    }
    if !best.is_empty() {
        return (best.len() == 1).then(|| best[0]);
    }
    // A worker's name, when no chat of the user's own has it.
    let above = longest(targets, |target| {
        let titles = target.workers.iter().map(|title| letters(title));
        titles
            .filter(|title| finds(&said, title).any(|at| addressed(&said[..at])))
            .map(|title| title.len())
            .max()
    });
    if above.0 > 0 {
        return match above.1.as_slice() {
            [only] => Some(only),
            _ => None,
        };
    }
    let place = |name: &str| -> Option<usize> {
        let name = letters(name);
        let named = finds(&said, &name).any(|at| {
            let the = at > 0 && said[at - 1].letters == "the";
            let before = at
                .checked_sub(1 + usize::from(the))
                .map(|at| said[at].letters.as_str());
            let after = said.get(at + name.len()).map(|word| word.letters.as_str());
            before.is_some_and(|word| BEFORE_PROJECT.contains(&word))
                || after.is_some_and(|word| AFTER_PROJECT.contains(&word))
        });
        named.then_some(name.len())
    };
    // "The Ghostex website" is that project, and not Ghostex.
    let lanes = longest(targets, |target| {
        target
            .lane
            .as_deref()
            .filter(|_| target.leads)
            .and_then(place)
    });
    let projects = longest(targets, |target| place(&target.project));
    if lanes.0 > 0 && lanes.0 >= projects.0 {
        return match lanes.1.as_slice() {
            [only] => Some(only),
            _ => None,
        };
    }
    lead(&projects.1)
}

/// Whether `text` tells who it is for, "send this to…" or "tell…", with `target`'s name right there.
/// A name anywhere else may only be talked about: "in the same style as the one from Maestro".
pub fn addresses(text: &str, target: &Target) -> bool {
    let said = heard(text, false);
    let title = letters(&target.title);
    let core: Vec<String> = title
        .iter()
        .filter(|word| !FILLER.contains(&word.as_str()))
        .cloned()
        .collect();
    let lane = target.lane.as_deref().filter(|_| target.leads);
    let names = [title, core, letters(&target.project)]
        .into_iter()
        .chain(lane.map(letters))
        .chain(target.workers.iter().map(|title| letters(title)));
    let mut names = names.filter(|name| !name.is_empty());
    names.any(|name| finds(&said, &name).any(|at| addressed(&said[..at])))
}

/// Whether the user takes back what they said: "Send this to Maestro. No wait, …".
pub fn takes_back(text: &str) -> bool {
    const BACK: [&[&str]; 6] = [
        &["no", "wait"],
        &["no", "not"],
        &["wait", "no"],
        &["no", "sorry"],
        &["actually", "no"],
        &["i", "mean"],
    ];
    let said = words(text);
    BACK.iter().any(|back| {
        said.windows(back.len()).any(|said| {
            said.iter()
                .zip(*back)
                .all(|(said, back)| said.letters == *back)
        })
    })
}

/// The most words a name is taken apart into: "Ghost X P M".
const APART: usize = 5;
/// Fewer consonants than this sound like too many things.
const LEAST_SOUNDS: usize = 4;

/// The chats whose name, or whose project's, sounds like what the user says right after "send this
/// to…" or "tell…", when no name is there as it is written: "Kiwi Make" for Kiwimake, "cost XPM" for
/// Ghostex PM. The best fits only, by their place in `targets`; a project's name means its
/// coordinators.
pub fn sounds_like(text: &str, targets: &[Target]) -> Vec<usize> {
    let said = words(text);
    let mut best: (usize, usize, Vec<usize>) = (usize::MAX, 0, Vec::new());
    for at in (0..said.len()).filter(|at| addressed(&said[..*at])) {
        for count in 1..=APART.min(said.len() - at) {
            let joined: String = said[at..at + count]
                .iter()
                .map(|word| word.letters.as_str())
                .collect();
            let heard = sounds(&joined);
            for (index, target) in targets.iter().enumerate() {
                let project = target.coordinator.then(|| target.project.clone());
                let led = target.main.then(|| format!("{} pm", target.project));
                for name in [Some(target.title.clone()), project, led]
                    .into_iter()
                    .flatten()
                {
                    let name = letters(&name).concat();
                    let sounded = sounds(&name);
                    let off = if joined == name {
                        0
                    } else if sounded.len() < LEAST_SOUNDS || heard.is_empty() {
                        continue;
                    } else {
                        // One sound off in a long name is a slip, in a short one another word.
                        let off = distance(&heard, &sounded);
                        if off > usize::from(sounded.len() > 6) {
                            continue;
                        }
                        1 + off
                    };
                    let better = off < best.0 || off == best.0 && sounded.len() > best.1;
                    if better {
                        best = (off, sounded.len(), vec![index]);
                    } else if (off, sounded.len()) == (best.0, best.1) && !best.2.contains(&index) {
                        best.2.push(index);
                    }
                }
            }
        }
    }
    best.2
}

fn longest<'a>(
    targets: &'a [Target],
    length: impl Fn(&Target) -> Option<usize>,
) -> (usize, Vec<&'a Target>) {
    let mut best = (0, Vec::new());
    for target in targets {
        match length(target) {
            Some(length) if length > best.0 => best = (length, vec![target]),
            Some(length) if length == best.0 => best.1.push(target),
            _ => {}
        }
    }
    best
}

/// The main coordinator among the chats of one project; `None` when they are of several.
fn lead<'a>(chats: &[&'a Target]) -> Option<&'a Target> {
    let first = chats.first()?;
    if chats
        .iter()
        .any(|other| (&other.project, &other.computer) != (&first.project, &first.computer))
    {
        return None;
    }
    match chats {
        [only] => Some(only),
        several => several.iter().copied().find(|target| target.main),
    }
}

/// "Undo" and "bring back the last one", said right after the name instead of a request. Answers
/// where it should go now, which is mostly empty: "move it to the Website Coordinator".
pub fn asks_back(text: &str) -> Option<&str> {
    // What Hex wrote for a spoken "undo" of six voices. They count as one only with nothing after.
    const UNDO_HEARD: [&str; 6] = [
        "and do",
        "and oh",
        "and do that",
        "and do it",
        "on do",
        "undue",
    ];
    const ASKS: [&str; 17] = [
        "undo the last one",
        "undo that",
        "undo it",
        "undo",
        "bring back the last one",
        "bring back the last message",
        "bring the last one back",
        "bring that back",
        "bring it back",
        "take the last one back",
        "take that back",
        "take it back",
        "move the last one",
        "move that",
        "move it",
        "send the last one",
        "send it",
    ];
    let said = words(text);
    let whole: Vec<&str> = said.iter().map(|word| word.letters.as_str()).collect();
    if UNDO_HEARD.contains(&whole.join(" ").as_str()) {
        return Some("");
    }
    let ask = ASKS.iter().map(|ask| letters(ask)).find(|ask| {
        ask.len() <= said.len() && said.iter().zip(ask).all(|(word, ask)| word.letters == *ask)
    })?;
    let mut rest = &said[ask.len()..];
    if rest.first().is_some_and(|word| word.letters == "please") {
        rest = &rest[1..];
    }
    let to = match rest {
        [] if matches!(ask[0].as_str(), "send" | "move") => return None,
        [] => return Some(""),
        [some, other]
            if (some.letters.as_str(), other.letters.as_str()) == ("somewhere", "else") =>
        {
            return Some("");
        }
        [to, name, ..] if to.letters == "to" => name,
        _ => return None,
    };
    Some(text[to.start..].trim())
}

/// The one chat that `text` is the name of, and nothing else.
pub fn called<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    let mut said: Vec<String> = heard(text, true).into_iter().map(|w| w.letters).collect();
    if said.first().is_some_and(|word| word == "the") {
        said.remove(0);
    }
    if said.is_empty() {
        return None;
    }
    let only = |found: Vec<&'a Target>| match found.as_slice() {
        [only] => Some(*only),
        _ => None,
    };
    let titled = |name: &[String]| -> Vec<&'a Target> {
        targets
            .iter()
            .filter(|target| letters(&target.title) == name)
            .collect()
    };
    if let Some(target) = only(titled(&said)) {
        return Some(target);
    }
    if said.len() > 1
        && said
            .last()
            .is_some_and(|word| AFTER_PROJECT.contains(&word.as_str()) || word == "chat")
    {
        said.pop();
    }
    let core = |target: &Target| -> Vec<String> {
        letters(&target.title)
            .into_iter()
            .filter(|word| !FILLER.contains(&word.as_str()))
            .collect()
    };
    let leads: Vec<_> = targets
        .iter()
        .filter(|target| {
            target.leads && target.lane.as_deref().map(letters).as_ref() == Some(&said)
        })
        .collect();
    let of_project: Vec<_> = targets
        .iter()
        .filter(|target| letters(&target.project) == said)
        .collect();
    only(leads)
        .or_else(|| {
            let coordinators = targets.iter().filter(|target| target.coordinator);
            only(coordinators.filter(|target| core(target) == said).collect())
        })
        .or_else(|| lead(&of_project))
        .or_else(|| {
            let has = |target: &&Target| target.workers.iter().any(|title| letters(title) == said);
            only(targets.iter().filter(has).collect())
        })
}

/// `text` without the name at its start, for words that are already known to follow it: a name
/// written so strangely that [`after_name_as`] misses it still goes.
pub fn without_name<'a>(text: &'a str, like: &[String]) -> &'a str {
    if let Some(mut rest) = after_name_as(text, like, true) {
        // Said twice: the first one seemed not to be heard.
        while let Some(again) = after_name_as(rest, like, false) {
            rest = again;
        }
        return rest;
    }
    let words = words(text);
    let greeted = words
        .first()
        .is_some_and(|word| GREETINGS.contains(&word.letters.as_str()));
    let named = words
        .get(1)
        .is_some_and(|word| sounds(&word.letters).starts_with('G'));
    match (greeted, named) {
        (true, true) => {
            text[words[1].end..].trim_start_matches(|char: char| !char.is_alphanumeric())
        }
        // "Hey", and the name is still being written.
        (true, false) if words.len() == 1 => "",
        _ => text,
    }
}

const ORDINALS: [[&str; 3]; 9] = [
    ["one", "first", "1"],
    ["two", "second", "2"],
    ["three", "third", "3"],
    ["four", "fourth", "4"],
    ["five", "fifth", "5"],
    ["six", "sixth", "6"],
    ["seven", "seventh", "7"],
    ["eight", "eighth", "8"],
    ["nine", "ninth", "9"],
];

/// Said around a name or a place, and in many titles.
const AROUND_NAME: [&str; 24] = [
    "a", "an", "and", "chat", "for", "go", "goes", "in", "is", "it", "number", "of", "on", "one",
    "please", "send", "that", "the", "thread", "this", "to", "with", "yes", "ghostex",
];

/// "The second one", and nothing else.
fn place<'a>(said: &[Word], targets: &'a [Target]) -> Option<&'a Target> {
    // From the back: "the second one" says "one" too.
    let place = ORDINALS.iter().rposition(|place| {
        said.iter()
            .any(|word| place.contains(&word.letters.as_str()))
    });
    let around = |word: &str| AROUND_NAME.contains(&word) || FILLER.contains(&word);
    let only_place = said.iter().all(|word| {
        around(&word.letters)
            || ORDINALS
                .iter()
                .any(|place| place.contains(&word.letters.as_str()))
    });
    place
        .filter(|_| only_place)
        .and_then(|place| targets.get(place))
}

/// Which of the chats on screen the user said: by name, by its lane or project, or by its place.
/// `None` while it could be more than one.
pub fn chosen<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    let said = heard(text, true);
    if said.is_empty() {
        return None;
    }
    if let Some(target) = called(text, targets).or_else(|| named(text, targets)) {
        return Some(target);
    }
    if let Some(target) = place(&said, targets) {
        return Some(target);
    }
    let around = |word: &str| AROUND_NAME.contains(&word) || FILLER.contains(&word);
    // Only words that belong to one of them count.
    let names: Vec<Vec<String>> = targets
        .iter()
        .map(|target| letters(&format!("{} {}", target.title, target.project)))
        .collect();
    let mut hits = (0..targets.len()).filter(|index| {
        said.iter().any(|word| {
            !around(&word.letters)
                && names[*index].contains(&word.letters)
                && names
                    .iter()
                    .filter(|other| other.contains(&word.letters))
                    .count()
                    == 1
        })
    });
    match (hits.next(), hits.next()) {
        (Some(only), None) => targets.get(only),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is said to the picked chat: a "send it" that isn't one would send to the wrong chat.
    #[test]
    fn yes_and_no_to_the_picked_chat() {
        for yes in [
            "Send it.",
            "Sent it",
            "Send",
            "Yes, send it.",
            "Over.",
            "Okay",
        ] {
            assert!(goes_ahead(yes) && !wants_change(yes), "{yes}");
        }
        for no in [
            "No.",
            "Wait",
            "Don't send it",
            "Do not send it yet.",
            "Not that one",
            "Hold on",
            "No, wait",
        ] {
            assert!(wants_change(no) && !goes_ahead(no), "{no}");
        }
        for neither in [
            "",
            "Send it to the website",
            "and the footer is broken too",
            "I will send it tomorrow",
        ] {
            assert!(!goes_ahead(neither) && !wants_change(neither), "{neither}");
        }
        for hold in [
            "Wait.",
            "No, wait",
            "Don't send it",
            "Do not send it yet.",
            "Hold on",
        ] {
            assert!(only_waits(hold), "{hold}");
        }
        for other in ["No.", "Not that one", "Stop, wrong chat", "Change"] {
            assert!(wants_change(other) && !only_waits(other), "{other}");
        }
        assert_eq!(
            after_no("No, wait, the Website Coordinator"),
            "the Website Coordinator"
        );
        assert_eq!(after_answered("No. Send it.", "No"), "Send it.");
        assert_eq!(after_answered("No.", "No."), "");
        assert_eq!(after_answered("Send it.", ""), "Send it.");
        assert_eq!(after_answered("Don't send it.", "No."), "Don't send it.");
        assert!(refuses("No, not the Website Coordinator") && refuses("Do not"));
        assert!(!refuses("No, the Website Coordinator") && !refuses("Do it"));
        assert!(stops_short("No, don't") && !stops_short("Don't send it"));
    }

    /// Whoever goes on with the message after a pause must not pick a chat with it.
    #[test]
    fn going_on_is_no_answer() {
        let chat = |id: &str, title: &str, project: &str| Target {
            id: id.to_string(),
            title: title.to_string(),
            project: project.to_string(),
            ..Default::default()
        };
        let chats = [
            Target {
                coordinator: true,
                ..chat("1", "Website Coordinator", "website")
            },
            chat("2", "Settings page", "ghostex"),
        ];
        let id = |text: &str| answers(text, &chats).map(|chat| chat.id.as_str());
        assert_eq!(id("and the settings page too"), None);
        assert_eq!(id("the website needs it"), None);
        assert_eq!(id("The Website Coordinator."), Some("1"));
        assert_eq!(id("Yes, send it to the Website Coordinator"), Some("1"));
        assert_eq!(id("The second one"), Some("2"));
        // While the countdown runs no list is on screen, so a place in it names nothing.
        let named = |text: &str| names_only(text, &chats).map(|chat| chat.id.as_str());
        assert_eq!(named("Send it to the Website Coordinator."), Some("1"));
        assert_eq!(
            named(after_no("No, send it to the settings page")),
            Some("2")
        );
        assert_eq!(named("The second one"), None);
        assert_eq!(named("send it to the printer and wait"), None);
        assert!(is_short_answer("Settings") && is_short_answer("the settings page"));
        assert!(!is_short_answer("and the settings") && !is_short_answer("the website needs it"));
    }

    #[test]
    fn noise_says_nothing() {
        for noise in ["", "...", "Um.", "Uh, hmm.", "[BLANK_AUDIO]", "(coughs) uh"] {
            assert!(!says_something(noise), "{noise}");
        }
        assert!(says_something("Um, fix the toast"));
    }

    /// Only the last word ends a message, so these words in the middle of it are text.
    #[test]
    fn command_words_inside_a_message_are_text() {
        for text in [
            "Send it to the printer and wait for the result",
            "Move it over there",
            "The button says cancel",
            "Say no when it asks",
        ] {
            assert_eq!(ending(text), Ending::Open, "{text}");
        }
    }
}
