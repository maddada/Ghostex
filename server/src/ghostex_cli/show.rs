use std::{
    fs,
    io::IsTerminal,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::ghostex_cli::args::{parse_args, Flags};
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_gxserver_server_target, resolve_local_gxserver_target, CliError,
    CliResult,
};
use crate::ghostex_cli::{visual_page_check, visual_page_media};
use crate::visual_pages::{
    autofix_page, generic_title_refusal, internal_id_title_refusal, is_modern_page,
    page_look_refusal, page_too_large, prepare_page, question_placement_refusal,
    PAGE_VERSION_META_TAG, PUBLISH_VISUAL_PAGE_ENDPOINT, VISUAL_PAGE_MAX_BYTES,
};

// CDXC:SessionChat 2026-12-30 DECISION (Q3743):
// User, after one week in which 73% of the page checks agents ran themselves found nothing and `ghostex show` ran the same check again: "Let the agent decide. When it's creating a live page, we say in its instructions that it can look at the page to make sure that it's good, but don't block the agent from sending it without looking first." So no text orders `ghostex visual check` on a page any more (the guide, the builder's next step, these refusals); this command's own check stays and is the one every page passes.

/// Minimum non-whitespace character count for `--allow-broken --reason "..."` so the emergency
/// skip flag always records a real explanation.
const MIN_SKIP_REASON_CHARS: usize = 10;

/// Stands in every page made of ready-made parts (visual_pages/parts/page.rs).
const PARTS_MARK: &str = "<!--gx-parts-->";

/// `ghostex show <page.json|file.html> [--title <text>] [--json]`: repairs safe mechanical slips, runs the
/// full six-size check before publishing, publishes a self-contained HTML page through gxserver,
/// and prints the ```visual block that shows it as a card in the chat.
///
/// CDXC:SessionChat 2026-10-06 DECISION:
/// User: "both": the chat's native ```visual blocks (charts, stats, tables, text) and HTML pages ship together. A page covers what a block cannot express, such as a UI mockup or a small interactive tool; this verb publishes it and prints the page block the agent pastes into its reply.
/// CDXC:SessionChat 2026-12-06 DECISION:
/// User (live-page-guards Q640 "A. Auto-fix safe slips, block broken pages" and Q644): `ghostex show` repairs safe mechanical slips first, then runs the full six-size check plus generic-title and question-placement guards BEFORE publishing (for both local pages and `--computer` remote pages) and refuses to publish or print a chat card when blocking defects remain. `--no-check` is refused so nothing skips the gate silently; `--allow-broken --reason "<why>"` is the rare emergency escape hatch.
/// Collects repeated single-value `--flag <val>` / `--flag=<val>` entries without swallowing
/// following positional arguments (like `<file.html>`).
fn collect_single_value_flag(args: &[String], flag_name: &str) -> CliResult<Vec<String>> {
    let prefix = format!("{flag_name}=");
    let mut values = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        if let Some(inline) = arg.strip_prefix(&prefix) {
            let trimmed = inline.trim();
            if trimmed.is_empty() {
                return Err(CliError::Other(format!("{flag_name} requires a value.")));
            }
            values.push(trimmed.to_string());
        } else if arg == flag_name {
            let Some(next) = args.get(i + 1).filter(|v| !v.starts_with("--")) else {
                return Err(CliError::Other(format!("{flag_name} requires a value.")));
            };
            let trimmed = next.trim();
            if trimmed.is_empty() {
                return Err(CliError::Other(format!("{flag_name} requires a value.")));
            }
            values.push(trimmed.to_string());
            i += 1;
        }
        i += 1;
    }
    Ok(values)
}

pub fn show_command(args: &[String]) -> CliResult<()> {
    show_command_inner(args, false, false)
}

/// Internal entry point for built-in Ghostex pages (`ghostex coordinator explain`) so they do not
/// require the CLI emergency skip flag or headless Chrome.
pub fn show_shipped_page(args: &[String]) -> CliResult<()> {
    show_command_inner(args, true, false)
}

/// The same for a page that goes only into the Inbox, whose command says itself what comes next
/// (`ghostex coordinator progress`): prints nothing, so no block to paste either.
pub fn show_shipped_page_in_inbox(args: &[String]) -> CliResult<()> {
    show_command_inner(args, true, true)
}

