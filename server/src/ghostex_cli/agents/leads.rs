//! `ghostex agents link | unlink | links` and `create --lead`: lead links (gxserver's
//! `/api/leadLinks`, server/src/agents/lead_links/). Only `ghostex agents guide leads` and
//! `ghostex agents link --help` teach them (CDXC:LeadLinks 2026-11-20 in that module).

use super::{
    arguments::Arguments,
    identity::{self, text},
};
use crate::ghostex_cli::{
    args::Flags,
    rpc::{call_gxserver_rpc, CliError, CliResult},
    selector, sessions,
};
use serde_json::{json, Value};

/// Parses a global ref belonging to another computer (`S...:P...:G...`), or `None` for local.
fn parse_remote_ref(reference: &str) -> Option<(String, String, String)> {
    if !crate::ghostex_cli::rpc::is_gxserver_global_session_ref(reference) {
        return None;
    }
    let mut parts = reference.splitn(3, ':');
    let (server_id, project_id, session_id) = (parts.next()?, parts.next()?, parts.next()?);
    if crate::ghostex_cli::rpc::local_gxserver_server_id().as_deref() == Some(server_id) {
        return None;
    }
    Some((
        server_id.to_string(),
        project_id.to_string(),
        session_id.to_string(),
    ))
}

/// The session a ref names on the computer `flags` selects (local or connected remote).
fn resolve_on(reference: &str, flags: &Flags) -> CliResult<Value> {
    let rows = sessions::fetch_session_list(flags, false)?;
    let session = selector::resolve_one_listed_session(reference, &rows, flags)?;
    if !identity::is_agent(&session) {
        return Err(CliError::Other(format!(
            "{reference} is not an agent session."
        )));
    }
    Ok(session)
}

/// The session a ref names on this computer (`self` is the calling session).
fn resolve_local(reference: &str, flags: &Flags) -> CliResult<Value> {
    if reference == "self" {
        return identity::caller().map_err(|_| {
            CliError::Other(
                "--lead self works only inside a Ghostex session. From your own terminal, name the lead's session ref.".into(),
            )
        });
    }
    let local = local_flags(flags);
    let inv = identity::inventory_flags(&local, reference)?;
    if names_another_computer(&inv) {
        return Err(CliError::Other(
            "A lead must live on this computer; remote sessions can be linked as workers under a local lead.".into(),
        ));
    }
    resolve_on(reference, &inv)
}

/// The session `agents unlink` names on this computer: a live one first, else a closed one.
///
/// CDXC:LeadLinks 2026-12-03 WHY: GitHub #985: a closed session keeps its link (a lead's message
/// resumes it and its turn still reports), but `agents unlink <its ref>` looked only among the
/// live sessions and answered "No matching session found", so the link could not be ended.
fn resolve_linked_local(reference: &str, flags: &Flags) -> CliResult<Value> {
    if reference == "self" {
        return resolve_local(reference, flags);
    }
    let inv = identity::inventory_flags(&local_flags(flags), reference)?;
    selector::resolve_live_or_closed_session(reference, &inv)
}

/// A full ref of this computer's own session reads as `--server local`.
/// Whether `--computer`/`--server` point away from this computer: `--computer this`, `local` or
/// this computer's own server id name this one, as the CLI's routing reads them (computers.rs
/// `pick_computer`), so a link with them is a local link.
fn names_another_computer(flags: &Flags) -> bool {
    let computer_elsewhere = flags.text("computer").is_some_and(|wanted| {
        let wanted = wanted.trim();
        !matches!(wanted, "" | "true" | "this" | "local")
            && crate::ghostex_cli::rpc::local_gxserver_server_id().as_deref() != Some(wanted)
    });
    computer_elsewhere || flags.text("server").is_some_and(|server| server != "local")
}

fn local_flags(flags: &Flags) -> Flags {
    let mut flags = flags.clone();
    flags.0.remove("computer");
    flags.0.remove("server");
    flags
}

