//! Reads the docs site's two agent files into groups, pages and sections.
//!
//! `llms.txt` gives the order: `## Group` headings, each followed by `- [Title](url): description`
//! lines. `llms-full.txt` gives the words: each page starts with `# Title` and a
//! `Source: <url>` line and holds the page's MDX, split here at its `##` and `###` headings.

use std::collections::HashMap;

use super::blocks::{blocks, Block};

pub(crate) const SITE: &str = "https://ghostex.dev/docs";

pub(crate) struct DocsSite {
    pub groups: Vec<Group>,
    pub pages: Vec<Page>,
    pub sections: Vec<Section>,
}

pub(crate) struct Group {
    pub id: String,
    pub title: String,
    pub pages: Vec<usize>,
}

pub(crate) struct Page {
    /// The page's path under the docs site, `""` for the home page (`basics/the-window`).
    pub route: String,
    pub title: String,
    pub description: String,
    pub group: usize,
    /// Its sections, in page order; the first is the text above the first heading.
    pub sections: Vec<usize>,
}

pub(crate) struct Section {
    pub page: usize,
    /// The heading's anchor on the site (GitHub-style), `""` for the text above the first heading.
    pub id: String,
    pub heading: String,
    /// 2 for `##`, 3 for `###`, 1 for the page's opening text.
    pub level: u8,
    pub text: String,
    /// The same words in the parts the Docs window draws (steps and callouts kept apart).
    pub blocks: Vec<Block>,
}

impl DocsSite {
    pub fn page_url(&self, page: usize) -> String {
        url_for(&self.pages[page].route, "")
    }
}

pub(crate) fn url_for(route: &str, section: &str) -> String {
    let mut url = if route.is_empty() {
        SITE.to_string()
    } else {
        format!("{SITE}/{route}")
    };
    if !section.is_empty() {
        url.push('#');
        url.push_str(section);
    }
    url
}

/// The route of a docs address or of what a user typed for one: a full URL, `/docs/x`, `x.md`.
pub(crate) fn route_of(text: &str) -> String {
    let text = text.trim();
    let text = text
        .strip_prefix("https://ghostex.dev")
        .or_else(|| text.strip_prefix("http://ghostex.dev"))
        .unwrap_or(text);
    let text = text.split(['?', '#']).next().unwrap_or("");
    let text = text.trim_matches('/');
    let text = text
        .strip_prefix("docs/")
        .or_else(|| (text == "docs").then_some(""))
        .unwrap_or(text);
    let text = text.strip_suffix(".md").unwrap_or(text);
    text.trim_end_matches('/').to_string()
}

/// The group a docs-site heading becomes: the untitled first group is Start, and the site's
/// "Agent resources" (its own machine-readable files) is left out.
fn group_for(heading: &str) -> Option<(String, String)> {
    let id = slug(heading);
    match id.as_str() {
        "docs" => Some(("start".to_string(), "Start".to_string())),
        "agent-resources" => None,
        "agent-skills" => Some(("skills".to_string(), heading.to_string())),
        _ => Some((id, heading.to_string())),
    }
}

pub(crate) fn parse(index: &str, full: &str) -> Option<DocsSite> {
    let mut site = DocsSite {
        groups: Vec::new(),
        pages: Vec::new(),
        sections: Vec::new(),
    };
    let mut current: Option<usize> = None;
    for line in index.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            current = group_for(heading.trim()).map(|(id, title)| {
                site.groups.push(Group {
                    id,
                    title,
                    pages: Vec::new(),
                });
                site.groups.len() - 1
            });
            continue;
        }
        let (Some(group), Some(entry)) = (current, line.strip_prefix("- [")) else {
            continue;
        };
        let Some((title, rest)) = entry.split_once("](") else {
            continue;
        };
        let Some((url, rest)) = rest.split_once(')') else {
            continue;
        };
        let route = route_of(url);
        if site.pages.iter().any(|page| page.route == route) {
            continue;
        }
        site.groups[group].pages.push(site.pages.len());
        site.pages.push(Page {
            route,
            title: title.to_string(),
            description: rest.trim_start_matches(':').trim().to_string(),
            group,
            sections: Vec::new(),
        });
    }
    site.groups.retain(|group| !group.pages.is_empty());
    for (index, group) in site.groups.iter().enumerate() {
        for &page in &group.pages {
            site.pages[page].group = index;
        }
    }
    if site.pages.is_empty() {
        return None;
    }
    let by_route: HashMap<String, usize> = site
        .pages
        .iter()
        .enumerate()
        .map(|(index, page)| (page.route.clone(), index))
        .collect();
    for (route, body) in full_pages(full) {
        if let Some(&page) = by_route.get(&route) {
            if site.pages[page].sections.is_empty() {
                add_sections(&mut site, page, &super::guide::images(&body));
            }
        }
    }
    for page in 0..site.pages.len() {
        if site.pages[page].sections.is_empty() {
            // The window shows the description above every page already, so it draws nothing
            // more for a page that has no words of its own.
            let text = site.pages[page].description.clone();
            add_section(
                &mut site,
                page,
                String::new(),
                String::new(),
                1,
                text,
                Vec::new(),
            );
        }
    }
    Some(site)
}

