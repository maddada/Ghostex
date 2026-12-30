use std::{
    path::PathBuf,
    sync::OnceLock,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::ghostex_cli::actions::send_gxserver_cli_action;
use crate::ghostex_cli::args::{parse_args, Flags};
use crate::ghostex_cli::output::{normalize_js_numbers, print_json};
use crate::ghostex_cli::rpc::{self, CliError, CliResult};
use crate::ghostex_cli::usage;
use ghostex_settings_catalog::new_chats_open_in;

/// The agent-facing settings catalog, rendered from the Settings catalog crate
/// (`packages/settings-catalog`), the same text `cargo xtask help-generate` writes to
/// server/src/ghostex_cli/guide/settings-catalog.json. Built in, so the installed CLI
/// validates against the catalog of its own build.
pub(super) fn settings_catalog_json() -> &'static str {
    static JSON: OnceLock<String> = OnceLock::new();
    JSON.get_or_init(ghostex_settings_catalog::help::catalog_json)
}

const SETTINGS_FILE_NAME: &str = "native-sidebar-settings.json";
const SETTINGS_WRITE_CONFIRM_TIMEOUT: Duration = Duration::from_secs(3);
const SETTINGS_WRITE_POLL_INTERVAL: Duration = Duration::from_millis(100);
pub(super) const SETTINGS_UPDATE_SOURCE: &str = "cli:settings";

#[derive(Clone, Debug, Deserialize)]
pub struct CatalogOption {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogEntry {
    pub key: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    pub tab: String,
    pub tab_title: String,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub group_title: Option<String>,
    pub section: String,
    pub section_title: String,
    #[serde(rename = "type")]
    pub value_type: String,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(default)]
    pub options: Option<Vec<CatalogOption>>,
    #[serde(default)]
    pub min: Option<f64>,
    #[serde(default)]
    pub max: Option<f64>,
    #[serde(default)]
    pub step: Option<f64>,
    /// Folded into its page's Advanced section, which always shows.
    #[serde(default)]
    pub advanced: Option<bool>,
    /// In its page's Power User Flags section
    /// (packages/settings-catalog power_user_flags.rs).
    #[serde(default)]
    pub power_user_flag: Option<bool>,
    pub agent_writable: bool,
}

#[derive(Debug, Deserialize)]
pub(crate) struct SettingsCatalog {
    pub(crate) settings: Vec<CatalogEntry>,
}

pub(crate) fn catalog() -> CliResult<&'static SettingsCatalog> {
    static CATALOG: OnceLock<Result<SettingsCatalog, String>> = OnceLock::new();
    CATALOG
        .get_or_init(|| {
            serde_json::from_str::<SettingsCatalog>(settings_catalog_json())
                .map(|mut catalog| {
                    // Option B: every setting the API writes, the CLI writes too, whatever the
                    // bundled Help still says (CDXC:Security 2026-11-10 in settings-catalog help).
                    for entry in &mut catalog.settings {
                        entry.agent_writable = ghostex_settings_catalog::help::api_may_write(
                            &entry.key,
                            entry.agent_writable,
                        );
                    }
                    catalog
                })
                .map_err(|error| format!("Bundled settings catalog is invalid: {error}"))
        })
        .as_ref()
        .map_err(|message| CliError::Other(message.clone()))
}

pub fn find_entry(key: &str) -> CliResult<&'static CatalogEntry> {
    let catalog = catalog()?;
    let trimmed = key.trim();
    if let Some(entry) = catalog.settings.iter().find(|entry| entry.key == trimmed) {
        return Ok(entry);
    }
    let suggestions = super::look_alikes::look_alikes(
        trimmed,
        catalog
            .settings
            .iter()
            .map(|entry| (entry.key.as_str(), entry.title.as_str())),
    );
    let hint = if suggestions.is_empty() {
        "Run `ghostex settings list` to see every key.".to_string()
    } else {
        format!("Did you mean: {}", suggestions.join(", "))
    };
    Err(CliError::Other(format!(
        "Unknown setting \"{trimmed}\". {hint}"
    )))
}

fn settings_file_path() -> PathBuf {
    rpc::ghostex_config_home().join(SETTINGS_FILE_NAME)
}

pub fn read_settings_file() -> CliResult<Map<String, Value>> {
    let path = settings_file_path();
    let read = ghostex_paths::settings_file::read(&path).map_err(|error| {
        CliError::Other(format!(
            "Could not read {}: {error}",
            path.to_string_lossy()
        ))
    })?;
    if !read.problems.is_empty() {
        for problem in &read.problems {
            eprintln!("Ghostex settings: {problem}");
        }
        crate::shared_settings_file::log_problems(
            &crate::paths::get_gxserver_paths(None),
            &read.problems,
        );
    }
    let mut object = read.object.unwrap_or_default();
    // The experimental switches in place of Enable Experimental Features (CDXC:Extensions
    // 2026-11-09 in the settings catalog), as the app and gxserver read them.
    ghostex_settings_catalog::migrate_experimental_features_switch(&mut object);
    ghostex_settings_catalog::migrate_retired_chat_looks(&mut object);
    // Marked handovers is Off, Coordinators only or Every session (CDXC:MarkedHandovers 2026-11-13).
    ghostex_settings_catalog::migrate_marked_handovers(&mut object);
    // Named from Agent approvals when it has no level yet (CDXC:Permissions 2026-12-06).
    ghostex_settings_catalog::permission_level::migrate_permission_level(&mut object);
    // Whoever is on a removed named preset moves to Default (CDXC:Theming 2026-11-28).
    ghostex_settings_catalog::migrate_removed_theme_presets(&mut object);
    // What gxserver holds while the app's file doesn't say it yet (held_settings.rs: the sign-ins
    // choice, the outside-chats switch, Broadcast mode and its marker), as gxserver reads them, so
    // a write held with the app closed confirms and `ghostex broadcast status` tells the truth.
    let paths = crate::paths::get_gxserver_paths(None);
    if let Ok(Some(Value::Object(held))) =
        crate::held_settings::with_held(&paths, Some(Value::Object(object.clone())))
    {
        object = held;
    }
    Ok(object)
}

