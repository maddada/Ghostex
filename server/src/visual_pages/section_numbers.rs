//! The number of every section heading on a Live page (1, 2, 3) and of the headings under it (1.1,
//! 2.4), so the reader can name one in the chat. gxserver writes each number on its heading
//! (`data-gx-n="2.4"`) when the page is prepared and again when it is published; the kit draws it
//! (kit/section_numbers.js), and agents read the same numbers in the page's source, in
//! `ghostex show`'s output and with `ghostex page numbers` ([`section_numbers`]).
//!
//! CDXC:LivePages 2026-12-26 DECISION:
//! User: "from now on, we must change live pages so that agents when they create them ALWAYS tag sections and sub sections with numbers / I want like 1.1 1.2 2.4 etc so i can refer to a seciton easily in my chat", and after a page with a number on every bullet: "you went overboard, [...] it's for sub headings fam, headings of sections get '1' and then sub headings under it get '1.1'". So only headings get one, two levels deep: never a bullet, a paragraph, a table row, a tab, a caption, a question (it has its Q tag) or a card without a heading. Ghostex adds them, so no page depends on its author remembering. A number the author wrote is kept when it numbers the page ([`Own`]); a new version of a page keeps the number of what did not change ([`assign`]); pages published before stay as they are.
//!
//! CDXC:LivePages 2026-12-26 WHY:
//! The number is an attribute, not text: a heading's words are also a choice's label, a row's answer and what ties a Pick button to its choice, so a number written into them would change the answers agents get. The kit adds the visible number after it has read them.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use super::{
    markup::{tokens, Token},
    questions::label_text,
};

pub(super) const NUMBER: &str = "data-gx-n";
/// On an element whose own words already start with its number, so the kit draws none.
const OWN: &str = "data-gx-own";
/// Keeps an author's drawing out of the numbering (a heading inside a mockup).
const SKIP: &str = "data-gx-no-number";
/// The highest numbers ever used on the page, where a later version dropped the thing that had one:
/// `<!--gx-section-numbers :7;2:5-->`, a section's number before the colon (none for the sections).
const HIGHEST: &str = "<!--gx-section-numbers ";
/// `2.4`: a section and a heading under it.
const DEEPEST: usize = 2;

const VOID: &[&str] = &[
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];
/// Elements whose headings are not the page's own parts.
const APART: &[&str] = &[
    "svg",
    "math",
    "template",
    "gx-example",
    "select",
    "button",
    "dialog",
    "nav",
    "gx-question",
];
const CONTAINERS: &[&str] = &["section", "article", "aside", "li", "details", "gx-pick"];
/// A dotted number before one of these is a measurement ("1.3 GB vs 1.1 GB"), not a section.
const UNITS: &[&str] = &[
    "s", "ms", "sec", "secs", "second", "seconds", "min", "mins", "minute", "minutes", "h", "hr",
    "hour", "hours", "day", "days", "week", "weeks", "month", "months", "year", "years", "B", "kB",
    "KB", "MB", "GB", "TB", "KiB", "MiB", "GiB", "m", "M", "k", "million", "billion", "x", "px",
    "pt", "em", "rem", "mm", "cm", "km", "kg", "g", "fps", "Hz", "kHz", "MHz", "GHz", "to", "of",
    "vs", "and", "or", "per", "times", "points", "stars",
];

/// One numbered heading on a page, as agents read it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SectionNumber {
    pub(crate) number: String,
    pub(crate) title: String,
}

/// `html` with every section heading and the headings under it numbered. What `previous`, the version
/// it replaces, already numbered keeps its number; without one, numbers the page itself carries (a
/// copy of a published page) are kept the same way.
pub(crate) fn number_sections(html: &str, previous: Option<&str>) -> String {
    let page = Page::read(html);
    let earlier = previous
        .map(Page::read)
        .filter(Page::is_numbered)
        .map(|page| page.numbered());
    let own = || page.is_numbered().then(|| page.numbered());
    let earlier = earlier.or_else(own).unwrap_or_default();
    let numbers = assign(&page, &earlier);
    page.write(html, &numbers, &earlier)
}

