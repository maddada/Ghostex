//! The way back from broadcast_mask.rs: a sent card's answer the reader changed while Broadcast mode
//! was on, with what the page hid from them put back, so the agent never gets the mask's dots.
//!
//! CDXC:ScreenshotMode 2026-12-24 DECISION:
//! User, asked what should happen to a change whose hidden part can't be told (Q2586, over "Don't send it, say why"): "Send the dots anyway". So a change is never refused and shows no message: what can be told is put back, the rest goes as the dots the reader saw.
//!
//! CDXC:ScreenshotMode 2026-12-24 WHY:
//! A mask says too little to be looked up on its own (two emails can look the same masked, and `~` is also typed). What the reader left untouched at the start and the end of the text decides first, and a mask in the changed part is put back only when it can mean one thing. When it can mean two, it stays dots: the agent must not act on somebody else's address.

use ghostex_gx_chat_core::screen_mask::{apply_spans, screen_spans_with, KnownValue, MaskStyle};
use serde_json::{Map, Value};

/// The home folder's mask, the only one that is also typed.
const HOME: &str = "~";

/// One hidden part of a sent text.
struct Hidden {
    /// Where its mask sits in the text as the page showed it.
    start: usize,
    end: usize,
    mask: String,
    was: String,
}

/// A sent text as the page showed it, and what it hid there.
struct Shown<'a> {
    was: &'a str,
    text: String,
    hidden: Vec<Hidden>,
}

impl<'a> Shown<'a> {
    fn new(was: &'a str, known: &[KnownValue]) -> Self {
        let mut shown = Self {
            was,
            text: String::with_capacity(was.len()),
            hidden: Vec::new(),
        };
        let mut cursor = 0;
        for mut span in screen_spans_with(was, known) {
            if span.start < cursor || span.end > was.len() {
                continue;
            }
            shown.text.push_str(&was[cursor..span.start]);
            let body = &was[span.start..span.end];
            cursor = span.end;
            (span.start, span.end) = (0, body.len());
            let mask = apply_spans(body, &[span], MaskStyle::Fixed);
            let start = shown.text.len();
            shown.text.push_str(&mask);
            shown.hidden.push(Hidden {
                start,
                end: shown.text.len(),
                mask,
                was: body.to_string(),
            });
        }
        shown.text.push_str(&was[cursor..]);
        shown
    }

    /// `edited` (this text changed by the reader) with its masks put back. `others` are the card's
    /// other sent texts, for a mask that was moved here from one of them.
    fn restore(&self, edited: &str, others: &[Shown<'_>]) -> String {
        if edited == self.text {
            return self.was.to_string();
        }
        // What the reader left alone: the same start and the same end, without cutting a mask.
        let mut head = common_prefix(&self.text, edited);
        let mut tail = common_suffix(&self.text[head..], &edited[head..]);
        for hidden in &self.hidden {
            if hidden.start < head && head < hidden.end {
                head = hidden.start;
            }
            let tail_at = self.text.len() - tail;
            if hidden.start < tail_at && tail_at < hidden.end {
                tail = self.text.len() - hidden.end;
            }
        }
        let tail_at = self.text.len() - tail;
        let changed = &edited[head..edited.len() - tail];
        let (kept_first, rest): (Vec<_>, Vec<_>) =
            self.hidden.iter().partition(|hidden| hidden.end <= head);
        let (kept_last, touched): (Vec<_>, Vec<_>) =
            rest.into_iter().partition(|hidden| hidden.start >= tail_at);

        // Two different texts under one mask: once either was touched, which one is still there
        // can't be seen, so both stay masked.
        let unclear = |mask: &str| {
            touched.iter().any(|hidden| hidden.mask == mask)
                && meaning(mask, &self.hidden, &[]).is_none()
        };
        let mut out = String::with_capacity(self.was.len() + changed.len());
        put_back(&mut out, &self.text, 0..head, &kept_first, &unclear);
        let homes = touched.iter().filter(|hidden| hidden.mask == HOME).count();
        out.push_str(&reveal(changed, &self.hidden, others, homes));
        let end = tail_at..self.text.len();
        put_back(&mut out, &self.text, end, &kept_last, &unclear);
        out
    }
}

/// `text[range]` with each of `hidden` (all inside it) as it was sent, but for the `unclear` masks.
fn put_back(
    out: &mut String,
    text: &str,
    range: std::ops::Range<usize>,
    hidden: &[&Hidden],
    unclear: &dyn Fn(&str) -> bool,
) {
    let mut cursor = range.start;
    for hidden in hidden {
        out.push_str(&text[cursor..hidden.start]);
        out.push_str(if unclear(&hidden.mask) {
            &hidden.mask
        } else {
            &hidden.was
        });
        cursor = hidden.end;
    }
    out.push_str(&text[cursor..range.end]);
}

/// Text the reader wrote or moved, each mask in it as what it hid: in the text itself (`own`), else
/// in the card's other texts. `homes` is how many home folders the changed part held: a `~` is put
/// back only while there are exactly as many, or it may be one the reader typed.
fn reveal(text: &str, own: &[Hidden], others: &[Shown<'_>], homes: usize) -> String {
    let mut masks: Vec<&str> = own
        .iter()
        .chain(others.iter().flat_map(|shown| &shown.hidden))
        .map(|hidden| hidden.mask.as_str())
        .collect();
    // The longest first: a key's mask holds the plain one.
    masks.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    masks.dedup();
    let homes_kept = text
        .match_indices(HOME)
        .filter(|(at, _)| is_home(text, *at))
        .count();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(next) = text[at..].chars().next() {
        let found = masks.iter().find(|mask| {
            text[at..].starts_with(**mask)
                && (**mask != HOME || (is_home(text, at) && homes > 0 && homes_kept == homes))
        });
        if let Some(mask) = found {
            out.push_str(meaning(mask, own, others).unwrap_or(mask));
            at += mask.len();
        } else {
            out.push(next);
            at += next.len_utf8();
        }
    }
    out
}

/// The one text `mask` stands for, in the text itself, else in the card's other texts.
fn meaning<'a>(mask: &str, own: &'a [Hidden], others: &'a [Shown<'_>]) -> Option<&'a str> {
    let one = |mut all: Vec<&'a str>| {
        all.sort_unstable();
        all.dedup();
        (!all.is_empty()).then(|| (all.len() == 1).then_some(all[0]))
    };
    let of = |hidden: &'a Hidden| (hidden.mask == mask).then_some(hidden.was.as_str());
    one(own.iter().filter_map(of).collect())
        .or_else(|| {
            let hidden = others.iter().flat_map(|shown| &shown.hidden);
            one(hidden.filter_map(of).collect())
        })
        .flatten()
}

