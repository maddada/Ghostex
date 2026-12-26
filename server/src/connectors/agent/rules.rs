//! What a workspace does when an agent's connector call would change something: ask with
//! Ghostex's card (the default), allow it, or never run it, for every such call or one tool at a
//! time, or for a whole app (whole_app.rs). Reads never ask. Kept in `<gxserver state>/connectors/rules/<workspace>.json`.
//!
//! CDXC:Connectors 2026-10-16 DECISION:
//! User (Q7): before an agent sends, posts or deletes through a connector, Ghostex asks with its own card in that session, and each workspace can set it to Ask, Allow or Never. "Always allow" on a card allows that one tool in that workspace only; since 2026-12-26 a second button allows its whole app (whole_app.rs).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::{Deserialize, Serialize};

use crate::paths::GxserverPaths;
use crate::saved_choices::{self, Read};

use super::super::store::file_stem;
use super::whole_app::{AppRef, ToolFacts};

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

/// A workspace's rules: one for every call that changes something, one per tool, and the apps
/// whose tools run without asking.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct WorkspaceRules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default: Option<Rule>,
    /// Keyed `composio:<TOOL_SLUG>`, `executor:<app>.<tool>` or `mcp:<connection id>.<tool>`.
    #[serde(default)]
    pub(crate) tools: BTreeMap<String, Rule>,
    /// The apps allowed as a whole, by [`AppRef::key`]. An older Ghostex doesn't know the field and
    /// asks.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) apps: BTreeMap<String, AppRef>,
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
        ..WorkspaceRules::default()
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

/// Drops the workspace's rules for tools whose key starts with `prefix` (a removed server
/// connection's `mcp:<id>.`), and for the app they are of.
///
/// CDXC:Connectors 2026-12-11 WHY:
/// A server connection's rules name it by its random id, and go when it is removed, so an Always allow given to one server's tool never carries over to another server added later, even under the same name (as security review M4 found for Executor's app names).
pub(crate) fn forget_with_prefix(paths: &GxserverPaths, workspace: &str, prefix: &str) {
    let _lock = one_at_a_time();
    let (mut rules, may_save) = load_locked(paths, workspace);
    let count = |rules: &WorkspaceRules| rules.tools.len() + rules.apps.len();
    let before = count(&rules);
    rules.tools.retain(|key, _| !key.starts_with(prefix));
    rules.apps.retain(|_, app| app.prefix != prefix);
    if may_save && count(&rules) != before {
        let _ = save(paths, workspace, &rules);
    }
}

/// Changes the workspace's rules and saves them.
fn change(
    paths: &GxserverPaths,
    workspace: &str,
    edit: impl FnOnce(&mut WorkspaceRules),
) -> Result<WorkspaceRules, String> {
    let _lock = one_at_a_time();
    let (mut rules, may_save) = load_locked(paths, workspace);
    if !may_save {
        return Err(format!(
            "Couldn't save the connector rules. {}",
            saved_choices::cannot_open(&rules_path(paths, workspace))
        ));
    }
    edit(&mut rules);
    save(paths, workspace, &rules)?;
    Ok(rules)
}

/// Sets the rule for one tool (`Some(key)`) or for every call (`None`); `None` as the rule goes
/// back to the default (a tool follows the workspace's rule, the workspace asks).
pub(crate) fn set(
    paths: &GxserverPaths,
    workspace: &str,
    key: Option<&str>,
    rule: Option<Rule>,
) -> Result<WorkspaceRules, String> {
    change(paths, workspace, |rules| match (key, rule) {
        (Some(key), Some(rule)) => {
            rules.tools.insert(rule_key(key), rule);
        }
        (Some(key), None) => {
            rules.tools.remove(&rule_key(key));
        }
        (None, rule) => rules.default = rule,
    })
}