/// [`number_sections`] for a stored page whose file was prepared again. A page that is only written
/// back (published before numbers existed) has none, and stays as it is.
pub(super) fn keep_section_numbers(stored: &str, html: &str) -> String {
    if Page::read(html).is_numbered() {
        number_sections(html, Some(stored))
    } else {
        html.to_string()
    }
}

/// Every numbered heading on a published page, in reading order.
pub(crate) fn section_numbers(html: &str) -> Vec<SectionNumber> {
    Page::read(html)
        .items
        .into_iter()
        .filter_map(|item| {
            Some(SectionNumber {
                number: item.old?,
                title: item.text,
            })
        })
        .collect()
}

/// The numbered headings of a page that a reader's words name: `2.4` anywhere, and a section by "section 2",
/// "part 2", "#2" or a line that starts with "2:" (a bare "2" can count anything).
pub(super) fn named_in<'a>(words: &str, numbers: &'a [SectionNumber]) -> Vec<&'a SectionNumber> {
    let mut named: Vec<&str> = Vec::new();
    for line in words.lines() {
        let mut before = "";
        let words = line
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '/' | '\u{2013}'))
            .filter(|word| !word.is_empty());
        for (at, word) in words.enumerate() {
            let bare = word.trim_matches(|c: char| !c.is_ascii_digit());
            let is_number = bare.split('.').all(|part| {
                !part.is_empty() && part.len() <= 3 && part.bytes().all(|b| b.is_ascii_digit())
            });
            let says_section = ["section", "part", "number", "nr", "no"]
                .iter()
                .any(|says| {
                    before
                        .trim_matches(|c: char| !c.is_alphanumeric())
                        .eq_ignore_ascii_case(says)
                });
            let starts_line = at == 0 && word.ends_with([':', '.', ')']);
            if is_number
                && (bare.contains('.') || says_section || word.starts_with('#') || starts_line)
            {
                named.push(bare);
            }
            before = word;
        }
    }
    let mut found: Vec<&SectionNumber> = Vec::new();
    for bare in named {
        if let Some(number) = numbers.iter().find(|number| number.number == bare) {
            if !found.iter().any(|seen| seen.number == bare) {
                found.push(number);
            }
        }
    }
    found
}

impl SectionNumber {
    /// `2.4 "At the window's edge"`, for an agent's message.
    pub(crate) fn line(&self) -> String {
        let title: String = if self.title.chars().count() > 90 {
            self.title.chars().take(89).chain(['\u{2026}']).collect()
        } else {
            self.title.clone()
        };
        format!("{} \"{}\"", self.number, title.replace('"', "'"))
    }
}

/// The number a heading's own words start with.
///
/// CDXC:LivePages 2026-12-26 WHY:
/// Real titles start with numbers that number nothing ("8 ways", "14.2.0 is out", "1.3 GB vs 1.1 GB", the steps "1. Install" under a section), so a number counts as the author's only when the page's headings use it to count: the sections run 1, 2, 3, or the subsections are written 1.1, 1.2, 2.1. Those stay, sections without one take the next free numbers, and nothing gets a number twice. A lone "1. Install" counts only where it is the first section anyway.
#[derive(Clone, Debug, PartialEq)]
enum Own {
    /// `1.1 Title`, `2.4. Title`
    Dotted(Vec<u32>),
    /// `1. Title`, `1) Title`, `01 · Title`
    Marked(u32),
    /// `1 Title`: a count as often as a number.
    Bare(u32),
}

impl Own {
    fn number(&self) -> String {
        match self {
            Self::Dotted(parts) => joined(parts),
            Self::Marked(number) | Self::Bare(number) => number.to_string(),
        }
    }
}

/// A heading of the page.
#[derive(Debug)]
struct Item {
    /// Where its number goes: just past its tag's name.
    at: usize,
    /// 1 to 4.
    level: u8,
    parent: Option<usize>,
    text: String,
    own: Option<Own>,
    old: Option<String>,
    /// Empty, or deeper than what gets a number.
    dropped: bool,
}

