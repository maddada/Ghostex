use std::collections::HashMap;

use serde_json::{json, Value};

use crate::ghostex_cli::rpc::{CliError, CliResult};

use super::*;

/// The agent's project's pages (agent_pages.rs), in the endpoint's order, with the page it
/// opened marked `agentPage` and the one its project's Browser shows marked `front`. Pages of other
/// projects are not listed; a pageId still reaches them.
pub(super) fn browser_mcp_list_pages(state: &mut McpState) -> CliResult<Value> {
    let (pages, port) = discover_ghostex_cdp_pages(&state.options)?;
    let agent_pages = fetch_agent_pages(&state.options.scope)?;
    let selected_page_id = state
        .selected_page_id
        .clone()
        .map(Value::String)
        .unwrap_or(Value::Null);
    let (project_id, page_entries) = match &agent_pages {
        AgentPages::Project(project) => {
            let entries: Vec<Value> = pages
                .iter()
                .filter_map(|page| {
                    let id = page_id_of(page);
                    let own = project
                        .pages
                        .iter()
                        .find(|own| own.target_id.as_deref() == Some(id.as_str()))?;
                    Some((page, own))
                })
                .enumerate()
                .map(|(index, (page, own))| {
                    let mut entry = serde_json::Map::new();
                    entry.insert("index".to_string(), json!(index));
                    if let Some(id) = page.get("id") {
                        entry.insert("id".to_string(), id.clone());
                    }
                    entry.insert("title".to_string(), defaulted(page, "title"));
                    entry.insert("type".to_string(), defaulted(page, "type"));
                    entry.insert("url".to_string(), defaulted(page, "url"));
                    entry.insert("agentPage".to_string(), json!(own.agent_page));
                    entry.insert("lent".to_string(), json!(own.lent));
                    entry.insert("front".to_string(), json!(own.front));
                    let selected =
                        state.selected_page_id.as_deref() == page.get("id").and_then(Value::as_str);
                    entry.insert("selected".to_string(), Value::Bool(selected));
                    Value::Object(entry)
                })
                .collect();
            (json!(project.project_id), entries)
        }
        AgentPages::NoProject => (Value::Null, Vec::new()),
    };
    let mut answer = json!({
        "port": port,
        "projectId": project_id,
        "selectedPageId": selected_page_id,
        "pages": page_entries,
    });
    if page_entries_is_empty(&answer) {
        answer["note"] = json!(no_agent_page_error(&agent_pages, &state.options.scope).to_string());
    }
    Ok(answer)
}

fn page_entries_is_empty(answer: &Value) -> bool {
    answer
        .get("pages")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
}

pub(super) fn browser_mcp_select_page(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let (page, _port) = resolve_ghostex_cdp_page(args, state)?;
    state.selected_page_id = page.get("id").and_then(Value::as_str).map(str::to_string);
    // The agent's choice stays its page for the bridges after this one (agent_pages.rs).
    if let (Some(session), Some(page_id)) = (
        state.options.scope.agent_session.as_deref(),
        state.selected_page_id.as_deref(),
    ) {
        remember_agent_page(session, Some(page_id));
    }
    Ok(json!({ "selected": cdp_page_summary(&page) }))
}

pub(super) fn browser_mcp_navigate(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let url = string_flag(defined(args.get("url")))
        .ok_or_else(|| CliError::Other("ghostex_navigate requires url".to_string()))?;
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    client_call(state, &page_id, "Page.enable", json!({}))?;
    let result = client_call(
        state,
        &page_id,
        "Page.navigate",
        json!({ "url": normalize_browser_navigation_url(&url) }),
    )?;
    let mut response = serde_json::Map::new();
    if let Some(frame_id) = result.get("frameId") {
        response.insert("frameId".to_string(), frame_id.clone());
    }
    response.insert("page".to_string(), cdp_page_summary(&page));
    Ok(Value::Object(response))
}

