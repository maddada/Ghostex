//! Overrides of one section of the playbook.

use super::*;

/// One per-section replacement override stored under `sectionOverrides` or
/// `projectSectionOverrides[<ownerProjectId>]`.
#[derive(Clone, Debug, Default)]
pub(super) struct SectionOverride {
    pub(super) heading: String,
    pub(super) text: String,
    /// Digest of the section body this override replaced when saved, to flag upstream updates.
    pub(super) base: String,
    pub(super) updated_at: String,
}

impl SectionOverride {
    pub(super) fn from_value(value: &Value) -> Option<Self> {
        let text = value.get("text")?.as_str()?.trim().to_string();
        if text.is_empty() {
            return None;
        }
        Some(Self {
            heading: value
                .get("heading")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default()
                .to_string(),
            text,
            base: value
                .get("base")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            updated_at: value
                .get("updatedAt")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }

    pub(super) fn to_value(&self) -> Value {
        json!({
            "heading": self.heading,
            "text": self.text,
            "base": self.base,
            "updatedAt": self.updated_at,
        })
    }
}

/// One `## ` section parsed out of a playbook Markdown document.
#[derive(Clone, Debug)]
pub(super) struct PlaybookSection {
    pub(super) id: String,
    pub(super) heading: String,
    pub(super) body: String,
}

/// Deterministic lowercase ASCII slug for a `## ` playbook heading (trailing parenthetical dropped).
fn section_slug(heading: &str) -> String {
    let base = heading.split('(').next().unwrap_or(heading).trim();
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in base.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "section".to_string()
    } else {
        out
    }
}

/// Splits Markdown into `(preamble, sections)` on top-level `## ` headings (skipping fenced code).
pub(super) fn parse_playbook_sections(markdown: &str) -> (String, Vec<PlaybookSection>) {
    let mut preamble = Vec::<&str>::new();
    let mut sections = Vec::<PlaybookSection>::new();
    let mut current_heading: Option<String> = None;
    let mut current_lines = Vec::<&str>::new();
    let mut used_ids = std::collections::HashSet::<String>::new();
    let mut fenced = false;

    let flush = |heading: String,
                 lines: &mut Vec<&str>,
                 used: &mut std::collections::HashSet<String>,
                 out: &mut Vec<PlaybookSection>| {
        let base_id = section_slug(&heading);
        let mut id = base_id.clone();
        let mut suffix = 2usize;
        while !used.insert(id.clone()) {
            id = format!("{base_id}-{suffix}");
            suffix += 1;
        }
        let body = lines.join("\n").trim().to_string();
        lines.clear();
        out.push(PlaybookSection { id, heading, body });
    };

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && trimmed.starts_with("## ") && !trimmed.starts_with("###") {
            let heading = trimmed[3..].trim().to_string();
            if !heading.is_empty() {
                if let Some(prev) = current_heading.take() {
                    flush(prev, &mut current_lines, &mut used_ids, &mut sections);
                }
                current_heading = Some(heading);
                continue;
            }
        }
        if current_heading.is_some() {
            current_lines.push(line);
        } else {
            preamble.push(line);
        }
    }
    if let Some(prev) = current_heading.take() {
        flush(prev, &mut current_lines, &mut used_ids, &mut sections);
    }
    (preamble.join("\n").trim().to_string(), sections)
}

/// Replaces matching `## ` section bodies in place (`project` takes precedence over `global`).
/// Overrides whose section id no longer exists in `markdown` are appended under
/// `## Custom section overrides` so user rules are never silently dropped on an upstream rename.
pub(super) fn apply_section_overrides(
    markdown: &str,
    global: &Map<String, Value>,
    project: Option<&Map<String, Value>>,
) -> (String, bool) {
    let has_global = global
        .values()
        .any(|v| SectionOverride::from_value(v).is_some());
    let has_project = project.is_some_and(|map| {
        map.values()
            .any(|v| SectionOverride::from_value(v).is_some())
    });
    if !has_global && !has_project {
        return (markdown.trim().to_string(), false);
    }
    let (preamble, sections) = parse_playbook_sections(markdown);
    let mut matched = std::collections::HashSet::<String>::new();
    let mut parts = Vec::<String>::new();
    let mut applied = false;
    if !preamble.is_empty() {
        parts.push(preamble);
    }
    for section in &sections {
        let proj = project
            .and_then(|map| map.get(&section.id))
            .and_then(SectionOverride::from_value);
        let glob = global
            .get(&section.id)
            .and_then(SectionOverride::from_value);
        if proj.is_some() || glob.is_some() {
            matched.insert(section.id.clone());
            applied = true;
        }
        let body = proj
            .or(glob)
            .map(|entry| entry.text)
            .unwrap_or_else(|| section.body.clone());
        if body.is_empty() {
            parts.push(format!("## {}", section.heading));
        } else {
            parts.push(format!("## {}\n\n{body}", section.heading));
        }
    }
    let mut orphan_keys = std::collections::BTreeSet::<String>::new();
    for (key, value) in global {
        if !matched.contains(key) && SectionOverride::from_value(value).is_some() {
            orphan_keys.insert(key.clone());
        }
    }
    if let Some(map) = project {
        for (key, value) in map {
            if !matched.contains(key) && SectionOverride::from_value(value).is_some() {
                orphan_keys.insert(key.clone());
            }
        }
    }
    if !orphan_keys.is_empty() {
        applied = true;
        let mut custom = vec!["## Custom section overrides".to_string()];
        for key in orphan_keys {
            let entry = project
                .and_then(|map| map.get(&key))
                .and_then(SectionOverride::from_value)
                .or_else(|| global.get(&key).and_then(SectionOverride::from_value));
            if let Some(entry) = entry {
                let heading = if entry.heading.is_empty() {
                    key.as_str()
                } else {
                    entry.heading.as_str()
                };
                custom.push(format!("### {heading}\n\n{}", entry.text));
            }
        }
        parts.push(custom.join("\n\n"));
    }
    (parts.join("\n\n"), applied)
}

/// Resolves a user-supplied section id or heading title against parsed `sections` (also allowing
/// existing stored keys so orphaned overrides can be cleared).
pub(super) fn match_section_id(
    input: &str,
    sections: &[PlaybookSection],
    existing: &Map<String, Value>,
) -> Option<(String, String, String)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let slug = section_slug(trimmed);
    let slug_no_and = slug.replace("-and-", "-");
    if let Some(section) = sections.iter().find(|s| {
        s.id.eq_ignore_ascii_case(trimmed)
            || s.heading.eq_ignore_ascii_case(trimmed)
            || s.id == slug
            || s.id == slug_no_and
    }) {
        return Some((
            section.id.clone(),
            section.heading.clone(),
            section.body.clone(),
        ));
    }
    if let Some((key, value)) = existing
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&lower) || k.as_str() == slug)
    {
        let heading = SectionOverride::from_value(value)
            .map(|entry| entry.heading)
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| key.clone());
        return Some((key.clone(), heading, String::new()));
    }
    None
}

/// Clean `{ id: { heading, text, updatedAt } }` summary map for RPC responses.
pub(super) fn section_overrides_summary(map: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for (key, value) in map {
        if let Some(entry) = SectionOverride::from_value(value) {
            out.insert(
                key.clone(),
                json!({
                    "heading": entry.heading,
                    "text": entry.text,
                    "updatedAt": entry.updated_at,
                }),
            );
        }
    }
    Value::Object(out)
}
