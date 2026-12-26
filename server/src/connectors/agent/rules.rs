//! What a workspace does when an agent's connector call would change something: ask with
//! Ghostex's card (the default), allow it, or never run it, for every such call or one tool at a
//! time. Reads never ask. Kept in `<gxserver state>/connectors/rules/<workspace>.json`.
//!
//! CDXC:Connectors 2026-10-16 DECISION:
//! User (Q7): before an agent sends, posts or deletes through a connector, Ghostex asks with its own card in that session, and each workspace can set it to Ask, Allow or Never. "Always allow" on a card allows that one tool in that workspace only.
//!
//! CDXC:Connectors 2026-12-26 DECISION:
//! User (Q2992, "whole-app"), after a card for each of an app's 91 tools: beside "Always allow" a card has "Always allow <app>", one click for the whole app in that workspace, tools it adds later included. A tool named for deleting, publishing, exporting or uploading still asks, and so does one named for a sign-in, identity check or payment, which stay the user's; each can still be allowed by its own "Always allow". This adds to Q7 above, whose "Always allow" stays for the one tool.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;
use crate::saved_choices::{self, Read};

use super::super::composio::MULTI_WORD_TOOLKITS;
use super::super::store::file_stem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Rule {
    Ask,
    Allow,
    Never,
}

impl Rule {
    pub(crate) fn parse(text: &str) -> Option<Rule> {
        match text.trim().to_ascii_lowercase().as_str() {
            "ask" => Some(Rule::Ask),
            "allow" => Some(Rule::Allow),
            "never" => Some(Rule::Never),
            _ => None,
        }
    }
}

/// A workspace's rules: one for every call that changes something, and one per tool.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct WorkspaceRules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default: Option<Rule>,
    /// Keyed `composio:<TOOL_SLUG>`, `executor:<app>.<tool>` or `mcp:<connection id>.<tool>`; a
    /// whole app by [`app_key`].
    #[serde(default)]
    pub(crate) tools: BTreeMap<String, Rule>,
}

fn rules_path(paths: &GxserverPaths, workspace: &str) -> PathBuf {
    paths
        .root_dir
        .join("connectors")
        .join("rules")
        .join(format!("{}.json", file_stem(workspace)))
}

/// Marks that the old built-in Executor's rules were dropped, in `<gxserver state>/connectors`.
const OLD_EXECUTOR_RULES_DROPPED: &str = "executor-old-rules-dropped";

/// Drops every workspace's `executor:` tool rules once, the first time this build reads rules:
/// they were the old built-in Executor's.
///
/// CDXC:Connectors 2026-11-27 WHY:
/// Rule keys name an app by its address (`executor:linear.save_issue`), so an Always allow given to the old built-in Executor's personal Linear would have let the CLI sign-in's Linear, perhaps a company's, run with no card (security review of 769647fe4e, M4). They go at the switch, before any rule is read; Remove and the 30-day clean-up of the old data drop none, since by then every `executor:` rule is one set for the CLI's apps.
fn drop_old_executor_rules_once(paths: &GxserverPaths) {
    let flag = paths
        .root_dir
        .join("connectors")
        .join(OLD_EXECUTOR_RULES_DROPPED);
    if flag.exists() {
        return;
    }
    let dir = paths.root_dir.join("connectors").join("rules");
    for entry in fs::read_dir(&dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
            continue;
        }
        let Some(mut rules) = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<WorkspaceRules>(&text).ok())
        else {
            continue;
        };
        let before = rules.tools.len();
        rules.tools.retain(|key, _| !key.starts_with("executor:"));
        if rules.tools.len() != before {
            if saved_choices::save(&path, &rules).is_err() {
                // Tried again at the next read.
                return;
            }
        }
    }
    if let Some(parent) = flag.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&flag, b"");
}

/// One read or change of a rules file at a time, so two cards answered together both keep their
/// Always allow.
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) fn load(paths: &GxserverPaths, workspace: &str) -> WorkspaceRules {
    let _lock = one_at_a_time();
    load_locked(paths, workspace).0
}