/// A link to a numbered heading on the same page, in a list of the page's contents.
#[derive(Debug)]
struct Link {
    at: usize,
    target: String,
    text: String,
    in_contents: bool,
}

#[derive(Debug, Default)]
struct Page {
    items: Vec<Item>,
    links: Vec<Link>,
    ids: HashMap<String, usize>,
    /// Numbers written by an earlier numbering, taken out before the new ones go in.
    stale: Vec<Range<usize>>,
    highest: BTreeMap<String, u32>,
}

/// An element the reader is inside of.
struct Open {
    name: String,
    /// The first item inside it, for an element that ends the sections opened in it.
    contains_from: Option<usize>,
    /// How many sections were open before it, for a card: its headings are parts of what is around
    /// it, whatever their level.
    base: Option<usize>,
    apart: bool,
    mockup: bool,
    contents: bool,
    list_item: bool,
    options: bool,
    id: Option<String>,
    has_item: bool,
    item: Option<usize>,
    link: Option<usize>,
    text_from: usize,
}

/// What an earlier version numbered.
#[derive(Default)]
struct Earlier {
    /// Under a number ("" for the sections): each heading's words and own last part.
    under: HashMap<String, Vec<(String, u32)>>,
    highest: BTreeMap<String, u32>,
}

impl Page {
    fn read(html: &str) -> Page {
        let mut page = Page::default();
        let mut open: Vec<Open> = Vec::new();
        let mut scopes: Vec<usize> = Vec::new();
        let mut title_seen = false;
        for token in tokens(html) {
            match token {
                Token::Comment(range) => {
                    if let Some(kept) = html[range.clone()].strip_prefix(HIGHEST) {
                        page.highest = read_highest(kept);
                        page.stale.push(range);
                    }
                }
                Token::RawText => {}
                Token::End(tag) => {
                    if let Some(from) = open.iter().rposition(|element| element.name == tag.name) {
                        while open.len() > from {
                            if let Some(element) = open.pop() {
                                page.close(html, element, tag.start, &mut scopes);
                            }
                        }
                    }
                }
                Token::Start(tag) => {
                    let attributes = attributes(html, tag.start + 1 + tag.name.len(), tag.end);
                    let value = |name: &str| {
                        attributes
                            .iter()
                            .find(|attribute| attribute.name == name)
                            .map(|attribute| decode(attribute.value.trim()))
                    };
                    for attribute in &attributes {
                        if attribute.name == NUMBER || attribute.name == OWN {
                            page.stale.push(attribute.range.clone());
                        }
                    }
                    let apart = open.iter().any(|element| element.apart);
                    if VOID.contains(&tag.name.as_str()) {
                        continue;
                    }
                    // Only a drawing closes its elements with a slash.
                    if apart && tag.head.ends_with('/') {
                        continue;
                    }
                    let class = value("class").unwrap_or_default().to_ascii_lowercase();
                    let classes: Vec<&str> = class.split_whitespace().collect();
                    let at = tag.start + 1 + tag.name.len();
                    let mut element = Open {
                        contains_from: None,
                        base: None,
                        apart: false,
                        mockup: classes.iter().any(|class| is_mockup(class)),
                        contents: tag.name == "nav"
                            || classes
                                .iter()
                                .any(|class| matches!(*class, "toc" | "contents" | "on-this-page")),
                        list_item: tag.name == "li",
                        options: classes.contains(&"gx-options"),
                        id: value("id").filter(|id| !id.is_empty()),
                        has_item: false,
                        item: None,
                        link: None,
                        text_from: tag.end,
                        name: tag.name.clone(),
                    };
                    let heading = match tag.name.as_str() {
                        "h1" => 1,
                        "h2" => 2,
                        "h3" => 3,
                        "h4" => 4,
                        _ => 0,
                    };
                    if heading == 1 && !title_seen {
                        // The page's own title.
                        title_seen = true;
                        open.push(element);
                        continue;
                    }
                    if tag.name == "a" {
                        if let Some(target) = value("href")
                            .and_then(|href| href.strip_prefix('#').map(str::to_string))
                            .filter(|target| !target.is_empty())
                        {
                            let in_contents = open.iter().any(|element| element.contents);
                            if in_contents || open.iter().any(|element| element.list_item) {
                                element.link = Some(page.links.len());
                                page.links.push(Link {
                                    at,
                                    target,
                                    text: String::new(),
                                    in_contents,
                                });
                            }
                        }
                    }
                    element.apart = APART.contains(&tag.name.as_str())
                        || classes.contains(&"gx-frame")
                        || attributes.iter().any(|attribute| attribute.name == SKIP)
                        || value("aria-hidden").as_deref() == Some("true")
                        || attributes
                            .iter()
                            .any(|attribute| attribute.name == "contenteditable")
                        // The page's own header: its title, eyebrow and lede.
                        || (tag.name == "header"
                            && page.items.is_empty()
                            && !open
                                .iter()
                                .any(|element| element.name == "section" || element.name == "article"));
                    if apart || element.apart {
                        open.push(element);
                        continue;
                    }
                    if heading == 0 {
                        // Cards beside each other: their headings are parts of what is around them.
                        let is_card = classes.contains(&"gx-card")
                            || open.last().is_some_and(|parent| parent.options);
                        let holds = is_card
                            || CONTAINERS.contains(&tag.name.as_str())
                            || attributes.iter().any(|attribute| {
                                matches!(
                                    attribute.name.as_str(),
                                    "data-choice" | "data-pick" | "data-tab"
                                )
                            });
                        element.contains_from = holds.then_some(page.items.len());
                        element.base = is_card.then_some(scopes.len());
                    } else if !open.iter().any(|element| element.mockup) {
                        let index = page.items.len();
                        let base = open
                            .iter()
                            .rev()
                            .find_map(|element| element.base)
                            .unwrap_or(0);
                        while scopes.len() > base
                            && scopes
                                .last()
                                .is_some_and(|scope| page.items[*scope].level >= heading)
                        {
                            scopes.pop();
                        }
                        page.items.push(Item {
                            at,
                            level: heading,
                            parent: scopes.last().copied(),
                            text: String::new(),
                            own: None,
                            old: value(NUMBER).filter(|number| parts(number).is_some()),
                            dropped: false,
                        });
                        element.item = Some(index);
                        element.has_item = true;
                        if let Some(id) = &element.id {
                            page.ids.entry(id.clone()).or_insert(index);
                        }
                        for around in open.iter_mut().filter(|element| !element.has_item) {
                            around.has_item = true;
                            if let Some(id) = &around.id {
                                page.ids.entry(id.clone()).or_insert(index);
                            }
                        }
                        scopes.push(index);
                    }
                    open.push(element);
                }
            }
        }
        while let Some(element) = open.pop() {
            page.close(html, element, html.len(), &mut scopes);
        }
        page.settle();
        page
    }

