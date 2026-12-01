//! `ghostex settings export <file>` and `ghostex settings import <file>`: the Settings > Sync
//! export and import for agents and computers without the window. The rules (what the file
//! carries, what an import changes or skips) are gx-core's `settings_transfer`
//! (CDXC:SettingsSync 2026-11-14 there); an import saves through the same `updateSettingsPatch`
//! path as `ghostex settings set`, so it applies live, or is saved by gxserver on a computer
//! without the desktop app.
//!
//! CDXC:SettingsSync 2026-11-30 SEE-ALSO: the six read-out settings travel in the file (the user's W58 Q286, at `USER_ONLY_CARRIED` in packages/gx-core/src/settings_transfer.rs) and are the user's alone to change, so an import never sends them with `updateSettingsPatch`, which refuses them for every caller. It sends them to `/api/setVoiceAgentSettings`, whose gate (`voice_read_out_refused` in server/security_gates.rs) takes them from your own devices only, and inside a Ghostex session it leaves them out and says where to import them.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use ghostex_gx_core::settings_transfer::{
    describe_transfer_value, export_file_name, export_settings_document, plan_settings_import,
    ExportSource, ImportChange, ImportPlan,
};
use serde_json::{json, Map, Value};

use crate::ghostex_cli::actions::send_gxserver_cli_action;
use crate::ghostex_cli::args::{parse_args, Flags};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

use super::settings::{read_settings_file, values_equal, SETTINGS_UPDATE_SOURCE};

const IMPORT_CONFIRM_TIMEOUT: Duration = Duration::from_secs(5);
const IMPORT_POLL_INTERVAL: Duration = Duration::from_millis(100);

fn file_argument(rest: &[String], verb: &str) -> CliResult<PathBuf> {
    rest.first()
        .map(|path| path.trim())
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            CliError::Other(format!(
                "ghostex settings {verb} needs a file, like `ghostex settings {verb} {}`.",
                export_file_name("my-computer", "2026-11-14")
            ))
        })
}

pub(super) fn export_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let path = file_argument(&parsed.rest, "export")?;
    let settings = read_settings_file()?;
    let computer = crate::connected_computers::this_computer_name();
    let exported_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let document = export_settings_document(
        &settings,
        &ExportSource {
            ghostex_version: crate::constants::GXSERVER_VERSION,
            computer_name: &computer,
            exported_at: &exported_at,
        },
    );
    let count = document["settings"].as_object().map_or(0, Map::len);
    let text = serde_json::to_string_pretty(&document)
        .map_err(|error| CliError::Other(format!("Could not write the settings: {error}")))?;
    std::fs::write(&path, format!("{text}\n"))
        .map_err(|error| CliError::Other(format!("Could not save {}: {error}", path.display())))?;
    if parsed.flags.truthy("json") {
        print_json(&json!({ "ok": true, "path": path, "settings": count }));
    } else {
        println!(
            "Saved {} to {}. Secrets, sign-ins and settings that belong to this computer are left out.",
            ghostex_gx_protocol::plural(count, "setting", "settings"),
            path.display()
        );
    }
    Ok(())
}

pub(super) fn import_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    let path = file_argument(&parsed.rest, "import")?;
    let text = std::fs::read_to_string(&path)
        .map_err(|error| CliError::Other(format!("Could not read {}: {error}", path.display())))?;
    let settings = read_settings_file()?;
    let mut plan = plan_settings_import(&text, &settings)
        .map_err(|error| CliError::Other(error.message().to_string()))?;
    // What the voice agent reads out is the user's to import: a CLI that speaks as a session
    // leaves it out (gxserver would refuse it anyway).
    if runs_in_a_session() {
        plan.leave_user_only_to_the_user();
    }
    let read_out = plan.user_only_patch();
    let mut patch = plan.patch();
    patch.retain(|key, _| !read_out.contains_key(key));
    // The API's own rule once more, so the import can never send what `settings set` refuses.
    let refused = crate::settings_agent_writable::refused_keys(&patch);
    if !refused.is_empty() {
        plan.changes.retain(|change| !refused.contains(&change.key));
        patch.retain(|key, _| !refused.contains(key));
        plan.left_out.extend(refused);
    }
    let dry_run = parsed.flags.truthy("dryRun");
    let mut stopped = None;
    if !dry_run {
        let (saved, failure) = send_import(&patch, &read_out, &mut plan, &parsed.flags);
        if !saved.is_empty() {
            let shown = wait_until_saved(&saved);
            // A stopped import reports from the settings file below, whatever this wait saw.
            if failure.is_none() {
                shown?;
            }
        }
        if let Some(failure) = failure {
            // The settings file says what was saved: a call the app answered late may still have
            // been saved, and one gxserver took may not show yet.
            let now = read_settings_file()?;
            let (kept, not_changed) =
                std::mem::take(&mut plan.changes)
                    .into_iter()
                    .partition(|change| {
                        now.get(&change.key)
                            .is_some_and(|value| values_equal(value, &change.to))
                    });
            plan.changes = kept;
            stopped = Some(Stopped {
                why: failure.why,
                may_still_change: failure.late,
                not_changed,
            });
        }
    }
    report(
        &plan,
        stopped.as_ref(),
        dry_run,
        parsed.flags.truthy("json"),
    );
    if stopped.is_some() {
        crate::ghostex_cli::set_exit_code(1);
    }
    Ok(())
}