/// The rules, and whether they may be saved: not while their file can't be opened. Rules that
/// can't be read and have no good copy stand at Never.
fn load_locked(paths: &GxserverPaths, workspace: &str) -> (WorkspaceRules, bool) {
    drop_old_executor_rules_once(paths);
    let path = rules_path(paths, workspace);
    let never = || WorkspaceRules {
        default: Some(Rule::Never),
        tools: BTreeMap::new(),
    };
    let notice = format!("connectorRules:{}", file_stem(workspace));
    match saved_choices::read(&path, never) {
        Read::Missing => (WorkspaceRules::default(), true),
        Read::Saved(rules) => (rules, true),
        Read::Repaired {
            value,
            last_save,
            kept,
        } => {
            let kept = saved_choices::file_name(&kept);
            let body = if last_save {
                format!("The last saved rules are back, and the damaged file is kept as {kept}. Check them in Settings > Connectors.")
            } else {
                format!("Agents can only read through this workspace's connectors for now, and the damaged file is kept as {kept}. Set the rules again in Settings > Connectors.")
            };
            saved_choices::tell(paths, &notice, "Connector rules file was damaged", body);
            (value, true)
        }
        Read::Unreadable { value, last_save } => {
            let until = if last_save {
                "Ghostex uses the last saved rules until it can."
            } else {
                "Agents can only read through this workspace's connectors until it can."
            };
            saved_choices::tell_once(
                paths,
                &notice,
                "Couldn't read the connector rules",
                format!("{until} Check that you can open {}.", path.display()),
            );
            (value, false)
        }
    }
}

fn save(paths: &GxserverPaths, workspace: &str, rules: &WorkspaceRules) -> Result<(), String> {
    let path = rules_path(paths, workspace);
    saved_choices::save(&path, rules).map_err(|error| {
        eprintln!("Could not save {}: {error}", path.display());
        "Couldn't save the connector rules. Check that your disk isn't full, then try again."
            .to_string()
    })
}

/// A tool as a rule names it. A bare name is read as Composio's (`GMAIL_SEND_EMAIL`) or, with a
/// dot, Executor's (`linear.save_issue`).
pub(crate) fn rule_key(tool: &str) -> String {
    let tool = tool.trim();
    if tool.starts_with("composio:") || tool.starts_with("executor:") || tool.starts_with("mcp:") {
        tool.to_string()
    } else if tool.contains('.') {
        format!("executor:{tool}")
    } else {
        format!("composio:{}", tool.to_uppercase())
    }
}

/// The key of the rule for every tool of `key`'s app: `executor:<app>.*`, `mcp:<connection id>.*`
/// or `composio:<TOOLKIT>_*`. `None` when the tool belongs to no app that can be told for sure.
pub(crate) fn app_key(key: &str) -> Option<String> {
    let (provider, tool) = key.split_once(':')?;
    if provider != "composio" {
        let (app, _) = tool.split_once('.').filter(|(app, _)| !app.is_empty())?;
        return Some(format!("{provider}:{app}.*"));
    }
    let known = MULTI_WORD_TOOLKITS;
    let named = |toolkit: &&&str| {
        tool.strip_prefix(**toolkit)
            .is_some_and(|rest| rest.starts_with('_'))
    };
    if let Some(toolkit) = known.iter().find(named) {
        return Some(format!("composio:{toolkit}_*"));
    }
    let (toolkit, _) = tool.split_once('_')?;
    // Composio's own tools reach every app, and the first word of a name like GOOGLE_MAPS says
    // only whose app it is.
    let vague = toolkit == "COMPOSIO"
        || known
            .iter()
            .any(|known| known.split('_').next() == Some(toolkit));
    (!vague && !toolkit.is_empty()).then(|| format!("composio:{toolkit}_*"))
}

/// Whether a tool asks although its whole app is allowed, by its name.
fn asks_in_allowed_app(key: &str) -> bool {
    let tool = key.split_once(':').map_or(key, |(_, tool)| tool);
    let tool = tool.split_once('.').map_or(tool, |(_, tool)| tool);
    let tool = tool.to_ascii_lowercase();
    [
        "delet", "remove", "destroy", "erase", "purge", "trash", "wipe", "publish", "export",
        "upload",
    ]
    .iter()
    .any(|word| tool.contains(word))
        || crate::server::names_person_step(&tool)
}

