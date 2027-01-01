use serde_json::{json, Value};

use crate::ghostex_cli::args::parse_args;
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_gxserver_server_target, CliError, CliResult,
};
use crate::visual_pages::{
    page_id_of, READ_VISUAL_PAGE_SOURCE_ENDPOINT, REPORT_VISUAL_PAGE_CARD_ENDPOINT,
    RETIRE_VISUAL_PAGES_ENDPOINT,
};

/// `ghostex page retire <page>... [--json]`: takes back Ghostex pages the agent published and
/// replaced, with their open questions (CDXC:Coordinators 2026-11-16 DECISION in
/// server/src/visual_pages/retire.rs).
pub fn page_command(args: &[String]) -> CliResult<()> {
    match args.first().map(String::as_str) {
        Some("retire") => {
            super::computers::refuse_other_computer(&args[1..], "ghostex page retire")?;
            retire_command(&args[1..])
        }
        Some("card") => {
            super::computers::refuse_other_computer(&args[1..], "ghostex page card")?;
            card_command(&args[1..])
        }
        Some("numbers") => numbers_command(&args[1..]),
        None | Some("help") => {
            println!("{}", crate::ghostex_cli::usage::command_usage("page"));
            Ok(())
        }
        Some(other) => Err(CliError::Other(format!(
            "Unknown page command: {other}\n\n{}",
            crate::ghostex_cli::usage::command_usage("page")
        ))),
    }
}

const CARD_USAGE: &str = "page card needs a page, a card and how it goes: ghostex page card <page> <Q12> working|finished|left [--thread <session ref>] [--link <url>] [--text \"<short>\"] [--json]";

/// `ghostex page card <page> <tag> working|finished|left`: how the work of one card the reader sent
/// on its own goes, shown on the card (server/src/visual_pages/cards.rs).
fn card_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let [page, card, state] = parsed.rest.as_slice() else {
        return Err(CliError::Other(CARD_USAGE.to_string()));
    };
    let mut params = json!({"page": page, "card": card, "state": state});
    for key in ["thread", "link", "text"] {
        if let Some(value) = parsed.flags.string_value(key) {
            params[key] = json!(value);
        }
    }
    let target = resolve_gxserver_server_target(&parsed.flags, &params)?;
    let result = request_gxserver_rpc(
        &target,
        REPORT_VISUAL_PAGE_CARD_ENDPOINT,
        &params,
        &parsed.flags,
    )?;
    if parsed.flags.truthy("json") {
        println!("{result}");
    } else {
        println!("{card} now shows as {state} on the page.");
    }
    Ok(())
}

/// `ghostex page numbers <page> [<2.4>...]`: what each section number on a Live page stands for.
fn numbers_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let id = parsed.rest.first().and_then(|page| page_id_of(page));
    let Some(id) = id else {
        return Err(CliError::Other(
            "page numbers needs a Live page's id or address: ghostex page numbers <page> [<2.4>...] [--json]"
                .to_string(),
        ));
    };
    let wanted = &parsed.rest[1..];
    let params = json!({ "pageId": id, "numbers": true });
    let target = resolve_gxserver_server_target(&parsed.flags, &params)?;
    let result = request_gxserver_rpc(
        &target,
        READ_VISUAL_PAGE_SOURCE_ENDPOINT,
        &params,
        &parsed.flags,
    )?;
    let Some(mut numbers) = result["numbers"].as_array().cloned() else {
        return Err(CliError::Other(
            "The page's numbers could not be read: the page is gone, or this Ghostex is older than its command."
                .to_string(),
        ));
    };
    let on_page = !numbers.is_empty();
    numbers.retain(|item| {
        wanted.is_empty()
            || wanted.iter().any(|number| {
                item["number"]
                    .as_str()
                    .is_some_and(|own| own == number || own.starts_with(&format!("{number}.")))
            })
    });
    if parsed.flags.truthy("json") {
        println!("{}", json!({ "pageId": id, "numbers": numbers }));
    } else if !on_page {
        println!("This page has no section numbers: it was published before Ghostex added them.");
    } else if numbers.is_empty() {
        println!("The page has no {}.", wanted.join(" or "));
    } else {
        println!("{}", number_lines(&Value::Array(numbers)).join("\n"));
    }
    Ok(())
}

