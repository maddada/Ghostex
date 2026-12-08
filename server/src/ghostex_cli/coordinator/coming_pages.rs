//! `ghostex coordinator page add|list|drop`: the Live pages on the user's Being built list
//! (server/src/coordinators/coming_pages.rs). A thread's page goes on it with `start-thread
//! --page`; these add the coordinator's own coming page, list them, and take one off.

use serde_json::{json, Map, Value};

use super::command::{flag_text, target_coordinator};
use crate::ghostex_cli::{
    args::ParsedArgs,
    output::print_json,
    rpc::{call_gxserver_rpc, CliError, CliResult},
};

const USAGE: &str = "Usage: ghostex coordinator page add \"<title>\" [--ask \"<the user's words>\"] | page list | page drop <id> | page retire <page-id|url|file.html>...";

pub(super) fn page(parsed: &ParsedArgs) -> CliResult<()> {
    let verb = parsed.rest.first().map(String::as_str).unwrap_or("list");
    if verb == "retire" {
        let pages: Vec<String> = parsed.rest[1..].to_vec();
        if pages.is_empty() {
            return Err(CliError::Other(USAGE.into()));
        }
        if let Some(bad) = pages
            .iter()
            .find(|page| !crate::ghostex_cli::page::looks_like_page_ref(page))
        {
            return Err(CliError::Other(format!(
                "{bad} is not a Live page (give a 32-character page id, URL, or file path; for a question tag run `ghostex coordinator withdraw {bad}`)."
            )));
        }
        return crate::ghostex_cli::page::retire_pages_with_flags(&pages, &parsed.flags);
    }
    let (coordinator, flags) = target_coordinator(parsed)?;
    let mut params = Map::new();
    params.insert("projectId".into(), coordinator["projectId"].clone());
    params.insert("sessionId".into(), coordinator["sessionId"].clone());
    let rest = || parsed.rest[1..].join(" ").trim().to_string();
    match verb {
        "add" => {
            let title = Some(rest())
                .filter(|title| !title.is_empty())
                .or_else(|| flag_text(&parsed.flags, "title"))
                .ok_or_else(|| CliError::Other(USAGE.into()))?;
            params.insert("op".into(), json!("beingBuiltAdd"));
            params.insert("title".into(), json!(title));
            if let Some(ask) = flag_text(&parsed.flags, "ask") {
                params.insert("ask".into(), json!(ask));
            }
        }
        "drop" => {
            let id = Some(rest())
                .filter(|id| !id.is_empty())
                .ok_or_else(|| CliError::Other(USAGE.into()))?;
            params.insert("op".into(), json!("beingBuiltDrop"));
            params.insert("id".into(), json!(id));
        }
        "list" => {
            params.insert("op".into(), json!("beingBuiltList"));
        }
        _ => return Err(CliError::Other(USAGE.into())),
    }
    let result = call_gxserver_rpc("/api/coordinatorBoard", &Value::Object(params), &flags)?;
    if parsed.flags.truthy("json") {
        print_json(&result);
        return Ok(());
    }
    match verb {
        "add" => println!(
            "Page {} is on the user's In progress list. Give the page's <title> exactly \"{}\": the ghostex show of a page with that title takes it off.",
            result["id"].as_str().unwrap_or_default(),
            result["title"].as_str().unwrap_or_default()
        ),
        "drop" => println!(
            "Page {} is off the user's In progress list.",
            result["id"].as_str().unwrap_or_default()
        ),
        _ => {
            let pages = result["pages"].as_array().cloned().unwrap_or_default();
            if pages.is_empty() {
                println!("In progress: none.");
            }
            for page in pages {
                let who = match page["builder"]["kind"].as_str() {
                    Some("coordinator") => "you".to_string(),
                    _ => page["builder"]["globalRef"]
                        .as_str()
                        .or(page["builder"]["title"].as_str())
                        .unwrap_or("its thread")
                        .to_string(),
                };
                println!(
                    "{}  {}  [{}] by {who}, asked {}",
                    page["id"].as_str().unwrap_or_default(),
                    page["title"].as_str().unwrap_or_default(),
                    page["state"].as_str().unwrap_or_default(),
                    page["askedAt"].as_str().unwrap_or_default(),
                );
            }
        }
    }
    Ok(())
}
