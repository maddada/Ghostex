//! What a page says, for the Live page search (server/src/page_search/): the words a reader sees,
//! its headings and questions, whether it holds a video, and the answers sent from it.

use std::path::Path;
use std::time::UNIX_EPOCH;

use serde_json::Value;

use super::{
    answers::has_real_answers,
    markup::{rendered_markup, tokens, Token},
    prepare::decode_entities,
    questions::{answered_in, attribute, written_questions},
    store::{is_page_id, read_page, read_record_uncached, visual_pages_dir},
};

/// More of a page than this is not searched; the longest real one has a fifth of it.
const BODY_MAX_BYTES: usize = 400_000;

/// One page's files: its id, and a stamp each for the record and the page that change with them.
pub(crate) struct PageFiles {
    pub(crate) id: String,
    pub(crate) record_stamp: String,
    pub(crate) page_stamp: String,
}

#[derive(Default)]
pub(crate) struct PageWords {
    /// Headings and questions, a line each.
    pub(crate) heads: String,
    /// Everything else a reader sees, and what its pictures show in words.
    pub(crate) body: String,
    pub(crate) asks: bool,
    pub(crate) video: bool,
}

pub(crate) struct PageRecord {
    pub(crate) title: String,
    pub(crate) created_at: String,
    pub(crate) session_ref: String,
    /// Neither replaced nor withdrawn, and with a title.
    pub(crate) shown: bool,
    pub(crate) answered: bool,
    /// The user's notes, then what they picked.
    pub(crate) answers: String,
}

/// An error when the folder could not be read, which is not the same as no pages.
pub(crate) fn page_files(gxserver_state_dir: &Path) -> std::io::Result<Vec<PageFiles>> {
    let dir = visual_pages_dir(gxserver_state_dir);
    let stamp = |file: Option<std::fs::Metadata>| {
        file.map_or_else(String::new, |file| {
            let written = (file.modified().ok())
                .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |at| at.as_nanos());
            format!("{written}:{}", file.len())
        })
    };
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries.collect::<std::io::Result<Vec<_>>>()?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    Ok(entries
        .into_iter()
        .filter_map(|entry| {
            let name = entry.file_name();
            let id = name.to_str()?.strip_suffix(".json")?;
            is_page_id(id).then(|| PageFiles {
                id: id.to_string(),
                record_stamp: stamp(entry.metadata().ok()),
                page_stamp: stamp(std::fs::metadata(dir.join(format!("{id}.html"))).ok()),
            })
        })
        .collect())
}

pub(crate) fn page_record(gxserver_state_dir: &Path, id: &str) -> Option<PageRecord> {
    let record = read_record_uncached(gxserver_state_dir, id)?;
    let text = |key: &str| record[key].as_str().unwrap_or_default().trim().to_string();
    let title = text("title");
    let answered = answered_in(&record) && has_real_answers(&record);
    Some(PageRecord {
        shown: record["retiredAt"].is_null() && !title.is_empty(),
        title,
        created_at: text("createdAt"),
        session_ref: text("sessionRef"),
        answers: if answered {
            answer_text(std::slice::from_ref(&record["answers"]))
        } else {
            answer_text(&sent_on_their_own(&record))
        },
        answered,
    })
}

/// The answers of the cards sent with "Send this one" (cards.rs), while the page waits for the rest.
fn sent_on_their_own(record: &Value) -> Vec<Value> {
    let cards = record[super::cards::RECORD_KEY].as_object();
    (cards.into_iter().flat_map(|cards| cards.values()))
        .map(|card| card["answers"].clone())
        .collect()
}

/// What was typed first, so a snippet starts with the user's own words; the names of what was
/// picked after it.
fn answer_text(answers: &[Value]) -> String {
    let (mut typed, mut picked) = (Vec::new(), Vec::new());
    let answers = answers.iter().filter_map(Value::as_object);
    for value in answers.flat_map(|all| all.values()) {
        let values = match value {
            Value::Array(values) => values.as_slice(),
            value => std::slice::from_ref(value),
        };
        for text in values.iter().filter_map(Value::as_str).map(str::trim) {
            if text.contains(char::is_whitespace) {
                typed.push(text);
            } else if !text.is_empty() {
                picked.push(text);
            }
        }
    }
    typed.extend(picked);
    typed.join("\n")
}

pub(crate) fn page_words(gxserver_state_dir: &Path, id: &str) -> Option<PageWords> {
    let html = read_page(gxserver_state_dir, id)?;
    Some(words_of(&String::from_utf8_lossy(&html)))
}

fn words_of(html: &str) -> PageWords {
    let markup = rendered_markup(html);
    let markup = markup.as_ref();
    let mut words = PageWords {
        asks: !written_questions(html).is_empty(),
        ..PageWords::default()
    };
    let mut heading = false;
    let mut at = 0;
    let add = |heading: bool, text: &str, words: &mut PageWords| {
        let out = if heading {
            &mut words.heads
        } else {
            &mut words.body
        };
        if out.len() >= BODY_MAX_BYTES {
            return;
        }
        for word in decode_entities(text).split_whitespace() {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push(' ');
            }
            out.push_str(word);
        }
    };
    let is_heading = |name: &str| matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
    for token in tokens(markup) {
        match token {
            Token::Start(tag) => {
                add(heading, &markup[at..tag.start], &mut words);
                at = tag.end;
                heading |= is_heading(&tag.name);
                words.video |= tag.name == "video";
                if tag.name == "gx-question" {
                    if let Some(title) = attribute(tag.head, "title") {
                        words.heads.push('\n');
                        add(true, &title, &mut words);
                        words.heads.push('\n');
                    }
                } else if let Some(alt) = attribute(tag.head, "alt") {
                    add(false, &alt, &mut words);
                }
            }
            Token::End(tag) => {
                add(heading, &markup[at..tag.start], &mut words);
                at = tag.end;
                if is_heading(&tag.name) {
                    heading = false;
                    words.heads.push('\n');
                }
            }
            Token::Comment(range) => {
                add(heading, &markup[at..range.start], &mut words);
                at = range.end;
            }
            Token::RawText => {}
        }
    }
    add(heading, &markup[at..], &mut words);
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_page_is_read_as_its_reader_sees_it() {
        let words = words_of(
            "<!doctype html><title>T</title><style>.video{}</style><script>const film='<p>no</p>'</script>\
             <!-- hidden --><h2>The <b>phone</b> film</h2><p>Tom &amp; Jerry</p><img alt=\"A red door\" src=\"data:image/png;base64,AAAA\">\
             <video src=\"x.mp4\"></video><gx-questions><gx-question name=\"a\" title=\"Post it?\"><gx-choice value=\"y\">Yes</gx-choice></gx-question></gx-questions>",
        );
        assert_eq!(
            words.heads.split_whitespace().collect::<Vec<_>>().join(" "),
            "The phone film Post it?"
        );
        assert_eq!(words.body, "Tom & Jerry A red door Yes");
        assert!(words.video && words.asks);
    }

    #[test]
    fn typed_answers_come_before_picks() {
        let answers =
            json!({ "way": "group", "way (note)": "post it on my youtube", "what": ["a", "b"] });
        let text = answer_text(&[answers]);
        assert!(text.starts_with("post it on my youtube\n"), "{text}");
        assert!(text.contains("group") && text.contains('b'));
    }
}
