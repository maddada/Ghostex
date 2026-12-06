//! `ghostex coordinator item page` (and `ghostex work item page`): builds a v2 Live page HTML
//! file directly from a coordinator's work items — one `.gx-card` per item with the user's own
//! words, status/where it landed, what changed, steps, links, screenshots, and any open asks as
//! `<gx-question>` placed right under that item's card.
//!
//! With `--unseen`, gathers the "Finished since you looked" pile into one page and appends a
//! single `<gx-question>` (unless `--no-ping` is passed or the items already have open asks) so
//! publishing the page delivers one page and one ping instead of burying finished work in chat.

use std::{
    fs,
    path::{Path, PathBuf},
};

use chrono::{DateTime, Local, Utc};
use serde_json::{json, Map, Value};

use super::command::{flag_text, target_coordinator};
use super::request_rows;
use crate::ghostex_cli::{
    agents,
    args::ParsedArgs,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

const PAGE_HELP: &str = "Usage: ghostex coordinator item page [W1 W2 ... | --turn | --unseen]
                                      [--title \"<title>\"] [--out <file.html>]
                                      [--ping | --no-ping] [--json] [--coordinator <ref>]

Builds a v2 Live page HTML file from your work items: one card per item with the user's own
words, status and where it landed, what changed, steps, links and images, and open asks placed as
<gx-question> right below each card.

  W1 W2 ...    Include these exact items (in the order given).
  --unseen     Include every finished item the user has not seen yet (\"Finished since you looked\"),
               with one question at the end so `ghostex show` sends one page and one ping.
  --turn       Include items touched recently or still needing attention (default when no items are named).
  --title      Custom page title (must name a real subject, never a generic word like \"Report\").
  --out        Where to write the HTML file (default: ~/.local/share/agent-work/Ghostex/item-pages/...).
  --ping       Append a single review question when none of the cards has an open ask.
  --no-ping    Skip the review question on `--unseen` so the page is a quiet status page.

Then publish it with `ghostex show <file.html>` (and for `--unseen`, run `ghostex coordinator item mark-seen --all`).";

const RECENT_TURN_HOURS: i64 = 4;

pub(super) fn run_item_page(parsed: &ParsedArgs, words: &[String]) -> CliResult<()> {
    if parsed.flags.truthy("help")
        || parsed.flags.truthy("h")
        || words
            .first()
            .is_some_and(|w| matches!(w.as_str(), "help" | "--help" | "-h"))
    {
        println!("{PAGE_HELP}");
        return Ok(());
    }
    let (coordinator, flags) = target_coordinator(parsed)?;
    let unseen_mode = parsed.flags.truthy("unseen") || parsed.flags.truthy("finished");
    let turn_mode = parsed.flags.truthy("turn");
    let explicit_ping = parsed.flags.truthy("ping");
    let no_ping = parsed.flags.truthy("noPing") || parsed.flags.truthy("no-ping");
    let json_out = parsed.flags.truthy("json");
    let custom_title = flag_text(&parsed.flags, "title");
    let out_flag = flag_text(&parsed.flags, "out");

    let mut params = Map::new();
    params.insert("projectId".into(), coordinator["projectId"].clone());
    params.insert("sessionId".into(), coordinator["sessionId"].clone());
    params.insert("op".into(), json!("list"));
    params.insert("all".into(), json!(true));
    let work = call_gxserver_rpc("/api/coordinatorWork", &Value::Object(params), &flags)?;

    let all_items: Vec<&Value> = work["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["kind"] == "item")
        .collect();

    let selected: Vec<&Value> = if !words.is_empty() {
        let mut chosen = Vec::new();
        for raw in words {
            let wanted = normalize_item_ref(raw);
            let found = all_items
                .iter()
                .copied()
                .find(|item| agents::text(item, "ref").eq_ignore_ascii_case(&wanted))
                .ok_or_else(|| CliError::Other(format!("No work item {raw}.")))?;
            if !chosen.iter().any(|existing: &&Value| {
                agents::text(existing, "ref") == agents::text(found, "ref")
            }) {
                chosen.push(found);
            }
        }
        chosen
    } else if unseen_mode {
        all_items
            .iter()
            .copied()
            .filter(|item| item["unseenFinished"] == true)
            .collect()
    } else {
        select_turn_items(&all_items, turn_mode)
    };

    if selected.is_empty() {
        let message = if unseen_mode {
            "No unseen finished items to put on a page."
        } else {
            "No matching work items to put on a page. Pass item refs (W1 W2 ...) or --unseen."
        };
        if json_out {
            print_json(&json!({ "ok": false, "empty": true, "message": message }));
            return Ok(());
        }
        return Err(CliError::Other(message.to_string()));
    }

    let next_tag_start = parse_tag_number(agents::text(&work, "nextFreeTag")).unwrap_or(1);
    let session_title = agents::text(&coordinator, "title");
    let page_title = custom_title.unwrap_or_else(|| default_title(&selected, unseen_mode));
    let eyebrow = if unseen_mode {
        "Finished since you looked".to_string()
    } else if !session_title.is_empty() {
        session_title.to_string()
    } else {
        "Work items".to_string()
    };
    let want_ping = (unseen_mode && !no_ping) || explicit_ping;

    let built = render_items_html(
        &page_title,
        &eyebrow,
        &selected,
        unseen_mode,
        want_ping,
        next_tag_start,
    );

    let out_path = match out_flag {
        Some(path) => PathBuf::from(path),
        None => default_output_path(agents::text(&coordinator, "sessionId"), unseen_mode)?,
    };
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            CliError::Other(format!("Could not create {}: {error}", parent.display()))
        })?;
    }
    fs::write(&out_path, &built.html).map_err(|error| {
        CliError::Other(format!("Could not write {}: {error}", out_path.display()))
    })?;

    let item_refs: Vec<String> = selected
        .iter()
        .map(|item| agents::text(item, "ref").to_string())
        .collect();

    if json_out {
        print_json(&json!({
            "ok": true,
            "path": out_path.display().to_string(),
            "title": page_title,
            "items": item_refs,
            "questionTags": built.tags,
            "unseen": unseen_mode,
        }));
        return Ok(());
    }

    let quoted = shell_word(&out_path.display().to_string());
    println!(
        "Wrote {} ({} item{}, {} question{}).",
        out_path.display(),
        item_refs.len(),
        if item_refs.len() == 1 { "" } else { "s" },
        built.tags.len(),
        if built.tags.len() == 1 { "" } else { "s" },
    );
    println!("Next: ghostex show {quoted}");
    if unseen_mode {
        println!(
            "After showing: ghostex coordinator item mark-seen {}",
            item_refs.join(" ")
        );
    }
    Ok(())
}

struct BuiltItemPage {
    html: String,
    tags: Vec<String>,
}

fn normalize_item_ref(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(digits) = trimmed.strip_prefix(['W', 'w', 'B', 'b']) {
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            return format!("W{digits}");
        }
    }
    if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
        return format!("W{trimmed}");
    }
    trimmed.to_ascii_uppercase()
}

