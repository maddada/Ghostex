//! "Did you mean" for a setting or shortcut name nobody has.

/// Up to eight names that look like `query`, the closest first. Each candidate is an id and its
/// title; the id comes back.
///
/// CDXC:Cli 2026-12-25 DECISION:
/// User: "Ghostex guesses only names that look alike." Any name with the typed letters somewhere inside used to be offered, so `ghostex settings get nope` asked whether `mediaGenOpenrouterKey` was meant ("Ge-nOpe-nrouter"). A name looks alike when the typed text begins one of its words or is a typo away.
pub(super) fn look_alikes<'a>(
    query: &str,
    candidates: impl Iterator<Item = (&'a str, &'a str)>,
) -> Vec<&'a str> {
    let query = compact(query);
    let length = query.chars().count();
    if length < 2 {
        return Vec::new();
    }
    let mut found: Vec<(usize, &str)> = candidates
        .filter_map(|(id, title)| {
            [id, title]
                .into_iter()
                .filter_map(|name| difference(&query, length, name))
                .min()
                .map(|difference| (difference, id))
        })
        .collect();
    found.sort_unstable();
    found.truncate(8);
    found.into_iter().map(|(_, id)| id).collect()
}

/// How far `name` is from the typed text, or `None` when they do not look alike.
fn difference(query: &str, length: usize, name: &str) -> Option<usize> {
    let words = words(name);
    let whole = words.concat();
    // One typo in a short name, up to three in a long one.
    let typos = edits(query, &whole);
    if typos <= (length / 4).clamp(1, 3) && length > 2 {
        return Some(typos);
    }
    if (0..words.len()).any(|start| words[start..].concat().starts_with(query)) {
        return Some(4);
    }
    (length >= 5 && words.iter().any(|word| edits(query, word) <= 1)).then_some(5)
}

fn compact(text: &str) -> String {
    words(text).concat()
}

/// The words of `sidebarTheme`, `sidebar-theme` or `Sidebar theme`, in lower case.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut previous: Option<char> = None;
    for letter in text.chars() {
        if letter.is_alphanumeric() {
            let starts = match previous {
                Some(before) => {
                    !before.is_alphanumeric() || letter.is_uppercase() && !before.is_uppercase()
                }
                None => true,
            };
            if starts {
                words.push(String::new());
            }
            if let Some(word) = words.last_mut() {
                word.extend(letter.to_lowercase());
            }
        }
        previous = Some(letter);
    }
    words
}

/// Letters to add, drop or change to get from `a` to `b`; two swapped letters count as one.
fn edits(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for j in 0..=b.len() {
        rows[0][j] = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let changed = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + changed);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}