    fn close(&mut self, html: &str, element: Open, end: usize, scopes: &mut Vec<usize>) {
        let inner = &html[element.text_from.min(end)..end];
        if let Some(link) = element.link {
            self.links[link].text = title_text(inner);
        }
        if let Some(index) = element.item {
            let item = &mut self.items[index];
            item.text = title_text(inner);
            item.own = own_number(&item.text);
        }
        if let Some(from) = element.contains_from {
            while scopes.last().is_some_and(|scope| *scope >= from) {
                scopes.pop();
            }
        }
    }

    /// Decides what gets a number once the whole page is known.
    fn settle(&mut self) {
        let mut depths = vec![0usize; self.items.len()];
        for index in 0..self.items.len() {
            let mut parent = self.items[index].parent;
            while let Some(up) = parent.filter(|up| self.items[*up].text.is_empty()) {
                parent = self.items[up].parent;
            }
            depths[index] = parent.map_or(1, |up| depths[up] + 1);
            let item = &mut self.items[index];
            item.parent = parent;
            item.dropped = item.text.is_empty() || depths[index] > DEEPEST;
        }
    }

    fn is_numbered(&self) -> bool {
        !self.highest.is_empty() || self.items.iter().any(|item| item.old.is_some())
    }

    /// What this page has numbered, for the version that replaces it.
    fn numbered(&self) -> Earlier {
        let mut earlier = Earlier {
            highest: self.highest.clone(),
            ..Earlier::default()
        };
        for item in &self.items {
            let Some((under, last)) = item.old.as_deref().and_then(parts) else {
                continue;
            };
            let highest = earlier.highest.entry(under.to_string()).or_default();
            *highest = (*highest).max(last);
            earlier
                .under
                .entry(under.to_string())
                .or_default()
                .push((item.known_by(), last));
        }
        earlier
    }