pub(super) fn browser_mcp_evaluate(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let script = string_flag(defined(args.get("script")))
        .ok_or_else(|| CliError::Other("ghostex_evaluate requires script".to_string()))?;
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    let await_promise = args.get("awaitPromise") != Some(&Value::Bool(false));
    let result = client_call(
        state,
        &page_id,
        "Runtime.evaluate",
        json!({
            "awaitPromise": await_promise,
            "expression": script,
            "returnByValue": true,
        }),
    )?;
    if let Some(exception) = defined(result.get("exceptionDetails")) {
        return Ok(json!({
            "exception": exception,
            "ok": false,
            "page": cdp_page_summary(&page),
        }));
    }
    Ok(json!({
        "ok": true,
        "page": cdp_page_summary(&page),
        "result": normalize_remote_object(result.get("result")),
    }))
}

pub(super) fn browser_mcp_console_logs(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    ensure_capture_enabled(state, &page_id)?;
    pump_client_events(state, &page_id);
    let entries = state.captures.get(&page_id).cloned().unwrap_or_default();
    let limit =
        normalize_positive_integer_opt(defined(args.get("limit")).cloned()).unwrap_or(200) as usize;
    let selected: Vec<Value> = entries
        .iter()
        .skip(entries.len().saturating_sub(limit))
        .cloned()
        .collect();
    if args.get("clear") == Some(&Value::Bool(true)) {
        state.captures.insert(page_id.clone(), Vec::new());
    }
    Ok(json!({
        "entries": selected,
        "page": cdp_page_summary(&page),
        "total": entries.len(),
    }))
}

/// CDXC:Browser 2026-11-26 WHY:
/// Release 12.3.0 smoke: a page an agent opened in the background (`ghostex_open_page`) stayed
/// laid out in a 1×1 view, so every `ghostex_click` on it fell back to the script click (no element
/// is in a 1px view) and the snapshot listed nothing in view. The desktop gives the hidden page the
/// Browser panel's frame (`size_background_browser_page`), but Chromium applies a hidden view's new
/// size only when something captures it, which is why `ghostex_screenshot` "fixed" it. A hidden page
/// still at 1×1 gets a one-pixel capture first, which makes Chromium take that frame. At 125% a
/// 1×1 view can read as 2 by 2, so up to 2 counts as unsized (no real Browser panel is 2px; #762
/// re-check 11, N6).
fn give_hidden_page_its_size(state: &mut McpState, page_id: &str) -> CliResult<()> {
    let still_one_pixel = evaluate_function(
        state,
        page_id,
        "function ghostexUnsizedHiddenPage() { return document.visibilityState === \"hidden\" && window.innerWidth <= 2 && window.innerHeight <= 2; }",
        json!([]),
    )?;
    if still_one_pixel == Some(Value::Bool(true)) {
        client_call(
            state,
            page_id,
            "Page.captureScreenshot",
            json!({
                "clip": { "height": 1, "scale": 1, "width": 1, "x": 0, "y": 0 },
                "format": "png",
                "fromSurface": true,
            }),
        )?;
    }
    Ok(())
}

pub(super) fn browser_mcp_snapshot(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    give_hidden_page_its_size(state, &page_id)?;
    let limit = normalize_positive_integer_opt(defined(args.get("limit")).cloned()).unwrap_or(120);
    let snapshot = evaluate_function(state, &page_id, GHOSTEX_SNAPSHOT_SCRIPT, json!([limit]))?;
    let mut ref_map: HashMap<String, String> = HashMap::new();
    if let Some(elements) = snapshot
        .as_ref()
        .and_then(|snapshot| snapshot.get("elements"))
        .and_then(Value::as_array)
    {
        for element in elements {
            let element_ref = element.get("ref").and_then(Value::as_str).unwrap_or("");
            let selector = element
                .get("selector")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !element_ref.is_empty() && !selector.is_empty() {
                ref_map.insert(element_ref.to_string(), selector.to_string());
            }
        }
    }
    state.ref_maps.insert(page_id.clone(), ref_map);
    let mut response = serde_json::Map::new();
    response.insert("page".to_string(), cdp_page_summary(&page));
    if let Some(snapshot) = snapshot {
        response.insert("snapshot".to_string(), snapshot);
    }
    Ok(Value::Object(response))
}