fn parse_tag_number(tag: &str) -> Option<u64> {
    tag.trim()
        .strip_prefix(['Q', 'q'])
        .and_then(|digits| digits.parse::<u64>().ok())
        .filter(|n| *n > 0)
}

fn select_turn_items<'a>(items: &[&'a Value], strict_turn: bool) -> Vec<&'a Value> {
    let now = Utc::now();
    let cutoff = now - chrono::Duration::hours(RECENT_TURN_HOURS);
    let mut picked: Vec<&'a Value> = items
        .iter()
        .copied()
        .filter(|item| {
            let status = agents::text(item, "status");
            if status == "dropped" {
                return false;
            }
            if item["unseenFinished"] == true {
                return true;
            }
            if matches!(status, "needs" | "blocked") {
                return true;
            }
            let recent = item["at"]
                .as_str()
                .and_then(|at| DateTime::parse_from_rfc3339(at).ok())
                .is_some_and(|at| at.with_timezone(&Utc) >= cutoff);
            if recent && status != "later" {
                return true;
            }
            !strict_turn && matches!(status, "moving" | "idle")
        })
        .collect();

    if picked.is_empty() {
        picked = items
            .iter()
            .copied()
            .filter(|item| !matches!(agents::text(item, "status"), "dropped" | "finished"))
            .collect();
    }

    picked.sort_by_key(|item| match agents::text(item, "status") {
        "blocked" => 0u8,
        "needs" => 1,
        "finished" => 2,
        "moving" => 3,
        "idle" => 4,
        "waiting" => 5,
        _ => 6,
    });
    picked
}

fn default_title(selected: &[&Value], unseen_mode: bool) -> String {
    let first_ref = agents::text(selected[0], "ref");
    let first_title = clip_words(agents::text(selected[0], "title"), 52);
    if unseen_mode {
        if selected.len() == 1 {
            format!("Finished: {first_title}")
        } else {
            format!(
                "Finished since you looked: {first_title} and {} more",
                selected.len() - 1
            )
        }
    } else if selected.len() == 1 {
        format!("{first_ref}: {first_title}")
    } else {
        format!("{first_title} and {} more", selected.len() - 1)
    }
}