/// `(route, MDX body)` of every page in `llms-full.txt`.
fn full_pages(full: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = full.lines().collect();
    let mut starts = Vec::new();
    for index in 0..lines.len().saturating_sub(1) {
        if lines[index].starts_with("# ") && lines[index + 1].starts_with("Source: ") {
            starts.push(index);
        }
    }
    let mut pages = Vec::new();
    for (position, &start) in starts.iter().enumerate() {
        let end = starts.get(position + 1).copied().unwrap_or(lines.len());
        let mut body: Vec<&str> = lines[start + 2..end].to_vec();
        while body.last().is_some_and(|line| {
            let line = line.trim();
            line.is_empty() || line == "---"
        }) {
            body.pop();
        }
        let route = route_of(lines[start + 1].trim_start_matches("Source: "));
        pages.push((route, body.join("\n")));
    }
    pages
}

fn add_section(
    site: &mut DocsSite,
    page: usize,
    id: String,
    heading: String,
    level: u8,
    text: String,
    blocks: Vec<Block>,
) {
    site.pages[page].sections.push(site.sections.len());
    site.sections.push(Section {
        page,
        id,
        heading,
        level,
        text,
        blocks,
    });
}

fn add_sections(site: &mut DocsSite, page: usize, body: &str) {
    let mut used: HashMap<String, usize> = HashMap::new();
    let mut heading = (String::new(), String::new(), 1u8);
    let mut text: Vec<String> = Vec::new();
    // `text` with each callout's `:::` lines kept, for the parts the window draws.
    let mut raw: Vec<String> = Vec::new();
    let mut fence = false;
    let mut in_tag = false;
    let mut depth = 0usize;
    let mut skip_callout = false;
    for line in body.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            fence = !fence;
            text.push(line.to_string());
            raw.push(line.to_string());
            continue;
        }
        if fence {
            text.push(line.to_string());
            raw.push(line.to_string());
            continue;
        }
        // JSX: images carry no words a reader looks for; a container's `title` (an FAQ
        // question) is kept, and the lines inside it lose the indentation the tags gave them.
        if in_tag {
            if trimmed.ends_with("/>") {
                in_tag = false;
            } else if trimmed.ends_with('>') {
                in_tag = false;
                depth += 1;
            }
            continue;
        }
        if trimmed.starts_with("import ") {
            continue;
        }
        if trimmed.starts_with("</") {
            depth = depth.saturating_sub(1);
            continue;
        }
        if trimmed.starts_with('<') && !trimmed.starts_with("<kbd") {
            if let Some(title) = trimmed
                .split_once("title=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(title, _)| title)
            {
                text.push(format!("\n### {title}\n"));
                raw.push(format!("\n### {title}\n"));
            }
            if trimmed.ends_with('>') && !trimmed.ends_with("/>") {
                depth += 1;
            } else if !trimmed.ends_with('>') {
                in_tag = true;
            }
            continue;
        }
        // The "Stuck? Ask Ghostex" callout closes most pages; it is not what a search is for.
        if skip_callout {
            skip_callout = !trimmed.starts_with(":::");
            continue;
        }
        if trimmed.starts_with(":::tip[Stuck") {
            skip_callout = true;
            continue;
        }
        let line = if depth > 0 { trimmed } else { line };
        let level = if line.starts_with("### ") {
            3
        } else if line.starts_with("## ") {
            2
        } else {
            0
        };
        if level > 0 {
            let (id, title, level_before) =
                std::mem::replace(&mut heading, (String::new(), String::new(), level));
            let words = tidy(&text);
            if !(id.is_empty() && words.is_empty()) {
                let parts = blocks(&raw, tidy);
                add_section(site, page, id, title, level_before, words, parts);
            }
            text.clear();
            raw.clear();
            let title = line[level as usize + 1..].trim().replace('`', "");
            let mut id = slug(&title);
            let seen = used.entry(id.clone()).or_insert(0);
            if *seen > 0 {
                id = format!("{id}-{seen}");
            }
            *seen += 1;
            heading = (id, title, level);
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix(":::") {
            // `:::tip[Title]` opens a callout and `:::` closes it; keep the callout's title.
            if let Some(title) = rest
                .split_once('[')
                .and_then(|(_, title)| title.strip_suffix(']'))
            {
                text.push(title.to_string());
            }
            raw.push(trimmed.trim_end().to_string());
            continue;
        }
        text.push(line.to_string());
        raw.push(line.to_string());
    }
    let (id, title, level) = heading;
    let words = tidy(&text);
    if !(id.is_empty() && words.is_empty()) || site.pages[page].sections.is_empty() {
        let parts = blocks(&raw, tidy);
        add_section(site, page, id, title, level, words, parts);
    }
}

fn tidy(lines: &[String]) -> String {
    let mut out = String::new();
    let mut blank = true;
    for line in lines {
        if line.trim().is_empty() {
            if !blank {
                out.push('\n');
            }
            blank = true;
            continue;
        }
        out.push_str(line.trim_end());
        out.push('\n');
        blank = false;
    }
    out.trim().to_string()
}

/// The anchor the site gives a heading (github-slugger): lower case, letters, digits, `-` and
/// `_` kept, spaces turned to `-`, everything else dropped.
pub(crate) fn slug(text: &str) -> String {
    text.trim()
        .chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}
