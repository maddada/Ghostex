//! `{a,b}` in a word: the words the shell makes of it (reader.rs).

/// How many words one `{a,b}` word may become.
const MAX_BRACE_WORDS: usize = 32;

/// The words `{a,b}` makes of one word (a quoted brace or comma is text), and whether it holds a
/// `{a..b}` range, which this does not expand.
pub(super) fn expand_braces(chars: &[(char, bool)]) -> (Vec<String>, bool) {
    let mut done = Vec::new();
    let mut unknown = false;
    let mut waiting = vec![chars.to_vec()];
    while let Some(item) = waiting.pop() {
        let text = |item: &[(char, bool)]| item.iter().map(|(c, _)| *c).collect::<String>();
        if done.len() + waiting.len() >= MAX_BRACE_WORDS {
            unknown = true;
            done.push(text(&item));
            continue;
        }
        let Some((open, close, commas)) = brace_group(&item) else {
            unknown |= has_brace_range(&item);
            done.push(text(&item));
            continue;
        };
        // Never more words than the cap, however many commas one group holds.
        if done.len() + waiting.len() + commas.len() + 1 > MAX_BRACE_WORDS {
            unknown = true;
            done.push(text(&item));
            continue;
        }
        let mut edges = vec![open];
        edges.extend(commas);
        edges.push(close);
        // Pushed last to first, so the words come out in the order written.
        for pair in edges.windows(2).rev() {
            let mut choice = item[..open].to_vec();
            choice.extend_from_slice(&item[pair[0] + 1..pair[1]]);
            choice.extend_from_slice(&item[close + 1..]);
            waiting.push(choice);
        }
    }
    (done, unknown)
}

/// The first `{…,…}` of a word: where it opens and closes, and its commas.
fn brace_group(item: &[(char, bool)]) -> Option<(usize, usize, Vec<usize>)> {
    for open in 0..item.len() {
        if item[open] != ('{', false) {
            continue;
        }
        let mut depth = 1;
        let mut commas = Vec::new();
        for (offset, entry) in item[open + 1..].iter().enumerate() {
            let at = open + 1 + offset;
            match entry {
                ('{', false) => depth += 1,
                ('}', false) => {
                    depth -= 1;
                    if depth == 0 {
                        if !commas.is_empty() {
                            return Some((open, at, commas));
                        }
                        break;
                    }
                }
                (',', false) if depth == 1 => commas.push(at),
                _ => {}
            }
        }
    }
    None
}

fn has_brace_range(item: &[(char, bool)]) -> bool {
    let Some(open) = item.iter().position(|entry| *entry == ('{', false)) else {
        return false;
    };
    let rest = &item[open..];
    rest.windows(2)
        .any(|pair| pair[0].0 == '.' && pair[1].0 == '.')
        && rest.contains(&('}', false))
}