/// The catalog default of `entry` on this computer: a platform default (Enable transparency is
/// Never on Windows) wins over the shared one the catalog JSON carries.
pub(crate) fn effective_default(entry: &CatalogEntry) -> Option<Value> {
    ghostex_settings_catalog::availability::platform_default(
        ghostex_settings_catalog::Platform::current(),
        &entry.key,
    )
    .map(|value| ghostex_settings_catalog::ToJson::to_json(value).to_value())
    .or_else(|| entry.default.clone())
}

/// Whether Settings leaves the row out on this computer for the saved values (Blur on Windows
/// while the glass shows the desktop, Menu blur off macOS), or the page is one a built-in extension
/// this platform does not have owns (Cloud Boxes on Windows).
pub(crate) fn hidden_here(entry: &CatalogEntry, file: &Map<String, Value>) -> bool {
    !ghostex_settings_catalog::built_in_extensions::page_available_on(
        &entry.tab,
        ghostex_settings_catalog::Platform::current(),
    ) || ghostex_settings_catalog::availability::row_hidden(
        ghostex_settings_catalog::Platform::current(),
        &entry.key,
        |key| file.get(key).and_then(Value::as_str).map(str::to_string),
    )
}

fn current_value(entry: &CatalogEntry, file: &Map<String, Value>) -> (Value, &'static str) {
    match file.get(&entry.key) {
        Some(value) if !value.is_null() => {
            (new_chats_open_in::named(&entry.key, value.clone()), "file")
        }
        _ => (effective_default(entry).unwrap_or(Value::Null), "default"),
    }
}

pub(crate) fn format_value(value: &Value) -> String {
    let mut normalized = value.clone();
    normalize_js_numbers(&mut normalized);
    match &normalized {
        Value::String(text) if text.is_empty() => "(empty)".to_string(),
        Value::String(text) => text.clone(),
        Value::Null => "(unset)".to_string(),
        other => other.to_string(),
    }
}

pub(crate) fn option_values(entry: &CatalogEntry) -> Vec<&str> {
    entry
        .options
        .as_ref()
        .map(|options| options.iter().map(|option| option.value.as_str()).collect())
        .unwrap_or_default()
}

pub(crate) fn type_summary(entry: &CatalogEntry) -> String {
    match entry.value_type.as_str() {
        "boolean" => "boolean".to_string(),
        "enum" => format!("one of {}", option_values(entry).join("|")),
        "number" => {
            let values = option_values(entry);
            if !values.is_empty() {
                format!("number, one of {}", values.join("|"))
            } else if let (Some(min), Some(max)) = (entry.min, entry.max) {
                let step = entry
                    .step
                    .map(|step| format!(" step {}", format_number(step)))
                    .unwrap_or_default();
                format!(
                    "number {} to {}{step}",
                    format_number(min),
                    format_number(max)
                )
            } else {
                "number".to_string()
            }
        }
        "string" => "text".to_string(),
        "json" => "structured (Settings only)".to_string(),
        _ => "Settings UI only".to_string(),
    }
}

pub(crate) fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}

fn entry_json(entry: &CatalogEntry, file: &Map<String, Value>) -> Value {
    let (current, source) = current_value(entry, file);
    let mut object = Map::new();
    object.insert("key".into(), json!(entry.key));
    object.insert("title".into(), json!(entry.title));
    object.insert("subtitle".into(), json!(entry.subtitle));
    object.insert("tab".into(), json!(entry.tab));
    object.insert("tabTitle".into(), json!(entry.tab_title));
    if let Some(group) = &entry.group {
        object.insert("group".into(), json!(group));
    }
    if let Some(group_title) = &entry.group_title {
        object.insert("groupTitle".into(), json!(group_title));
    }
    object.insert("section".into(), json!(entry.section));
    object.insert("sectionTitle".into(), json!(entry.section_title));
    object.insert("type".into(), json!(entry.value_type));
    if let Some(default) = effective_default(entry) {
        object.insert("default".into(), default);
    }
    if let Some(options) = &entry.options {
        object.insert(
            "options".into(),
            Value::Array(
                options
                    .iter()
                    .map(|option| json!({ "label": option.label, "value": option.value }))
                    .collect(),
            ),
        );
    }
    if let Some(min) = entry.min {
        object.insert("min".into(), json!(min));
    }
    if let Some(max) = entry.max {
        object.insert("max".into(), json!(max));
    }
    if let Some(step) = entry.step {
        object.insert("step".into(), json!(step));
    }
    if entry.advanced == Some(true) {
        object.insert("advanced".into(), json!(true));
    }
    if entry.power_user_flag == Some(true) {
        object.insert("powerUserFlag".into(), json!(true));
    }
    object.insert("agentWritable".into(), json!(entry.agent_writable));
    if let Some(command) = dedicated_command_hint(entry) {
        object.insert("dedicatedCommand".into(), json!(command));
    }
    object.insert("current".into(), current);
    object.insert("currentSource".into(), json!(source));
    Value::Object(object)
}