fn default_output_path(session_id: &str, unseen_mode: bool) -> CliResult<PathBuf> {
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| CliError::Other("HOME is not set; pass --out <file.html>.".into()))?;
    let safe_sid: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    let safe_sid = if safe_sid.is_empty() {
        "coordinator".to_string()
    } else {
        safe_sid
    };
    let stamp = Local::now().format("%Y%m%d-%H%M%S");
    let kind = if unseen_mode { "finished" } else { "items" };
    Ok(home
        .join(".local/share/agent-work/Ghostex/item-pages")
        .join(format!("{safe_sid}-{kind}-{stamp}.html")))
}

fn render_items_html(
    title: &str,
    eyebrow: &str,
    items: &[&Value],
    unseen_mode: bool,
    want_ping: bool,
    mut next_tag: u64,
) -> BuiltItemPage {
    let mut tags = Vec::new();
    let mut cards_html = String::new();
    let mut finished_count = 0usize;
    let mut open_ask_count = 0usize;
    let pictures_folder = request_rows::pictures_folder();
    let mut pictures = request_rows::PagePictures::default();
    let mut has_request_rows = false;

    for item in items {
        let iref = agents::text(item, "ref");
        let ititle = agents::text(item, "title");
        let status = agents::text(item, "status");
        let status_text = human_status(status, item);
        if status == "finished" {
            finished_count += 1;
        }

        cards_html.push_str("  <div class=\"gx-card gx-item-card\">\n");
        cards_html.push_str(&format!(
            "    <div class=\"gx-item-top\"><span class=\"gx-item-tag\">{}</span><span class=\"gx-item-tag\">{}</span>",
            esc(iref),
            esc(&status_text)
        ));
        let parent_ref = agents::text(item, "parent");
        if !parent_ref.is_empty() {
            let parent_title = agents::text(item, "parentTitle");
            let label = if parent_title.is_empty() {
                format!("Part of {parent_ref}")
            } else {
                format!("Part of {parent_ref}: {}", clip_words(parent_title, 36))
            };
            cards_html.push_str(&format!(
                "<span class=\"gx-item-tag\">{}</span>",
                esc(&label)
            ));
        }
        if item["untested"] == true {
            cards_html.push_str("<span class=\"gx-item-tag\">Untested</span>");
        }
        cards_html.push_str("</div>\n");
        cards_html.push_str(&format!("    <h3>{}</h3>\n", esc(ititle)));

        // The user's own words (`requests.rows`), pictures as thumbnails (request_rows.rs).
        let req_rows: String = item
            .pointer("/requests/rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|req| {
                request_rows::request_row_html(req, pictures_folder.as_deref(), &mut pictures)
            })
            .collect();
        if !req_rows.is_empty() {
            has_request_rows = true;
            cards_html.push_str("    <div class=\"gx-item-asks\">\n");
            cards_html.push_str("      <div class=\"gx-item-label\">What you asked</div>\n");
            cards_html.push_str("      <ul class=\"gx-ask-list\">\n");
            cards_html.push_str(&req_rows);
            cards_html.push_str("      </ul>\n");
            cards_html.push_str("    </div>\n");
        }

        // What changed / where it stands (`now`).
        let now_line = agents::text(item, "now");
        if !now_line.is_empty() {
            cards_html.push_str(&format!(
                "    <p class=\"gx-item-now\">{}</p>\n",
                esc(now_line)
            ));
        }

        // Steps (non-chore).
        let step_rows = item
            .pointer("/steps/rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !step_rows.is_empty() {
            cards_html.push_str("    <ul class=\"gx-item-steps\">\n");
            for step in &step_rows {
                let text = agents::text(step, "text");
                if text.is_empty() {
                    continue;
                }
                let mark = if step["done"] == true {
                    "Done: "
                } else {
                    "Next: "
                };
                cards_html.push_str(&format!(
                    "      <li><strong>{}</strong>{}</li>\n",
                    esc(mark),
                    esc(text)
                ));
            }
            cards_html.push_str("    </ul>\n");
        }

        // Child progress when this item is a parent.
        let child_rows = item
            .pointer("/children/rows")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if !child_rows.is_empty() {
            let done = item["children"]["done"].as_u64().unwrap_or(0);
            let total = item["children"]["total"].as_u64().unwrap_or(0);
            cards_html.push_str(&format!(
                "    <div class=\"gx-item-label\">{done} of {total} items done</div>\n    <ul class=\"gx-item-steps\">\n"
            ));
            for child in &child_rows {
                cards_html.push_str(&format!(
                    "      <li>{} {} ({})</li>\n",
                    esc(agents::text(child, "ref")),
                    esc(agents::text(child, "title")),
                    esc(agents::text(child, "statusLabel")),
                ));
            }
            cards_html.push_str("    </ul>\n");
        }

        // Links and screenshots.
        let mut rendered_links = Vec::new();
        let mut image_links = Vec::new();
        for link in item["links"].as_array().into_iter().flatten() {
            let url = agents::text(link, "url");
            if url.is_empty() {
                continue;
            }
            let label = agents::text(link, "label");
            let state = agents::text(link, "state");
            if is_image_path(url) && Path::new(url).is_file() {
                image_links.push((url.to_string(), label.to_string()));
            } else {
                let display = if !label.is_empty() && !state.is_empty() {
                    format!("{label} ({state})")
                } else if !label.is_empty() {
                    label.to_string()
                } else {
                    url.to_string()
                };
                rendered_links.push((url.to_string(), display));
            }
        }
        if !rendered_links.is_empty() {
            cards_html.push_str("    <div class=\"gx-item-links\">\n");
            for (url, display) in rendered_links {
                if url.starts_with("http://") || url.starts_with("https://") {
                    cards_html.push_str(&format!(
                        "      <a href=\"{}\" target=\"_blank\" rel=\"noopener\">{}</a>\n",
                        attr(&url),
                        esc(&display)
                    ));
                } else {
                    cards_html.push_str(&format!("      <code>{}</code>\n", esc(&url)));
                }
            }
            cards_html.push_str("    </div>\n");
        }
        for (path, caption) in image_links {
            cards_html.push_str(&format!(
                "    <figure class=\"gx-item-shot\"><img src=\"{}\" alt=\"{}\"></figure>\n",
                attr(&path),
                attr(if caption.is_empty() { ititle } else { &caption })
            ));
        }
        cards_html.push_str("  </div>\n");

        // Open asks on this item become `<gx-question>` placed right below its card, using fresh
        // tags from `nextFreeTag` so `ghostex show` never collides with the item's own WorkAsk tag.
        for ask in item["asks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|ask| ask["open"] == true)
        {
            let tag = format!("Q{next_tag}");
            next_tag += 1;
            tags.push(tag.clone());
            open_ask_count += 1;

            let q_title = format!("{iref}: {}", agents::text(ask, "text"));
            let multi_attr = if ask["multiple"] == true {
                " multiple"
            } else {
                ""
            };
            cards_html.push_str(&format!(
                "  <gx-question tag=\"{}\" title=\"{}\"{multi_attr}>\n",
                attr(&tag),
                attr(&q_title)
            ));
            let detail = agents::text(ask, "detail");
            if !detail.is_empty() {
                cards_html.push_str(&format!("    <p>{}</p>\n", esc(detail)));
            }
            let answers = ask["answers"].as_array().cloned().unwrap_or_default();
            if answers.is_empty() {
                cards_html.push_str("    <gx-choice value=\"done\" recommended>Done</gx-choice>\n");
                cards_html.push_str("    <gx-choice value=\"later\">Later</gx-choice>\n");
            } else {
                for answer in &answers {
                    let label = agents::text(answer, "label");
                    if label.is_empty() {
                        continue;
                    }
                    let rec = if answer["recommended"] == true {
                        " recommended"
                    } else {
                        ""
                    };
                    cards_html.push_str(&format!(
                        "    <gx-choice value=\"{}\"{rec}>{}</gx-choice>\n",
                        attr(label),
                        esc(label)
                    ));
                }
            }
            cards_html.push_str("  </gx-question>\n");
        }
    }

    // For `--unseen` (or explicit `--ping`), when none of the cards has an open ask, add one short
    // confirmation question so publishing produces one page and one ping instead of a silent status.
    if want_ping && open_ask_count == 0 {
        let tag = format!("Q{next_tag}");
        tags.push(tag.clone());
        let q_title = if unseen_mode {
            format!(
                "Finished since you looked ({} item{})",
                items.len(),
                if items.len() == 1 { "" } else { "s" }
            )
        } else {
            format!("Review: {}", clip_words(title, 48))
        };
        cards_html.push_str(&format!(
            "  <gx-question tag=\"{}\" title=\"{}\">\n",
            attr(&tag),
            attr(&q_title)
        ));
        cards_html.push_str("    <gx-choice value=\"seen\" recommended>Looks good</gx-choice>\n");
        cards_html.push_str("    <gx-choice value=\"follow-up\">Needs a follow-up</gx-choice>\n");
        cards_html.push_str("  </gx-question>\n");
    }

    let has_questions = !tags.is_empty();
    let container_open = if has_questions {
        "<gx-questions submit=\"Send to the coordinator\">"
    } else {
        "<gx-page>"
    };
    let container_close = if has_questions {
        "</gx-questions>"
    } else {
        "</gx-page>"
    };

    let lede = if unseen_mode {
        format!(
            "{} finished while other work ran. Everything is collected here in one place.",
            if items.len() == 1 {
                "1 item".to_string()
            } else {
                format!("{} items", items.len())
            }
        )
    } else {
        format!(
            "{} item{} from this coordinator.",
            items.len(),
            if items.len() == 1 { "" } else { "s" }
        )
    };

    let mut chips = vec![format!(
        "<b>{}</b> item{}",
        items.len(),
        if items.len() == 1 { "" } else { "s" }
    )];
    if finished_count > 0 {
        chips.push(format!("<b>{finished_count}</b> finished"));
    }
    if open_ask_count > 0 {
        chips.push(format!(
            "<b>{open_ask_count}</b> question{}",
            if open_ask_count == 1 { "" } else { "s" }
        ));
    }
    let chips_html: String = chips
        .into_iter()
        .map(|chip| format!("<span class=\"gx-chip\">{chip}</span>"))
        .collect();

    let (rows_style, rows_script) = if has_request_rows {
        (
            request_rows::REQUEST_ROWS_STYLE,
            request_rows::REQUEST_ROWS_SCRIPT,
        )
    } else {
        ("", "")
    };
    let html = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"ghostex-page\" content=\"v2\">\n<title>{title}</title>\n<style>\n{rows_style}.gx-item-top{{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:8px;min-width:0}}\n.gx-item-tag{{display:inline-block;padding:2px 9px;border:1px solid var(--gx-line);border-radius:999px;font-size:12px;line-height:1.35;white-space:normal;max-width:100%;box-sizing:border-box;overflow-wrap:anywhere}}\n.gx-item-card h3{{margin:0 0 8px;overflow-wrap:anywhere}}\n.gx-item-label{{font-size:12px;font-weight:600;opacity:.7;margin:10px 0 4px}}\n.gx-item-asks ul,.gx-item-steps{{margin:4px 0 8px;padding-left:18px;overflow-wrap:anywhere}}\n.gx-item-now{{margin:8px 0;overflow-wrap:anywhere}}\n.gx-item-links{{display:flex;flex-wrap:wrap;gap:10px;margin-top:10px;font-size:13px;min-width:0}}\n.gx-item-links a,.gx-item-links code{{max-width:100%;overflow-wrap:anywhere}}\n.gx-item-shot{{margin:10px 0 0}}\n.gx-item-shot img{{max-width:100%;height:auto;border-radius:8px;display:block}}\n</style>\n</head>\n<body>\n{container_open}\n  <header>\n    <span class=\"gx-eyebrow\">{eyebrow}</span>\n    <h1>{title}</h1>\n    <p class=\"gx-lede\">{lede}</p>\n    <div class=\"gx-chips\">{chips_html}</div>\n  </header>\n{cards_html}{container_close}\n{rows_script}</body>\n</html>\n",
        title = esc(title),
        eyebrow = esc(eyebrow),
        lede = esc(&lede),
    );

    BuiltItemPage { html, tags }
}

fn human_status(status: &str, item: &Value) -> String {
    if status == "finished" {
        let landed = agents::text(item, "landedLabel");
        if !landed.is_empty() {
            return format!("Done, {landed}");
        }
        return "Done".to_string();
    }
    match status {
        "needs" => "Needs you".to_string(),
        "blocked" => "Blocked".to_string(),
        "moving" => "In progress".to_string(),
        "idle" => "Not being worked on".to_string(),
        "waiting" => "Waiting".to_string(),
        "later" => "Later".to_string(),
        other => other.to_string(),
    }
}

fn is_image_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".webp", ".gif"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

fn clip_words(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.trim().to_string();
    }
    let cut: String = text.chars().take(max_chars).collect();
    let trimmed = cut
        .rsplit_once(' ')
        .map(|(head, _)| head)
        .unwrap_or(&cut)
        .trim_end_matches([',', ';', ':', '-', ' ']);
    format!("{trimmed}...")
}

pub(super) fn esc(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn attr(text: &str) -> String {
    esc(text).replace('\'', "&#39;")
}

fn shell_word(text: &str) -> String {
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-~".contains(c))
    {
        text.to_string()
    } else {
        format!("'{}'", text.replace('\'', "'\\''"))
    }
}
