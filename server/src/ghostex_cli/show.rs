use std::{
    fs,
    io::IsTerminal,
    path::{Path, PathBuf},
};

use serde_json::{json, Value};

use crate::ghostex_cli::args::parse_args;
use crate::ghostex_cli::rpc::{
    request_gxserver_rpc, resolve_gxserver_server_target, resolve_local_gxserver_target, CliError,
    CliResult,
};
use crate::ghostex_cli::{visual_page_check, visual_page_media};
use crate::visual_pages::{
    is_current_layout, page_too_large, prepare_page, PAGE_VERSION_META_TAG,
    PUBLISH_VISUAL_PAGE_ENDPOINT, VISUAL_PAGE_MAX_BYTES,
};

/// `ghostex show <file.html> [--title <text>] [--json]`: publishes a self-contained HTML page
/// through gxserver and prints the ```visual block that shows it as a card in the chat.
///
/// CDXC:SessionChat 2026-10-06 DECISION:
/// User: "both": the chat's native ```visual blocks (charts, stats, tables, text) and HTML pages ship together. A page covers what a block cannot express, such as a UI mockup or a small interactive tool; this verb publishes it and prints the page block the agent pastes into its reply.
pub fn show_command(args: &[String]) -> CliResult<()> {
    if matches!(args.first().map(String::as_str), Some("help")) {
        println!("{}", crate::ghostex_cli::usage::command_usage("show"));
        return Ok(());
    }
    let parsed = parse_args(args);
    // `--browser` and `--no-check` take no value, but the shared parser reads the next word as one
    // when the file comes after them.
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
        .or_else(|| switch_value("no-check"));
    let popup = !parsed.flags.contains("browser");
    let Some(file) = file.as_ref() else {
        return Err(CliError::Other(
            "show needs an HTML file: ghostex show <file.html> [--title <text>] [--json]"
                .to_string(),
        ));
    };
    let computer = parsed
        .flags
        .text("computer")
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty() && value != "true");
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
    let mut params = json!({
        "title": title,
        "html": page.html,
    });
    // gxserver keeps the file's path so the desktop's page window can offer to refresh the page
    // when the file changes (visual_pages/source.rs); a file on another computer cannot be.
    if computer.is_none() {
        params["sourcePath"] = json!(path.to_string_lossy());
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
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let block = visual_page_block(
        title,
        &url,
        &file_name,
        &source_key(&path),
        popup,
        question_tags.as_deref(),
        awaits_seen,
    );
    let hint = old_layout_hint(page.current_layout);
    let visual_page_check::ShowFindings { phone, picks, fill } =
        if parsed.flags.contains("no-check") || computer.is_some() {
            visual_page_check::ShowFindings::default()
        } else {
            visual_page_check::findings_for_show(&path)
        };
    // Read from the page's source, so it needs no browser.
    let media = if parsed.flags.contains("no-check") || computer.is_some() {
        Vec::new()
    } else {
        visual_page_media::page_warnings(&path)
    };
    if parsed.flags.truthy("json") {
        let hint = hint
            .as_deref()
            .map(|hint| format!(",\"hint\":{}", json_string(hint)))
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
        let fill = if fill.is_empty() {
            String::new()
        } else {
            format!(",\"fill\":{}", json!(fill))
        };
        println!(
            "{{\"ok\":true,\"id\":{},\"title\":{},\"url\":{},\"block\":{}{hint}{phone}{picks}{media}{fill}}}",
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
        eprintln!(
            "Published \"{title}\".\n{hint}Put the ```visual block printed on stdout in your reply where the page should appear (the chat shows it as a Live page card that opens where the reader's Open Live pages in setting says, a floating window over the chat by default)."
        );
        if !std::io::stdout().is_terminal() {
            eprintln!(
                "Note: stdout is piped or redirected; keep the full 3-line ```visual block intact (including both fences)."
            );
        }
        println!("{block}");
        if !phone.is_empty() {
            eprintln!("\n{}", phone_note(&phone, file));
        }
        if !picks.is_empty() {
            eprintln!("\n{}", picks_note(&picks, file));
        }
        if !media.is_empty() {
            eprintln!("\n{}", media_note(&media));
        }
        if !fill.is_empty() {
            eprintln!("\n{}", fill_note(&fill));
        }
    }
    Ok(())
}

/// What the publishing agent is told when a video or audio on its page is a format Ghostex's page
/// viewer can't play (visual_page_media.rs). A warning: the page is published.
fn media_note(findings: &[String]) -> String {
    let mut note = "Video and audio: the page is published, but the reader sees a blank video where it has one of these. Put WebM (VP9 or AV1, Opus sound) in its place, then run ghostex show again and reply with the new block.".to_string();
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
}

fn local_page(file: &str) -> CliResult<ShowPage> {
    let path = absolute_path(file);
    let source = read_source(&path)?;
    let base_dir = path.parent().unwrap_or(Path::new("/"));
    let prepared = prepare_page(&source, base_dir).map_err(CliError::Other)?;
    Ok(ShowPage {
        questions: crate::visual_pages::page_question_tags(&source),
        current_layout: is_current_layout(&source),
        html: prepared.html,
        title: prepared.title,
        path,
    })
}

/// `--computer <name>`: the file is on that computer, which prepares it (with the images it embeds
/// from beside it) the way `ghostex show` does there; the page is then published on this one
/// (visual_pages/forward.rs, CDXC:Coordinators 2026-11-29).
fn remote_page(
    flags: &crate::ghostex_cli::args::Flags,
    computer: &str,
    file: &str,
) -> CliResult<ShowPage> {
    let path = PathBuf::from(file);
    if !path.is_absolute() {
        return Err(CliError::Other(format!(
            "Give the file's full path on {computer}: ghostex show --computer {computer} /path/to/page.html"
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
    Ok(ShowPage {
        path,
        html: html.to_string(),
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
    })
}

/// What the publishing agent is told when its page did not fit a phone (visual_page_check.rs): fix
/// the page and publish it again before replying, since the reader only sees the card once the
/// block is in the reply.
///
/// CDXC:SessionChat 2026-10-28 DECISION:
/// User: fix pages for phones "for customers and all future inline htmls like we did previously for light dark etc". The kit fits any page, and the agent is told right where it reads `ghostex show`'s result when its page needed fitting, so its next page is written for a phone; `--no-check` skips the check.
fn phone_note(findings: &[String], file: &str) -> String {
    let mut note = format!(
        "Narrow-screen check ({}px, {}px, and {}px with text at {:.0}%): the page needs work to read well on a phone or foldable. Fix it, look with `ghostex visual check {file}` (every size, with screenshots), then run ghostex show again and reply with the new block.",
        visual_page_check::PHONE_WIDTH,
        visual_page_check::SMALL_TABLET_WIDTH,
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
/// (visual_page_check.rs `pick_findings`). A warning: the page is published and still works.
fn picks_note(findings: &[String], file: &str) -> String {
    let mut note = format!(
        "Pick buttons: the reader cannot pick on the cards (or at all). Fix it, look with `ghostex visual check {file}`, then run ghostex show again and reply with the new block."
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
            "Note: this page has no {PAGE_VERSION_META_TAG}, so it was written for the old page layout and the reader sees a notice saying so. Run `ghostex visual guide pages` and start your next page from its skeleton."
        )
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
pub(super) fn source_key(path: &Path) -> String {
    let hash = path
        .to_string_lossy()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("{hash:016x}")
}

pub(super) fn json_string(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string())
}

pub(super) fn absolute_path(file: &str) -> PathBuf {
    let path = PathBuf::from(file);
    if path.is_absolute() {
        return path;
    }
    std::env::current_dir()
        .map(|cwd| cwd.join(&path))
        .unwrap_or(path)
}

pub(super) fn read_source(path: &Path) -> CliResult<String> {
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
    let bytes = fs::read(path)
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
        let hint = old_layout_hint(is_current_layout(
            "<html><head><title>t</title></head><body></body></html>",
        ))
        .expect("a hint");
        assert!(hint.contains(PAGE_VERSION_META_TAG));
        assert!(hint.contains("ghostex visual guide pages"));
    }

    #[test]
    fn a_v2_page_gets_no_hint() {
        assert!(old_layout_hint(is_current_layout(
            "<html><head><meta name=\"ghostex-page\" content=\"v2\"></head><body><gx-page></gx-page></body></html>"
        ))
        .is_none());
    }
}
