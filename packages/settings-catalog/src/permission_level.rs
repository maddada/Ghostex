//! Permissions: one level for how agents ask before acting on this computer (Ask for everything,
//! Ask for risky things, Skip permissions), picked in onboarding and on Settings > Permissions,
//! with a level of its own for a project and for a single chat.
//!
//! CDXC:Permissions 2026-12-06 DECISION:
//! User: "in the onboarding ux i want people to pick which mode to run agents in and i want to have a mode literally called skip permissinos which allows everything through but we show a notice that it's the users responsiblity to run agents in sandbox, backup their data, etc. ... only thing would be good to check is remove commands ran by agent i want supervisor model in auto pilot to check those ... for all stuff like trusting a folder, allow copying a file, switching from plan mode to edit mode, etc we just approve those automatically ... i want 1 cohesive ux ... I wanna move most stuff to a new permissions page and keep autopilot just for few things that it makes sense to keep it for (stuff that needs turning it off and on when i go to sleep for example". Answers on the Permissions design page: the levels are Ask for everything / Ask for risky things / Skip permissions (Q708); Ask for risky things is picked for new users in onboarding (Q709); the level is per computer, with per-project and per-chat overrides (Q710); Settings > Security stays separate for access approvals and its log (Q711); in Skip permissions a delete command the supervisor flags as unsafe is blocked and the agent is told to try another way, with no card (Q712). Supersedes the 2026-09-04 decision that new installs start on Keep default and the 2026-10-11 two-way Agent approvals toggle in onboarding. The user, on the design page's phone section (Q720 "Yes, build it on the phone"): the phone has Settings > Permissions too, with a computer picker; a paired phone may raise a computer's level (Skip permissions after the notice and the phone's Face ID or fingerprint check, as Never stop for approvals already does), while agents, the CLI and other computers may only lower it.
//! WHY a level over switches: the level is a preset that sets the switches gxserver already obeys (Agent approvals, Never stop for approvals, Trust project folders automatically) and two new ones (plan to edit, delete check), as Settings > Experience does; flipping one row shows Custom. So a person whose settings match no level keeps exactly what they had: [`migrate_permission_level`] only names the level, and never turns a switch on.
//! SEE-ALSO: server/src/server/never_stop.rs (what Skip permissions answers), server/src/acp/delete_check.rs (the delete check), server/src/acp/approval.rs `resolve_explicit_starting_level` (where a chat starts), server/src/agents/launch_plan.rs (terminal flags), server/src/settings_agent_writable.rs (who may raise it), apps/desktop/src/app/window/settings_modal/tabs/permissions.rs (the page), apps/desktop/src/app/window/onboarding/permissions_step.rs (the onboarding step).

use serde_json::{Map, Value};

use crate::folder_trust::{TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING, TRUST_PROJECT_FOLDERS_SETTING};
use crate::never_stop::{NEVER_STOP_CONFIRMED_SETTING, NEVER_STOP_SETTING};

/// This computer's level.
pub const PERMISSION_LEVEL_SETTING: &str = "agentPermissionLevel";
/// When Skip permissions was last confirmed after its notice and the system's prompt (RFC 3339);
/// empty or missing means never, and Skip permissions then counts as Ask for risky things.
pub const PERMISSION_LEVEL_CONFIRMED_SETTING: &str = "agentPermissionLevelConfirmedAt";
/// A project's own level: `{ "<projectId>": "<level>" }`. A worktree follows its main project.
pub const PERMISSION_LEVEL_PROJECTS_SETTING: &str = "agentPermissionLevelProjects";
/// "Switch from plan mode to edit mode": a Native chat on Skip permissions has its plan approved.
pub const PLAN_EXIT_SETTING: &str = "agentApprovePlanExit";
/// "Check delete commands with the supervisor": on Skip permissions a delete command waits for
/// Autopilot's supervisor model instead of running at once.
pub const DELETE_CHECK_SETTING: &str = "agentCheckDeletesWithSupervisor";
/// The old Agent approvals switch, kept in step with the level for older readers.
pub const ACCEPT_ALL_SETTING: &str = "agentAcceptAllEnabled";