/// The lines of a `numbers` answer, a part indented under its section.
pub(super) fn number_lines(numbers: &Value) -> Vec<String> {
    numbers
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let depth = item["number"].as_str()?.matches('.').count();
            Some(format!("{}{}", "  ".repeat(depth), item["line"].as_str()?))
        })
        .collect()
}

/// The page id and card a `start-thread --card <page>#<Q12>` names.
pub fn card_ref(raw: &str) -> CliResult<(String, String)> {
    raw.rsplit_once('#')
        .and_then(|(page, card)| Some((page_id_of(page)?, card.trim().to_string())))
        .filter(|(_, card)| !card.is_empty())
        .ok_or_else(|| {
            CliError::Other(
                "--card names a page and one of its cards: --card <page id>#<Q12> (both are in the <ghostex-page-card> message). No thread was started."
                    .to_string(),
            )
        })
}

pub fn looks_like_page_ref(raw: &str) -> bool {
    if page_id_of(raw).is_some() {
        return true;
    }
    let trimmed = raw.trim().strip_prefix("file://").unwrap_or(raw.trim());
    !trimmed.is_empty()
        && (trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.ends_with(".html")
            || trimmed.ends_with(".htm"))
}

pub(crate) fn retire_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let pages: Vec<String> = parsed.rest.clone();
    if pages.is_empty() {
        return Err(CliError::Other(
            "page retire needs a page: ghostex page retire <page id, address, or file.html>... [--discard-answers] [--json]"
                .to_string(),
        ));
    }
    if let Some(bad) = pages.iter().find(|page| !looks_like_page_ref(page)) {
        let trimmed = bad.trim();
        let hint = if trimmed
            .strip_prefix(['Q', 'q'])
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
        {
            format!(" To withdraw a question tag, run `ghostex question withdraw {trimmed}`.")
        } else {
            String::new()
        };
        return Err(CliError::Other(format!(
            "{bad} is not a Live page. Give the page's id (32 characters), its address (the \"url\" in the block `ghostex show` printed), or its HTML file path.{hint}"
        )));
    }
    retire_pages_with_flags(&pages, &parsed.flags)
}

pub fn retire_pages_with_flags(
    pages: &[String],
    flags: &crate::ghostex_cli::args::Flags,
) -> CliResult<()> {
    let params = if flags.truthy("discard-answers") {
        json!({ "pageIds": pages, "discardAnswers": true })
    } else {
        json!({ "pageIds": pages })
    };
    let target = resolve_gxserver_server_target(flags, &params)?;
    let result = request_gxserver_rpc(&target, RETIRE_VISUAL_PAGES_ENDPOINT, &params, flags)?;
    if flags.truthy("json") {
        println!("{result}");
        return Ok(());
    }
    let list = |key: &str| {
        result
            .get(key)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    for page in list("retired") {
        let text = |key: &str| {
            page.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let via = if page["viaCoordinator"] == true {
            " (via coordinator)"
        } else {
            ""
        };
        println!(
            "Retired {} ({}){via}: it no longer waits on the reader.",
            text("title"),
            text("id")
        );
    }
    for page in list("keptWithDraft") {
        let text = |key: &str| {
            page.get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        println!(
            "Kept {} ({}): the reader typed answers there that are not sent yet, so it stays in their Inbox. Publish its replacement with `ghostex show --replaces {}` to move the answers onto it, or run `ghostex page retire {} --discard-answers` to drop them.",
            text("title"),
            text("id"),
            text("id"),
            text("id")
        );
    }
    for id in list("noSession") {
        println!(
            "{}: no chat shows it and no session published it, so it waits on nobody.",
            id.as_str().unwrap_or_default()
        );
    }
    let forbidden = list("forbidden");
    if !forbidden.is_empty() {
        let reasons: Vec<String> = forbidden
            .iter()
            .map(|row| {
                let id = row.get("id").and_then(Value::as_str).unwrap_or_default();
                let reason = row
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("forbidden");
                format!("{id}: {reason}")
            })
            .collect();
        return Err(CliError::Other(reasons.join("\n")));
    }
    let missing = list("notFound");
    if !missing.is_empty() {
        let names: Vec<&str> = missing.iter().filter_map(Value::as_str).collect();
        return Err(CliError::Other(format!(
            "No such page on this computer: {}",
            names.join(", ")
        )));
    }
    Ok(())
}