/// CDXC:Browser 2026-11-26 DECISION:
/// User (Q4999, #762): `ghostex_click` clicks like a person: the mouse is pressed and released
/// through DevTools at the element's centre, so the page gets a trusted click (`isTrusted`), which
/// some sites need before they react. When that point does not reach the element (another element
/// covers it, or it is outside the view) it falls back to the script click it always used. A file
/// upload field (or its label) is refused: a person's click there opens the file chooser on the
/// user's screen, and `ghostex_set_input_files` fills it without one. A page that is not on screen
/// opens the popups such a click starts beside it, never in front (browser_pane.rs).
/// Coordinator, on the user's behalf (security review of #762, B3): a trusted press must land on the
/// named element and nothing else, so a frame inside the element counts as not reachable (the press
/// would go to the framed site: a like, follow, sign-in or pay button), the element is scrolled at
/// once rather than smoothly, the point is checked again after the mouse moved there and right
/// before the press, a guard in the page swallows a press that lands outside the element, and the
/// answer says which element took the click.
/// Coordinator, on the user's behalf (re-check of #762, N2): whether the press goes is decided
/// through DevTools' DOM domain, out of the page script's reach (click_hit_test.rs); the page
/// script's own answers (its hit test, its guard) can only make the tool fall back to the script
/// click, never make it press.
pub(super) fn browser_mcp_click(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    let selector = resolve_browser_element_selector(args, state, &page_id)?;
    give_hidden_page_its_size(state, &page_id)?;
    let guard = format!("__ghostexClickGuard_{}", uuid::Uuid::new_v4().simple());
    let point = evaluate_function(
        state,
        &page_id,
        GHOSTEX_CLICK_POINT_SCRIPT,
        json!([selector, guard]),
    )?
    .unwrap_or(Value::Null);
    let target = click_target(state, &page_id, &selector)?;
    if point.get("fileUpload") == Some(&Value::Bool(true))
        || target.as_ref().is_some_and(|target| target.file_field)
    {
        return Err(CliError::Other(format!(
            "{selector} is a file upload field (or holds one). Use ghostex_set_input_files with absolute paths: clicking it would open a file chooser on the user's screen."
        )));
    }
    let page_says_reachable = point.get("reachable") == Some(&Value::Bool(true));
    let mut refusal = None;
    let wary = state
        .script_clicks_until
        .get(&page_id)
        .is_some_and(|until| std::time::Instant::now() < *until);
    let pressed = match (&target, target.as_ref().and_then(|target| target.point)) {
        (Some(_), Some(_)) if wary => {
            refusal = Some(
                "A recent press on this page was refused (it scrolled, something came under the pointer, or the press did not reach the element), so it gets the script click for a minute",
            );
            Pressed::NotTried
        }
        (Some(target), Some(_)) if page_says_reachable && is_disabled(state, &page_id, target) => {
            refusal = Some(DISABLED);
            Pressed::NotTried
        }
        (Some(target), Some(at)) if page_says_reachable => {
            refusal = press_refusal(state, &page_id, target, at)?;
            match refusal {
                None => press_mouse_at(state, &page_id, target, at, &mut refusal)?,
                Some(_) => Pressed::NotTried,
            }
        }
        _ => Pressed::NotTried,
    };
    // A press refused after the move (or a scroll before it) starts the minute only when a frame,
    // nothing or a scroll came under the pointer, never the page's own element (re-check 6, R2).
    let raced =
        matches!(pressed, Pressed::Moved | Pressed::Covered) || refusal == Some(PAGE_SCROLLED);
    if raced && refusal.is_some_and(may_be_a_race) {
        state.script_clicks_until.insert(
            page_id.clone(),
            std::time::Instant::now() + SCRIPT_CLICKS_AFTER_REFUSAL,
        );
    }
    let reachable = page_says_reachable;
    let mut clicked = if pressed == Pressed::Pressed {
        json!({ "method": "mouse" })
    } else {
        let mut clicked =
            evaluate_function(state, &page_id, GHOSTEX_CLICK_SCRIPT, json!([selector]))?
                .unwrap_or_else(|| json!({}));
        clicked["method"] = json!("script");
        clicked["reason"] = json!(match pressed {
            Pressed::Moved => refusal.map_or(
                "Something else came under the pointer after it moved there".to_string(),
                |why| format!("{why} after the pointer moved there"),
            ),
            Pressed::Refused => "The page did not take the mouse".to_string(),
            Pressed::Covered => refusal.map_or(
                "Something else came under the pointer while the button was down".to_string(),
                |why| format!("{why} while the button was down (released elsewhere)"),
            ),
            _ if target.as_ref().is_some_and(|target| target.point.is_none())
                || point.get("inView") == Some(&Value::Bool(false)) =>
            {
                "The element has no size or is outside the view".to_string()
            }
            _ => refusal
                .unwrap_or("Another element or a frame covers the element's centre")
                .to_string(),
        });
        clicked
    };
    if reachable {
        let seen = evaluate_function(
            state,
            &page_id,
            GHOSTEX_CLICK_GUARD_RESULT_SCRIPT,
            json!([guard]),
        )
        .ok()
        .flatten()
        .unwrap_or(Value::Null);
        note_who_took_the_click(&mut clicked, &seen, pressed == Pressed::Pressed);
    }
    if file_chooser_opened(state, &page_id) {
        clicked["fileChooser"] = json!(
            "The click opened a file chooser, which Ghostex cancelled. Use ghostex_set_input_files to fill the upload field."
        );
    }
    if clicked.get("bounds").is_none() {
        clicked["bounds"] = point.get("bounds").cloned().unwrap_or(Value::Null);
    }
    clicked["selector"] = json!(selector);
    Ok(json!({ "clicked": clicked, "page": cdp_page_summary(&page) }))
}