/// Dedicated CLI verb for a setting when one exists (for features, themes, hotkeys, agents,
/// Spaces, or Broadcast mode). Shown in `ghostex settings get` and error messages so agents
/// know the exact command to run instead of guessing.
fn dedicated_command_hint(entry: &CatalogEntry) -> Option<String> {
    use ghostex_settings_catalog::built_in_extensions;
    match entry.key.as_str() {
        "hotkeys" => {
            return Some(
                "ghostex settings hotkeys list | set <id> <keys> | reset <id>|--all".to_string(),
            );
        }
        key if key == ghostex_settings_catalog::TERMINAL_HOTKEYS_SETTING_KEY => {
            return Some(
                "ghostex settings hotkeys list --terminal | set <id> <keys> --terminal | reset <id> --terminal".to_string(),
            );
        }
        "themeRoles"
        | "savedThemes"
        | "customSidebarTitlebarForegroundColor"
        | "customSidebarTitlebarBackgroundColor" => {
            return Some(
                "ghostex theme read | set <key>=<value> | apply <theme> | save <name>".to_string(),
            );
        }
        "agentDefaultModels" | "agentDefaultEfforts" => {
            return Some(
                "ghostex agents default <agent> [--model <model>] [--effort <effort>]".to_string(),
            );
        }
        "agentSwitches" => {
            return Some("ghostex agents show|hide <agent>".to_string());
        }
        "screenshotMode" => {
            return Some("ghostex broadcast on|off".to_string());
        }
        "sidebarSpacesEnabled" => {
            return Some("ghostex spaces".to_string());
        }
        _ => {}
    }
    if entry.value_type == "ui" {
        if let Some((switch_key, _)) = built_in_extensions::switch_key(&entry.key) {
            let title = built_in_extensions::title(&entry.key);
            if matches!(
                entry.key.as_str(),
                "ghostexApps" | "cliProxyApi" | "freefall"
            ) {
                return None;
            }
            if matches!(entry.key.as_str(), "gbots" | "debugging") {
                return Some(format!("ghostex settings set {switch_key} true|false"));
            }
            return Some(format!("ghostex features on|off \"{title}\""));
        }
    }
    if let Some(id) = built_in_extensions::feature_switched_by(&entry.key) {
        if entry.agent_writable && !matches!(id, "cliProxyApi" | "gbots" | "debugging") {
            let title = built_in_extensions::title(id);
            return Some(format!("ghostex features on|off \"{title}\""));
        }
    }
    if entry.tab == "theme" && entry.agent_writable {
        return Some(format!("ghostex theme set {}=<value>", entry.key));
    }
    None
}

/// Restriction note for settings that agents may only lower or turn off, never raise or turn on.
fn partial_write_note(entry: &CatalogEntry) -> Option<&'static str> {
    use ghostex_settings_catalog::folder_trust::TRUST_PROJECT_FOLDERS_SETTING;
    use ghostex_settings_catalog::help::{
        CHAT_STATUS_LINE_COMMAND_RUN_SETTING, CLAUDE_IN_CHROME_SETTING,
    };
    use ghostex_settings_catalog::permission_level::{ACCEPT_ALL_SETTING, LEVEL_KEYS};
    if entry.key == ACCEPT_ALL_SETTING || LEVEL_KEYS.contains(&entry.key.as_str()) {
        Some("may lower it with `ghostex settings set`; raising requires the user in Settings")
    } else if entry.key == TRUST_PROJECT_FOLDERS_SETTING {
        Some(
            "may turn it off with `ghostex settings set`; turning it on requires the user in Settings",
        )
    } else if entry.key == CHAT_STATUS_LINE_COMMAND_RUN_SETTING {
        Some(
            "may turn it off with `ghostex settings set`; turning it on requires the user in Settings",
        )
    } else if entry.key == CLAUDE_IN_CHROME_SETTING {
        Some(
            "may turn it off with `ghostex settings set`; turning it back on requires the user in Settings",
        )
    } else {
        None
    }
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let head: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{head}~")
    }
}

pub fn settings_command(args: &[String]) -> CliResult<()> {
    let subcommand = args.first().map(String::as_str).unwrap_or("help");
    let rest: Vec<String> = args.iter().skip(1).cloned().collect();
    if subcommand == "help" || subcommand == "-h" || subcommand == "--help" {
        println!("{}", usage::settings_usage());
        return Ok(());
    }
    if rest.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{}", usage::settings_usage());
        return Ok(());
    }
    let label = match subcommand {
        "list" | "ls" | "get" | "set" | "reset" | "open" | "hotkeys" | "hotkey" | "export"
        | "import" => format!("ghostex settings {subcommand}"),
        _ => "ghostex settings".to_string(),
    };
    if subcommand == "get" {
        super::computers::refuse_non_local_server(&rest, &label)?;
    } else {
        super::computers::refuse_other_computer_or_server(args, &label)?;
    }
    match subcommand {
        "list" | "ls" => list_command(&rest),
        "get" => get_command(&rest),
        "set" => set_command(&rest),
        "reset" => reset_command(&rest),
        "open" => open_command(&rest),
        "hotkeys" | "hotkey" => super::settings_hotkeys::hotkeys_command(&rest),
        "export" => super::settings_transfer::export_command(&rest),
        "import" => super::settings_transfer::import_command(&rest),
        other => Err(CliError::Other(format!(
            "Unknown settings command: {other}\n\n{}",
            usage::settings_usage()
        ))),
    }
}

/// Refuses a `--tab` that names no Settings page, listing the ones there are.
fn require_settings_page(tab: &str) -> CliResult<()> {
    if ghostex_settings_catalog::settings_page(tab).is_some() {
        return Ok(());
    }
    Err(CliError::Other(format!(
        "There is no Settings page \"{tab}\". Pages: {}",
        ghostex_settings_catalog::SETTINGS_PAGES.join(", ")
    )))
}