fn show_command_inner(args: &[String], shipped_page: bool, says_nothing: bool) -> CliResult<()> {
    if matches!(args.first().map(String::as_str), Some("help")) {
        println!("{}", crate::ghostex_cli::usage::command_usage("show"));
        return Ok(());
    }
    let parsed = parse_args(args);
    let replaces = collect_single_value_flag(args, "--replaces")?;
    for old_ref in &replaces {
        if !crate::ghostex_cli::page::looks_like_page_ref(old_ref) {
            return Err(CliError::Other(format!(
                "--replaces {old_ref} is not a Live page. Pass a 32-character page id, a /visual/<id> URL, or the old page's HTML file path."
            )));
        }
    }
    // `--about <page>#<card>`: the card of another page that asked for this one
    // (server/src/visual_pages/card_pages.rs); its line there links to it.
    let about = match collect_single_value_flag(args, "--about")?.as_slice() {
        [] => None,
        [card] if card.split_once('#').is_some_and(|(page, card)| {
            crate::ghostex_cli::page::looks_like_page_ref(page) && !card.trim().is_empty()
        }) => Some(card.clone()),
        _ => {
            return Err(CliError::Other(
                "--about names a page and one of its cards, once: --about <page id>#<Q12> (both are in the message that asked for this page)."
                    .to_string(),
            ))
        }
    };
    // `--purpose <word>`: what the page is for, so a Finished card linking it names it
    // (server/src/coordinators/link_purpose.rs). Never guessed: only what the agent declares.
    let purpose = match collect_single_value_flag(args, "--purpose")?.as_slice() {
        [] => None,
        [word] => Some(crate::coordinators::LinkPurpose::parse(word).ok_or_else(|| {
            CliError::Other(format!(
                "--purpose \"{word}\" is not one of: {}. Pass it only when the page truly is that; leave it out otherwise.",
                crate::coordinators::LINK_PURPOSE_WORDS
            ))
        })?),
        _ => {
            return Err(CliError::Other(
                "Pass --purpose once.".to_string(),
            ))
        }
    };
    // `parse_args` converts kebab-case flags to camelCase (`--no-check` -> `noCheck`,
    // `--allow-broken` -> `allowBroken`).
    if !shipped_page && (parsed.flags.contains("noCheck") || parsed.flags.contains("no-check")) {
        return Err(CliError::Other(
            "--no-check no longer skips the publish check. Fix what it lists and run `ghostex show` again, or for a rare emergency pass --allow-broken --reason \"<why>\"."
                .to_string(),
        ));
    }
    // `--browser`, `--allow-broken` and `--keep-local` take no value, but the shared parser reads
    // the next word as one when the file comes after them.
    let switch_value = |name: &str| {
        parsed
            .flags
            .string_value(name)
            .filter(|value| !matches!(*value, "true" | "false"))
            .map(str::to_string)
    };
    let file = parsed
        .rest
        .first()
        .cloned()
        .or_else(|| switch_value("browser"))
        .or_else(|| switch_value("allowBroken"))
        .or_else(|| switch_value("allow-broken"))
        .or_else(|| switch_value("keepLocal"))
        .or_else(|| switch_value("keep-local"));
    let popup = !parsed.flags.contains("browser");
    let keep_local = match parsed.flags.get("keepLocal") {
        Some(crate::ghostex_cli::args::FlagValue::Bool(flag)) => *flag,
        Some(crate::ghostex_cli::args::FlagValue::Text(value)) => value != "false",
        None => false,
    };
    let Some(file) = file.as_ref() else {
        return Err(CliError::Other(
            "show needs a file: ghostex show <page.json|file.html> [--title <text>] [--json]"
                .to_string(),
        ));
    };
    let allow_broken =
        parsed.flags.contains("allowBroken") || parsed.flags.contains("allow-broken");
    let skip_reason = if shipped_page {
        None
    } else if allow_broken {
        let reason = parsed
            .flags
            .text("reason")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty() && value != "true");
        let Some(reason) = reason else {
            return Err(CliError::Other(
                "--allow-broken requires --reason \"<why>\" explaining the emergency skip."
                    .to_string(),
            ));
        };
        let meaningful = reason.chars().filter(|c| !c.is_whitespace()).count();
        if meaningful < MIN_SKIP_REASON_CHARS {
            return Err(CliError::Other(format!(
                "--allow-broken --reason must explain why (at least {MIN_SKIP_REASON_CHARS} characters)."
            )));
        }
        Some(reason)
    } else {
        None
    };
    let skip_gate = shipped_page || skip_reason.is_some();
    let computer = super::computers::explicit_computer_arg(args)?;
    // A page made of parts can be published from its list (visual_page_build.rs).
    let built = match &computer {
        None => super::visual_page_build::page_of_spec(file)?,
        Some(_) => None,
    };
    let built = built.map(|path| path.to_string_lossy().into_owned());
    let file = built.as_ref().unwrap_or(file);
    let page = match &computer {
        Some(computer) => remote_page(&parsed.flags, computer, file)?,
        None => local_page(file)?,
    };
    let path = page.path.clone();
    let title = parsed
        .flags
        .string_value("title")
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(str::to_string)
        .or(page.title)
        .unwrap_or_else(|| file_stem(&path));

    // Pre-publish gate: static guards (generic title, question placement) + full six-size Chrome
    // layout/card check, for BOTH local files and `--computer` remote files, BEFORE publishing or
    // printing a chat card.
    let is_worker_thread = std::env::var("GHOSTEX_COORDINATOR_ROLE")
        .ok()
        .is_some_and(|role| role.trim().eq_ignore_ascii_case("thread"));
    let gate = if skip_gate {
        visual_page_check::PublishGateReport::default()
    } else {
        if let Some(refusal) = generic_title_refusal(&title) {
            return Err(CliError::Other(refusal));
        }
        if let Some(refusal) = internal_id_title_refusal(&title) {
            return Err(CliError::Other(refusal));
        }
        if is_worker_thread && !page.current_layout {
            return Err(CliError::Other(
                "Refused: worker Live pages must use the Ghostex v2 page kit. Make the page of ready-made parts (`ghostex visual parts` lists them) and publish the list with `ghostex show page.json`."
                    .to_string(),
            ));
        }
        if let Some(refusal) = page_look_refusal(&page.html, is_worker_thread) {
            return Err(CliError::Other(refusal));
        }
        if let Some(refusal) = question_placement_refusal(&page.html) {
            return Err(CliError::Other(refusal));
        }
        // A page read from another computer is published, and so checked, on this one.
        let check_flags = match &computer {
            Some(_) => Flags::default(),
            None => parsed.flags.clone(),
        };
        let report = visual_page_check::check_for_show_from_cli(&page.html, &check_flags).map_err(
            |error| match error {
                // Without gxserver the page could not be published either, so skipping the check
                // is no way out.
                CliError::Connection(_) => error,
                error => CliError::Other(format!(
                    "Publish check could not run: {error}\nGhostex checks pages in Google Chrome, Chromium, Edge or Brave on this computer. For a rare emergency pass --allow-broken --reason \"<why>\"."
                )),
            },
        )?;
        if !report.blocking.is_empty() {
            return Err(CliError::Other(refusal_note(
                &report.blocking,
                file,
                computer.as_deref(),
            )));
        }
        report
    };
    let visual_page_check::PublishGateReport {
        phone,
        picks,
        fill,
        adrift,
        overlap_hints,
        ..
    } = gate;
    // How the parts fold on a narrow screen is theirs to do well: the agent has nothing to clean up there.
    let phone = if page.html.contains(PARTS_MARK) {
        Vec::new()
    } else {
        phone
    };
    // Read from the page's HTML (works for local and `--computer` remote pages alike).
    let media = if skip_gate {
        Vec::new()
    } else {
        visual_page_media::media_warnings(&page.html)
    };

    let mut params = json!({
        "title": title,
        "html": page.html,
    });
    // gxserver keeps the file's path so the desktop's page window can offer to refresh the page
    // when the file changes (visual_pages/source.rs); a file on another computer cannot be, so
    // remote pages pass `remoteSourcePath` separately (only used to clear Being built).
    if computer.is_none() {
        params["sourcePath"] = json!(path.to_string_lossy());
    } else {
        params["remoteSourcePath"] = json!(path.to_string_lossy());
    }
    if let Some(session_ref) = calling_session_ref() {
        params["sessionRef"] = Value::String(session_ref);
    }
    // A page that asks nothing waits until the reader marks it seen (CDXC:SessionChat 2026-11-11
    // DECISION in server/src/visual_pages/publish.rs).
    let question_tags = page.questions;
    let awaits_seen = question_tags.is_none();
    if awaits_seen {
        params["awaitsSeen"] = Value::Bool(true);
    }
    if !replaces.is_empty() {
        params["replaces"] = json!(replaces);
    }
    if let Some(about) = about {
        params["about"] = json!(about);
    }
    if let Some(purpose) = purpose {
        params["purpose"] = json!(purpose.as_str());
    }
    if keep_local {
        params["keepLocal"] = Value::Bool(true);
    }
    // A page with one question goes out as a buttons card (server/src/visual_pages/one_question.rs).
    // Only a `ghostex` that can say so asks for it.
    if !shipped_page {
        params["oneQuestionCard"] = Value::Bool(true);
    }
    // A file on another computer is published here, in the chat of the session that runs this.
    let target = match &computer {
        Some(_) => resolve_local_gxserver_target()?,
        None => resolve_gxserver_server_target(&parsed.flags, &params)?,
    };
    let result = request_gxserver_rpc(
        &target,
        PUBLISH_VISUAL_PAGE_ENDPOINT,
        &params,
        &parsed.flags,
    )?;
    let text = |key: &str| result.get(key).and_then(Value::as_str).unwrap_or_default();
    let (id, page_path) = (text("id"), text("path"));
    if id.is_empty() || page_path.is_empty() {
        return Err(CliError::Other(
            "gxserver did not return the published page's address. Update Ghostex and try again."
                .to_string(),
        ));
    }
    let title = Some(text("title"))
        .filter(|title| !title.is_empty())
        .unwrap_or(title.as_str());
    let url = format!("{}{page_path}", target.base_url.trim_end_matches('/'));
    if let Some(card) = result.get("questionCard") {
        print_question_card(card, id, title, &url, parsed.flags.truthy("json"));
        return Ok(());
    }
    // A Windows path read on another computer (`--computer`) splits on either slash.
    let identity = if computer.is_some() {
        crate::visual_pages::with_forward_slashes_if_windows_path(&path)
    } else {
        path.clone()
    };
    let file_name = identity
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tag_list = |key: &str| -> Option<Vec<String>> {
        result
            .get(key)
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
    };
    let assigned_tags = tag_list("assignedTags");
    let page_tags = tag_list("questionTags").or_else(|| assigned_tags.clone());
    let effective_tags = page_tags.as_deref().or(question_tags.as_deref());
    let block = visual_page_block(
        title,
        &url,
        &file_name,
        &source_key(&identity),
        popup,
        effective_tags,
        awaits_seen,
    );
    let forwarded_to_coordinator = result.get("forwardedToCoordinator") == Some(&Value::Bool(true));
    let forwarded_to_lead = result.get("forwardedToLead") == Some(&Value::Bool(true));
    let auto_surfaced_in_inbox = result.get("autoSurfacedInInbox") == Some(&Value::Bool(true));
    if says_nothing {
        return Ok(());
    }
    let hint = old_layout_hint(page.current_layout).or_else(|| by_hand_hint(&page.html));
    if parsed.flags.truthy("json") {
        let hint = hint
            .as_deref()
            .map(|hint| format!(",\"hint\":{}", json_string(hint)))
            .unwrap_or_default();
        let repairs = if page.repairs.is_empty() {
            String::new()
        } else {
            format!(",\"repairs\":{}", json!(page.repairs))
        };
        let skipped = skip_reason
            .as_deref()
            .map(|reason| format!(",\"checksSkippedReason\":{}", json_string(reason)))
            .unwrap_or_default();
        let phone = if phone.is_empty() {
            String::new()
        } else {
            format!(",\"phone\":{}", json!(phone))
        };
        let picks = if picks.is_empty() {
            String::new()
        } else {
            format!(",\"picks\":{}", json!(picks))
        };
        let media = if media.is_empty() {
            String::new()
        } else {
            format!(",\"media\":{}", json!(media))
        };
        let adrift = if adrift.is_empty() {
            String::new()
        } else {
            format!(",\"outOfLine\":{}", json!(adrift))
        };
        let overlap_hints = if overlap_hints.is_empty() {
            String::new()
        } else {
            format!(",\"overlapHints\":{}", json!(overlap_hints))
        };
        let fill = if fill.is_empty() {
            String::new()
        } else {
            format!(",\"fill\":{}", json!(fill))
        };
        let videos = if page.videos.is_empty() {
            String::new()
        } else {
            format!(",\"videos\":{}", json!(page.videos))
        };
        let forwarded_json = if forwarded_to_coordinator {
            match result.get("coordinatorRef").and_then(Value::as_str) {
                Some(cref) if !cref.is_empty() => format!(
                    ",\"forwardedToCoordinator\":true,\"coordinatorRef\":{}",
                    json_string(cref)
                ),
                _ => ",\"forwardedToCoordinator\":true".to_string(),
            }
        } else if forwarded_to_lead {
            match result.get("leadRef").and_then(Value::as_str) {
                Some(lref) if !lref.is_empty() => format!(
                    ",\"forwardedToLead\":true,\"leadRef\":{}",
                    json_string(lref)
                ),
                _ => ",\"forwardedToLead\":true".to_string(),
            }
        } else {
            String::new()
        };
        let assigned_json = match assigned_tags.as_deref() {
            Some(tags) if !tags.is_empty() => format!(",\"assignedTags\":{}", json!(tags)),
            _ => String::new(),
        };
        let retired_json = result
            .get("retired")
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
            .map(|arr| format!(",\"retired\":{}", Value::Array(arr.clone())))
            .unwrap_or_default();
        let retire_not_found_json = result
            .get("retireNotFound")
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
            .map(|arr| format!(",\"retireNotFound\":{}", Value::Array(arr.clone())))
            .unwrap_or_default();
        let retire_forbidden_json = result
            .get("retireForbidden")
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
            .map(|arr| format!(",\"retireForbidden\":{}", Value::Array(arr.clone())))
            .unwrap_or_default();
        let numbers = result
            .get("numbers")
            .map(|numbers| format!(",\"numbers\":{numbers}"))
            .unwrap_or_default();
        println!(
            "{{\"ok\":true,\"id\":{},\"title\":{},\"url\":{},\"block\":{}{numbers}{forwarded_json}{assigned_json}{retired_json}{retire_not_found_json}{retire_forbidden_json}{hint}{repairs}{skipped}{phone}{picks}{media}{videos}{fill}{adrift}{overlap_hints}}}",
            json_string(id),
            json_string(title),
            json_string(&url),
            json_string(&block)
        );
    } else {
        // Q679: keep stdout strictly to the 3-line ```visual block so callers have no reason to
        // pipe or filter stdout (which stripped the opening/closing fences in the wild). All
        // instructions, layout hints, and check warnings go to stderr.
        let hint = hint.map(|hint| format!("{hint}\n")).unwrap_or_default();
        if forwarded_to_coordinator {
            let bucket = if awaits_seen { "Review" } else { "Pings" };
            eprintln!(
                "Published \"{title}\" directly to your coordinator's Inbox under {bucket}: {url}\n{hint}Link [{title}]({url}) in your final report (not the local HTML file path). No need to ask your coordinator to publish or paste it; user answers route straight back to you."
            );
        } else if forwarded_to_lead {
            eprintln!(
                "Published \"{title}\" directly to your lead's chat: {url}\n{hint}Link [{title}]({url}) in your final report (not the local HTML file path). User answers route straight back to you."
            );
        } else if auto_surfaced_in_inbox {
            let bucket = if awaits_seen { "Review" } else { "Pings" };
            eprintln!(
                "Published \"{title}\" directly to your Inbox under {bucket}.\n{hint}No need to paste the ```visual block in chat."
            );
        } else {
            eprintln!(
                "Published \"{title}\".\n{hint}Put the ```visual block printed on stdout in your reply where the page should appear (the chat shows it as a Live page card that opens where the reader's Open Live pages in setting says, a floating window over the chat by default)."
            );
        }
        if let Some(why) = result.get("staysPage").and_then(Value::as_str) {
            eprintln!("It asks one question, which normally goes out as a card with buttons; this one stays a page: {why}.");
        }
        if let Some(tags) = assigned_tags.as_deref() {
            eprintln!("Auto-assigned question tags: {}.", tags.join(", "));
        }
        if let Some(note) = numbers_note(id, &result) {
            eprintln!("{note}");
        }
        if let Some(retired) = result.get("retired").and_then(Value::as_array) {
            for item in retired {
                let old_title = item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Live page");
                let old_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                let via = if item["viaCoordinator"] == true {
                    " (via coordinator)"
                } else {
                    ""
                };
                eprintln!("Retired replaced page \"{old_title}\" ({old_id}){via}.");
            }
        }
        if let Some(missing) = result
            .get("retireNotFound")
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
        {
            let names: Vec<&str> = missing.iter().filter_map(Value::as_str).collect();
            eprintln!("Warning: --replaces page not found: {}.", names.join(", "));
        }
        if let Some(why) = result.get("aboutProblem").and_then(Value::as_str) {
            eprintln!("Warning: {why} The page is published all the same.");
        }
        if let Some(forbidden) = result
            .get("retireForbidden")
            .and_then(Value::as_array)
            .filter(|arr| !arr.is_empty())
        {
            for item in forbidden {
                let old_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
                let reason = item
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("forbidden");
                eprintln!("Warning: could not retire {old_id}: {reason}");
            }
        }
        if !std::io::stdout().is_terminal() {
            eprintln!(
                "Note: stdout is piped or redirected; keep the full 3-line ```visual block intact (including both fences)."
            );
        }
        println!("{block}");
        if let Some(reason) = skip_reason.as_deref() {
            eprintln!("\nWarning: publish checks were skipped (--allow-broken: {reason}).");
        }
        if !page.repairs.is_empty() {
            eprintln!("\n{}", repairs_note(&page.repairs));
        }
        if !phone.is_empty() {
            eprintln!("\n{}", phone_note(&phone, file));
        }
        if !picks.is_empty() {
            eprintln!("\n{}", picks_note(&picks, file));
        }
        if !page.videos.is_empty() {
            eprintln!("\n{}", page.videos.join("\n"));
        }
        if !media.is_empty() {
            eprintln!("\n{}", media_note(&media));
        }
        if !adrift.is_empty() {
            eprintln!(
                "\nOut of line (the page is published; fix it in your next version):\n  - {}",
                adrift.join("\n  - ")
            );
        }
        if !overlap_hints.is_empty() {
            eprintln!(
                "\nCovered text (hint — the page is published; check the screenshot if unintended):\n  - {}",
                overlap_hints.join("\n  - ")
            );
        }
        if !fill.is_empty() {
            eprintln!("\n{}", fill_note(&fill));
        }
    }
    Ok(())
}

