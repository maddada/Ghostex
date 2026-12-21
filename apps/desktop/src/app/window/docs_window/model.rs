//! What the Docs window draws, read from gxserver's `/api/docs` (server/src/docs_site/mod.rs):
//! the docs' sections with their pages, and the search's results.

use serde_json::Value;

/// The docs site the window shows.
pub(crate) const DOCS_SITE: &str = "https://ghostex.dev/docs";

pub(crate) struct DocsGroup {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) pages: Vec<DocsPage>,
}

pub(crate) struct DocsPage {
    /// The page's path under the site, `""` for the start page.
    pub(crate) route: String,
    pub(crate) title: String,
    /// The one-line summary under the title.
    pub(crate) description: String,
    /// Everything under the title, in page order: the opening text, then each heading's part.
    pub(crate) parts: Vec<DocsPart>,
    /// Its `##` headings: anchor and title.
    pub(crate) sections: Vec<(String, String)>,
}

/// The text above the first heading, or one heading and the text under it.
pub(crate) struct DocsPart {
    /// The heading's anchor, `""` for the opening text.
    pub(crate) id: String,
    pub(crate) heading: String,
    /// 2 for `##`, 3 for `###`.
    pub(crate) level: u8,
    pub(crate) blocks: Vec<DocsBlock>,
}

pub(crate) enum DocsBlock {
    Markdown(gpui::SharedString),
    /// Numbered steps: each step's number, title and Markdown.
    Steps(Vec<(u64, String, gpui::SharedString)>),
    /// A tip, note or warning box.
    Callout {
        tone: String,
        title: String,
        text: gpui::SharedString,
    },
}

pub(crate) struct DocsHit {
    pub(crate) route: String,
    pub(crate) section: String,
    pub(crate) page_title: String,
    pub(crate) heading: String,
    pub(crate) group: String,
    pub(crate) snippet: String,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

pub(crate) fn groups_from(index: &Value) -> Vec<DocsGroup> {
    list(index, "groups")
        .iter()
        .map(|group| DocsGroup {
            id: text(group, "id"),
            title: text(group, "title"),
            pages: list(group, "pages")
                .iter()
                .map(|page| DocsPage {
                    route: text(page, "route"),
                    title: text(page, "title"),
                    description: text(page, "description"),
                    parts: list(page, "sections")
                        .iter()
                        .map(|section| part_from(section, &text(page, "description")))
                        .collect(),
                    sections: list(page, "sections")
                        .iter()
                        .filter(|section| section.get("level").and_then(Value::as_u64) == Some(2))
                        .map(|section| (text(section, "id"), text(section, "heading")))
                        .collect(),
                })
                .collect(),
        })
        .filter(|group: &DocsGroup| !group.pages.is_empty())
        .collect()
}

fn part_from(section: &Value, description: &str) -> DocsPart {
    let body = text(section, "text");
    let blocks = match section.get("blocks").and_then(Value::as_array) {
        Some(blocks) => blocks.iter().filter_map(block_from).collect(),
        // A gxserver from before the parts (14.0.0 and older) sends the words only. A page with
        // no words of its own sends its description again, which the window already shows.
        None if body.is_empty() || body == description => Vec::new(),
        None => vec![DocsBlock::Markdown(body.into())],
    };
    DocsPart {
        id: text(section, "id"),
        heading: text(section, "heading"),
        level: section.get("level").and_then(Value::as_u64).unwrap_or(2) as u8,
        blocks,
    }
}

fn block_from(block: &Value) -> Option<DocsBlock> {
    match block.get("kind").and_then(Value::as_str)? {
        "markdown" => Some(DocsBlock::Markdown(text(block, "text").into())),
        "steps" => Some(DocsBlock::Steps(
            list(block, "steps")
                .iter()
                .enumerate()
                .map(|(index, step)| {
                    let number = step.get("number").and_then(Value::as_u64);
                    (
                        number.unwrap_or(index as u64 + 1),
                        text(step, "title"),
                        text(step, "text").into(),
                    )
                })
                .collect(),
        )),
        "callout" => Some(DocsBlock::Callout {
            tone: text(block, "tone"),
            title: text(block, "title"),
            text: text(block, "text").into(),
        }),
        // A kind a later gxserver adds is left out rather than shown as raw words.
        _ => None,
    }
}

pub(crate) fn hits_from(found: &Value) -> Vec<DocsHit> {
    list(found, "results")
        .iter()
        .map(|hit| DocsHit {
            route: text(hit, "route"),
            section: text(hit, "section"),
            page_title: text(hit, "pageTitle"),
            heading: text(hit, "heading"),
            group: text(hit, "group"),
            snippet: text(hit, "snippet"),
        })
        .collect()
}

/// The page's address, at `section` when there is one.
pub(crate) fn page_url(route: &str, section: Option<&str>) -> String {
    let mut url = if route.is_empty() {
        DOCS_SITE.to_string()
    } else {
        format!("{DOCS_SITE}/{route}")
    };
    if let Some(section) = section.filter(|section| !section.is_empty()) {
        url.push('#');
        url.push_str(section);
    }
    url
}

/// The route of a docs path the page reported (`/docs/basics/sessions`).
pub(crate) fn route_of_path(path: &str) -> Option<String> {
    let path = path.trim_end_matches('/');
    if path == "/docs" {
        return Some(String::new());
    }
    path.strip_prefix("/docs/").map(str::to_string)
}

/// A section's icon-rail look: its button label and icon. The rail's labels are fixed words, so a
/// section the site adds later shows under its own name, held for the app's run.
pub(crate) fn group_look(id: &str, title: &str) -> (&'static str, &'static str) {
    match id {
        "start" => ("Start", "titlebar/home.svg"),
        "basics" => ("Basics", "titlebar/layout-sidebar.svg"),
        "views" => ("Views", "titlebar/layout-dashboard.svg"),
        "workflows" => ("Workflows", "titlebar/route.svg"),
        "skills" => ("Skills", "titlebar/sparkles.svg"),
        "anywhere" => ("Anywhere", "titlebar/devices.svg"),
        "customize" => ("Customize", "modals/settings/adjustments-horizontal.svg"),
        _ => (interned(title), "titlebar/book.svg"),
    }
}

fn interned(title: &str) -> &'static str {
    use std::cell::RefCell;
    use std::collections::HashMap;
    thread_local! {
        static TITLES: RefCell<HashMap<String, &'static str>> = RefCell::new(HashMap::new());
    }
    TITLES.with(|titles| {
        *titles
            .borrow_mut()
            .entry(title.to_string())
            .or_insert_with(|| Box::leak(title.to_string().into_boxed_str()))
    })
}