fn list_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    super::args::reject_unknown_flags(
        &parsed.flags,
        "ghostex settings list",
        &["json", "writable", "tab", "computer", "server"],
    )?;
    let catalog = catalog()?;
    let file = read_settings_file()?;
    let writable_only = parsed.flags.truthy("writable");
    let tab_filter = parsed
        .flags
        .text("tab")
        .map(|tab| tab.trim().to_string())
        .filter(|tab| !tab.is_empty());
    if let Some(tab) = &tab_filter {
        require_settings_page(tab)?;
    }
    let entries: Vec<&CatalogEntry> = catalog
        .settings
        .iter()
        .filter(|entry| !hidden_here(entry, &file))
        .filter(|entry| !writable_only || entry.agent_writable)
        // `interface` was the page Themes is now (it keeps the `theme` id).
        // `devices` names the Devices group, whose rows all have the tab `remote`; its other pages are
        // the sections of that tab.
        .filter(|entry| {
            tab_filter.as_deref().is_none_or(|tab| match tab {
                "interface" => entry.group.as_deref() == Some("appearance"),
                "devices" => entry.tab == "remote",
                tab if ghostex_settings_catalog::devices_page_title(tab).is_some() => {
                    entry.tab == "remote" && entry.section == tab
                }
                tab => Some(entry.tab.as_str()) == ghostex_settings_catalog::settings_page(tab),
            })
        })
        .collect();
    if parsed.flags.truthy("json") {
        print_json(&json!({
            "ok": true,
            "settingsFile": settings_file_path().to_string_lossy(),
            "settings": entries.iter().map(|entry| entry_json(entry, &file)).collect::<Vec<_>>(),
        }));
        return Ok(());
    }
    let mut current_tab = "";
    let mut current_group: Option<&str> = None;
    let mut current_section = "";
    for entry in entries {
        if entry.tab != current_tab {
            current_tab = entry.tab.as_str();
            current_group = None;
            current_section = "";
            println!("\n== {} (tab {}) ==", entry.tab_title, entry.tab);
        }
        let group = entry.group.as_deref();
        if group.is_some() && group != current_group {
            current_group = group;
            current_section = "";
            println!("\n  [{}]", entry.group_title.as_deref().unwrap_or_default());
        }
        if entry.section != current_section {
            current_section = entry.section.as_str();
            println!("  -- {} --", entry.section_title);
        }
        let (current, _) = current_value(entry, &file);
        let mut markers = String::new();
        if !entry.agent_writable {
            markers.push_str(" [read-only for agents]");
        }
        if entry.advanced == Some(true) {
            markers.push_str(" [advanced]");
        }
        if entry.power_user_flag == Some(true) {
            markers.push_str(" [power user flag]");
        }
        println!(
            "  {:<44} {:<18} {:<30} {}{}",
            truncate(&entry.key, 44),
            truncate(&format_value(&current), 18),
            truncate(&type_summary(entry), 30),
            entry.title,
            markers
        );
    }
    println!();
    println!(
        "Use `ghostex settings list --writable` to filter to agent-writable keys, `ghostex settings get <key>` for details, and `ghostex settings set <key> <value>` to change one."
    );
    println!(
        "Dedicated verbs: `ghostex features on|off <name>`, `ghostex theme`, `ghostex settings hotkeys`, `ghostex agents default|show|hide`, `ghostex spaces`, `ghostex broadcast`, or `ghostex settings open <key>` for user-only rows."
    );
    Ok(())
}

fn required_key(rest: &[String], verb: &str) -> CliResult<String> {
    rest.first()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .ok_or_else(|| {
            CliError::Other(format!(
                "ghostex settings {verb} requires a settings key.\n\n{}",
                usage::settings_usage()
            ))
        })
}

fn get_command(args: &[String]) -> CliResult<()> {
    let wanted_computer = super::computers::explicit_computer_arg(args)?;
    let parsed = parse_args(args);
    super::args::reject_unknown_flags(
        &parsed.flags,
        "ghostex settings get",
        &["json", "computer", "server", "port", "timeout", "noWait"],
    )?;
    let key = required_key(&parsed.rest, "get")?;
    let entry = find_entry(&key)?;
    if let Some(wanted) = wanted_computer {
        let local = rpc::resolve_local_gxserver_target()?;
        if let Some((computer, target)) =
            super::computers::resolve_computer_target(&local, &wanted)?
        {
            return get_remote_command(entry, &computer, &target, &parsed.flags);
        }
    }
    let file = read_settings_file()?;
    if parsed.flags.truthy("json") {
        let mut object = entry_json(entry, &file);
        if let Some(map) = object.as_object_mut() {
            map.insert("ok".into(), json!(true));
        }
        print_json(&object);
        return Ok(());
    }
    let (current, source) = current_value(entry, &file);
    print_setting_details(
        entry,
        &current,
        source,
        effective_default(entry),
        hidden_here(entry, &file),
        None,
    );
    Ok(())
}

