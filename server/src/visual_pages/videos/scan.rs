//! Finds a page's `<video>` and `<audio>` elements and the files they load: the element's own
//! `src` and the `src` of each `<source>` inside it, skipping comments, scripts and styles.

use std::ops::Range;

use super::super::prepare::{find_ignore_case, parse_start_tag, OPAQUE_ELEMENTS};

/// A `<video>` or `<audio>` element, from its start tag to the end of its `</video>`.
pub(in crate::visual_pages) struct MediaElement {
    pub(in crate::visual_pages) is_video: bool,
    /// The whole element, start tag to end tag (the start tag alone when it has no end tag).
    pub(in crate::visual_pages) range: Range<usize>,
    pub(in crate::visual_pages) attributes: Vec<(String, String)>,
    /// Every file it names, in the order the browser tries them.
    pub(in crate::visual_pages) sources: Vec<SourceRef>,
}

impl MediaElement {
    pub(in crate::visual_pages) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(attribute, _)| attribute == name)
            .map(|(_, value)| value.as_str())
    }
}

/// One `src` value and where it sits in the page.
pub(in crate::visual_pages) struct SourceRef {
    pub(in crate::visual_pages) span: Range<usize>,
    pub(in crate::visual_pages) src: String,
    /// The `type` written on a `<source>`, lowercased.
    pub(in crate::visual_pages) declared: String,
}

/// The page's video and audio elements in document order.
pub(in crate::visual_pages) fn media_elements(html: &str) -> Vec<MediaElement> {
    let mut elements = Vec::new();
    let mut index = 0;
    while let Some(offset) = html[index..].find('<') {
        let at = index + offset;
        let rest = &html[at..];
        if rest.starts_with("<!--") {
            index = rest[4..]
                .find("-->")
                .map_or(html.len(), |end| at + 4 + end + 3);
            continue;
        }
        if rest.starts_with("<!") || rest.starts_with("<?") || rest.starts_with("</") {
            index = rest.find('>').map_or(html.len(), |end| at + end + 1);
            continue;
        }
        let Some(tag) = parse_start_tag(html, at) else {
            index = at + 1;
            continue;
        };
        index = tag.end;
        if tag.name == "video" || tag.name == "audio" {
            let mut sources = Vec::new();
            if let Some(source) = source_ref(&tag, "") {
                sources.push(source);
            }
            let close = find_ignore_case(html, index, &format!("</{}", tag.name));
            let inner_end = close.unwrap_or(index);
            sources.extend(inner_sources(html, index..inner_end));
            let end = close.map_or(index, |close| {
                html[close..]
                    .find('>')
                    .map_or(html.len(), |end| close + end + 1)
            });
            elements.push(MediaElement {
                is_video: tag.name == "video",
                range: at..end,
                attributes: tag.attributes,
                sources,
            });
            index = end;
            continue;
        }
        let opaque = OPAQUE_ELEMENTS.contains(&tag.name.as_str());
        if opaque || tag.name == "style" {
            let close = find_ignore_case(html, index, &format!("</{}", tag.name));
            index = close.map_or(html.len(), |close| {
                html[close..]
                    .find('>')
                    .map_or(html.len(), |end| close + end + 1)
            });
        }
    }
    elements
}

/// The `<source src>` tags between a media element's start and end tags.
fn inner_sources(html: &str, range: Range<usize>) -> Vec<SourceRef> {
    let mut sources = Vec::new();
    let mut index = range.start;
    while index < range.end {
        let Some(offset) = html[index..range.end].find('<') else {
            break;
        };
        let at = index + offset;
        let Some(tag) = parse_start_tag(html, at).filter(|tag| tag.end <= range.end) else {
            index = at + 1;
            continue;
        };
        index = tag.end;
        if tag.name == "source" {
            let declared = tag
                .attribute("type")
                .unwrap_or_default()
                .to_ascii_lowercase();
            if let Some(source) = source_ref(&tag, &declared) {
                sources.push(source);
            }
        }
    }
    sources
}

fn source_ref(tag: &super::super::prepare::StartTag, declared: &str) -> Option<SourceRef> {
    let position = tag.attributes.iter().position(|(name, _)| name == "src")?;
    let raw = &tag.attributes[position].1;
    let span = tag.value_spans[position].clone();
    let src = raw.trim();
    if src.is_empty() {
        return None;
    }
    let lead = raw.len() - raw.trim_start().len();
    let start = span.start + lead;
    Some(SourceRef {
        span: start..start + src.len(),
        src: src.to_string(),
        declared: declared.to_string(),
    })
}