/// What the agent is told when its page's one question went out as a buttons card. Nothing goes to
/// stdout but the JSON it asked for: there is no block to paste.
fn print_question_card(card: &Value, id: &str, title: &str, url: &str, as_json: bool) {
    let tag = card["tag"].as_str().unwrap_or_default();
    let answers: Vec<&str> = card["answers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let place = if card["coordinator"] == true {
        "in your coordinator's Inbox"
    } else {
        "above your chat box and in the Inbox"
    };
    let link = if card["linked"] == true {
        " The card links to the page for the rest."
    } else {
        ""
    };
    let note = format!(
        "This page asks one question, so the user got it as a card with buttons ({tag}: {}) {place}, and no page card.{link} The answer comes to you as a message, as \"{tag}: <choice>\". Don't ask it again and paste no ```visual block. To take it back: ghostex needs-you drop {tag}.",
        answers.join(", ")
    );
    if as_json {
        println!(
            "{}",
            json!({ "ok": true, "id": id, "title": title, "url": url, "block": "", "questionCard": card, "note": note })
        );
    } else {
        eprintln!("{note}\nThe page itself, without the question: {url}");
    }
}

/// How many numbered lines `ghostex show` prints; the rest are a command away.
const NUMBERS_SHOWN: usize = 40;

/// The page's section numbers, so the agent knows what the reader means by "2.4".
fn numbers_note(id: &str, result: &Value) -> Option<String> {
    let lines = crate::ghostex_cli::page::number_lines(result.get("numbers")?);
    if lines.is_empty() {
        return None;
    }
    let more = lines.len().saturating_sub(NUMBERS_SHOWN);
    let mut note = format!(
        "Numbers the reader sees on the page (they may write \"2.4\"):\n  {}",
        lines[..lines.len() - more].join("\n  ")
    );
    if more > 0 {
        note.push_str(&format!("\n  and {more} more: ghostex page numbers {id}"));
    }
    Some(note)
}

