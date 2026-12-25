//! `ghostex import-chats`: what the Import Chats screen does, from a terminal (crate::chat_import).

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{parse_args, Flags};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

fn wants_help(args: &[String]) -> bool {
    args.iter()
        .any(|arg| arg == "-h" || arg == "--help" || arg == "help")
}

fn usage() -> &'static str {
    "Usage: ghostex import-chats [scan|run|progress] [options]

  scan       List the chats Ghostex can import (the default)
  run        Import them and wait until the import is done
  progress   Show the running or last import

Options:
  --range 7d|30d|all            Last active within (default 30d)
  --source <id>                 claudeCode, claudeDesktop, t3Code or codex (repeat; default all)
  --project <folder>            Only this project folder (repeat; default all)
  --include-missing-folders     Also import chats whose folder is gone, as read-only history
  --no-skip-duplicates          Refresh chats imported before (titles, read-only copies' messages)
  --refresh                     Read the apps again instead of the last minute's read
  --confirm <server>:<chats>    From inside a Ghostex session, run stops first and says which
                                Ghostex it would change and with how many chats; repeat it
                                with this, only when the user asked for that import
  --json                        Print JSON"
}

fn filters(args: &[String], flags: &Flags) -> Value {
    let mut params = Map::new();
    if let Some(range) = flags.string_value("range") {
        params.insert("range".into(), json!(range));
    }
    let repeated = |name: &str| -> Vec<String> {
        args.windows(2)
            .filter(|pair| pair[0] == name)
            .map(|pair| pair[1].clone())
            .collect()
    };
    let sources = repeated("--source");
    if !sources.is_empty() {
        params.insert("sources".into(), json!(sources));
    }
    let projects = repeated("--project");
    if !projects.is_empty() {
        let keys: Vec<String> = projects
            .iter()
            .map(|path| crate::chat_import::project_key(path))
            .collect();
        params.insert("projects".into(), json!(keys));
    }
    params.insert(
        "includeMissingFolders".into(),
        json!(flags.truthy("includeMissingFolders")),
    );
    params.insert(
        "skipDuplicates".into(),
        json!(!flags.truthy("noSkipDuplicates")),
    );
    params.insert("refresh".into(), json!(flags.truthy("refresh")));
    if let Some(confirm) = flags.string_value("confirm") {
        params.insert("confirm".into(), json!(confirm));
    }
    if let Some(layout) = flags.string_value("osLayout") {
        params.insert("osLayout".into(), json!(layout));
    }
    Value::Object(params)
}

fn print_scan(scan: &Value) {
    if scan["allowed"] == false {
        println!(
            "Read chats from outside Ghostex is off (Settings > Accounts), so nothing is read."
        );
        return;
    }
    for source in scan["sources"].as_array().into_iter().flatten() {
        if source["detected"] != true {
            continue;
        }
        println!(
            "{}: {} new ({} resumable, {} read-only), {} already in Ghostex",
            source["name"].as_str().unwrap_or_default(),
            source["new"],
            source["resumable"],
            source["readOnly"],
            source["alreadyImported"],
        );
    }
    for project in scan["projects"].as_array().into_iter().flatten() {
        println!(
            "  {} ({} chats){}",
            project["path"].as_str().unwrap_or_default(),
            project["chats"],
            if project["folderExists"] == false {
                ", folder gone"
            } else {
                ""
            }
        );
    }
    println!("{} chats to import", scan["chats"]);
    if scan["hiddenMissingFolders"].as_u64().unwrap_or(0) > 0 {
        println!(
            "{} more whose folder is gone (--include-missing-folders imports them read-only)",
            scan["hiddenMissingFolders"]
        );
    }
}

fn print_progress(progress: &Value) {
    println!(
        "{}: {} of {} ({} imported, {} read-only, {} refreshed, {} skipped, {} failed)",
        progress["state"].as_str().unwrap_or("idle"),
        progress["done"],
        progress["total"],
        progress["imported"],
        progress["readOnly"],
        progress["refreshed"],
        progress["skipped"],
        progress["failed"],
    );
    for error in progress["errors"].as_array().into_iter().flatten() {
        println!("  {}", error.as_str().unwrap_or_default());
    }
}

pub fn run(args: &[String]) -> CliResult<()> {
    if wants_help(args) {
        println!("{}", usage());
        return Ok(());
    }
    let parsed = parse_args(args);
    let flags = &parsed.flags;
    let json_output = flags.truthy("json");
    let params = filters(args, flags);
    match parsed.rest.first().map(String::as_str).unwrap_or("scan") {
        "scan" => {
            let scan = call_gxserver_rpc("/api/scanImportableChats", &params, flags)?;
            if json_output {
                print_json(&scan);
            } else {
                print_scan(&scan);
            }
        }
        "run" => {
            call_gxserver_rpc("/api/startChatImport", &params, flags)?;
            let progress = loop {
                let progress = call_gxserver_rpc("/api/readChatImportProgress", &json!({}), flags)?;
                if progress["state"] != "running" {
                    break progress;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            };
            if progress["state"] == "failed" || progress["failed"].as_u64().unwrap_or(0) > 0 {
                crate::ghostex_cli::set_exit_code(1);
            }
            if json_output {
                print_json(&progress);
            } else {
                print_progress(&progress);
            }
        }
        "progress" => {
            let progress = call_gxserver_rpc("/api/readChatImportProgress", &json!({}), flags)?;
            if json_output {
                print_json(&progress);
            } else {
                print_progress(&progress);
            }
        }
        other => {
            return Err(CliError::Other(format!(
                "Unknown import-chats action `{other}`.\n\n{}",
                usage()
            )))
        }
    }
    Ok(())
}