/// An import gxserver stopped part of the way: why, and the changes the settings file does not
/// show.
struct Stopped {
    why: String,
    /// The app took a save and had not answered in time, so it may still make it.
    may_still_change: bool,
    not_changed: Vec<ImportChange>,
}

/// Why a call of the import failed, in plain words.
struct Failure {
    why: String,
    /// The desktop app had the save and did not answer in time (or went away before answering).
    late: bool,
}

impl Failure {
    /// CDXC:SettingsSync 2026-11-30 SEE-ALSO: gxserver answers `dependencyUnavailable` both when no app is open, with `NO_RENDERER_MESSAGE` (server/src/events.rs, already plain words), and when the app had the save and did not answer; the second kind keeps wording the phone matches, so it is put in plain words here, as `ghostex session-groups` does (session_groups.rs `explain_no_answer`).
    fn of(error: &CliError) -> Self {
        let unanswered = match error {
            CliError::Timeout { .. } => true,
            CliError::Rpc { response, .. } => {
                ["error", "code"].iter().any(|field| {
                    response.get(*field).and_then(Value::as_str) == Some("dependencyUnavailable")
                }) && response.get("message").and_then(Value::as_str)
                    != Some(crate::events::NO_RENDERER_MESSAGE)
            }
            _ => false,
        };
        if unanswered {
            Self {
                why: "The Ghostex app did not answer in time.".to_string(),
                late: true,
            }
        } else {
            Self {
                why: error.to_string(),
                late: false,
            }
        }
    }
}

/// Sends the import: the patch in pieces the settings route takes, then the read-out settings to
/// the voice settings route. Answers what gxserver took and, when one call failed, why; nothing
/// after the failed call is sent.
///
/// CDXC:SettingsSync 2026-11-30 WHY: the file is saved with several calls, and one of them can fail after others were saved (the desktop app closed on a computer that has it, gxserver going away). The command used to end with that call's error alone, so nobody could tell that part of the file had been imported. It now reports both parts and ends with exit code 1.
fn send_import(
    patch: &Map<String, Value>,
    read_out: &Map<String, Value>,
    plan: &mut ImportPlan,
    flags: &Flags,
) -> (Map<String, Value>, Option<Failure>) {
    let mut saved = Map::new();
    let entries: Vec<(&String, &Value)> = patch.iter().collect();
    for chunk in entries.chunks(ghostex_gx_core::SETTINGS_PATCH_MAX_KEYS) {
        let piece: Map<String, Value> = chunk
            .iter()
            .map(|(key, value)| ((*key).clone(), (*value).clone()))
            .collect();
        if let Err(error) = send_gxserver_cli_action(
            "updateSettingsPatch",
            &json!({ "patch": piece, "source": SETTINGS_UPDATE_SOURCE }),
            flags,
        ) {
            return (saved, Some(Failure::of(&error)));
        }
        saved.extend(piece);
    }
    if !read_out.is_empty() {
        match send_read_out(read_out, flags) {
            Ok(()) => saved.extend(read_out.clone()),
            // gxserver took this call for an agent's: the rest is imported, these are left.
            Err(error) if is_forbidden(&error) => plan.leave_user_only_to_the_user(),
            Err(error) => return (saved, Some(Failure::of(&error))),
        }
    }
    (saved, None)
}

/// Whether this CLI speaks as a Ghostex session: it holds the session's token, or the variables
/// Ghostex sets in every session (the ones the CLI names its session with, rpc.rs).
fn runs_in_a_session() -> bool {
    std::env::var("GHOSTEX_SESSION_TOKEN").is_ok_and(|token| !token.trim().is_empty())
        || crate::ghostex_cli::rpc::caller_session_from_env().is_some()
}

fn is_forbidden(error: &CliError) -> bool {
    matches!(error, CliError::Rpc { response, .. }
    if ["error", "code"].iter().any(|field| {
        response.get(*field).and_then(Value::as_str) == Some("forbidden")
    }))
}