/// Refusal message printed when the pre-publish gate blocks a broken page before any card is
/// stored or printed.
fn refusal_note(blocking: &[String], file: &str, computer: Option<&str>) -> String {
    let check_hint = match computer {
        Some(computer) => format!(
            "Ask the thread on {computer} to fix these issues in {file}, then publish again."
        ),
        None => format!(
            "Fix these issues in {file} and run `ghostex show` again; it checks the page itself."
        ),
    };
    let mut note = format!(
        "Refused to publish: {} check failure{} found across the six screen sizes. {check_hint}",
        blocking.len(),
        if blocking.len() == 1 { "" } else { "s" }
    );
    for finding in blocking {
        note.push_str("\n- ");
        note.push_str(finding);
    }
    note
}

/// What the publishing agent is told when `ghostex show` auto-repaired safe mechanical slips.
fn repairs_note(repairs: &[String]) -> String {
    let mut note =
        "Auto-fixed safe mechanical slips before publishing (fix them in the source file next time):"
            .to_string();
    for repair in repairs {
        note.push_str("\n- ");
        note.push_str(repair);
    }
    note
}

/// What the publishing agent is told when a video or audio on its page is a format some page
/// viewers can't play (visual_page_media.rs). A warning: the page is published.
fn media_note(findings: &[String]) -> String {
    let mut note = "Video and audio: the page is published, but some viewers can’t play one of these. To reach them too, add a WebM (VP9 or AV1, Opus sound) `<source>` beside it, then run ghostex show again and reply with the new block.".to_string();
    for finding in findings {
        note.push_str("\n- ");
        note.push_str(finding);
    }
    note
}