/// Whether the `~` at `at` stands for a home folder: on its own or before a path, never "~5 min".
fn is_home(text: &str, at: usize) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '~';
    !text[..at].chars().next_back().is_some_and(word)
        && !text[at + HOME.len()..]
            .chars()
            .next()
            .is_some_and(|c| word(c) || c.is_whitespace())
}

/// How many bytes `a` and `b` share at the start, whole characters only.
fn common_prefix(a: &str, b: &str) -> usize {
    a.chars()
        .zip(b.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum()
}

fn common_suffix(a: &str, b: &str) -> usize {
    a.chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum()
}

/// The changed answers of a sent card with what the page hid put back. `sent` are the answers the
/// card holds.
pub(super) fn unmask_answers(
    answers: &mut Map<String, Value>,
    sent: &Map<String, Value>,
    known: &[KnownValue],
) {
    let mut texts = Vec::new();
    for value in sent.values() {
        shown_texts(value, known, &mut texts);
    }
    for (key, answer) in answers.iter_mut() {
        restore_value(answer, sent.get(key), known, &texts);
    }
}

fn shown_texts<'a>(value: &'a Value, known: &[KnownValue], out: &mut Vec<Shown<'a>>) {
    match value {
        Value::String(text) => out.push(Shown::new(text, known)),
        Value::Array(items) => items.iter().for_each(|item| shown_texts(item, known, out)),
        Value::Object(entries) => entries
            .values()
            .for_each(|entry| shown_texts(entry, known, out)),
        _ => {}
    }
}

fn restore_value(
    value: &mut Value,
    was: Option<&Value>,
    known: &[KnownValue],
    texts: &[Shown<'_>],
) {
    match value {
        Value::String(text) => {
            *text = match was {
                Some(Value::String(was)) => Shown::new(was, known).restore(text, texts),
                // A pick of a list, or a text whose question now also has a pick.
                _ => {
                    let same: Vec<_> = texts.iter().filter(|shown| shown.text == *text).collect();
                    match same.first() {
                        Some(first) if same.iter().all(|shown| shown.was == first.was) => {
                            first.was.to_string()
                        }
                        Some(_) => return,
                        None => reveal(text, &[], texts, 0),
                    }
                }
            };
        }
        Value::Array(items) => {
            for item in items {
                restore_value(item, None, known, texts);
            }
        }
        Value::Object(entries) => {
            for (key, entry) in entries {
                let was = was.and_then(|was| was.get(key));
                restore_value(entry, was, known, texts);
            }
        }
        _ => {}
    }
}