/// Links `linked` to `lead`. `owed`: the lead handed it a task with the link. `started_for_lead`:
/// `agents create --lead` just made it for the lead (a lean Codex worker, agents/codex_lean.rs).
/// `report_marker`: `--report-marker` (or "" for `--all-reports`); `None` leaves the link's as it is.
fn link_to(
    linked: &Value,
    lead: &Value,
    owed: bool,
    started_for_lead: bool,
    report_marker: Option<&str>,
    flags: &Flags,
) -> CliResult<Value> {
    let mut params = json!({
        "op": "link",
        "projectId": linked["projectId"], "sessionId": linked["sessionId"],
        "leadProjectId": lead["projectId"], "leadSessionId": lead["sessionId"],
        "owed": owed,
        "startedForLead": started_for_lead,
    });
    if let Some(marker) = report_marker {
        params["reportMarker"] = json!(marker);
    }
    let result = call_gxserver_rpc(
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
        &params,
        &local_flags(flags),
    )?;
    // A gxserver older than report markers ignores the param and forwards every turn.
    if report_marker.is_some_and(|marker| !marker.is_empty())
        && result.get("reportMarker").is_none()
    {
        return Err(CliError::Other("Linked, but this Ghostex is too old for --report-marker, so every finished turn is forwarded. Update Ghostex, then link again.".into()));
    }
    Ok(result)
}

/// `agents create --lead` / `ghostex lead start`, before anything is created: the lead `--lead`
/// names, once gxserver says a new session (local or remote) may be linked under it.
pub(super) fn lead_for_new_session(
    lead_ref: &str,
    remote: bool,
    flags: &Flags,
) -> CliResult<Value> {
    let lead = resolve_local(lead_ref, flags)?;
    let op = if remote { "checkRemote" } else { "check" };
    match call_gxserver_rpc(
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
        &json!({ "op": op, "leadProjectId": lead["projectId"], "leadSessionId": lead["sessionId"] }),
        &local_flags(flags),
    ) {
        Err(CliError::Rpc { message, .. }) if message.contains("Unknown lead link op") => Ok(lead),
        Err(error) => Err(error),
        Ok(_) => Ok(lead),
    }
}

/// Links a local session `agents create --lead` just made to `lead`.
pub(super) fn link_new_session(
    linked: &Value,
    lead: &Value,
    owed: bool,
    report_marker: Option<&str>,
    flags: &Flags,
) -> CliResult<Value> {
    link_to(linked, lead, owed, true, report_marker, flags)
}

/// Links a remote session (on another connected computer) to a local `lead`.
pub(super) fn link_new_remote_session(
    server_id: &str,
    project_id: &str,
    session_id: &str,
    title: &str,
    lead: &Value,
    owed: bool,
    report_marker: Option<&str>,
    flags: &Flags,
) -> CliResult<Value> {
    let mut params = json!({
        "op": "linkRemote",
        "serverId": server_id,
        "projectId": project_id,
        "sessionId": session_id,
        "title": title,
        "leadProjectId": lead["projectId"],
        "leadSessionId": lead["sessionId"],
        "owed": owed,
    });
    if let Some(marker) = report_marker {
        params["reportMarker"] = json!(marker);
    }
    let result = call_gxserver_rpc(
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
        &params,
        &local_flags(flags),
    )?;
    if report_marker.is_some_and(|marker| !marker.is_empty())
        && result.get("reportMarker").is_none()
    {
        return Err(CliError::Other("Linked, but this Ghostex is too old for --report-marker, so every finished turn is forwarded. Update Ghostex, then link again.".into()));
    }
    Ok(result)
}