/// Puts what the page's click guard saw into the answer: the element that took the press, the
/// presses it swallowed, and a warning when a mouse press reached nothing in the page itself
/// (another frame or layer took it).
fn note_who_took_the_click(clicked: &mut Value, seen: &Value, mouse: bool) {
    let target_of = |list: &str| {
        seen.get(list)
            .and_then(Value::as_array)
            .and_then(|events| {
                events
                    .iter()
                    .find(|event| event.get("type").and_then(Value::as_str) == Some("click"))
                    .or_else(|| events.first())
            })
            .and_then(|event| event.get("target"))
            .cloned()
    };
    if let Some(target) = target_of("presses") {
        clicked["target"] = target;
    } else if mouse {
        clicked["warning"] = json!(
            "No press reached the element in the page itself: a frame or another layer may have taken it."
        );
    }
    if let Some(swallowed) = seen
        .get("swallowed")
        .and_then(Value::as_array)
        .filter(|swallowed| !swallowed.is_empty())
    {
        clicked["swallowed"] = Value::Array(swallowed.clone());
    }
}

/// Whether Ghostex cancelled a file chooser the agent's input opened on the page since the last
/// call (apps/desktop/src/cef/shell/hidden_page_dialogs.rs).
fn file_chooser_opened(state: &mut McpState, page_id: &str) -> bool {
    let Some(client) = state.clients.get_mut(page_id) else {
        return false;
    };
    client.pump_events();
    let opened = client.events.iter().any(|event| {
        event.get("method").and_then(Value::as_str) == Some("Ghostex.fileChooserCancelled")
    });
    pump_client_events(state, page_id);
    opened
}

/// How long a page gets only the script click after a press on it was refused because a frame,
/// nothing, or a scroll came under the pointer, or the press went to another site's frame
/// (`may_be_a_race`, re-checks 5 to 7 of #762): a page racing the checks needs many tries, and an
/// honest page almost never trips one.
const SCRIPT_CLICKS_AFTER_REFUSAL: std::time::Duration = std::time::Duration::from_secs(60);

/// How the mouse press went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pressed {
    /// The point was not reachable, so no press was tried.
    NotTried,
    /// The page would not take the first move; nothing was pressed.
    Refused,
    /// After the move the point no longer reached the element; nothing was pressed.
    Moved,
    /// While the button was down the element was not the one pressed, or the point no longer
    /// reached it: it was released at the far corner (see `press_mouse_at` for what the page then
    /// gets).
    Covered,
    /// Pressed and released on the element.
    Pressed,
}