/// What a write through gxserver's API that would raise the level is told.
pub const RAISE_REFUSAL: &str = "To raise the level, open Settings > Agent Permissions on that computer or on a phone paired directly with it. On the phone, pick the computer at the top and confirm Skip permissions with Face ID or your fingerprint. You can lower the level from anywhere.";

/// The three levels, from strictest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PermissionLevel {
    AskEverything,
    AskRisky,
    SkipPermissions,
}

impl PermissionLevel {
    pub const ALL: [Self; 3] = [Self::AskEverything, Self::AskRisky, Self::SkipPermissions];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AskEverything => "ask-everything",
            Self::AskRisky => "ask-risky",
            Self::SkipPermissions => "skip-permissions",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::AskEverything => "Ask for everything",
            Self::AskRisky => "Ask for risky things",
            Self::SkipPermissions => "Skip permissions",
        }
    }

    /// One line for the level's card in onboarding and on Settings > Permissions.
    pub const fn description(self) -> &'static str {
        match self {
            Self::AskEverything => "Asks before edits, file copies, shell commands, trusting a new folder, and leaving plan mode.",
            Self::AskRisky => "Allows reads, edits, builds, and tests inside your project. Asks before risky commands, deletes, or changing files outside your project.",
            Self::SkipPermissions => "Allows edits, commands, file copies, folder trust, and plan-to-edit switches automatically. Delete commands are checked by the supervisor model first.",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            "ask-everything" => Some(Self::AskEverything),
            "ask-risky" => Some(Self::AskRisky),
            "skip-permissions" => Some(Self::SkipPermissions),
            _ => None,
        }
    }

    /// The `acceptAllMode` word a launch reads for this level (Keep default, Auto, Full
    /// permissions).
    pub const fn accept_all_mode(self) -> &'static str {
        match self {
            Self::AskEverything => "disabled",
            Self::AskRisky => "auto",
            Self::SkipPermissions => "enabled",
        }
    }

    /// The level an `acceptAllMode` word names, for an agent's own override.
    pub fn of_accept_all_mode(mode: &str) -> Option<Self> {
        match mode.trim() {
            "disabled" => Some(Self::AskEverything),
            "auto" => Some(Self::AskRisky),
            "enabled" | "acceptAll" => Some(Self::SkipPermissions),
            _ => None,
        }
    }

    /// The switches this level sets, as a settings patch. `confirmed_at` is the time Skip
    /// permissions' notice and system prompt were passed (and the folder trust switch's
    /// confirmation), given only by the desktop's own Settings window and onboarding.
    pub fn preset_patch(self, confirmed_at: &str) -> Map<String, Value> {
        let skip = self == Self::SkipPermissions;
        let trust = self != Self::AskEverything;
        let mut patch = Map::new();
        let mut put = |key: &str, value: Value| {
            patch.insert(key.to_string(), value);
        };
        put(PERMISSION_LEVEL_SETTING, Value::from(self.as_str()));
        if skip {
            put(
                PERMISSION_LEVEL_CONFIRMED_SETTING,
                Value::from(confirmed_at),
            );
        }
        put(ACCEPT_ALL_SETTING, Value::Bool(skip));
        put(NEVER_STOP_SETTING, Value::Bool(skip));
        put(
            NEVER_STOP_CONFIRMED_SETTING,
            Value::from(if skip { confirmed_at } else { "" }),
        );
        put(TRUST_PROJECT_FOLDERS_SETTING, Value::Bool(trust));
        put(
            TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING,
            Value::from(if trust { confirmed_at } else { "" }),
        );
        put(PLAN_EXIT_SETTING, Value::Bool(skip));
        put(DELETE_CHECK_SETTING, Value::Bool(true));
        patch
    }
}

/// The saved level, without checking Skip permissions' confirmation.
pub fn saved_level(settings: &Map<String, Value>) -> Option<PermissionLevel> {
    settings
        .get(PERMISSION_LEVEL_SETTING)
        .and_then(Value::as_str)
        .and_then(PermissionLevel::parse)
}

