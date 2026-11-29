//! An opened web or file search: its results as rows instead of the raw output.
//!
//! CDXC:SessionChat 2026-11-28 DECISION: User, on the search results page (Q5378): web search results as "Title and site only" (Q129), "but pls allow clicking to expand to see that description u showed and lets please make the style match one of the existing ui we have", and the file search list as drawn (Q130). An opened "Searched the web for" row lists each result as one row (the title, its site on the right) that a click opens onto the result's snippet, when the search gave one, and its link, which opens the page; an opened "Searched for" or "Found files" row lists the files it found, each with how many lines matched when the output says, and a click opens the file at its first match, with the file menu on a right click. Both lists wear the rows of an opened "Edited N files" fold (desktop `file_fold_entry_row`, phone `FileChanges.tsx`). An output these readers cannot read whole keeps today's raw Result block. The renderers only draw this: desktop `native_chat/search_results.rs`, phone `SearchResults.tsx`.

use serde_json::{json, Value};

use crate::transcript::file_change_rows::file_change_path_parts;
use crate::transcript::jsstr::{collapse_whitespace, js_trim};
use crate::transcript::tool_fold::ToolPair;
use crate::transcript::tool_label::tool_label;
use crate::transcript::tool_summary::truncate_tool_preview;

/// How many rows a list shows before its "Show all" button.
pub const SHOWN_RESULTS: usize = 20;
/// The most rows a list carries at all.
const MAX_RESULTS: usize = 200;
/// How far into an output the readers look.
const SCAN_BYTES: usize = 128 * 1024;
const SNIPPET_LENGTH: usize = 320;
const TITLE_LENGTH: usize = 160;

/// The `searchResults` of an open tool row's detail, or `None` when the call is no search or its
/// output does not read as a list.
pub fn search_results(pair: &ToolPair<'_>, working_directory: Option<&str>) -> Option<Value> {
    if pair.result_is_error() {
        return None;
    }
    let name = pair.call_name()?;
    let input = pair.call_input().unwrap_or(&Value::Null);
    let verb = tool_label(name, input, working_directory, true)?.verb?;
    let output = readable_output(pair.result_output()?);
    let (kind, items, many) = match verb {
        "Searched the web for" => ("web", web_results(output), "results"),
        "Searched for" | "Found files" => (
            "files",
            file_results(output, input, working_directory)?,
            "files",
        ),
        _ => return None,
    };
    if items.is_empty() {
        return None;
    }
    let total = items.len();
    let show_all_label = format!("Show all {total} {many}");
    Some(json!({
        "kind": kind,
        "items": items,
        "shown": SHOWN_RESULTS,
        "showAllLabel": show_all_label,
    }))
}

/// The part of an output a list reads: the kept head of a cut one, past the lines a Codex script or
/// command opens with.
fn readable_output(output: &str) -> &str {
    let output = output
        .split(crate::transcript::output_cut::SENTINEL)
        .next()
        .unwrap_or(output);
    let mut end = output.len().min(SCAN_BYTES);
    while !output.is_char_boundary(end) {
        end -= 1;
    }
    let output = &output[..end];
    let first = output.lines().next().unwrap_or_default();
    let preamble = [
        "Script completed",
        "Chunk ID:",
        "Command:",
        "Wall time:",
        "Process exited",
        "Exit code",
    ]
    .iter()
    .any(|prefix| first.starts_with(prefix));
    if preamble {
        if let Some(at) = output.find("\nOutput:") {
            return output[at + "\nOutput:".len()..].trim_start_matches(['\r', '\n']);
        }
    }
    output
}

// ---------------------------------------------------------------------------
// Web
// ---------------------------------------------------------------------------

struct WebResult {
    title: String,
    url: String,
    snippet: String,
}

fn web_results(output: &str) -> Vec<Value> {
    let mut found = json_web_results(output);
    if found.is_empty() {
        found = labelled_web_results(output);
    }
    if found.is_empty() {
        found = numbered_web_results(output);
    }
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|result| seen.insert(result.url.clone()))
        .take(MAX_RESULTS)
        .map(|result| {
            let site = site_of(&result.url);
            let title = if result.title.is_empty() {
                site.clone()
            } else {
                result.title
            };
            json!({
                "title": title,
                "site": site,
                "url": result.url,
                "snippet": result.snippet,
            })
        })
        .collect()
}