/// Moves the mouse to `at`, waits a moment, checks through DevTools that the point still reaches
/// the element (click_hit_test.rs) and that it is not already pressed, then presses the left button
/// there at once. While it is down, the element must be the one the page's own document has
/// pressed (`:active`) and the point must still reach it; it is then released there, else at the
/// far corner of the view. Released there, a frame that took the press gets no click (only its
/// mousedown), but a press that landed on the page's own element gives the page a trusted click
/// on the parent the two points share (often `body` or `html`): the page's own handlers run,
/// nothing else's. Only a press that passed every check counts as the mouse click; otherwise the
/// caller's script click on the element follows, and `refusal` says why.
fn press_mouse_at(
    state: &mut McpState,
    page_id: &str,
    target: &ClickTarget,
    at: (i64, i64),
    refusal: &mut Option<&'static str>,
) -> CliResult<Pressed> {
    let (x, y) = at;
    let event = |kind: &str, button: &str, buttons: u64, click_count: u64| {
        json!({
            "type": kind,
            "x": x,
            "y": y,
            "button": button,
            "buttons": buttons,
            "clickCount": click_count,
            "pointerType": "mouse",
        })
    };
    if client_call(
        state,
        page_id,
        "Input.dispatchMouseEvent",
        event("mouseMoved", "none", 0, 0),
    )
    .is_err()
    {
        return Ok(Pressed::Refused);
    }
    settle_after_move();
    // Not pressed yet, so that being pressed after the press means this press (re-check 7, S4);
    // asked before the last hit test so the gap to the press does not grow.
    if being_pressed(state, page_id, target) {
        *refusal = Some(ALREADY_PRESSED);
        return Ok(Pressed::Moved);
    }
    if select_open(state, page_id, target) {
        *refusal = Some(SELECT_ALREADY_OPEN);
        return Ok(Pressed::Moved);
    }
    *refusal = press_refusal(state, page_id, target, at)?;
    if refusal.is_some() {
        return Ok(Pressed::Moved);
    }
    client_call(
        state,
        page_id,
        "Input.dispatchMouseEvent",
        event("mousePressed", "left", 1, 1),
    )?;
    // The page's own document must have the element pressed: a press Chromium routed to another
    // site's frame at the frame's edge leaves nothing `:active` in the page. Not pressed, the hit
    // test's "another element" still stands (a button drawn again on mousedown), which is not a
    // race (re-check 8, R5); anything else is another site's frame. A failed check releases far
    // away too, so the button is never left down on an unchecked point.
    let pressed_here = being_pressed(state, page_id, target);
    let hit = press_refusal(state, page_id, target, at).unwrap_or(Some(PRESS_WENT_ELSEWHERE));
    *refusal = match (pressed_here, hit) {
        (true, hit) => hit,
        (false, Some(why)) if why == ANOTHER_ELEMENT => Some(ANOTHER_ELEMENT),
        // An open list is not proof of the press: the page can open it (re-check 9, S6).
        (false, _) if select_open(state, page_id, target) => Some(SELECT_OPENED),
        (false, _) => Some(PRESS_WENT_ELSEWHERE),
    };
    if refusal.is_some() {
        let (far_x, far_y) = target.far_corner(at);
        for kind in ["mouseMoved", "mouseReleased"] {
            client_call(
                state,
                page_id,
                "Input.dispatchMouseEvent",
                json!({
                    "type": kind, "x": far_x, "y": far_y, "button": "left",
                    "buttons": if kind == "mouseMoved" { 1 } else { 0 },
                    "clickCount": 1, "pointerType": "mouse",
                }),
            )?;
        }
        return Ok(Pressed::Covered);
    }
    client_call(
        state,
        page_id,
        "Input.dispatchMouseEvent",
        event("mouseReleased", "left", 0, 1),
    )?;
    Ok(Pressed::Pressed)
}