/// Whether Skip permissions' notice was confirmed on this computer.
pub fn skip_confirmed(settings: &Map<String, Value>) -> bool {
    settings
        .get(PERMISSION_LEVEL_CONFIRMED_SETTING)
        .and_then(Value::as_str)
        .is_some_and(|at| !at.trim().is_empty())
}

/// A level as it counts: Skip permissions without its confirmation is Ask for risky things, and
/// with Agent approvals turned off since (by an older phone or computer that knows only that
/// switch) it is Ask for everything, which is what that switch's Keep default meant.
fn counted(level: PermissionLevel, settings: &Map<String, Value>) -> PermissionLevel {
    if level != PermissionLevel::SkipPermissions {
        return level;
    }
    if settings.get(ACCEPT_ALL_SETTING) == Some(&Value::Bool(false)) {
        PermissionLevel::AskEverything
    } else if !skip_confirmed(settings) {
        PermissionLevel::AskRisky
    } else {
        level
    }
}

/// This computer's level as it counts. A file that names none reads the way
/// [`migrate_permission_level`] would name it; a new install's is Ask for risky things, the
/// level onboarding picks for new users (Q709).
pub fn computer_level(settings: &Map<String, Value>) -> PermissionLevel {
    match saved_level(settings) {
        Some(level) => counted(level, settings),
        // Full permissions was confirmed in its own dialog when it was turned on.
        None => legacy_level(settings).unwrap_or(PermissionLevel::AskRisky),
    }
}

/// The settings keys of the permission level, which a reader of only some settings copies in.
pub const LEVEL_KEYS: [&str; 5] = [
    PERMISSION_LEVEL_SETTING,
    PERMISSION_LEVEL_CONFIRMED_SETTING,
    PERMISSION_LEVEL_PROJECTS_SETTING,
    PLAN_EXIT_SETTING,
    DELETE_CHECK_SETTING,
];

/// A project's own level, if it has one.
pub fn project_override(
    settings: &Map<String, Value>,
    project_id: &str,
) -> Option<PermissionLevel> {
    settings
        .get(PERMISSION_LEVEL_PROJECTS_SETTING)
        .and_then(Value::as_object)
        .and_then(|projects| projects.get(project_id))
        .and_then(Value::as_str)
        .and_then(PermissionLevel::parse)
}

/// The level a new chat in this project starts from: the project's own (or, for a worktree, its
/// main project's), else this computer's.
pub fn level_for_project(
    settings: &Map<String, Value>,
    project_id: Option<&str>,
    main_project_id: Option<&str>,
) -> PermissionLevel {
    let own = project_id
        .and_then(|id| project_override(settings, id))
        .or_else(|| main_project_id.and_then(|id| project_override(settings, id)));
    match own {
        // A project's Skip permissions counts once its notice was confirmed on this computer; the
        // computer's own Agent approvals switch says nothing about a project.
        Some(PermissionLevel::SkipPermissions) if !skip_confirmed(settings) => {
            PermissionLevel::AskRisky
        }
        Some(level) => level,
        None => computer_level(settings),
    }
}

/// Whether "Switch from plan mode to edit mode" is on.
pub fn plan_exit_on(settings: &Map<String, Value>) -> bool {
    settings.get(PLAN_EXIT_SETTING) == Some(&Value::Bool(true))
}

/// Whether "Check delete commands with the supervisor" is on.
pub fn delete_check_on(settings: &Map<String, Value>) -> bool {
    settings.get(DELETE_CHECK_SETTING) == Some(&Value::Bool(true))
}

/// The level a file from before levels existed stands for, read from Agent approvals and Never
/// stop for approvals: Full permissions is Skip permissions, Keep default is Ask for everything.
/// `None` when the file says nothing about approvals (a new install, which onboarding names).
fn legacy_level(settings: &Map<String, Value>) -> Option<PermissionLevel> {
    let accept_all = settings.get(ACCEPT_ALL_SETTING).and_then(Value::as_bool)?;
    Some(if accept_all {
        PermissionLevel::SkipPermissions
    } else {
        PermissionLevel::AskEverything
    })
}

