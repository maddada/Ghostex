//! `ghostex docs`: the Ghostex docs (ghostex.dev/docs) from the terminal, for the user and for
//! Ghostex AI answering a question asked in the Docs window: list the pages, search them, print a
//! page or one section, and open one in the Docs window (server/src/docs_site/mod.rs).

use serde_json::{json, Map, Value};

use crate::ghostex_cli::actions::send_gxserver_cli_action;
use crate::ghostex_cli::args::parse_args;
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

const ENDPOINT: &str = "/api/docs";

pub(crate) fn docs_usage() -> String {
    "Ghostex docs - the pages at ghostex.dev/docs

Usage:
  ghostex docs [--json] [--fresh]
  ghostex docs search <words...> [--limit n] [--json]
  ghostex docs read <page>[#section] [--json]
  ghostex docs export [--json] [--fresh]   Print the complete Markdown guide.
  ghostex docs open [<page>[#section]]

  docs           Lists every page by section, with its address.
  search         The best matching parts of the docs, best first, each with
                 the <page>#<section> to read or open.
  read           Prints a page, or only one part of it, as Markdown.
  open           Opens the Docs window at that page and part (the start page
                 when none is given), scrolled to it and highlighted.

  <page> is a page's address (basics/sessions), its last part (sessions), its
  title or its full https://ghostex.dev/docs/... link.
  --fresh downloads the docs again instead of using the copy from the last hour."
        .to_string()
}

pub fn docs_command(args: &[String]) -> CliResult<()> {
    if args
        .iter()
        .any(|arg| arg == "help" || arg == "-h" || arg == "--help")
    {
        println!("{}", docs_usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let json_out = parsed.flags.truthy("json");
    let fresh = parsed.flags.truthy("fresh");
    let words: Vec<&str> = parsed.rest.iter().map(String::as_str).collect();
    match words.split_first() {
        None | Some((&"list", _)) => {
            let index = call_gxserver_rpc(
                ENDPOINT,
                &json!({"op": "index", "fresh": fresh}),
                &parsed.flags,
            )?;
            if json_out {
                print_json(&index);
            } else {
                print_index(&index);
            }
            Ok(())
        }
        Some((&"export", [])) => {
            let result = call_gxserver_rpc(
                ENDPOINT,
                &json!({"op":"export","fresh":fresh}),
                &parsed.flags,
            )?;
            if json_out {
                print_json(&result);
            } else {
                print!("{}", text(&result, "markdown"));
            }
            Ok(())
        }
        Some((&"search", query)) => {
            let query = query.join(" ");
            if query.trim().is_empty() {
                return Err(CliError::Other(format!(
                    "Say what to look for: ghostex docs search <words>\n\n{}",
                    docs_usage()
                )));
            }
            let mut params = json!({"op": "search", "query": query, "fresh": fresh});
            if let Some(limit) = parsed
                .flags
                .text("limit")
                .and_then(|n| n.parse::<u64>().ok())
            {
                params["limit"] = json!(limit);
            }
            let found = call_gxserver_rpc(ENDPOINT, &params, &parsed.flags)?;
            if json_out {
                print_json(&found);
            } else {
                eprintln!("{}", text(&found, "versionNotice"));
                print_results(&found);
            }
            Ok(())
        }
        Some((&"read", page)) => {
            let page = page.join(" ");
            if page.trim().is_empty() {
                return Err(CliError::Other(format!(
                    "Say which page: ghostex docs read <page>[#section]\n\n{}",
                    docs_usage()
                )));
            }
            let read = call_gxserver_rpc(
                ENDPOINT,
                &json!({"op": "read", "page": page, "fresh": fresh}),
                &parsed.flags,
            )?;
            if json_out {
                print_json(&read);
            } else {
                eprintln!("{}", text(&read, "versionNotice"));
                print_page(&read);
            }
            Ok(())
        }
        Some((&"open", page)) => open_command(&page.join(" "), &parsed.flags, json_out),
        Some((other, _)) => Err(CliError::Other(format!(
            "Unknown docs command: {other}\n\n{}",
            docs_usage()
        ))),
    }
}

fn open_command(
    page: &str,
    flags: &crate::ghostex_cli::args::Flags,
    json_out: bool,
) -> CliResult<()> {
    let mut payload = Map::new();
    if !page.trim().is_empty() {
        // Checked here, so a wrong page is an error in the terminal and not a blank window.
        let read = call_gxserver_rpc(ENDPOINT, &json!({"op": "read", "page": page}), flags)?;
        let route = read.get("route").and_then(Value::as_str).unwrap_or("");
        payload.insert("route".into(), Value::from(route));
        if let Some((_, section)) = page.split_once('#') {
            payload.insert("section".into(), Value::from(section.trim()));
        }
    }
    let result = send_gxserver_cli_action("openDocs", &Value::Object(payload), flags)?;
    let answer = result.get("result").unwrap_or(&result);
    if answer.get("ok").and_then(Value::as_bool) == Some(false) {
        let error = answer
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The app did not open the Docs window.");
        return Err(CliError::Other(error.to_string()));
    }
    if json_out {
        print_json(&result);
    } else {
        println!("Opened the Docs window.");
    }
    Ok(())
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

fn print_index(index: &Value) {
    for group in list(index, "groups") {
        println!("{}", text(group, "title"));
        for page in list(group, "pages") {
            let route = text(page, "route");
            let route = if route.is_empty() {
                "(start page)"
            } else {
                route
            };
            println!("  {:<34} {}", route, text(page, "title"));
        }
        println!();
    }
    println!(
        "Read one with `ghostex docs read <page>`, or search with `ghostex docs search <words>`."
    );
}

fn print_results(found: &Value) {
    let results = list(found, "results");
    if results.is_empty() {
        println!(
            "Nothing in the docs matches that. Try other words, or `ghostex docs` for every page."
        );
        return;
    }
    for result in results {
        let heading = text(result, "heading");
        let title = if heading.is_empty() {
            text(result, "pageTitle").to_string()
        } else {
            format!("{} > {}", text(result, "pageTitle"), heading)
        };
        let section = text(result, "section");
        let address = if section.is_empty() {
            text(result, "route").to_string()
        } else {
            format!("{}#{}", text(result, "route"), section)
        };
        println!("{title}\n  {address}\n  {}\n", text(result, "snippet"));
    }
}

fn print_page(read: &Value) {
    println!("# {}\n{}\n", text(read, "title"), text(read, "url"));
    for section in list(read, "sections") {
        let heading = text(section, "heading");
        if !heading.is_empty() {
            let level = section.get("level").and_then(Value::as_u64).unwrap_or(2) as usize;
            println!(
                "{} {}  (#{})\n",
                "#".repeat(level),
                heading,
                text(section, "id")
            );
        }
        let body = text(section, "text");
        if !body.is_empty() {
            println!("{body}\n");
        }
    }
}