    /// `html` with `numbers` written on its elements and on the links of its contents list.
    fn write(&self, html: &str, numbers: &[Option<Given>], earlier: &Earlier) -> String {
        let mut edits: Vec<(Range<usize>, String)> = self
            .stale
            .iter()
            .map(|range| (range.clone(), String::new()))
            .collect();
        for (item, given) in self.items.iter().zip(numbers) {
            if let Some(given) = given {
                let own = if given.own {
                    format!(" {OWN}")
                } else {
                    String::new()
                };
                edits.push((
                    item.at..item.at,
                    format!(" {NUMBER}=\"{}\"{own}", given.number),
                ));
            }
        }
        for link in &self.links {
            let Some(target) = self.ids.get(&link.target).copied() else {
                continue;
            };
            let Some(given) = &numbers[target] else {
                continue;
            };
            let listed = link.in_contents || same_words(&link.text, &self.items[target].text);
            let says_it = own_number(&link.text).is_some_and(|own| {
                (given.own || !matches!(own, Own::Bare(_))) && own.number() == given.number
            });
            if listed && !link.text.is_empty() && !says_it {
                edits.push((link.at..link.at, format!(" {NUMBER}=\"{}\"", given.number)));
            }
        }
        // The highest number each place ever used, so the number of something that is gone never
        // comes to mean something else.
        let mut now: BTreeMap<String, u32> = BTreeMap::new();
        now.insert(String::new(), 0);
        for given in numbers.iter().flatten() {
            now.entry(given.number.clone()).or_default();
            if let Some((under, last)) = parts(&given.number) {
                let highest = now.entry(under.to_string()).or_default();
                *highest = (*highest).max(last);
            }
        }
        let gone: Vec<String> = now
            .iter()
            .filter_map(|(under, highest)| {
                let before = *earlier.highest.get(under)?;
                (before > *highest).then(|| format!("{under}:{before}"))
            })
            .collect();
        if !gone.is_empty() {
            edits.push((
                html.len()..html.len(),
                format!("{HIGHEST}{}-->", gone.join(";")),
            ));
        }
        // Stable: a number goes in where the old one came out.
        edits.sort_by_key(|(range, _)| (range.start, range.end));
        let mut out = String::with_capacity(html.len() + 24 * edits.len());
        let mut copied = 0;
        for (range, text) in edits {
            out.push_str(&html[copied..range.start]);
            out.push_str(&text);
            copied = range.end;
        }
        out.push_str(&html[copied..]);
        out
    }
}

impl Item {
    fn known_by(&self) -> String {
        words(&self.text).join(" ")
    }
}

/// The number one item gets.
#[derive(Clone, Debug)]
struct Given {
    number: String,
    /// Its own words start with it.
    own: bool,
}