fn get_remote_command(
    entry: &CatalogEntry,
    computer: &super::computers::ConnectedComputer,
    target: &rpc::Target,
    flags: &Flags,
) -> CliResult<()> {
    let mut rpc_flags = Flags::default();
    if let Some(timeout) = flags.string_value("timeout") {
        rpc_flags.insert_text("timeout", timeout);
    }
    if flags.truthy("noWait") {
        rpc_flags.insert_bool("noWait", true);
    }
    let answer = rpc::request_gxserver_rpc(
        target,
        crate::server::READ_SETTING_ENDPOINT,
        &json!({ "key": entry.key }),
        &rpc_flags,
    )
    .map_err(|error| match &error {
        CliError::Rpc { response, .. }
            if matches!(
                response.get("error").and_then(Value::as_str),
                Some("notFound" | "notTakenOverLink")
            ) =>
        {
            CliError::Other(format!(
                "Update Ghostex on {} to read its settings from another computer.",
                computer.name
            ))
        }
        _ => error,
    })?;
    let remote_name = answer
        .pointer("/computer/name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(&computer.name);
    let remote_server_id = answer
        .pointer("/computer/serverId")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .unwrap_or(&computer.server_id);
    let current = answer.get("value").cloned().unwrap_or(Value::Null);
    let source = answer
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("default");
    let remote_default = answer
        .get("default")
        .filter(|value| !value.is_null())
        .cloned()
        .or_else(|| entry.default.clone());
    let hidden = answer
        .get("hidden")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if flags.truthy("json") {
        let mut object = entry_json(entry, &Map::new());
        if let Some(map) = object.as_object_mut() {
            map.insert("ok".into(), json!(true));
            map.insert("current".into(), current);
            map.insert("currentSource".into(), json!(source));
            if let Some(default) = remote_default {
                map.insert("default".into(), default);
            }
            map.insert(
                "computer".into(),
                json!({
                    "name": remote_name,
                    "serverId": remote_server_id,
                }),
            );
        }
        print_json(&object);
        return Ok(());
    }
    print_setting_details(
        entry,
        &current,
        source,
        remote_default,
        hidden,
        Some((remote_name, remote_server_id)),
    );
    Ok(())
}

fn print_setting_details(
    entry: &CatalogEntry,
    current: &Value,
    source: &str,
    default: Option<Value>,
    hidden: bool,
    computer: Option<(&str, &str)>,
) {
    match computer {
        Some((name, server_id)) => {
            println!(
                "{}: {} (on {name}, {server_id})",
                entry.key,
                format_value(current)
            );
            println!("  computer:  {name} ({server_id})");
        }
        None => println!("{}: {}", entry.key, format_value(current)),
    }
    println!("  title:     {}", entry.title);
    if !entry.subtitle.is_empty() {
        println!("  about:     {}", entry.subtitle);
    }
    println!("  type:      {}", type_summary(entry));
    if let Some(default) = default {
        println!("  default:   {}", format_value(&default));
    }
    if hidden {
        match computer {
            Some((name, _)) => {
                println!("  note:      Settings does not show this row on {name} right now.");
            }
            None => {
                println!(
                    "  note:      Settings does not show this row on this computer right now."
                );
            }
        }
    }
    println!(
        "  source:    {}",
        if source == "file" {
            "saved value"
        } else {
            "default (not saved)"
        }
    );
    if let Some(options) = &entry.options {
        let labelled: Vec<String> = options
            .iter()
            .map(|option| {
                if option.label == option.value {
                    option.value.clone()
                } else {
                    format!("{} ({})", option.value, option.label)
                }
            })
            .collect();
        println!("  options:   {}", labelled.join(", "));
    }
    let location = match (&entry.group_title, &entry.section_title) {
        (Some(group), section) if group != section => {
            format!("{} > {} > {}", entry.tab_title, group, section)
        }
        (_, section) => format!("{} > {}", entry.tab_title, section),
    };
    println!("  location:  Settings > {location}");
    let dedicated = dedicated_command_hint(entry);
    println!(
        "  agents:    {}",
        if let Some(note) = partial_write_note(entry) {
            format!("{note} (`ghostex settings open {}`)", entry.key)
        } else if entry.agent_writable {
            match &dedicated {
                Some(command) => {
                    format!("may change it with `ghostex settings set` (or `{command}`)")
                }
                None => "may change it with `ghostex settings set`".to_string(),
            }
        } else {
            match &dedicated {
                Some(command) => format!(
                    "not writable via `settings set`; use `{command}` (or `ghostex settings open {}`)",
                    entry.key
                ),
                None => format!(
                    "read-only; ask the user to change it, or run `ghostex settings open {}`",
                    entry.key
                ),
            }
        }
    );
}

pub(crate) fn not_writable_error(entry: &CatalogEntry) -> CliError {
    if entry.key == "hotkeys" {
        return CliError::Other(
            "Hotkeys are changed one at a time: `ghostex settings hotkeys list`, `ghostex settings hotkeys set <id> <keys>`, `ghostex settings hotkeys reset <id>|--all`.".to_string(),
        );
    }
    if entry.key == ghostex_settings_catalog::TERMINAL_HOTKEYS_SETTING_KEY {
        return CliError::Other(
            "Terminal focused hotkeys are changed one at a time: `ghostex settings hotkeys list --terminal`, `ghostex settings hotkeys set <id> <keys> --terminal`, `ghostex settings hotkeys reset <id> --terminal`.".to_string(),
        );
    }
    if let Some(command) = dedicated_command_hint(entry) {
        return CliError::Other(format!(
            "\"{}\" ({}) is not changed with `ghostex settings set`. Use `{command}`, or open it in Settings with `ghostex settings open {}`.",
            entry.title, entry.key, entry.key
        ));
    }
    let lowered = entry.key.to_ascii_lowercase();
    let looks_secret = ["token", "password", "secret", "apikey", "credential"]
        .iter()
        .any(|word| lowered.contains(word));
    let reason = match entry.value_type.as_str() {
        "json" => "it is a structured value that only the Settings UI can edit".to_string(),
        "ui" => "it is a Settings UI action, not a stored value".to_string(),
        _ if entry.key == "analyticsEnabled" => {
            "it is the user's analytics privacy preference, so only the user changes it".to_string()
        }
        _ if entry.key == ghostex_settings_catalog::help::CHAT_STATUS_LINE_COMMAND_SETTING => {
            "it runs a command in every Claude Code session, so only the user changes it"
                .to_string()
        }
        _ if matches!(
            entry.key.as_str(),
            "ghostexAppsEnabled" | "cliProxyApiEnabled" | "freefallEnabled"
        ) =>
        {
            "only the user can turn this feature on or off in Settings > Extensions".to_string()
        }
        _ if entry.tab == "accounts" || entry.tab == "remote" => {
            "it is account or remote-device state".to_string()
        }
        _ if entry.key
            == ghostex_settings_catalog::help::AGENT_PAGES_OPEN_WITHOUT_ASKING_SETTING =>
        {
            "it decides whether agents may switch the user's view, so only the user changes it"
                .to_string()
        }
        _ if ghostex_settings_catalog::help::BROADCAST_USER_ONLY_SETTINGS
            .contains(&entry.key.as_str()) =>
        {
            "it decides what is hidden while the user's screen is shared, so only the user changes it"
                .to_string()
        }
        _ if ghostex_settings_catalog::help::VOICE_READ_OUT_SETTINGS
            .contains(&entry.key.as_str()) =>
        {
            "it decides what the voice agent reads out and what reaches the voice provider, so only the user changes it"
                .to_string()
        }
        _ if entry.key == ghostex_settings_catalog::help::HEY_GHOSTEX_SETTING => {
            "it keeps the microphone open, so only the user changes it".to_string()
        }
        _ if looks_secret => "it may hold a secret".to_string(),
        _ => "only the user can change it in Settings".to_string(),
    };
    CliError::Other(format!(
        "\"{}\" ({}) is not agent-writable: {reason}. Open it for the user with `ghostex settings open {}`.",
        entry.title, entry.key, entry.key
    ))
}

/// A yes/no word (`on`, `false`, `1`…); `None` when it is neither.
pub(crate) fn parse_boolean(raw: &str) -> Option<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "on" | "yes" | "1" | "enabled" | "enable" => Some(true),
        "false" | "off" | "no" | "0" | "disabled" | "disable" => Some(false),
        _ => None,
    }
}

fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 1e15 {
        json!(number as i64)
    } else {
        json!(number)
    }
}

