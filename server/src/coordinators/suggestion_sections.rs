//! The suggestions in an agent's reply: the bullets under its `💡` sections. A coordinator's become
//! cards in the Inbox (stop_guard.rs); any other agent's go on the project's list of suggestions
//! without a card (session_needs_you/suggestion_lines.rs).

use ghostex_gx_protocol::suggestion_ratings;

/// One top-level bullet of a `💡` section: its bold-free lead (before `: `), the rest, and the
/// bullet as written.
struct SuggestionBullet {
    lead: String,
    rest: String,
    written: String,
    /// Its rating, written in front (`P2 Bug: …`), or empty.
    rating: &'static str,
}

/// One card of a reply.
pub(super) struct SuggestionCard {
    pub(super) title: String,
    pub(super) detail: String,
    /// Its rating (gx-protocol `suggestion_ratings`), or empty.
    pub(super) rating: &'static str,
}

/// The cards a reply's `💡` sections make: one card per section, as much as its highest bullet.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User, of a coordinator's four-step answer under a `💡 Best way to try Coordinator v2 here` heading that became four Inbox cards: "wtf is this why answering like this in 4 suggestion pieces are u serious? why not 1 with 4 steps maybe?". A section with one bullet keeps its own card (`Suggestion: <lead>`, the rest as its detail). A section with several makes one card titled from the heading's own words (`Suggestion: Best way to try Coordinator v2 here`), or, when the heading only says "Suggestion(s)", from the first bullet's lead plus "and N more"; its detail lists every bullet in order, so Do it, Reply and Not now act on the whole card. Supersedes one card per bullet.
/// SEE-ALSO: the `💡` lines in playbook.md and playbook_v1.md (an answer to the user's own question never goes under `💡`).
pub(super) fn suggestion_cards(reply: &str) -> Vec<SuggestionCard> {
    suggestion_sections(reply, false)
        .into_iter()
        .filter_map(|(heading, bullets)| {
            let rating = (bullets.iter()).fold("", |highest, bullet| {
                suggestion_ratings::higher(highest, bullet.rating)
            });
            let (title, detail) = card_words(&heading, &bullets)?;
            Some(SuggestionCard {
                title,
                detail,
                rating,
            })
        })
        .collect()
}

