//! The permission rules a Native Antigravity chat follows: the `permissions.allow`, `deny` and `ask`
//! lists the user saved for their own `agy`, copied into the settings folder Ghostex's agy reads.
//!
//! CDXC:NativeApprovals 2026-12-24 WHY:
//! GitHub #2147 (the rest of #1835): `agy acp` runs with `--cli_dir_name ghostex-acp` so agy never runs a chat on the user's `toolPermission: always-proceed` behind Ghostex's back (Ghostex reads that one itself, acp/cli_default.rs), and that flag moves the whole settings file. Their saved rules went with it, so a command they had allowed kept asking and one they had denied was not denied. Only the three rule lists are copied, each rule exactly as written, and agy alone decides what a rule covers (compound commands, pipes, redirects and environment prefixes included); Ghostex never matches a command against one. `agy acp` has no flag that takes rules, and linking the file would bring `toolPermission` with it.
//! The folder's file also holds rules that are not copies (added there by hand, by agy, or by `ensure_antigravity_acp_cli_sandbox_read_allow`), so [`COPIED_FILE`] beside it names the copied ones: a rule the user takes out of their own settings leaves with the next start, and the others stay.
//! A read-only chat has a folder of its own that gets the `deny` and `ask` lists alone: nothing is allowed ahead of time there.
//! The private profile gets none: it leaves the user's settings out by design (acp/antigravity_profile.rs).

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// The value of `--cli_dir_name` in the argv (acp/spec.rs), and what a read-only chat gets instead.
const CLI_DIR: &str = "ghostex-acp";
const READ_ONLY_CLI_DIR: &str = "ghostex-acp-read-only";
const SETTINGS_FILE: &str = "settings.json";
/// The rules in the folder's settings that are copies of the user's.
const COPIED_FILE: &str = "ghostex-copied-rules.json";
/// Held while the folder's files change: several chats can start at once.
const LOCK_FILE: &str = "ghostex-rules.lock";
const LISTS: [&str; 3] = ["allow", "deny", "ask"];

/// Readies the settings folder of a Native Antigravity chat about to start and points `argv` at it.
/// A folder that cannot be readied leaves agy asking, as it does without rules.
pub(crate) fn prepare(home: &Path, read_only: bool, argv: &mut [String]) {
    let cli_dir = if read_only {
        READ_ONLY_CLI_DIR
    } else {
        CLI_DIR
    };
    if let Some(at) = argv.iter().position(|arg| arg == "--cli_dir_name") {
        if let Some(value) = argv.get_mut(at + 1) {
            *value = cli_dir.to_string();
        }
    }
    let app_data = home.join(".gemini").join("antigravity-cli");
    if ready_folder(&app_data, cli_dir, read_only).is_err() {
        // The host's output is the chat's Terminal view.
        eprintln!(
            "Saved Antigravity rules not applied. Ghostex could not copy them. Check {}, then start the chat again.",
            app_data.join(SETTINGS_FILE).display()
        );
    }
}

fn ready_folder(app_data: &Path, cli_dir: &str, read_only: bool) -> io::Result<()> {
    let folder = app_data.join(cli_dir);
    let settings = folder.join(SETTINGS_FILE);
    // Linked to their own settings by the user: agy reads those directly.
    if fs::symlink_metadata(&settings).is_ok_and(|meta| meta.is_symlink()) {
        return Ok(());
    }
    fs::create_dir_all(&folder)?;
    let lock = File::create(folder.join(LOCK_FILE))?;
    lock.lock()?;
    crate::ghostex_tools::ensure_antigravity_acp_cli_sandbox_read_allow(&settings);
    copy_rules(&app_data.join(SETTINGS_FILE), &folder, read_only)
}

/// A JSON object from `path`: `None` when there is no file, an error when it is not one.
fn read_object(path: &Path) -> io::Result<Option<Map<String, Value>>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    match serde_json::from_str(text.trim_start_matches('\u{feff}'))? {
        Value::Object(object) => Ok(Some(object)),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} is not a JSON object", path.display()),
        )),
    }
}

/// Written beside the file and renamed over it, so agy never reads half of one.
fn write_object(path: &Path, object: &Map<String, Value>) -> io::Result<()> {
    let temporary = path.with_extension(format!("tmp.{}", std::process::id()));
    fs::write(
        &temporary,
        format!("{}\n", serde_json::to_string_pretty(object)?),
    )?;
    fs::rename(&temporary, path)
}

fn rules(object: Option<&Value>, list: &str) -> Vec<String> {
    object
        .and_then(|object| object.get(list))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn copy_rules(own_settings: &Path, folder: &Path, read_only: bool) -> io::Result<()> {
    let settings_path = folder.join(SETTINGS_FILE);
    let copied_path = folder.join(COPIED_FILE);
    let mut settings = read_object(&settings_path)?.unwrap_or_default();
    let copied = read_object(&copied_path)?
        .map(Value::Object)
        .unwrap_or_default();
    let own = read_object(own_settings);
    let own_permissions = match &own {
        Ok(own) => own.as_ref().and_then(|own| own.get("permissions")),
        Err(_) => None,
    };

    let mut permissions = match settings.get("permissions") {
        None => Map::new(),
        Some(Value::Object(permissions)) => permissions.clone(),
        // Not a shape agy takes rules from: whoever wrote it keeps it.
        Some(_) => return Ok(()),
    };
    let mut now_copied = Map::new();
    let mut ever_copied = Map::new();
    let mut changed = false;
    for list in LISTS {
        let before = match permissions.get(list) {
            None => Vec::new(),
            Some(Value::Array(rules)) => rules.clone(),
            Some(_) => continue,
        };
        let was_copied = rules(Some(&copied), list);
        let wanted = match (&own, list) {
            (_, "allow") if read_only => Vec::new(),
            // Settings that cannot be read allow nothing, and take back no refusal.
            (Err(_), "allow") => Vec::new(),
            (Err(_), _) => was_copied.clone(),
            (Ok(_), _) => rules(own_permissions, list),
        };
        let mut after: Vec<Value> = before
            .iter()
            .filter(|rule| {
                rule.as_str().is_none_or(|rule| {
                    !was_copied.iter().any(|copied| copied == rule)
                        || wanted.iter().any(|wanted| wanted == rule)
                })
            })
            .cloned()
            .collect();
        let mut copies = Vec::new();
        for rule in wanted {
            let present = after.iter().any(|kept| kept.as_str() == Some(&rule));
            if !present {
                after.push(Value::String(rule.clone()));
            }
            if (!present || was_copied.contains(&rule)) && !copies.contains(&rule) {
                copies.push(rule);
            }
        }
        let mut either = was_copied;
        either.extend(copies.iter().cloned());
        ever_copied.insert(list.to_string(), json!(either));
        now_copied.insert(list.to_string(), json!(copies));
        if after != before {
            changed = true;
            permissions.insert(list.to_string(), Value::Array(after));
        }
    }
    if changed {
        // Named as copies before they are in the settings, and until they are out of them, so a
        // start cut short never leaves a copy that passes for the user's own rule.
        write_object(&copied_path, &ever_copied)?;
        settings.insert("permissions".to_string(), Value::Object(permissions));
        write_object(&settings_path, &settings)?;
        write_object(&copied_path, &now_copied)?;
    }
    own.map(|_| ())
}
