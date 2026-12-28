//! The words a search for one word also looks for.

/// Words people use for the same thing. A short fixed list: every entry was checked against real
/// pages, and a longer one finds more pages than anyone wants.
const RELATED: [&[&str]; 4] = [
    &["video", "film", "movie", "clip", "recording"],
    &["homepage", "website", "landing"],
    &["picture", "image", "screenshot", "photo"],
    &["phone", "mobile", "iphone", "android"],
];

/// What one typed word looks for: itself first (without a plural s), then its related words.
pub(super) struct Sought {
    pub words: Vec<String>,
    /// The word means a video, which a page can hold without saying so.
    pub video: bool,
}

pub(super) fn sought(term: &str) -> Sought {
    let one = match term.strip_suffix('s') {
        Some(one) if term.len() > 4 && !one.ends_with('s') => one,
        _ => term,
    };
    match RELATED.iter().position(|family| family.contains(&one)) {
        Some(at) => {
            let mut words = vec![one.to_string()];
            words.extend(
                (RELATED[at].iter())
                    .filter(|word| **word != one)
                    .map(|word| word.to_string()),
            );
            Sought {
                words,
                video: at == 0,
            }
        }
        None => Sought {
            words: vec![one.to_string()],
            video: false,
        },
    }
}