/// What the publishing agent is told when its v2 page colours the whole page, which Ghostex
/// doesn't show (visual_page_fill.rs). A warning: the page is published.
fn fill_note(findings: &[String]) -> String {
    let mut note = "Page colour: the page is published, but Ghostex shows the reader's artwork or wallpaper behind it, not the colour it gives the whole page. Move that colour onto a card or panel, then run ghostex show again and reply with the new block.".to_string();
    for finding in findings {
        note.push_str("\n- ");
        note.push_str(finding);
    }
    note
}

/// A page file ready to publish.
struct ShowPage {
    path: PathBuf,
    html: String,
    title: Option<String>,
    /// The tags it asks, or `None` when it asks nothing (`page_question_tags`).
    questions: Option<Vec<String>>,
    current_layout: bool,
    repairs: Vec<String>,
    /// What the video step did (visual_pages/videos/embed.rs), one line each.
    videos: Vec<String>,
}

fn local_page(file: &str) -> CliResult<ShowPage> {
    let path = absolute_path(file);
    let source = read_source(&path)?;
    if let Some(refusal) = crate::visual_pages::doubled_page_refusal(&source) {
        return Err(CliError::Other(refusal));
    }
    let fixed = autofix_page(&source);
    let base_dir = path.parent().unwrap_or(Path::new("/"));
    let prepared = prepare_page(&fixed.html, base_dir).map_err(|error| {
        // A page over the limit says what makes it large, biggest first (size_report.rs).
        if error.contains("the limit is 8 MiB") {
            let report = crate::visual_pages::size_report(&fixed.html, base_dir, None).lines();
            CliError::Other(format!("{error}\n{}", report.join("\n")))
        } else {
            CliError::Other(error)
        }
    })?;
    Ok(ShowPage {
        questions: crate::visual_pages::page_question_tags(&fixed.html),
        current_layout: is_modern_page(&fixed.html),
        videos: video_lines(&prepared.media),
        html: prepared.html,
        title: prepared.title,
        path,
        repairs: fixed.repairs,
    })
}