fn clean(text: &str, length: usize) -> String {
    truncate_tool_preview(js_trim(&collapse_whitespace(text)), length)
}

fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://")
}

fn field<'a>(object: &'a serde_json::Map<String, Value>, keys: &[&str]) -> &'a str {
    keys.iter()
        .find_map(|key| object.get(*key).and_then(Value::as_str))
        .unwrap_or_default()
}

/// Every JSON object in the output that names a page: Claude's `Links: [{"title","url"}]` and the
/// JSON replies of other search tools, read one object at a time so a cut list still reads.
fn json_web_results(output: &str) -> Vec<WebResult> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = output[at..].find('{') {
        let start = at + offset;
        let mut stream = serde_json::Deserializer::from_str(&output[start..]).into_iter::<Value>();
        match stream.next() {
            Some(Ok(Value::Object(object))) => {
                let url = field(&object, &["url", "link", "href", "uri"]);
                if is_web_url(url) {
                    found.push(WebResult {
                        title: clean(field(&object, &["title", "name"]), TITLE_LENGTH),
                        url: url.to_string(),
                        snippet: clean(
                            field(
                                &object,
                                &[
                                    "snippet",
                                    "description",
                                    "summary",
                                    "content",
                                    "text",
                                    "highlight",
                                ],
                            ),
                            SNIPPET_LENGTH,
                        ),
                    });
                    at = start + stream.byte_offset();
                    if found.len() >= MAX_RESULTS {
                        break;
                    }
                    continue;
                }
                at = start + 1;
            }
            _ => at = start + 1,
        }
    }
    found
}

/// "Title: …", "URL: …" and a "Text:"/"Snippet:" line per result, the way Exa-style tools print.
fn labelled_web_results(output: &str) -> Vec<WebResult> {
    let mut found: Vec<WebResult> = Vec::new();
    let mut title = String::new();
    for line in output.lines().map(js_trim) {
        let (label, value) = match line.split_once(':') {
            Some((label, value)) => (label.to_ascii_lowercase(), js_trim(value)),
            None => continue,
        };
        match label.as_str() {
            "title" => title = clean(value, TITLE_LENGTH),
            "url" | "link" if is_web_url(value) => found.push(WebResult {
                title: std::mem::take(&mut title),
                url: value.to_string(),
                snippet: String::new(),
            }),
            "text" | "snippet" | "description" | "summary" | "content" => {
                if let Some(last) = found.last_mut().filter(|last| last.snippet.is_empty()) {
                    last.snippet = clean(value, SNIPPET_LENGTH);
                }
            }
            _ => {}
        }
    }
    found
}

/// "[1] Title (https://…)" source lines.
fn numbered_web_results(output: &str) -> Vec<WebResult> {
    output
        .lines()
        .map(js_trim)
        .filter_map(|line| {
            let rest = line.strip_prefix('[')?;
            let (number, rest) = rest.split_once(']')?;
            number.parse::<usize>().ok()?;
            let rest = rest.strip_suffix(')')?;
            let (title, url) = rest.rsplit_once('(')?;
            is_web_url(url).then(|| WebResult {
                title: clean(title, TITLE_LENGTH),
                url: url.to_string(),
                snippet: String::new(),
            })
        })
        .collect()
}

/// "aws.amazon.com" for "https://www.aws.amazon.com/builders/…".
fn site_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host = host.rsplit_once('@').map(|(_, host)| host).unwrap_or(host);
    let host = host.split(':').next().unwrap_or(host);
    host.strip_prefix("www.")
        .unwrap_or(host)
        .to_ascii_lowercase()
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

struct FileResult {
    path: String,
    matches: usize,
    counted: bool,
    line: Option<usize>,
}

fn looks_like_path(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && !text.contains(char::is_whitespace)
        && !text.contains("://")
        && (text.contains('/') || text.contains('.'))
}