pub(super) fn link(args: &Arguments) -> CliResult<Value> {
    let standing_role = args
        .role
        .as_deref()
        .map(super::role::validate_role)
        .transpose()?;
    let target_ref = &args.positional[0];
    let target_flags = identity::inventory_flags(&args.flags, target_ref)?;
    let is_remote = parse_remote_ref(target_ref).is_some() || names_another_computer(&target_flags);
    let lead = resolve_local(args.lead.as_deref().unwrap_or("self"), &args.flags)?;
    if is_remote {
        let linked = resolve_on(target_ref, &target_flags)?;
        let global_ref = text(&linked, "globalRef");
        let server_id = global_ref
            .split(':')
            .next()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| CliError::Other("Remote session lacks a server id.".into()))?;
        let result = link_new_remote_session(
            server_id,
            text(&linked, "projectId"),
            text(&linked, "sessionId"),
            text(&linked, "title"),
            &lead,
            false,
            args.report_marker.as_deref(),
            &args.flags,
        )?;
        let note = match result["reportMarker"].as_str() {
            Some(marker) => format!("Its final message reaches the lead after each turn the lead starts with a message (ghostex agents send), only when that message starts with {marker}."),
            None => "Its final message reaches the lead after each turn the lead starts with a message (ghostex agents send).".to_string(),
        };
        let mut answer = json!({
            "ok": true,
            "status": "linked",
            "remote": true,
            "session": identity::summary(&linked),
            "lead": result["leadGlobalRef"],
            "leadTitle": result["leadTitle"],
            "reportMarker": result["reportMarker"],
            "note": note,
        });
        if let Some(role) = standing_role.as_deref() {
            match super::role::set_session_role(&linked, role, &target_flags) {
                Ok(saved) => answer["role"] = saved["role"].clone(),
                Err(error) => {
                    answer["roleError"] = json!(format!(
                        "Linked {}, but setting its standing role failed: {}.",
                        global_ref,
                        error.to_string().trim_end_matches('.')
                    ));
                }
            }
        }
        return Ok(answer);
    }
    let linked = resolve_local(target_ref, &args.flags)?;
    let result = link_to(
        &linked,
        &lead,
        false,
        false,
        args.report_marker.as_deref(),
        &args.flags,
    )?;
    let note = match result["reportMarker"].as_str() {
        Some(marker) => format!("Its final message reaches the lead after each turn the lead starts with a message (ghostex agents send), only when that message starts with {marker}; questions, 8 quiet minutes and a close still reach the lead."),
        None => "Its final message reaches the lead after each turn the lead starts with a message (ghostex agents send).".to_string(),
    };
    let mut answer = json!({
        "ok": true,
        "status": "linked",
        "session": identity::summary(&linked),
        "lead": result["leadGlobalRef"],
        "leadTitle": result["leadTitle"],
        "reportMarker": result["reportMarker"],
        "note": note,
    });
    if let Some(role) = standing_role.as_deref() {
        match super::role::set_session_role(&linked, role, &local_flags(&args.flags)) {
            Ok(saved) => answer["role"] = saved["role"].clone(),
            Err(error) => {
                answer["roleError"] = json!(format!(
                    "Linked {}, but setting its standing role failed: {}.",
                    text(&linked, "globalRef"),
                    error.to_string().trim_end_matches('.')
                ));
            }
        }
    }
    Ok(answer)
}

pub(super) fn unlink(args: &Arguments) -> CliResult<Value> {
    let flags = local_flags(&args.flags);
    if args.all {
        let lead = resolve_local(args.lead.as_deref().unwrap_or("self"), &args.flags).map_err(|_| {
            CliError::Other("unlink --all ends the links to the calling session; from your own terminal, name the lead with --lead <session-ref>.".into())
        })?;
        let result = call_gxserver_rpc(
            crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
            &json!({ "op": "stopLeading", "leadProjectId": lead["projectId"], "leadSessionId": lead["sessionId"] }),
            &flags,
        )?;
        return Ok(json!({ "ok": true, "status": "unlinked", "count": result["unlinked"] }));
    }
    let target_ref = &args.positional[0];
    // Remote refs unlink locally even if the remote computer is offline.
    if let Some((server_id, project_id, session_id)) = parse_remote_ref(target_ref) {
        let result = call_gxserver_rpc(
            crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
            &json!({
                "op": "unlinkRemote",
                "serverId": server_id,
                "projectId": project_id,
                "sessionId": session_id,
            }),
            &flags,
        )?;
        return Ok(json!({
            "ok": true,
            "status": "unlinked",
            "remote": true,
            "globalRef": result["globalRef"],
            "lead": result["leadGlobalRef"],
        }));
    }
    if names_another_computer(&args.flags) {
        let inv = identity::inventory_flags(&args.flags, target_ref)?;
        let linked = resolve_on(target_ref, &inv)?;
        let global_ref = text(&linked, "globalRef");
        if let Some((server_id, project_id, session_id)) = parse_remote_ref(global_ref) {
            let result = call_gxserver_rpc(
                crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
                &json!({
                    "op": "unlinkRemote",
                    "serverId": server_id,
                    "projectId": project_id,
                    "sessionId": session_id,
                }),
                &flags,
            )?;
            return Ok(json!({
                "ok": true,
                "status": "unlinked",
                "remote": true,
                "session": identity::summary(&linked),
                "lead": result["leadGlobalRef"],
            }));
        }
    }
    let linked = resolve_linked_local(target_ref, &args.flags)?;
    let result = call_gxserver_rpc(
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
        &json!({ "op": "unlink", "projectId": linked["projectId"], "sessionId": linked["sessionId"] }),
        &flags,
    )?;
    Ok(json!({
        "ok": true,
        "status": "unlinked",
        "session": identity::summary(&linked),
        "lead": result["leadGlobalRef"],
    }))
}