/// The agent's lines about its page's videos: how many were converted (so it uses WebM next time)
/// and which show as a thumbnail with a Play link.
///
/// CDXC:SessionChat 2026-12-12 DECISION:
/// User (Live pages Q1412 "A + C"): `ghostex show` says "Converted N videos to WebM in Xs; use WebM next time", with the fast command, so the agent's next page carries WebM and publishes without the wait.
pub(crate) fn video_lines(report: &crate::visual_pages::MediaReport) -> Vec<String> {
    let mut lines = Vec::new();
    if report.converted > 0 {
        let videos = if report.converted == 1 {
            "1 video".to_string()
        } else {
            format!("{} videos", report.converted)
        };
        let took = if report.seconds > 0.0 {
            format!(" in {:.1}s", report.seconds)
        } else {
            " (converted on an earlier publish)".to_string()
        };
        lines.push(format!(
            "Converted {videos} to WebM{took}; use WebM next time: `{}`.",
            visual_page_media::FAST_CONVERT
                .replace("{in}", "in.mp4")
                .replace("{out}", "out.webm")
        ));
    }
    for note in &report.notes {
        lines.push(format!("Video: {note}"));
    }
    lines
}

/// `--computer <name>`: the file is on that computer, which prepares it (with the images it embeds
/// from beside it) the way `ghostex show` does there; the page is then published on this one
/// (visual_pages/forward.rs, CDXC:Coordinators 2026-11-29).
fn remote_page(flags: &Flags, computer: &str, file: &str) -> CliResult<ShowPage> {
    let path = PathBuf::from(file);
    if !crate::visual_pages::is_full_path_on_some_computer(file) {
        return Err(CliError::Other(format!(
            "Give the file's full path on {computer}: ghostex show --computer {computer} /path/to/page.html (or C:\\path\\to\\page.html on Windows)"
        )));
    }
    let params = json!({ "file": file });
    let target = resolve_gxserver_server_target(flags, &params)?;
    let answer = request_gxserver_rpc(
        &target,
        crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
        &params,
        flags,
    )
    .map_err(|error| match error {
        CliError::Other(message) if message.contains("No gxserver endpoint") || message.contains("404") => {
            CliError::Other(format!(
                "{computer} runs a Ghostex too old to send its page files here. Update Ghostex there and run this again."
            ))
        }
        other => other,
    })?;
    let html = answer
        .get("html")
        .and_then(Value::as_str)
        .filter(|html| !html.trim().is_empty())
        .ok_or_else(|| CliError::Other(format!("{computer} sent no page for {file}.")))?;
    let (html, missing) = crate::visual_pages::carry_videos(html.to_string(), |params| {
        request_gxserver_rpc(
            &target,
            crate::visual_pages::READ_VISUAL_PAGE_ENDPOINT,
            &params,
            flags,
        )
        .ok()
    });
    Ok(ShowPage {
        path,
        html,
        title: answer
            .get("title")
            .and_then(Value::as_str)
            .map(str::to_string),
        questions: answer.get("questions").and_then(|tags| {
            tags.as_array().map(|tags| {
                tags.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
        }),
        current_layout: answer.get("currentLayout").and_then(Value::as_bool) != Some(false),
        repairs: answer
            .get("repairs")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default(),
        videos: missing
            .into_iter()
            .map(|line| format!("Video: {line}"))
            .collect(),
    })
}

/// What the publishing agent is told when its page did not fit a phone (visual_page_check/): fix
/// the page and publish it again before replying, since the reader only sees the card once the
/// block is in the reply.
///
/// CDXC:SessionChat 2026-10-28 DECISION:
/// User: fix pages for phones "for customers and all future inline htmls like we did previously for light dark etc". The kit fits any page, and the agent is told right where it reads `ghostex show`'s result when its page needed fitting, so its next page is written for a phone; `--no-check` skips the check.
fn phone_note(findings: &[String], file: &str) -> String {
    let mut note = format!(
        "Responsive fit notes ({}px, {}px, {}px, {}px, and {}px/{}px with text at {:.0}%): the page passed the publish gate, but the kit had to adjust these on narrow screens. Clean them up in {file} when you update the page.",
        visual_page_check::PHONE_WIDTH,
        visual_page_check::SMALL_TABLET_WIDTH,
        visual_page_check::FOLDABLE_WIDTH,
        visual_page_check::DESKTOP_WIDTH,
        visual_page_check::PHONE_WIDTH,
        visual_page_check::FOLDABLE_WIDTH,
        visual_page_check::LARGE_TEXT_SCALE * 100.0
    );
    for finding in findings {
        note.push_str("\n- ");
        note.push_str(finding);
    }
    note
}

/// What the publishing agent is told when a question sits under mockups that have no Pick button
/// (visual_page_check/pick_findings.rs `pick_findings`). A warning: the page is published and still works.
fn picks_note(findings: &[String], file: &str) -> String {
    let mut note = format!(
        "Pick buttons: the reader cannot pick on the cards (or at all). Fix it in {file}, then run ghostex show again and reply with the new block."
    );
    for finding in findings {
        note.push_str("\n- ");
        note.push_str(finding);
    }
    note
}

/// What the publishing agent is told when its page lacks the v2 marker (visual_pages/version.rs):
/// the page still publishes, with the old layout and a notice to the reader about it.
///
/// CDXC:SessionChat 2026-10-27 DECISION:
/// User: tell the sessions that still write old pages ("mention it again to his sessions"). The agent that publishes is the one that can change, so `ghostex show` says it right where the agent reads its result; it covers customers' agents too, whatever skill copy they loaded.
fn old_layout_hint(current_layout: bool) -> Option<String> {
    (!current_layout).then(|| {
        format!(
            "Note: this page has no {PAGE_VERSION_META_TAG}, so it was written for the old page layout and the reader sees a notice saying so. Make your next page of ready-made parts: `ghostex visual parts` lists them, `ghostex visual guide pages` has the rest."
        )
    })
}

/// What the publishing agent is told when it wrote the whole page itself: the page is published, the
/// next one can be easier.
///
/// CDXC:LivePages 2026-12-30 DECISION:
/// User (Q3799): "discourage building by hand unless really necessary".
fn by_hand_hint(html: &str) -> Option<String> {
    let made = [PARTS_MARK, "name=\"generator\"", "data-gx-app"];
    (!made.iter().any(|mark| html.contains(mark))).then(|| {
        "Note: you wrote this page's HTML yourself. Nearly every page can be made of ready-made parts, which fit a phone by themselves and get later repairs; a drawing of your own goes into a `canvas`. Start the next one with `ghostex visual parts`.".to_string()
    })
}

/// CDXC:SessionChat 2026-10-06 SEE-ALSO:
/// The page block `{"page":{"title","url","file","open","questions"}}` is a contract with the chat's visual parser in packages/gx-visual, which draws it as a card whose Open button opens the URL, and with server/src/ghostex_cli/visual_guide.md, which tells agents to paste it exactly as printed.
/// CDXC:SessionChat 2026-10-09 DECISION:
/// User: the agent gives its HTML link "some mark so when we click to open it it's intended to be opened floating", so the agent can show a card for its page in the chat. The mark is `"open": "popup"`, printed by default; `--browser` leaves it out. Superseded in part on 2026-10-26, user: "My setting wins for every page": the desktop opens every card where Settings > Chat > Open Ghostex pages in says and ignores the mark, which only steers Ghostex apps older than that (they open an unmarked card in the browser). `--browser` stays accepted so agents and scripts written for older apps keep working.
fn visual_page_block(
    title: &str,
    url: &str,
    file: &str,
    source: &str,
    popup: bool,
    questions: Option<&[String]>,
    awaits_seen: bool,
) -> String {
    let open = if popup { ",\"open\":\"popup\"" } else { "" };
    let questions = questions
        .map(|tags| format!(",\"questions\":{}", json!(tags)))
        .unwrap_or_default();
    let seen = if awaits_seen {
        ",\"awaitsSeen\":true"
    } else {
        ""
    };
    format!(
        "```visual\n{{\"page\":{{\"title\":{},\"url\":{},\"file\":{},\"source\":{}{open}{questions}{seen}}}}}\n```",
        json_string(title),
        json_string(url),
        json_string(file),
        json_string(source)
    )
}

/// The block's `"source"`: which file the page was published from, as 16 hex characters of the
/// file's whole path (FNV-1a), so the chat can tell a newer `ghostex show` of the same file from a
/// page of another folder's file with the same name, without printing the path into the reply.
///
/// CDXC:SessionChat 2026-11-16 DECISION:
/// User picked "reply and build" on issue #626 (each `ghostex show` of an updated file made a new
/// card and the older ones kept counting as "not seen yet"): a newer `ghostex show` of the same
/// file replaces its older cards in the chat; they stop counting and read Replaced, and the newest
/// card is the page (gx-chat-core transcript/open_questions.rs `settle_askers`). Blocks printed
/// before carry no source and replace nothing.
pub fn source_key(path: &Path) -> String {
    crate::visual_pages::source_key_of(&path.to_string_lossy())
}

pub fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

pub fn absolute_path(file: &str) -> PathBuf {
    let path = crate::resume_lookup::expand_home(file);
    let joined = if path.is_absolute() {
        path
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&path))
            .unwrap_or(path)
    };
    crate::coordinators::clean_path(&joined)
}