/// The most files one `ghostex_set_input_files` call may put in a field.
const MAX_UPLOAD_FILES: usize = 20;

/// CDXC:Browser 2026-11-26 DECISION:
/// User (Q4999, #762): `ghostex_set_input_files` puts local files in a page's file upload field
/// (`DOM.setFileInputFiles`), the one thing the other tools could not do. It is kept narrow: only an
/// `input type=file` that is enabled (and takes several files when given several), only absolute
/// paths of existing regular files (at most `MAX_UPLOAD_FILES`). It sends the files to the page's
/// site exactly as a person choosing them would.
/// Coordinator, on the user's behalf (security review of #762, B2): which files may go is decided
/// by gxserver's DevTools relay, not here, since an agent can open the page socket without this
/// tool and sets this process's `HOME`: a session's own token uploads only from its project's
/// folders and Ghostex's attachments, every caller is refused credential folders and Ghostex's own
/// data, and each upload is logged (server/src/server/cef_devtools_scope.rs). The checks here only
/// give a clear error early.
pub(super) fn browser_mcp_set_input_files(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let files = upload_paths(defined(args.get("files")).or_else(|| defined(args.get("paths"))))?;
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    let selector = resolve_browser_element_selector(args, state, &page_id)?;
    let call_args = serde_json::to_string(&json!([selector, files.len()]))
        .map_err(|error| CliError::Other(error.to_string()))?;
    let found = client_call(
        state,
        &page_id,
        "Runtime.evaluate",
        json!({
            "expression": format!("({GHOSTEX_FILE_INPUT_SCRIPT})(...{call_args})"),
            "returnByValue": false,
        }),
    )?;
    if let Some(details) = defined(found.get("exceptionDetails")) {
        let message = details
            .get("exception")
            .and_then(|exception| exception.get("description"))
            .and_then(Value::as_str)
            .and_then(|description| description.lines().next())
            .or_else(|| details.get("text").and_then(Value::as_str))
            .unwrap_or("The file upload field could not be found");
        return Err(CliError::Other(
            message.trim_start_matches("Error: ").to_string(),
        ));
    }
    let object_id = found
        .get("result")
        .and_then(|remote| remote.get("objectId"))
        .and_then(Value::as_str)
        .ok_or_else(|| CliError::Other("The file upload field could not be found".to_string()))?
        .to_string();
    let set = client_call(
        state,
        &page_id,
        "DOM.setFileInputFiles",
        json!({ "files": files, "objectId": object_id }),
    );
    let _ = client_call(
        state,
        &page_id,
        "Runtime.releaseObject",
        json!({ "objectId": object_id }),
    );
    set?;
    Ok(json!({
        "files": files,
        "page": cdp_page_summary(&page),
        "selector": selector,
        "set": true,
    }))
}

/// The paths `ghostex_set_input_files` was given, each resolved to the file it names, or why one
/// may not be used.
fn upload_paths(value: Option<&Value>) -> CliResult<Vec<String>> {
    let usage = || {
        CliError::Other(
            "ghostex_set_input_files requires files: a list of absolute file paths".to_string(),
        )
    };
    let given: Vec<String> = match value {
        Some(Value::String(path)) => vec![path.clone()],
        Some(Value::Array(paths)) => paths
            .iter()
            .map(|path| path.as_str().map(str::to_string))
            .collect::<Option<_>>()
            .ok_or_else(usage)?,
        _ => return Err(usage()),
    };
    if given.is_empty() {
        return Err(usage());
    }
    if given.len() > MAX_UPLOAD_FILES {
        return Err(CliError::Other(format!(
            "ghostex_set_input_files takes at most {MAX_UPLOAD_FILES} files at a time"
        )));
    }
    given
        .iter()
        .map(|path| {
            let path = std::path::Path::new(path.trim());
            if !path.is_absolute() {
                return Err(CliError::Other(format!(
                    "{} is not an absolute path; give the file's full path",
                    path.display()
                )));
            }
            let resolved = std::fs::canonicalize(path)
                .map_err(|_| CliError::Other(format!("{} does not exist", path.display())))?;
            if !resolved.is_file() {
                return Err(CliError::Other(format!("{} is not a file", path.display())));
            }
            Ok(resolved.to_string_lossy().to_string())
        })
        .collect()
}