/// Names the level of a settings file from before levels existed, from its Agent approvals
/// switch, and confirms Skip permissions for a person who had Full permissions on (they passed its
/// confirmation dialog then). Leaves every switch as it is, so nothing anyone had is loosened: a
/// person whose switches match no level sees Custom. A file that already names a level, or says
/// nothing about approvals, is left alone. Returns whether it changed anything.
///
/// CDXC:Permissions 2026-12-06 WHY: the brief for the build said "pick the level that matches their current settings on first start, never loosen anyone silently". Full permissions already ran agents without asking, so it is Skip permissions; Never stop for approvals, folder trust and the two new switches keep their own values (off for the new ones) until the person picks a level.
pub fn migrate_permission_level(settings: &mut Map<String, Value>) -> bool {
    if saved_level(settings).is_some() {
        return false;
    }
    let Some(level) = legacy_level(settings) else {
        return false;
    };
    settings.insert(
        PERMISSION_LEVEL_SETTING.to_string(),
        Value::from(level.as_str()),
    );
    if level == PermissionLevel::SkipPermissions && !skip_confirmed(settings) {
        settings.insert(
            PERMISSION_LEVEL_CONFIRMED_SETTING.to_string(),
            Value::from("migrated-from-full-permissions"),
        );
    }
    true
}

/// The level the switches on the page match, or `None` for Custom.
pub fn preset_matching(settings: &Map<String, Value>) -> Option<PermissionLevel> {
    let level = computer_level(settings);
    let preset = level.preset_patch("x");
    let matches = preset.iter().all(|(key, want)| match key.as_str() {
        PERMISSION_LEVEL_SETTING | PERMISSION_LEVEL_CONFIRMED_SETTING => true,
        NEVER_STOP_CONFIRMED_SETTING | TRUST_PROJECT_FOLDERS_CONFIRMED_SETTING => true,
        NEVER_STOP_SETTING => {
            crate::never_stop::never_stop_on(settings) == (want == &Value::Bool(true))
        }
        TRUST_PROJECT_FOLDERS_SETTING => {
            crate::folder_trust::trust_project_folders_on(settings) == (want == &Value::Bool(true))
        }
        _ => {
            settings.get(key).and_then(Value::as_bool).unwrap_or(false)
                == (want == &Value::Bool(true))
        }
    });
    matches.then_some(level)
}

/// Whether writing `value` to `key` through gxserver's API (an agent, the CLI, a phone, another
/// computer) would raise what agents may do without asking: a higher level for this computer or a
/// project, the confirmation, or a switch turned on. Lowering always passes.
pub fn api_write_raises_level(key: &str, value: &Value, settings: &Map<String, Value>) -> bool {
    match key {
        PERMISSION_LEVEL_SETTING => value
            .as_str()
            .and_then(PermissionLevel::parse)
            .is_none_or(|next| next > computer_level(settings)),
        PERMISSION_LEVEL_CONFIRMED_SETTING => value.as_str().is_none_or(|at| !at.trim().is_empty()),
        PERMISSION_LEVEL_PROJECTS_SETTING => {
            let none = Map::new();
            let next = match value {
                Value::Object(next) => next,
                Value::Null => &none,
                _ => return true,
            };
            // A project left out loses its own level and falls back to the computer's (or, for a
            // worktree, its main project's), which may let its agents do more.
            let dropped = settings
                .get(PERMISSION_LEVEL_PROJECTS_SETTING)
                .and_then(Value::as_object)
                .is_some_and(|projects| {
                    projects
                        .keys()
                        .filter(|project| !next.contains_key(*project))
                        .filter_map(|project| project_override(settings, project))
                        .any(|own| computer_level(settings) > own)
                });
            dropped
                || next.iter().any(|(project, level)| {
                    let Some(level) = level.as_str().and_then(PermissionLevel::parse) else {
                        return true;
                    };
                    let now = project_override(settings, project)
                        .unwrap_or_else(|| computer_level(settings));
                    level > now
                })
        }
        PLAN_EXIT_SETTING => value != &Value::Bool(false),
        // Turning the delete check off lets more through.
        DELETE_CHECK_SETTING => value != &Value::Bool(true),
        _ => false,
    }
}