pub fn read_source(path: &Path) -> CliResult<String> {
    let metadata = fs::metadata(path)
        .map_err(|_| CliError::Other(format!("Could not find {}.", path.display())))?;
    if !metadata.is_file() {
        return Err(CliError::Other(format!(
            "{} is not a file.",
            path.display()
        )));
    }
    // The page only grows once its head and images are added, so a source already over the
    // finished page's limit is refused before it is read.
    if metadata.len() > VISUAL_PAGE_MAX_BYTES as u64 {
        return Err(CliError::Other(page_too_large(
            usize::try_from(metadata.len()).unwrap_or(usize::MAX),
        )));
    }
    let bytes = super::named_files::read(path)
        .map_err(|error| CliError::Other(format!("Could not read {}: {error}", path.display())))?;
    String::from_utf8(bytes).map_err(|_| {
        CliError::Other(
            "The page is not UTF-8 text. Save it as UTF-8 and run ghostex show again.".to_string(),
        )
    })
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().trim().to_string())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| "Live page".to_string())
}

/// The session this runs in, from the environment every Ghostex pane exports; kept with the page
/// so it can be traced back to the conversation that made it, and so the reader's answers
/// (`ghostex.submit`) reach that session.
pub(super) fn calling_session_ref() -> Option<String> {
    ["GHOSTEX_GLOBAL_SESSION_REF", "GHOSTEX_NATIVE_SESSION_ID"]
        .iter()
        .find_map(|key| {
            std::env::var(key)
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_without_the_v2_marker_gets_the_old_layout_hint() {
        let hint = old_layout_hint(is_modern_page(
            "<html><head><title>t</title></head><body></body></html>",
        ))
        .expect("a hint");
        assert!(hint.contains(PAGE_VERSION_META_TAG));
        assert!(hint.contains("ghostex visual guide pages"));
    }

    #[test]
    fn a_v2_page_gets_no_hint() {
        assert!(old_layout_hint(is_modern_page(
            "<html><head><meta name=\"ghostex-page\" content=\"v2\"></head><body><gx-page></gx-page></body></html>"
        ))
        .is_none());
    }

    #[test]
    fn a_page_written_by_hand_is_told_of_the_parts_and_one_made_of_them_is_not() {
        let hint = by_hand_hint("<gx-page><h1>Mine</h1></gx-page>").expect("a hint");
        assert!(hint.contains("ghostex visual parts"));
        for made in [
            "<!--gx-parts--><script type=\"application/json\" id=\"gx-parts\">{}</script>",
            "<meta name=\"generator\" content=\"ghostex visual build\">",
        ] {
            assert!(by_hand_hint(made).is_none());
        }
    }
}