/// `path:N:text` (a match on line N), `path:N` (N matches), or `path:text` (a match).
enum Line<'a> {
    Match(&'a str, Option<usize>),
    Count(&'a str, usize),
    File(&'a str),
    Context,
}

fn digits_then<'a>(text: &'a str, separator: char) -> Option<(usize, &'a str)> {
    let count = text.bytes().take_while(u8::is_ascii_digit).count();
    if count == 0 {
        return None;
    }
    let number = text[..count].parse().ok()?;
    let rest = &text[count..];
    if rest.is_empty() {
        return Some((number, rest));
    }
    rest.strip_prefix(separator).map(|rest| (number, rest))
}

fn classify<'a>(line: &'a str, single_file: Option<&'a str>) -> Option<Line<'a>> {
    // A search of one file prints its lines without the path: "12:text".
    if let Some(file) = single_file {
        if let Some((number, _)) = digits_then(line, ':').filter(|(_, rest)| !rest.is_empty()) {
            return Some(Line::Match(file, Some(number)));
        }
        if digits_then(line, '-').is_some() {
            return Some(Line::Context);
        }
    }
    if let Some((path, rest)) = line.split_once(':') {
        if looks_like_path(path) {
            return Some(match digits_then(rest, ':') {
                Some((number, "")) if !rest.ends_with(':') => Line::Count(path, number),
                Some((number, _)) => Line::Match(path, Some(number)),
                None => Line::Match(path, None),
            });
        }
    }
    if looks_like_path(line) {
        return Some(Line::File(line));
    }
    // Context lines around a match: "path-11-text".
    let (path, rest) = line.split_once('-')?;
    (looks_like_path(path) && digits_then(rest, '-').is_some()).then_some(Line::Context)
}

/// The files a search found, or `None` when a line of its output reads as something else.
fn file_results(
    output: &str,
    input: &Value,
    working_directory: Option<&str>,
) -> Option<Vec<Value>> {
    let single_file = ["path", "file", "file_path"]
        .iter()
        .find_map(|key| input.get(*key).and_then(Value::as_str))
        .filter(|path| {
            let last = path.rsplit(['/', '\\']).next().unwrap_or(path);
            last.contains('.') && !last.starts_with('.')
        });
    let mut files: Vec<FileResult> = Vec::new();
    for (index, line) in output.lines().map(js_trim).enumerate() {
        if line.starts_with("<system-reminder>") {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if line.is_empty()
            || line == "--"
            || line.starts_with('[')
            || (index == 0 && line.starts_with("Found "))
            || (lower.starts_with("found ") && lower.contains("total"))
        {
            continue;
        }
        if lower.starts_with("no ") && (lower.contains("found") || lower.contains("match")) {
            return None;
        }
        let (path, matches, line_number) = match classify(line, single_file)? {
            Line::Context => continue,
            Line::Match(path, number) => (path, 1, number),
            Line::Count(path, count) => (path, count, None),
            Line::File(path) => (path, 0, None),
        };
        let counted = matches > 0;
        match files.iter_mut().find(|file| file.path == path) {
            Some(file) => {
                file.matches += matches;
                file.counted |= counted;
                file.line = file.line.or(line_number);
            }
            None => {
                if files.len() >= MAX_RESULTS {
                    continue;
                }
                files.push(FileResult {
                    path: path.to_string(),
                    matches,
                    counted,
                    line: line_number,
                })
            }
        }
    }
    Some(
        files
            .into_iter()
            .map(|file| {
                let path = absolute(&file.path, working_directory);
                let parts = file_change_path_parts(&path, working_directory, None);
                let meta = match (file.counted, file.matches) {
                    (false, _) => String::new(),
                    (true, 1) => "1 match".to_string(),
                    (true, count) => format!("{count} matches"),
                };
                let href = match file.line {
                    Some(line) => format!("{path}:{line}"),
                    None => path.clone(),
                };
                json!({
                    "path": path,
                    "filename": parts.filename,
                    "parent": parts.parent,
                    "meta": meta,
                    "href": href,
                })
            })
            .collect(),
    )
}

fn absolute(path: &str, working_directory: Option<&str>) -> String {
    let path = path.strip_prefix("./").unwrap_or(path);
    match working_directory {
        Some(directory) if !path.starts_with('/') && !path.starts_with('~') => {
            format!("{}/{path}", directory.trim_end_matches('/'))
        }
        _ => path.to_string(),
    }
}