fn card_words(heading: &str, bullets: &[SuggestionBullet]) -> Option<(String, String)> {
    match bullets {
        [] => None,
        [one] => Some(typed_card(one).unwrap_or_else(|| {
            (
                format!("Suggestion: {}", one.lead),
                if one.rest.is_empty() {
                    one.written.clone()
                } else {
                    one.rest.clone()
                },
            )
        })),
        [first, others @ ..] => {
            let title = if heading.is_empty() {
                format!("Suggestion: {} and {} more", first.lead, others.len())
            } else {
                format!("Suggestion: {heading}")
            };
            let detail = bullets
                .iter()
                .map(|bullet| {
                    if bullet.rest.is_empty() {
                        format!("- {}", bullet.lead)
                    } else {
                        format!("- **{}:** {}", bullet.lead, bullet.rest)
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            Some((title, detail))
        }
    }
}

/// The `💡` sections of a reply, each with its heading's own words and its bullets. `plain` takes a
/// "Suggestions" heading without the mark too, and ends a section at the next bold line.
fn suggestion_sections(reply: &str, plain: bool) -> Vec<(String, Vec<SuggestionBullet>)> {
    let mut sections: Vec<(String, Vec<SuggestionBullet>)> = Vec::new();
    let mut in_section = false;
    let mut fenced = false;
    for raw in reply.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let unheaded = trimmed.trim_start_matches('#').trim_start();
        let heading = unheaded
            .strip_prefix('💡')
            .or_else(|| plain_heading(trimmed).filter(|_| plain));
        if let Some(heading) = heading {
            in_section = true;
            sections.push((suggestion_heading(heading), Vec::new()));
            continue;
        }
        if !in_section {
            continue;
        }
        if trimmed.starts_with('#')
            || (plain && is_bold_line(trimmed))
            || trimmed.starts_with(['✅', '🚀', '📣', '🛫', '🔄', '📦', '🧪', '⚠', '🛑', '❓'])
        {
            in_section = false;
            continue;
        }
        let bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .map(str::trim);
        let Some(bullet) =
            bullet.filter(|b| !b.is_empty() && raw.len() - raw.trim_start().len() < 2)
        else {
            continue;
        };
        let clean = bullet.replace("**", "");
        let (rating, clean) = suggestion_ratings::split_front(&clean);
        let rated = !rating.is_empty();
        let (lead, rest) = match clean.split_once(": ") {
            Some((head, rest)) if !head.is_empty() && head.chars().count() <= 96 => {
                (head.trim(), rest.trim())
            }
            _ => (clean, ""),
        };
        let lead = lead
            .strip_prefix("Suggestion:")
            .or_else(|| lead.strip_prefix("suggestion:"))
            .map(str::trim)
            .unwrap_or(lead);
        if let Some((_, bullets)) = sections.last_mut() {
            // A P0 says why; without a reason it counts as not rated.
            let rating = if rating == "p0" && rest.is_empty() {
                ""
            } else {
                rating
            };
            bullets.push(SuggestionBullet {
                lead: lead.to_string(),
                rest: rest.to_string(),
                written: if rated {
                    clean.to_string()
                } else {
                    bullet.to_string()
                },
                rating,
            });
        }
    }
    sections
}

fn is_bold_line(line: &str) -> bool {
    line.len() > 4 && line.starts_with("**") && line.trim_end_matches(':').ends_with("**")
}

/// "Suggestions" as a heading or a bold line of its own.
fn plain_heading(line: &str) -> Option<&str> {
    if !line.starts_with('#') && !is_bold_line(line) {
        return None;
    }
    let words = line
        .trim_matches(|c: char| matches!(c, '#' | '*' | ':') || c.is_whitespace())
        .trim();
    ["suggestion", "suggestions"]
        .iter()
        .any(|word| words.eq_ignore_ascii_case(word))
        .then_some(words)
}

/// Each suggestion of a reply on its own, as its title and the rest of its words.
pub(crate) fn suggestion_bullets(reply: &str) -> Vec<(String, String)> {
    suggestion_sections(reply, true)
        .into_iter()
        .flat_map(|(_, bullets)| bullets)
        .map(|one| {
            if let Some((title, detail)) = typed_card(&one) {
                return (title, detail);
            }
            if !one.rest.is_empty() {
                return (one.lead, one.rest);
            }
            // One long line: its first sentence is the title.
            match one.lead.split_once(". ") {
                Some((first, rest)) => (first.to_string(), rest.to_string()),
                None => (one.lead, String::new()),
            }
        })
        .collect()
}

/// The card of a bullet that starts with a type (`Bug: The list is cut off. It hides…`).
fn typed_card(one: &SuggestionBullet) -> Option<(String, String)> {
    let kind = ghostex_gx_protocol::suggestion_types::SUGGESTION_TYPES
        .iter()
        .find(|kind| kind.word.eq_ignore_ascii_case(&one.lead))?;
    let (title, rest) = one
        .rest
        .split_once(": ")
        .or_else(|| one.rest.split_once(". "))
        .unwrap_or((&one.rest, ""));
    let title = title.trim().trim_end_matches('.');
    (!title.is_empty()).then(|| (format!("{}: {title}", kind.word), rest.trim().to_string()))
}

/// A `💡` heading's own words (`Best way to try Coordinator v2 here`), or empty when it only says
/// "Suggestion(s)".
fn suggestion_heading(heading: &str) -> String {
    let words = heading
        .replace("**", "")
        .trim()
        .trim_start_matches('\u{fe0f}')
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_string();
    match words.to_ascii_lowercase().as_str() {
        "" | "suggestion" | "suggestions" => String::new(),
        _ => words,
    }
}
