//! What the transcript says: whether it starts with the name, whether it ended with "over" or
//! "cancel", and where the circles go in it. The app (live words) and gxserver (the check of the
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
    let Some(last) = words.last() else {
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

/// How many words `text` has: a circle remembers this many words had been said when it was drawn.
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

/// `text` with each circle's `[Image #n]` after the word it was drawn at. `circles` are
/// `(number, words said before it)`.
pub fn with_circles(text: &str, circles: &[(u32, usize)]) -> String {
    // After the full stop or comma behind the word.
    let ends: Vec<usize> = words(text)
        .iter()
        .map(|word| {
            let rest = &text[word.end..];
            word.end + rest.find(char::is_whitespace).unwrap_or(rest.len())
        })
        .collect();
    let mut out = String::with_capacity(text.len() + circles.len() * 12);
    let mut from = 0;
    let mut circles = circles.to_vec();
    circles.sort_by_key(|(number, after)| (*after, *number));
    for (number, after) in circles {
        let at = match after {
            0 => 0,
            after => ends.get(after - 1).copied().unwrap_or(text.len()),
        };
        out.push_str(&text[from..at]);
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&format!("[Image #{number}]"));
        if at == 0 && !text.is_empty() {
            out.push(' ');
        }
        from = at;
    }
    out.push_str(&text[from..]);
    out.trim().to_string()
}

/// A coordinator the words can go to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub title: String,
    pub project: String,
    /// The computer's name, for one on another computer.
    pub computer: Option<String>,
    /// Its project's main coordinator, which gets what is said about the project.
    pub main: bool,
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

/// Whether `name`'s words come right after each other in `text`; answers where they start.
fn find(text: &[Word], name: &[String]) -> Option<usize> {
    if name.is_empty() || name.len() > text.len() {
        return None;
    }
    (0..=text.len() - name.len()).find(|at| {
        text[*at..]
            .iter()
            .zip(name)
            .all(|(word, name)| word.letters == *name)
    })
}

/// The coordinator `text` names outright, if it names exactly one: the coordinator by its title
/// ("tell the Feedback Coordinator to…"), else the main coordinator of a project ("in Maestro…").
/// Anything less plain is for the small agent.
pub fn named<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    let said = words(text);
    let letters =
        |name: &str| -> Vec<String> { words(name).into_iter().map(|w| w.letters).collect() };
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
        let called = find(&said, &core).is_some_and(|at| {
            said.get(at + core.len())
                .is_some_and(|next| next.letters == "coordinator")
        });
        if !(whole || called) {
            continue;
        }
        match core.len().max(1).cmp(&length) {
            std::cmp::Ordering::Greater => (best, length) = (vec![target], core.len().max(1)),
            std::cmp::Ordering::Equal => best.push(target),
            std::cmp::Ordering::Less => {}
        }
    }
    if !best.is_empty() {
        return (best.len() == 1).then(|| best[0]);
    }
    let mut projects: Vec<&Target> = Vec::new();
    let mut length = 0;
    for target in targets {
        let name = letters(&target.project);
        let Some(at) = find(&said, &name) else {
            continue;
        };
        let the = at > 0 && said[at - 1].letters == "the";
        let before = at
            .checked_sub(1 + usize::from(the))
            .map(|at| said[at].letters.as_str());
        let after = said.get(at + name.len()).map(|word| word.letters.as_str());
        if before.is_some_and(|word| BEFORE_PROJECT.contains(&word)) || after == Some("project") {
            // "The Ghostex website" is that project, and not Ghostex.
            match name.len().cmp(&length) {
                std::cmp::Ordering::Greater => (projects, length) = (vec![target], name.len()),
                std::cmp::Ordering::Equal => projects.push(target),
                std::cmp::Ordering::Less => {}
            }
        }
    }
    let first = projects.first()?;
    if projects
        .iter()
        .any(|other| (&other.project, &other.computer) != (&first.project, &first.computer))
    {
        return None;
    }
    match projects.as_slice() {
        [only] => Some(only),
        several => several.iter().copied().find(|target| target.main),
    }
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

const ORDINALS: [[&str; 3]; 4] = [
    ["one", "first", "1"],
    ["two", "second", "2"],
    ["three", "third", "3"],
    ["four", "fourth", "4"],
];

/// Which of the coordinators on screen the user said: by name, by its project, or by its place.
/// `None` while it could be more than one.
pub fn chosen<'a>(text: &str, targets: &'a [Target]) -> Option<&'a Target> {
    let said = words(text);
    if said.is_empty() {
        return None;
    }
    if let Some(target) = named(text, targets) {
        return Some(target);
    }
    // The name alone, which may be the start of another one's: "Ghostex" beside "Ghostex website".
    let is = |name: &str| {
        words(name)
            .iter()
            .map(|word| &word.letters)
            .eq(said.iter().map(|word| &word.letters))
    };
    let mut alone = targets
        .iter()
        .filter(|target| is(&target.project) || is(&target.title));
    if let (Some(only), None) = (alone.next(), alone.next()) {
        return Some(only);
    }
    // Only words that belong to one of them count.
    let own = |target: &Target| -> Vec<String> {
        words(&format!("{} {}", target.title, target.project))
            .into_iter()
            .map(|word| word.letters)
            .filter(|word| !FILLER.contains(&word.as_str()))
            .collect()
    };
    let names: Vec<Vec<String>> = targets.iter().map(own).collect();
    let mut hits = (0..targets.len()).filter(|index| {
        said.iter().any(|word| {
            names[*index].contains(&word.letters)
                && names
                    .iter()
                    .filter(|other| other.contains(&word.letters))
                    .count()
                    == 1
        })
    });
    match (hits.next(), hits.next()) {
        (Some(only), None) => return targets.get(only),
        (Some(_), Some(_)) => return None,
        _ => {}
    }
    if said.iter().any(|word| word.letters == "last") {
        return targets.last();
    }
    // From the back: "the second one" says "one" too.
    let place = ORDINALS.iter().rposition(|place| {
        said.iter()
            .any(|word| place.contains(&word.letters.as_str()))
    })?;
    targets.get(place)
}