/// A number for every item that takes one: the author's own first, then the one it had in the
/// earlier version, then the next number nothing under the same section ever had.
///
/// CDXC:LivePages 2026-12-26 WHY:
/// "2.4" in the reader's message must still mean what they saw, so a new version never renumbers what stayed: a new section between 1 and 2 is numbered after the last one, out of reading order on purpose, and a number whose section is gone is not used again. A section keeps its number wherever on the page it moves; what moves into another section gets a new number there, since its old one starts with the section it left. A heading with a few words changed is still the same one ([`alike`]).
fn assign(page: &Page, earlier: &Earlier) -> Vec<Option<Given>> {
    let items = &page.items;
    let mut children: HashMap<Option<usize>, Vec<usize>> = HashMap::new();
    for (index, item) in items.iter().enumerate().filter(|(_, item)| !item.dropped) {
        children.entry(item.parent).or_default().push(index);
    }
    let mut numbers: Vec<Option<Given>> = vec![None; items.len()];
    let written = written_by_author(items, &children);
    let mut taken: HashSet<String> = written.values().cloned().collect();
    let mut waiting: Vec<(Option<usize>, String)> = vec![(None, String::new())];
    while let Some((parent, under)) = waiting.pop() {
        let Some(group) = children.get(&parent) else {
            continue;
        };
        let full = |last: u32| {
            if under.is_empty() {
                last.to_string()
            } else {
                format!("{under}.{last}")
            }
        };
        let mut left: Vec<usize> = Vec::new();
        for index in group {
            match written.get(index) {
                Some(number) => {
                    numbers[*index] = Some(Given {
                        number: number.clone(),
                        own: items[*index]
                            .own
                            .as_ref()
                            .is_some_and(|own| own.number() == *number),
                    })
                }
                None => left.push(*index),
            }
        }
        let mut before: Vec<&(String, u32)> = earlier
            .under
            .get(&under)
            .map(|before| before.iter().collect())
            .unwrap_or_default();
        for exact in [true, false] {
            left.retain(|index| {
                let item = &items[*index];
                let key = item.known_by();
                let same = |known: &&(String, u32)| {
                    if exact {
                        known.0 == key
                    } else {
                        alike(&known.0, &key)
                    }
                };
                let Some(at) = before.iter().position(same) else {
                    return true;
                };
                let number = full(before.remove(at).1);
                if !taken.insert(number.clone()) {
                    return true;
                }
                numbers[*index] = Some(Given { number, own: false });
                false
            });
        }
        let mut next = earlier.highest.get(&under).copied().unwrap_or(0) + 1;
        for index in left {
            while !taken.insert(full(next)) {
                next += 1;
            }
            numbers[index] = Some(Given {
                number: full(next),
                own: false,
            });
        }
        for index in group {
            if let Some(given) = &mut numbers[*index] {
                given.own |= match &items[*index].own {
                    Some(Own::Dotted(own)) => joined(own) == given.number,
                    Some(Own::Marked(own)) => own.to_string() == given.number,
                    _ => false,
                };
                waiting.push((Some(*index), given.number.clone()));
            }
        }
    }
    numbers
}