pub(crate) fn parse_value(entry: &CatalogEntry, raw: &str) -> CliResult<Value> {
    match entry.value_type.as_str() {
        "boolean" => parse_boolean(raw).map(Value::Bool).ok_or_else(|| {
            CliError::Other(format!(
                "\"{}\" is a boolean; pass true or false (also on/off, yes/no).",
                entry.key
            ))
        }),
        "number" => {
            let number: f64 = raw.trim().parse().map_err(|_| {
                CliError::Other(format!(
                    "\"{}\" is a number ({}); \"{raw}\" is not numeric.",
                    entry.key,
                    type_summary(entry)
                ))
            })?;
            if !number.is_finite() {
                return Err(CliError::Other(format!(
                    "\"{}\" must be a finite number.",
                    entry.key
                )));
            }
            let allowed = option_values(entry);
            if !allowed.is_empty() {
                let matches = allowed
                    .iter()
                    .any(|value| value.parse::<f64>().ok() == Some(number));
                if !matches {
                    return Err(CliError::Other(format!(
                        "\"{}\" must be one of: {}",
                        entry.key,
                        allowed.join(", ")
                    )));
                }
            }
            if let Some(min) = entry.min {
                if number < min {
                    return Err(CliError::Other(format!(
                        "\"{}\" must be at least {}.",
                        entry.key,
                        format_number(min)
                    )));
                }
            }
            if let Some(max) = entry.max {
                if number > max {
                    return Err(CliError::Other(format!(
                        "\"{}\" must be at most {}.",
                        entry.key,
                        format_number(max)
                    )));
                }
            }
            if let (Some(step), Some(min)) = (entry.step, entry.min) {
                if step > 0.0 {
                    let steps = (number - min) / step;
                    if (steps - steps.round()).abs() > 1e-9 {
                        return Err(CliError::Other(format!(
                            "\"{}\" changes in steps of {} from {}.",
                            entry.key,
                            format_number(step),
                            format_number(min)
                        )));
                    }
                }
            }
            Ok(number_value(number))
        }
        // Its yes and no from before it was a choice of three.
        "enum" if entry.key == new_chats_open_in::SETTING_KEY && parse_boolean(raw).is_some() => {
            let detailed = Value::Bool(parse_boolean(raw) == Some(true));
            Ok(new_chats_open_in::named(&entry.key, detailed))
        }
        "enum" => {
            let allowed = option_values(entry);
            if allowed.contains(&raw) {
                Ok(json!(raw))
            } else {
                let lowered = raw.to_ascii_lowercase();
                let case_hint = allowed
                    .iter()
                    .find(|value| value.to_ascii_lowercase() == lowered)
                    .map(|value| format!(" Values are case-sensitive; did you mean \"{value}\"?"))
                    .unwrap_or_default();
                Err(CliError::Other(format!(
                    "\"{}\" must be one of: {}.{case_hint}",
                    entry.key,
                    allowed.join(", ")
                )))
            }
        }
        "string" => Ok(json!(raw)),
        _ => Err(not_writable_error(entry)),
    }
}

pub(crate) fn values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => match (left.as_f64(), right.as_f64()) {
            (Some(left), Some(right)) => (left - right).abs() < 1e-9,
            _ => left == right,
        },
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(left, right)| values_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, value)| {
                    right
                        .get(key)
                        .is_some_and(|other| values_equal(value, other))
                })
        }
        _ => left == right,
    }
}

fn is_app_not_running(error: &CliError) -> bool {
    match error {
        CliError::Rpc { response, .. } => ["error", "code"].iter().any(|field| {
            response.get(*field).and_then(Value::as_str) == Some("dependencyUnavailable")
        }),
        _ => false,
    }
}

/// The command found no app to send it to (not one that did not answer in time: that one may
/// still save it), on this computer's gxserver: the closed-app switch below may then leave the
/// choice for the next start. Another computer's choice is never saved here.
fn app_closed_on_this_computer(error: &CliError, flags: &Flags) -> bool {
    let CliError::Rpc { response, .. } = error else {
        return false;
    };
    let no_app = ["message", "error"].iter().any(|field| {
        response.get(*field).and_then(Value::as_str) == Some(crate::events::NO_RENDERER_MESSAGE)
    });
    no_app
        && is_app_not_running(error)
        && rpc::resolve_gxserver_server_target(flags, &Value::Null)
            .is_ok_and(|target| rpc::targets_this_computer(&target))
}

fn app_not_running_error(error: CliError, entry: &CatalogEntry) -> CliError {
    if is_app_not_running(&error) {
        CliError::Other(format!(
            "Ghostex desktop app is not running. Open Ghostex and retry, or change \"{}\" in Settings.",
            entry.title
        ))
    } else {
        error
    }
}

/// CDXC:Settings 2026-09-09 DECISION:
/// User: agent settings writes go through the running desktop app (renderer command -> the Settings modal's own save path), not a direct file write, so every save gets the same normalization and fan-out; when the app is not running the command fails instead of writing the file.
/// SEE-ALSO: packages/gx-core/src/renderer_commands/verbs.rs (`updateSettingsPatch`), apps/desktop/src/app/gx_store/renderer_commands/perform.rs, packages/settings-catalog/src/help/ (the catalog this validates against), server/src/headless_settings.rs (a computer without the desktop app, where gxserver saves the write itself, issue #475).
pub fn apply_setting(
    entry: &CatalogEntry,
    value: Value,
    flags: &Flags,
    verb: &str,
) -> CliResult<()> {
    if !entry.agent_writable {
        return Err(not_writable_error(entry));
    }
    // In the words `current_value` answers with, so a reset's saved default compares too.
    let value = new_chats_open_in::named(&entry.key, value);
    let file = read_settings_file()?;
    let (previous, previous_source) = current_value(entry, &file);
    refuse_taken_swipe_keys(entry, &value, &file)?;
    let payload = json!({
        "patch": { entry.key.clone(): new_chats_open_in::as_saved(&entry.key, value.clone()) },
        "source": SETTINGS_UPDATE_SOURCE,
    });
    if let Err(error) = send_gxserver_cli_action("updateSettingsPatch", &payload, flags) {
        if entry.key == WINDOWLESS_WEB_VIEWS_KEY && app_closed_on_this_computer(&error, flags) {
            return save_windowless_choice_for_next_start(entry, value, previous, flags);
        }
        return Err(app_not_running_error(error, entry));
    }
    let started = Instant::now();
    let mut confirmed = false;
    while started.elapsed() < SETTINGS_WRITE_CONFIRM_TIMEOUT {
        let latest = read_settings_file()?;
        // The value as it reads, its default when the file leaves it out: a setting set back to
        // its default may be left out (gxserver ends a hold whose value is the file's default).
        if values_equal(&current_value(entry, &latest).0, &value) {
            confirmed = true;
            break;
        }
        std::thread::sleep(SETTINGS_WRITE_POLL_INTERVAL);
    }
    if !confirmed {
        return Err(CliError::Other(format!(
            "Ghostex accepted the {verb} for \"{}\" but the saved settings did not show the new value within {} seconds. Check Settings for \"{}\".",
            entry.key,
            SETTINGS_WRITE_CONFIRM_TIMEOUT.as_secs(),
            entry.title
        )));
    }
    let next = what_to_press(entry, &previous, &value);
    if flags.truthy("json") {
        let mut answer = json!({
            "ok": true,
            "key": entry.key,
            "title": entry.title,
            "previous": previous,
            "previousSource": previous_source,
            "value": value,
            "confirmed": true,
        });
        if let Some(next) = next {
            answer["note"] = next.into();
        }
        print_json(&answer);
    } else {
        println!(
            "{}: {} -> {}",
            entry.key,
            format_value(&previous),
            format_value(&value)
        );
        if let Some(next) = next {
            println!("{next}");
        }
    }
    Ok(())
}