/// CDXC:Browser 2026-11-26 DECISION:
/// User (Q4999, #762): the browser tools' way to open a page, always in the background: it opens or
/// reuses a tab of this agent's own project without showing it, focusing it or asking (gxserver
/// pins it to the agent's project, switch_requests.rs), and the tools drive that page next.
pub(super) fn browser_mcp_open_page(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let url = string_flag(defined(args.get("url")))
        .ok_or_else(|| CliError::Other("ghostex_open_page requires url".to_string()))?;
    let reuse = match string_flag(defined(args.get("reuse"))).as_deref() {
        None => "similar".to_string(),
        Some(reuse @ ("similar" | "exact" | "none")) => reuse.to_string(),
        Some(other) => {
            return Err(CliError::Other(format!(
                "ghostex_open_page reuse must be similar, exact or none, not {other}"
            )))
        }
    };
    let show = args.get("show").and_then(Value::as_bool) == Some(true);
    let scope = state.options.scope.clone();
    let mut payload = serde_json::Map::new();
    payload.insert("url".to_string(), json!(url));
    payload.insert("reuse".to_string(), json!(reuse));
    payload.insert("background".to_string(), json!(true));
    if show {
        payload.insert("show".to_string(), json!(true));
    }
    if let Some(session) = &scope.agent_session {
        payload.insert("agentSessionId".to_string(), json!(session));
    }
    match (
        &scope.project_id,
        &scope.project_path,
        &scope.session_project_id,
    ) {
        (Some(project_id), _, _) | (None, None, Some(project_id)) => {
            payload.insert("projectId".to_string(), json!(project_id));
        }
        (None, Some(project_path), _) => {
            payload.insert("projectPath".to_string(), json!(project_path));
        }
        (None, None, None) => {}
    }
    let payload = Value::Object(payload);
    let flags = crate::ghostex_cli::args::Flags::default();
    let send = |payload: &Value| {
        crate::ghostex_cli::actions::send_gxserver_cli_action("openBrowserPane", payload, &flags)
    };
    let mut opened = match send(&payload) {
        Err(error) if error.to_string().contains("No matching project") => {
            match browser_open_in_session_project(
                &payload,
                false,
                scope.session_project_id.as_deref(),
            ) {
                Some(retry) => send(&retry)?,
                None => return Err(error),
            }
        }
        other => other?,
    };
    if opened.get("ok") == Some(&Value::Bool(false)) {
        let reason = opened
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("The page could not be opened");
        return Err(CliError::Other(reason.to_string()));
    }
    // The page just opened is the one the tools drive next (agent_pages.rs).
    state.selected_page_id = None;
    if let Some(session) = &scope.agent_session {
        remember_agent_page(session, None);
    }
    // The server adds its `--show` hint when the setting is on and this was a plain open.
    let show_hint = !show && opened.get("note").is_some();
    if show_hint {
        if let Some(object) = opened.as_object_mut() {
            object.remove("note");
        }
    }
    let note = if show {
        "The page opened in this agent's project. With show it comes to the front without the notice only when \"Let agents open and switch pages without asking\" is on and this agent's project is on screen; otherwise it stays in the background. The other tools now drive it; ghostex_list_pages gives its pageId."
    } else if show_hint {
        "The page opened in the background, in a tab of this agent's project that the user is not shown. If the user asked to see it, call ghostex_open_page again with show: true: it comes to the front by itself. The other tools now drive it; ghostex_list_pages gives its pageId."
    } else {
        "The page opened in the background, in a tab of this agent's project that the user is not shown. The other tools now drive it; ghostex_list_pages gives its pageId."
    };
    Ok(json!({
        "opened": opened,
        "note": note,
    }))
}