/// The rule of one tool: its own, else its app's, else the workspace's.
fn rule_of(rules: &WorkspaceRules, key: &str) -> Rule {
    let default = rules.default.unwrap_or(Rule::Ask);
    if let Some(rule) = rules.tools.get(key) {
        return *rule;
    }
    match app_key(key).and_then(|app| rules.tools.get(&app)) {
        Some(Rule::Allow) if asks_in_allowed_app(key) => default,
        Some(rule) => *rule,
        None => default,
    }
}

/// Drops the workspace's rules for tools whose key starts with `prefix` (a removed server
/// connection's `mcp:<id>.`).
///
/// CDXC:Connectors 2026-12-11 WHY:
/// A server connection's rules name it by its random id, and go when it is removed, so an Always allow given to one server's tool never carries over to another server added later, even under the same name (as security review M4 found for Executor's app names).
pub(crate) fn forget_with_prefix(paths: &GxserverPaths, workspace: &str, prefix: &str) {
    let _lock = one_at_a_time();
    let (mut rules, may_save) = load_locked(paths, workspace);
    let before = rules.tools.len();
    rules.tools.retain(|key, _| !key.starts_with(prefix));
    if may_save && rules.tools.len() != before {
        let _ = save(paths, workspace, &rules);
    }
}

/// Sets the rule for one tool (`Some(key)`) or for every call (`None`); `None` as the rule goes
/// back to the default (a tool follows the workspace's rule, the workspace asks).
pub(crate) fn set(
    paths: &GxserverPaths,
    workspace: &str,
    key: Option<&str>,
    rule: Option<Rule>,
) -> Result<WorkspaceRules, String> {
    let _lock = one_at_a_time();
    let (mut rules, may_save) = load_locked(paths, workspace);
    if !may_save {
        return Err(format!(
            "Couldn't save the connector rules. {}",
            saved_choices::cannot_open(&rules_path(paths, workspace))
        ));
    }
    match (key, rule) {
        (Some(key), Some(rule)) => {
            rules.tools.insert(rule_key(key), rule);
        }
        (Some(key), None) => {
            rules.tools.remove(&rule_key(key));
        }
        (None, rule) => rules.default = rule,
    }
    save(paths, workspace, &rules)?;
    Ok(rules)
}

/// What a call that would change something does: never when any of its tools says never,
/// allowed when all of them are allowed, else ask.
pub(crate) fn decide(paths: &GxserverPaths, workspace: &str, keys: &[String]) -> Rule {
    let rules = load(paths, workspace);
    let rule_of = |key: &String| rule_of(&rules, key);
    if keys.iter().any(|key| rule_of(key) == Rule::Never) {
        Rule::Never
    } else if !keys.is_empty() && keys.iter().all(|key| rule_of(key) == Rule::Allow) {
        Rule::Allow
    } else {
        Rule::Ask
    }
}

/// What an Executor program does: never under a Never default; else as [`decide`] for the tools
/// it calls (`keys`) and, for each app it may use any tool of (`apps`), the default and every
/// rule for that app's tools. A program that reaches no app runs.
pub(crate) fn decide_program(
    paths: &GxserverPaths,
    workspace: &str,
    keys: &[String],
    apps: &[String],
) -> Rule {
    let rules = load(paths, workspace);
    let default = rules.default.unwrap_or(Rule::Ask);
    if default == Rule::Never {
        return Rule::Never;
    }
    let mut found: Vec<Rule> = keys.iter().map(|key| rule_of(&rules, key)).collect();
    for app in apps {
        let prefix = format!("executor:{app}.");
        found.push(default);
        found.extend(
            rules
                .tools
                .iter()
                .filter(|(key, _)| key.starts_with(&prefix))
                .map(|(_, rule)| *rule),
        );
    }
    if found.contains(&Rule::Never) {
        Rule::Never
    } else if found.iter().all(|rule| *rule == Rule::Allow) {
        Rule::Allow
    } else {
        Rule::Ask
    }
}