/// The items whose own words carry the number they get ([`Own`]), and the sections whose
/// subsections are written with it.
fn written_by_author(
    items: &[Item],
    children: &HashMap<Option<usize>, Vec<usize>>,
) -> HashMap<usize, String> {
    let mut written: HashMap<usize, String> = HashMap::new();
    let empty = Vec::new();
    let sections = children.get(&None).unwrap_or(&empty);
    let counted = |marked: bool| -> Vec<(usize, u32)> {
        sections
            .iter()
            .filter_map(|index| match items[*index].own {
                Some(Own::Marked(number)) if marked => Some((*index, number)),
                Some(Own::Bare(number)) if !marked => Some((*index, number)),
                _ => None,
            })
            .collect()
    };
    for (marked, fewest) in [(true, 2), (false, 3)] {
        let run = counted(marked);
        let counts_up = run
            .iter()
            .enumerate()
            .all(|(at, (_, number))| *number as usize == at + 1);
        if written.is_empty() && run.len() >= fewest && counts_up {
            written.extend(
                run.into_iter()
                    .map(|(index, number)| (index, number.to_string())),
            );
        }
    }
    let dotted: Vec<(usize, &Vec<u32>)> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.dropped)
        .filter_map(|(index, item)| match &item.own {
            Some(Own::Dotted(own)) => Some((index, own)),
            _ => None,
        })
        .collect();
    let all: HashSet<&Vec<u32>> = dotted.iter().map(|(_, own)| *own).collect();
    let follows = dotted
        .iter()
        .filter(|(_, own)| {
            let mut before = (*own).clone();
            match before.last_mut() {
                Some(last) if *last > 1 => {
                    *last -= 1;
                    all.contains(&before)
                }
                _ => true,
            }
        })
        .count();
    if dotted.len() >= 2
        && all.len() == dotted.len()
        && all.contains(&vec![1, 1])
        && follows * 5 >= dotted.len() * 3
    {
        for (index, own) in &dotted {
            written.insert(*index, joined(own));
        }
        // "1.1", "1.2" under a section without a number make it section 1.
        for section in sections {
            if written.contains_key(section) {
                continue;
            }
            let firsts: HashSet<u32> = children
                .get(&Some(*section))
                .unwrap_or(&empty)
                .iter()
                .filter_map(|child| match &items[*child].own {
                    Some(Own::Dotted(own)) => own.first().copied(),
                    _ => None,
                })
                .collect();
            if let (1, Some(first)) = (firsts.len(), firsts.iter().next()) {
                let number = first.to_string();
                if !written.values().any(|known| *known == number) {
                    written.insert(*section, number);
                }
            }
        }
    }
    written
}

fn own_number(text: &str) -> Option<Own> {
    let text: String = text
        .trim()
        .chars()
        .take(40)
        .map(|character| match character {
            '\u{660}'..='\u{669}' => char::from(b'0' + (character as u32 - 0x660) as u8),
            '\u{6f0}'..='\u{6f9}' => char::from(b'0' + (character as u32 - 0x6f0) as u8),
            _ => character,
        })
        .collect();
    let mut rest = text.as_str();
    let mut own: Vec<u32> = Vec::new();
    let mut padded = false;
    loop {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=2).contains(&digits) {
            return None;
        }
        padded |= rest.starts_with('0');
        own.push(rest[..digits].parse().ok().filter(|part| *part > 0)?);
        rest = &rest[digits..];
        match rest.strip_prefix('.') {
            Some(more) if more.starts_with(|next: char| next.is_ascii_digit()) => rest = more,
            _ => break,
        }
    }
    let marked = rest.strip_prefix(['.', ')', ':']);
    let words = marked.unwrap_or(rest);
    let spaced = words.trim_start();
    let first: String = spaced
        .chars()
        .take_while(|character| !character.is_whitespace())
        .collect();
    let is_measure =
        UNITS.contains(&first.trim_end_matches(|character: char| !character.is_alphanumeric()));
    if let [number] = own[..] {
        let separated = spaced
            .strip_prefix(['\u{b7}', '/', '\u{2013}', '\u{2014}', '-', '|', '\u{2022}'])
            .is_some_and(|after| {
                words.len() > spaced.len() && after.starts_with(char::is_whitespace)
            });
        if separated || (marked.is_some() && words.len() > spaced.len() && !spaced.is_empty()) {
            return Some(Own::Marked(number));
        }
        let glued = words.len() == spaced.len();
        let is_word = spaced
            .chars()
            .next()
            .is_some_and(|next| next.is_alphabetic() && (!glued || !next.is_lowercase()));
        return (marked.is_none() && is_word && !is_measure).then_some(Own::Bare(number));
    }
    let is_title = words.len() > spaced.len()
        && spaced
            .chars()
            .next()
            .is_some_and(|next| next.is_alphanumeric() || matches!(next, '"' | '\u{201c}' | '('));
    (own.len() <= DEEPEST && !padded && is_title && !is_measure).then_some(Own::Dotted(own))
}