/// What the user still has to press for a saved setting to show.
///
/// CDXC:Islands 2026-12-28 WHY: turning Ghostex Flow on only offers it on the rail (the decision of 2026-12-23 beside its switch in packages/settings-catalog/src/data/official_extensions.rs), so an open window stays in Classic and the command looked as if it had done nothing. Turning it off needs no word: every window goes back to Classic by itself.
fn what_to_press(entry: &CatalogEntry, previous: &Value, value: &Value) -> Option<&'static str> {
    let turned_on = previous != &Value::Bool(true) && value == &Value::Bool(true);
    (entry.key == ghostex_settings_catalog::flow::SWITCH_KEY && turned_on).then_some(
        "The open window stays in Classic. Press Flow near the top of the rail to switch it.",
    )
}

/// Two of the swipe and mouse wheel rows (Settings > Hotkeys and Settings > Flow) never have the
/// same keys, as in Settings.
fn refuse_taken_swipe_keys(
    entry: &CatalogEntry,
    value: &Value,
    file: &Map<String, Value>,
) -> CliResult<()> {
    use ghostex_settings_catalog::{built_in_extensions, swipe_keys, Platform};
    let hidden = built_in_extensions::hidden_setting_keys_with(|key| file.get(key)?.as_bool());
    let taken_by = value.as_str().and_then(|value| {
        swipe_keys::taken_by(
            Platform::current(),
            &entry.key,
            value,
            |other| !hidden.contains(&other),
            |key| Some(file.get(key)?.as_str()?.to_string()),
        )
    });
    taken_by.map_or(Ok(()), |other| {
        Err(CliError::Other(format!(
            "{} already goes with \"{}\" ({other}). Pick other keys for \"{}\", or change that one first.",
            format_value(value),
            swipe_keys::title(other),
            entry.title
        )))
    })
}

const WINDOWLESS_WEB_VIEWS_KEY: &str = "windowlessWebViews";

/// CDXC:CefRuntime 2026-12-17 DECISION:
/// User, on the "Windowless web views on by default?" page (Q1773), picked an off switch that works while the app is closed, for a computer where Windowless keeps Ghostex from opening. This one setting is the exception to the 2026-09-09 rule above: with the app closed its choice waits in `ghostex_paths::windowless_pages::pending_choice_file`, and the app saves it through its own settings file at the next start, before it decides how to draw pages (apps/desktop/src/cef/windowless_pages.rs).
fn save_windowless_choice_for_next_start(
    entry: &CatalogEntry,
    value: Value,
    previous: Value,
    flags: &Flags,
) -> CliResult<()> {
    let Some(enabled) = value.as_bool() else {
        return Err(not_writable_error(entry));
    };
    let path = ghostex_paths::windowless_pages::pending_choice_file(
        &ghostex_paths::GhostexPaths::resolve().state_dir,
    );
    let body = serde_json::to_vec(&json!({ WINDOWLESS_WEB_VIEWS_KEY: enabled }))
        .expect("a JSON object serializes");
    path.parent()
        .map(std::fs::create_dir_all)
        .transpose()
        .and_then(|_| std::fs::write(&path, body))
        .map_err(|error| {
            CliError::Other(format!(
                "Ghostex is not running and the choice could not be saved for its next start ({}): {error}",
                path.to_string_lossy()
            ))
        })?;
    if flags.truthy("json") {
        print_json(&json!({
            "ok": true,
            "key": entry.key,
            "title": entry.title,
            "previous": previous,
            "value": value,
            "confirmed": false,
            "appliesAtNextStart": true,
        }));
    } else {
        println!(
            "{}: {} -> {} (Ghostex is not running; this applies when it next starts)",
            entry.key,
            format_value(&previous),
            format_value(&value)
        );
    }
    Ok(())
}

fn set_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    super::args::reject_unknown_flags(
        &parsed.flags,
        "ghostex settings set",
        &["json", "computer", "server", "port", "timeout", "noWait"],
    )?;
    let key = required_key(&parsed.rest, "set")?;
    let entry = find_entry(&key)?;
    if !entry.agent_writable {
        return Err(not_writable_error(entry));
    }
    let raw = parsed.rest.get(1).ok_or_else(|| {
        CliError::Other(format!(
            "ghostex settings set requires a value for \"{}\" ({}).",
            entry.key,
            type_summary(entry)
        ))
    })?;
    let value = parse_value(entry, raw)?;
    apply_setting(entry, value, &parsed.flags, "change")
}