/// Allows everything in an app (whole_app.rs).
pub(crate) fn allow_app(
    paths: &GxserverPaths,
    workspace: &str,
    app: AppRef,
) -> Result<WorkspaceRules, String> {
    change(paths, workspace, |rules| {
        rules.apps.insert(app.key.clone(), app);
    })
}

/// Takes back what the user allowed for an app: the app as a whole (`key`), and with `prefix` also
/// its tools set to Allow. Tools set to Ask or Never keep their rule.
pub(crate) fn take_back_app(
    paths: &GxserverPaths,
    workspace: &str,
    key: &str,
    prefix: Option<&str>,
) -> Result<WorkspaceRules, String> {
    change(paths, workspace, |rules| {
        rules.apps.remove(key);
        if let Some(prefix) = prefix {
            rules
                .tools
                .retain(|tool, rule| *rule != Rule::Allow || !tool.starts_with(prefix));
        }
    })
}

/// What a call does, and which of its tools the user's rules allow by name or for every call.
pub(crate) struct Decision {
    pub(crate) rule: Rule,
    /// Not the tools that run only because they read or their app is allowed: when Executor itself
    /// pauses one of those, its app declared that it needs approval, so it still asks.
    pub(crate) allowed_by_name: Vec<String>,
}

impl Decision {
    pub(crate) fn ask() -> Self {
        Self {
            rule: Rule::Ask,
            allowed_by_name: Vec::new(),
        }
    }
}

/// One tool's rule: its own; else allowed when it only reads or its app is allowed; else the
/// workspace's.
fn rule_of(rules: &WorkspaceRules, tool: &ToolFacts) -> Rule {
    if let Some(rule) = rules.tools.get(&tool.key) {
        return *rule;
    }
    let app_allowed = tool
        .app
        .as_ref()
        .is_some_and(|app| rules.apps.contains_key(&app.key));
    if tool.read_only || app_allowed {
        return Rule::Allow;
    }
    rules.default.unwrap_or(Rule::Ask)
}

/// Never when any rule says never, allowed when all of them do, else ask.
fn together(found: &[Rule]) -> Rule {
    if found.contains(&Rule::Never) {
        Rule::Never
    } else if found.iter().all(|rule| *rule == Rule::Allow) {
        Rule::Allow
    } else {
        Rule::Ask
    }
}

/// What a call does: never when any of its tools says never, allowed when all of them are
/// allowed, else ask.
pub(crate) fn decide(paths: &GxserverPaths, workspace: &str, tools: &[ToolFacts]) -> Decision {
    let rules = load(paths, workspace);
    let found: Vec<Rule> = tools.iter().map(|tool| rule_of(&rules, tool)).collect();
    let by_name = |tool: &&ToolFacts| {
        rules.tools.get(&tool.key).copied().or(rules.default) == Some(Rule::Allow)
    };
    Decision {
        rule: if tools.is_empty() {
            Rule::Ask
        } else {
            together(&found)
        },
        allowed_by_name: tools
            .iter()
            .filter(by_name)
            .map(|tool| tool.key.clone())
            .collect(),
    }
}

/// What an Executor program does: never under a Never default unless it only reads; else as
/// [`decide`] for the tools it calls and, for each app it may use any tool of (`apps`), the
/// default and every rule for that app's tools: a rule for the whole app doesn't cover the tools
/// that keep asking, and such a program could use them. A program that reaches no app runs.
pub(crate) fn decide_program(
    paths: &GxserverPaths,
    workspace: &str,
    tools: &[ToolFacts],
    apps: &[String],
) -> Rule {
    let rules = load(paths, workspace);
    let default = rules.default.unwrap_or(Rule::Ask);
    let only_reads =
        apps.is_empty() && !tools.is_empty() && tools.iter().all(|tool| tool.read_only);
    if default == Rule::Never && !only_reads {
        return Rule::Never;
    }
    let mut found: Vec<Rule> = tools.iter().map(|tool| rule_of(&rules, tool)).collect();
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
    together(&found)
}