pub(super) fn links(args: &Arguments) -> CliResult<Value> {
    let mut params = json!({ "op": "list" });
    if !args.all {
        if let Ok(caller) = identity::caller() {
            params["leadProjectId"] = caller["projectId"].clone();
            params["leadSessionId"] = caller["sessionId"].clone();
        }
    }
    let result = call_gxserver_rpc(
        crate::agents::lead_links::LEAD_LINKS_ENDPOINT,
        &params,
        &local_flags(&args.flags),
    )?;
    let mut answer = json!({ "ok": true, "links": result["links"] });
    if result["reportsTo"]
        .as_array()
        .is_some_and(|chain| !chain.is_empty())
    {
        answer["reportsTo"] = result["reportsTo"].clone();
    }
    Ok(answer)
}

fn one_line(value: &str) -> String {
    value.replace(['\n', '\r', '\t'], " ")
}

/// A chain of leads, top first, as "Main lead > Sub-lead" (`leadChain` rows).
fn chain_text(chain: &[Value]) -> Option<String> {
    let titles = chain.iter().map(entry_title).collect::<Vec<_>>();
    (!titles.is_empty()).then(|| titles.join(" > "))
}

fn entry_title(entry: &Value) -> String {
    match text(entry, "title") {
        "" => text(entry, "globalRef").to_string(),
        title => one_line(title),
    }
}

/// "S (under M)" for a chain of leads, top first: the direct lead, and the one above it.
fn reports_to_text(chain: &[Value]) -> Option<String> {
    let (direct, above) = chain.split_last()?;
    Some(match chain_text(above) {
        Some(above) => format!("{} (under {above})", entry_title(direct)),
        None => entry_title(direct),
    })
}

pub(super) fn print_links(result: &Value, all: bool) {
    // CDXC:LeadLinks 2026-11-21 WHY: with two levels (#701) a lead's list holds its sub-leads'
    // sessions too. Each row is printed under its own lead, and a lead that is not a row of the
    // list (the top lead, or the sub-lead whose list it is) gets a row of its own above its
    // sessions (Opus review of #701, finding 4); the last column names the whole chain. A gxserver
    // older than two levels sends no chain, and the direct lead stands in.
    let reports_to = result["reportsTo"].as_array().cloned().unwrap_or_default();
    if let Some(lead) = reports_to_text(&reports_to) {
        println!("You report to: {lead}");
    }
    let rows = result["links"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        println!(
            "{}",
            if all {
                "No sessions are linked to a lead."
            } else {
                "No sessions are linked to you."
            }
        );
        return;
    }
    println!("REFERENCE\tTITLE\tLEADS (TOP FIRST)\tREPORT OWED\tREPORT MARKER");
    let mut printed: Vec<(String, usize)> = Vec::new();
    for row in rows {
        let chain = row["leadChain"].as_array().cloned().unwrap_or_default();
        let lead_ref = text(&row, "leadGlobalRef").to_string();
        let lead_indent = match printed.iter().find(|(reference, _)| *reference == lead_ref) {
            Some((_, indent)) => *indent,
            None => {
                let above = chain
                    .split_last()
                    .map(|(_, above)| above)
                    .unwrap_or_default();
                println!(
                    "{lead_ref}\t{} (lead)\t{}\t-\t-",
                    one_line(text(&row, "leadTitle")),
                    chain_text(above).unwrap_or_else(|| "-".to_string()),
                );
                printed.push((lead_ref.clone(), 0));
                0
            }
        };
        let indent = lead_indent + 1;
        printed.push((text(&row, "globalRef").to_string(), indent));
        let suffix = if row["isLead"] == json!(true) {
            " (sub-lead)".to_string()
        } else if row["remote"] == json!(true) {
            let computer = text(&row, "computer");
            if computer.is_empty() {
                " (remote)".to_string()
            } else {
                format!(" (on {computer})")
            }
        } else {
            String::new()
        };
        println!(
            "{}\t{}{}{}\t{}\t{}\t{}",
            text(&row, "globalRef"),
            "  ".repeat(indent),
            one_line(text(&row, "title")),
            suffix,
            chain_text(&chain).unwrap_or_else(|| one_line(text(&row, "leadTitle"))),
            if row["reportOwed"] == json!(true) {
                "yes"
            } else {
                "no"
            },
            row["reportMarker"].as_str().unwrap_or("-"),
        );
    }
}