pub(super) fn browser_mcp_fill(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let text = string_flag(defined(args.get("text")))
        .ok_or_else(|| CliError::Other("ghostex_fill requires text".to_string()))?;
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    let selector = resolve_browser_element_selector(args, state, &page_id)?;
    let result = evaluate_function(
        state,
        &page_id,
        GHOSTEX_FILL_SCRIPT,
        json!([selector, text]),
    )?;
    let mut response = serde_json::Map::new();
    if let Some(result) = result {
        response.insert("filled".to_string(), result);
    }
    response.insert("page".to_string(), cdp_page_summary(&page));
    Ok(Value::Object(response))
}

pub(super) fn browser_mcp_press_key(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let key = string_flag(defined(args.get("key")))
        .ok_or_else(|| CliError::Other("ghostex_press_key requires key".to_string()))?;
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    let event = key_event_for_browser_mcp(&key);
    let mut key_down = event.as_object().cloned().unwrap_or_default();
    key_down.insert("type".to_string(), json!("keyDown"));
    client_call(
        state,
        &page_id,
        "Input.dispatchKeyEvent",
        Value::Object(key_down),
    )?;
    let mut key_up = event.as_object().cloned().unwrap_or_default();
    key_up.insert("type".to_string(), json!("keyUp"));
    client_call(
        state,
        &page_id,
        "Input.dispatchKeyEvent",
        Value::Object(key_up),
    )?;
    Ok(json!({
        "key": key,
        "page": cdp_page_summary(&page),
        "pressed": true,
    }))
}

/// The layout size a screenshot asks for: both or neither of `width` and `height`.
fn screenshot_layout_size(args: &Value) -> CliResult<Option<(u64, u64)>> {
    let read = |key: &str| defined(args.get(key)).and_then(Value::as_u64);
    match (read("width"), read("height")) {
        (None, None) => Ok(None),
        (Some(width), Some(height))
            if (200..=4000).contains(&width) && (200..=4000).contains(&height) =>
        {
            Ok(Some((width, height)))
        }
        _ => Err(CliError::Other(
            "Pass both width and height, each from 200 to 4000.".to_string(),
        )),
    }
}

/// CDXC:Browser 2026-12-09 DECISION:
/// User (Q997 = "Screenshot tool takes a size", W115): agents were told to picture pages at
/// 1650×962 and forced that size on the page through DevTools themselves, which on a page the user
/// was looking at drew it past its box and out of the window. The tool now takes `width` and
/// `height`: the page is laid out at that size (`Emulation.setDeviceMetricsOverride`), pictured,
/// and given its own size back. The desktop hides a page on screen behind its latest picture while
/// that happens (apps/desktop/src/cef/shell/agent_page_size.rs). Without a size the page is
/// pictured as it is, as before.
pub(super) fn browser_mcp_screenshot(args: &Value, state: &mut McpState) -> CliResult<Value> {
    let size = screenshot_layout_size(args)?;
    let page = get_ghostex_cdp_client(args, state)?;
    let page_id = page_id_of(&page);
    client_call(state, &page_id, "Page.enable", json!({}))?;
    if let Some((width, height)) = size {
        client_call(
            state,
            &page_id,
            "Emulation.setDeviceMetricsOverride",
            json!({ "width": width, "height": height, "deviceScaleFactor": 0, "mobile": false }),
        )?;
        // Lets the page lay itself out at the new size (timers: a hidden page gets no frames).
        let _ = evaluate_function(
            state,
            &page_id,
            "function ghostexScreenshotSettle() { return new Promise((done) => setTimeout(() => done(true), 250)); }",
            json!([]),
        );
    }
    let result = client_call(
        state,
        &page_id,
        "Page.captureScreenshot",
        json!({ "format": "png", "fromSurface": true }),
    );
    if size.is_some() {
        client_call(
            state,
            &page_id,
            "Emulation.clearDeviceMetricsOverride",
            json!({}),
        )?;
    }
    let result = result?;
    let mut size_info = json!({ "encoding": "base64", "mimeType": "image/png" });
    if let Some((width, height)) = size {
        size_info["width"] = json!(width);
        size_info["height"] = json!(height);
    }
    Ok(json!({
        "data": result.get("data").cloned().unwrap_or(Value::Null),
        "page": cdp_page_summary(&page),
        "size": size_info,
    }))
}