fn reset_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    super::args::reject_unknown_flags(
        &parsed.flags,
        "ghostex settings reset",
        &["json", "computer", "server", "port", "timeout", "noWait"],
    )?;
    let key = required_key(&parsed.rest, "reset")?;
    let entry = find_entry(&key)?;
    if !entry.agent_writable {
        return Err(not_writable_error(entry));
    }
    // As in the Settings window: whoever started without Unsend goes back to off.
    let started_without_unsend = entry.key == ghostex_settings_catalog::unsend::SWITCH_KEY
        && ghostex_settings_catalog::unsend::started_off(&read_settings_file()?);
    let default = started_without_unsend
        .then_some(Value::Bool(false))
        .or_else(|| {
            ghostex_settings_catalog::availability::platform_default(
                ghostex_settings_catalog::Platform::current(),
                &entry.key,
            )
            .map(|value| ghostex_settings_catalog::ToJson::to_json(value).to_value())
        })
        .or_else(|| {
            ghostex_settings_catalog::reset_value(&entry.key)
                .map(|value| ghostex_settings_catalog::ToJson::to_json(&value).to_value())
        })
        .or_else(|| entry.default.clone())
        .ok_or_else(|| {
            CliError::Other(format!(
                "\"{}\" has no catalog default to reset to.",
                entry.key
            ))
        })?;
    apply_setting(entry, default, &parsed.flags, "reset")
}

pub(super) fn open_command(args: &[String]) -> CliResult<()> {
    let parsed = parse_args(args);
    super::args::reject_unknown_flags(
        &parsed.flags,
        "ghostex settings open",
        &[
            "json", "tab", "computer", "server", "port", "timeout", "noWait",
        ],
    )?;
    let key = parsed
        .rest
        .first()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty());
    let entry = match &key {
        Some(key) => Some(find_entry(key)?),
        None => None,
    };
    let explicit_tab = parsed
        .flags
        .text("tab")
        .map(|tab| tab.trim().to_string())
        .filter(|tab| !tab.is_empty());
    if let Some(tab) = &explicit_tab {
        require_settings_page(tab)?;
    }
    let tab = explicit_tab
        .or_else(|| entry.map(|entry| entry.tab.clone()))
        .unwrap_or_else(|| "settings".to_string());
    // A page of a built-in extension that is off (Actions, Open In) is not in Settings to open.
    if let Some(feature) = ghostex_settings_catalog::built_in_extensions::feature_owning_page(&tab)
    {
        super::built_in_extensions::require_built_in_extension(feature)?;
    }
    /*
    CDXC:Settings 2026-10-05 WHY:
    Settings searches only its own rows. A key the Help catalog adds without one (a supplemental row such as `hideAccountEmails`, or app state) was opened with its title searched, which matched nothing and showed "No settings match your search" over a page that has the setting. Those keys open on their page without a search.
    */
    let platform = ghostex_settings_catalog::Platform::current();
    let search_query = entry.and_then(|entry| {
        if ghostex_settings_catalog::has_search_row(platform, &entry.key) {
            return Some(entry.title.clone());
        }
        // A built-in extension's switch (`freefallEnabled`) is its card on Settings > Extensions,
        // whose search row is keyed by the extension's id.
        let id = ghostex_settings_catalog::built_in_extensions::feature_switched_by(&entry.key)?;
        ghostex_settings_catalog::has_search_row(platform, id)
            .then(|| ghostex_settings_catalog::built_in_extensions::title(id).to_string())
    });
    let mut payload = Map::new();
    payload.insert("tab".into(), json!(tab));
    if let Some(query) = &search_query {
        payload.insert("searchQuery".into(), json!(query));
    }
    let result = send_gxserver_cli_action("openSettings", &Value::Object(payload), &parsed.flags)
        .map_err(|error| match (&error, entry) {
        (CliError::Rpc { response, .. }, _)
            if ["error", "code"].iter().any(|field| {
                response.get(*field).and_then(Value::as_str) == Some("dependencyUnavailable")
            }) =>
        {
            CliError::Other(
                "Ghostex desktop app is not running. Open Ghostex and retry.".to_string(),
            )
        }
        _ => error,
    })?;
    if parsed.flags.truthy("json") {
        print_json(&json!({
            "ok": true,
            "tab": tab,
            "searchQuery": search_query,
            "key": entry.map(|entry| entry.key.clone()),
            "result": result,
        }));
    } else {
        match (&search_query, entry) {
            (Some(query), Some(entry)) => println!(
                "Opened Settings > {} with \"{query}\" searched ({}).",
                entry.tab_title, entry.key
            ),
            (None, Some(entry)) => println!(
                "Opened Settings > {}; \"{}\" is on that page ({}).",
                entry.tab_title, entry.title, entry.key
            ),
            _ => println!("Opened Settings tab {tab}."),
        }
    }
    Ok(())
}

#[cfg(test)]
mod computer_and_flag_tests {
    use super::settings_command;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| item.to_string()).collect()
    }

    #[test]
    fn settings_refuses_writes_and_list_on_other_computers_and_unknown_flags() {
        for argv in [
            vec![
                "set",
                "coordinatorUseV2",
                "true",
                "--computer",
                "NoSuchComputer",
            ],
            vec!["reset", "coordinatorUseV2", "--computer", "NoSuchComputer"],
            vec!["list", "--computer", "NoSuchComputer"],
            vec!["open", "coordinatorUseV2", "--computer", "NoSuchComputer"],
            vec!["hotkeys", "list", "--computer", "NoSuchComputer"],
        ] {
            let err = settings_command(&s(&argv)).unwrap_err().to_string();
            assert!(
                err.contains("only runs on this computer"),
                "{argv:?}: {err}"
            );
        }

        let err = settings_command(&s(&["get", "coordinatorUseV2", "--computer"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("--computer requires"), "{err}");

        let err = settings_command(&s(&["get", "coordinatorUseV2", "--server", "remote"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("--server remote"), "{err}");

        let err = settings_command(&s(&["get", "coordinatorUseV2", "--bogus"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("Unknown flag --bogus"), "{err}");

        let err = settings_command(&s(&["set", "coordinatorUseV2", "true", "--bogus"]))
            .unwrap_err()
            .to_string();
        assert!(err.contains("Unknown flag --bogus"), "{err}");
    }
}