fn joined(parts: &[u32]) -> String {
    parts
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// `2.4` as what it is under and its last part; `None` for anything that is no section number.
fn parts(number: &str) -> Option<(&str, u32)> {
    let is_part =
        |part: &str| (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit());
    if !number.split('.').all(is_part) {
        return None;
    }
    let (under, last) = number.rsplit_once('.').unwrap_or(("", number));
    Some((under, last.parse().ok()?))
}

fn read_highest(kept: &str) -> BTreeMap<String, u32> {
    kept.trim_end_matches("-->")
        .split(';')
        .filter_map(|entry| {
            let (under, highest) = entry.split_once(':')?;
            Some((under.to_string(), highest.trim().parse().ok()?))
        })
        .collect()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

fn same_words(a: &str, b: &str) -> bool {
    words(a) == words(b)
}

/// Whether two titles are one with a few words changed: they share more than half of them.
fn alike(a: &str, b: &str) -> bool {
    let a: HashSet<&str> = a.split(' ').filter(|word| !word.is_empty()).collect();
    let b: HashSet<&str> = b.split(' ').filter(|word| !word.is_empty()).collect();
    let shared = a.intersection(&b).count();
    shared * 2 > a.union(&b).count()
}

/// A class that draws an app's window or a phone, whose headings are part of the drawing.
fn is_mockup(class: &str) -> bool {
    ["mock", "device", "screen", "window", "phone"]
        .iter()
        .any(|word| {
            class
                .strip_prefix(word)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_', 'u']))
        })
}

struct Attribute {
    name: String,
    value: String,
    /// With the space before it.
    range: Range<usize>,
}

/// The attributes of the start tag whose name ends at `from` and which ends at `end`.
fn attributes(html: &str, from: usize, end: usize) -> Vec<Attribute> {
    let bytes = html.as_bytes();
    let end = if end > from && bytes[end - 1] == b'>' {
        end - 1
    } else {
        end
    };
    let mut found = Vec::new();
    let mut at = from;
    while at < end {
        let start = at;
        while at < end && (bytes[at].is_ascii_whitespace() || bytes[at] == b'/') {
            at += 1;
        }
        let name_from = at;
        while at < end
            && !bytes[at].is_ascii_whitespace()
            && !(bytes[at] == b'=' && at > name_from)
            && bytes[at] != b'/'
        {
            at += 1;
        }
        if at == name_from {
            break;
        }
        let name = html[name_from..at].to_ascii_lowercase();
        let mut value_at = at;
        while value_at < end && bytes[value_at].is_ascii_whitespace() {
            value_at += 1;
        }
        let mut value = Range { start: at, end: at };
        if value_at < end && bytes[value_at] == b'=' {
            value_at += 1;
            while value_at < end && bytes[value_at].is_ascii_whitespace() {
                value_at += 1;
            }
            match bytes.get(value_at).filter(|_| value_at < end) {
                Some(quote @ (b'"' | b'\'')) => {
                    let close = html[value_at + 1..end]
                        .find(*quote as char)
                        .map_or(end, |found| value_at + 1 + found);
                    value = value_at + 1..close;
                    at = (close + 1).min(end);
                }
                _ => {
                    let close = html[value_at..end]
                        .find(|character: char| character.is_ascii_whitespace())
                        .map_or(end, |found| value_at + found);
                    value = value_at..close;
                    at = close;
                }
            }
        }
        found.push(Attribute {
            name,
            value: html[value].to_string(),
            range: start..at,
        });
    }
    found
}

/// An element's words as the page shows them.
fn title_text(inner: &str) -> String {
    decode(&label_text(inner))
}

fn decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let known = rest
            .bytes()
            .skip(1)
            .take(9)
            .position(|byte| byte == b';')
            .and_then(|end| Some((entity(&rest[1..=end])?, end + 2)));
        let (character, length) = known.unwrap_or(('&', 1));
        out.push(character);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(code) = name.strip_prefix('#') {
        return char::from_u32(match code.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => code.parse().ok()?,
        });
    }
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201c}',
        "rdquo" => '\u{201d}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "hellip" => '\u{2026}',
        "middot" => '\u{b7}',
        "rarr" => '\u{2192}',
        "times" => '\u{d7}',
        _ => return None,
    })
}