/// Sends the read-out settings to the voice settings route, keyed by its fields.
fn send_read_out(read_out: &Map<String, Value>, flags: &Flags) -> CliResult<()> {
    call_gxserver_rpc(
        "/api/setVoiceAgentSettings",
        &json!({ "readOut": crate::voice_agent::read_out_request_fields(read_out) }),
        flags,
    )
    .map(|_| ())
}

/// Waits until the settings file shows every value of `patch`.
fn wait_until_saved(patch: &Map<String, Value>) -> CliResult<()> {
    let started = Instant::now();
    loop {
        let saved = read_settings_file()?;
        let missing = patch
            .iter()
            .filter(|(key, value)| {
                !saved
                    .get(key.as_str())
                    .is_some_and(|saved| values_equal(saved, value))
            })
            .count();
        if missing == 0 {
            return Ok(());
        }
        if started.elapsed() >= IMPORT_CONFIRM_TIMEOUT {
            return Err(CliError::Other(format!(
                "Ghostex accepted the import, but {missing} of {} did not show the new value within {}. Check Settings.",
                ghostex_gx_protocol::plural(patch.len(), "setting", "settings"),
                ghostex_gx_protocol::plural(IMPORT_CONFIRM_TIMEOUT.as_secs(), "second", "seconds")
            )));
        }
        std::thread::sleep(IMPORT_POLL_INTERVAL);
    }
}

fn change_json(change: &ImportChange) -> Value {
    json!({ "key": change.key, "title": change.title, "from": change.from, "to": change.to })
}

/// Prints what the import changed (or would), what it skipped and, for an import gxserver stopped
/// part of the way, what was not changed and why.
fn report(plan: &ImportPlan, stopped: Option<&Stopped>, dry_run: bool, as_json: bool) {
    if as_json {
        let changes: Vec<Value> = plan.changes.iter().map(change_json).collect();
        let mut document = json!({
            "ok": stopped.is_none(),
            "applied": !dry_run && !plan.changes.is_empty(),
            "changes": changes,
            "unchanged": plan.unchanged,
            "skipped": {
                "unknown": plan.unknown,
                "wrongType": plan.wrong_type,
                "leftOut": plan.left_out,
                "otherSystem": plan.other_system,
                "onlyYou": plan.only_you,
            },
            "from": {
                "computer": plan.from_computer,
                "ghostexVersion": plan.from_version,
                "platform": plan.from_platform,
            },
        });
        if let Some(stopped) = stopped {
            document["error"] = json!(stopped.why);
            document["mayStillChange"] = json!(stopped.may_still_change);
            document["notChanged"] =
                Value::Array(stopped.not_changed.iter().map(change_json).collect());
        }
        print_json(&document);
        return;
    }
    let count = plan.changes.len();
    if let Some(stopped) = stopped {
        println!("The import stopped before it finished. {}", stopped.why);
    }
    let headline = match (count, dry_run, stopped.is_some()) {
        (0, _, true) => "No settings were changed.".to_string(),
        (0, _, false) => "Nothing to change: this computer already has these settings.".to_string(),
        (1, true, _) => "Importing would change 1 setting:".to_string(),
        (_, true, _) => format!("Importing would change {count} settings:"),
        (1, false, _) => "Changed 1 setting:".to_string(),
        (_, false, _) => format!("Changed {count} settings:"),
    };
    println!("{headline}");
    for change in &plan.changes {
        println!(
            "  {} ({}): {} -> {}",
            change.title,
            change.key,
            describe_transfer_value(&change.key, change.from.as_ref()),
            describe_transfer_value(&change.key, Some(&change.to))
        );
    }
    if let Some(stopped) = stopped {
        println!(
            "{} ({}):",
            if stopped.may_still_change {
                "Not changed so far"
            } else {
                "Not changed"
            },
            ghostex_gx_protocol::plural(stopped.not_changed.len(), "setting", "settings")
        );
        for change in &stopped.not_changed {
            println!(
                "  {} ({}): still {}, the file has {}",
                change.title,
                change.key,
                describe_transfer_value(&change.key, change.from.as_ref()),
                describe_transfer_value(&change.key, Some(&change.to))
            );
        }
        if stopped.may_still_change {
            println!("The app may still make these changes. Check with --dry-run, then import the file again if it still lists them.");
        } else if !plan.changes.is_empty() {
            // With nothing changed there is no rest, and the reason already says what to do.
            println!("Import the file again to change the rest.");
        }
    }
    for note in plan.skipped_notes() {
        println!("{note}");
    }
}
