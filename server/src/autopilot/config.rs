//! Autopilot's saved choices: the switch, which sessions it covers, what it may do, and the
//! projects and sessions taken out of it (or, in the narrower scopes, put into it). gxserver owns
//! them in one file so Settings, the chat pill, the sidebar menu, the CLI and the phone all read
//! and change the same thing.
//!
//! CDXC:Autopilot 2026-11-07 DECISION:
//! User, on the design page (Q1530 to Q1542): the mode is called "Autopilot" (Settings > Accounts keeps its own "Keep going at a limit" row), it stays on "until turned off", and "we need a setting to make it enabled on all sessions or have toggle per session. or enable it per project." It covers every thread and session, not only coordinators. Its default tier is Everything. The hard limits it may cross are each their own toggle, all off by default ("add all those as toggles in the page in settings for autopilot please"): push a branch, finish a release, push main, merge, delete outside the project, post publicly; sign-ins, 2FA, identity checks and payments are never done. Answering questions is "1 toggle under the autopilot, shouldn't be enabled by default", after a wait of 5, 10 or 15 minutes; answering approval cards is "yes if it's enabled in the page", off by default. The supervisor model is Opus 5.5 at medium or "sol 6.1 high" (Codex's GPT 6.1 Sol at high), and the sweep has a sensible default (2 minutes) with a slider.
//! SEE-ALSO: server/src/autopilot/runtime.rs (the watcher), apps/desktop/src/app/window/settings_modal/tabs/autopilot/ (the page), packages/settings-catalog/src/pages/ (its search rows).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::paths::GxserverPaths;
use crate::saved_choices::{self, Read};

const CONFIG_FILE: &str = "autopilot.json";
/// Its row in the bell when the file can't be read.
const NOTICE_ID: &str = "autopilotSettings";

/// The sweep's default and bounds, in seconds.
pub const SWEEP_DEFAULT_SECS: u64 = 120;
pub const SWEEP_MIN_SECS: u64 = 60;
pub const SWEEP_MAX_SECS: u64 = 600;
/// The waits a question may get before Autopilot picks its recommended choice, in minutes; 0 is
/// Right away.
///
/// CDXC:Autopilot 2026-12-05 DECISION:
/// User (Q522, round 2 Autopilot page, option C): add "Right away" to the question wait; the default stays 10 minutes. An older gxserver reads a saved 0 as 10 (`normalized`).
pub const ANSWER_WAITS: [u64; 4] = [0, 5, 10, 15];
/// The supervisor check-up's periods in minutes; 0 is Off.
pub const CHECKUP_MINUTES: [u64; 5] = [0, 10, 20, 30, 60];
pub const CHECKUP_DEFAULT_MINUTES: u64 = 10;

/// Which sessions the switch covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Scope {
    /// Every session, except projects and sessions turned off.
    #[default]
    All,
    /// Only projects turned on (and their worktrees), except sessions turned off.
    Projects,
    /// Only sessions turned on one by one.
    Sessions,
}

/// Which approval cards Autopilot approves while "Answer approval cards" (the page's "When it
/// asks permission") is on.
///
/// CDXC:Autopilot 2026-11-14 DECISION:
/// User, on the Autopilot design page: layout C (Off / Careful / Full presets over one row per situation, Q3030) and "merge" for the level and the two Answer switches that set the same thing (Q3031). The level is no longer a choice of its own: questions are "Wait for me" or a wait (`answer_questions`), approval cards are "Wait for me", "Safe steps" ([`Tier::Decide`]) or "All but limits" ([`Tier::Everything`]). Heal is kept only so an older phone or a saved file that sends it still reads: it becomes Decide with both answer choices on "Wait for me", which is what Heal did. Since 2026-12-06 (CDXC:Permissions in packages/settings-catalog/src/permission_level.rs) the desktop's Autopilot page has no presets and no level, only the switch for answering approval cards at all (since 2026-12-24); gxserver still keeps and honours these choices so phones' Autopilot pages work as before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Tier {
    /// Old: questions and approvals wait for the user. Read as Decide with both answers off.
    Heal,
    /// Safe steps: reads, builds, tests, edits and local commits inside the project.
    Decide,
    /// All but limits: any card that is not a hard limit.
    #[default]
    Everything,
}

/// The hard limits Autopilot may cross, each off until the user turns it on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct HardLimits {
    pub push_branch: bool,
    pub finish_release: bool,
    pub push_main: bool,
    pub merge: bool,
    pub delete_outside_project: bool,
    pub post_publicly: bool,
    /// Changing files outside the project (server/src/server/autopilot_write_reach.rs). Newer
    /// than the other six: a client that doesn't know it never sends it, and it stays off.
    pub write_outside_project: bool,
}

/// The old two-choice supervisor setting, kept so a file, a phone or a desktop from before
/// [`SupervisorPick`] still reads and sets it. [`AutopilotConfig::supervisor_pick`] is the truth;
/// this one is derived from it on every write (`Custom` for any other pick).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SupervisorModel {
    /// Claude Code, Opus 5.6 (`opus[1m]`) at medium.
    #[default]
    OpusMedium,
    /// Codex, GPT 6.1 Sol (`gpt-6.1-sol`) at high: the user's "sol 6.1 high". It starts on the newest
    /// Sol Codex lists (agent_model_follow.rs), so the saved value stays.
    SolHigh,
    /// Any other agent, model or effort ([`AutopilotConfig::supervisor_pick`]).
    Custom,
}

impl SupervisorModel {
    /// The pick this old choice stands for; `Custom` has none.
    pub fn pick(self) -> Option<SupervisorPick> {
        match self {
            Self::OpusMedium => Some(SupervisorPick::new("claude", "opus[1m]", "medium")),
            Self::SolHigh => Some(SupervisorPick::new("codex", "gpt-6.1-sol", "high")),
            Self::Custom => None,
        }
    }

    fn of(pick: &SupervisorPick) -> Self {
        [Self::OpusMedium, Self::SolHigh]
            .into_iter()
            .find(|preset| preset.pick().as_ref() == Some(pick))
            .unwrap_or(Self::Custom)
    }
}

/// The agent, model and effort the judgment agent (the supervisor) starts on, as a new session's
/// picker names them: an agent id (`claude`, `codex`, `antigravity`, a `custom-…` agent), a model
/// id of that agent's catalog, and an effort, empty for a model with none (Antigravity's are
/// whole ids).
///
/// CDXC:Autopilot 2026-11-26 DECISION:
/// Issue #765 asked for Antigravity's models as the supervisor, so Autopilot keeps going when Claude and Codex are at their limits. User: "show the model picker we show when user is on new session, he can pick any agent and any model and any effort there". The two fixed choices (Opus 5.5 medium, GPT 6.1 Sol high) become one pick of any agent, model and effort; a saved `supervisor: "opusMedium" | "solHigh"` still reads as that pick, and an older client that sets one still sets it. The supervisor always starts with the agent's "run without asking" (server/src/server/autopilot_judge.rs), so an agent that has none can't be picked.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SupervisorPick {
    pub agent: String,
    pub model: String,
    pub effort: String,
}

impl SupervisorPick {
    pub fn new(agent: &str, model: &str, effort: &str) -> Self {
        Self {
            agent: agent.to_string(),
            model: model.to_string(),
            effort: effort.to_string(),
        }
    }

    fn trimmed(self) -> Option<Self> {
        let pick = Self::new(self.agent.trim(), self.model.trim(), self.effort.trim());
        (!pick.agent.is_empty()).then_some(pick)
    }

    /// The pick the supervisor starts on when there is none: Opus 5.6 at medium.
    pub fn default_pick() -> Self {
        SupervisorModel::OpusMedium.pick().unwrap_or_default()
    }

    /// The model, or `None` for the agent's own default.
    pub fn model(&self) -> Option<&str> {
        Some(self.model.as_str()).filter(|model| !model.is_empty())
    }

    /// The effort, or `None` for a model with none.
    pub fn effort(&self) -> Option<&str> {
        Some(self.effort.as_str()).filter(|effort| !effort.is_empty())
    }
}

/// What Autopilot does with a removal Claude flagged as dangerous
/// ([`AutopilotConfig::flagged_removals`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FlaggedRemovals {
    /// Leave for me: the card waits for the user.
    #[default]
    LeaveForMe,
    /// "Approve dangerous commands after checking with supervisor model".
    AskSupervisor,
}

/// What Autopilot does on All but limits with the GitHub CLI (`gh`) commands that change
/// something on GitHub, beyond the ones a hard limit already covers whatever this says (merging,
/// creating pull requests and comments, releases, running workflows). A held command is declined
/// like a hard limit left off (server/src/server/autopilot_hard_limits/github.rs says which
/// command is which; server/src/server/autopilot_answers.rs reads the choice).
///
/// CDXC:Autopilot 2026-12-01 DECISION:
/// User (Q316, which GitHub CLI commands Autopilot approves): "new toggle about this specifically. let user pick between options u shared here (hold risky, hold all, allow all)". Then, shown the row as a segmented control with those three (Q324 "ship", Q325 default "allow all"): "we need one like \"check commands with supervisor\" <- might replace one of those options you're showing and do a dropdown not a split button". Then, shown the dropdown with four choices and asked whether to keep all four (Q327 "ship", Q328): "drop hold all". So it is one dropdown with three choices: Allow all (the default), Check them with the supervisor, which hands each such command to Autopilot's supervisor the way a removal Claude flags as dangerous is handed to it (server/src/server/autopilot_github_check.rs), and Hold the risky ones. "Hold all of them" was never released; a saved `holdAll` reads as Hold the risky ones, the nearest choice left. Since 2026-12-06 (CDXC:Permissions) the desktop's dropdown is in Settings > Agent Permissions > While Autopilot answers for you, with the hard-limit switches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GhCommands {
    /// These commands are approved, as before the choice existed.
    #[default]
    AllowAll,
    /// Each of them is approved only once Autopilot's supervisor has checked it; the
    /// supervisor may decline it and tell the agent what to do instead.
    CheckSupervisor,
    /// Hold the ones that are hard to undo or touch access: deleting anything, a repository
    /// created, renamed, archived, transferred or edited, secrets and variables, SSH and GPG
    /// keys, signing out. The rest are approved.
    #[serde(alias = "holdAll")]
    HoldRisky,
}

impl GhCommands {
    /// Whether going from `before` to this lets Autopilot run a command it would not run
    /// before, which only the user may choose. Nothing lets more through than Allow all;
    /// between the supervisor's check and Hold the risky ones each lets through something
    /// the other does not.
    pub fn lets_more_than(self, before: Self) -> bool {
        self != before && before != Self::AllowAll
    }
}

/// A project's or a session's own setting, against the scope's default.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Membership {
    On,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutopilotConfig {
    pub enabled: bool,
    /// When the switch last went on (RFC 3339), for the summary.
    pub enabled_at: Option<String>,
    pub scope: Scope,
    pub tier: Tier,
    pub limits: HardLimits,
    pub answer_questions: bool,
    pub answer_after_minutes: u64,
    /// Whether Autopilot answers Live pages (separate from normal questions and Ghostex forms).
    /// Off ("Wait for me") by default so Live pages wait for the user unless explicitly enabled.
    pub answer_live_pages: bool,
    pub answer_live_pages_after_minutes: u64,
    /// On unless the user turned it off ([`AutopilotConfig::answer_approvals_set`]).
    pub answer_approvals: bool,
    /// The user set "Answer approval cards" themselves; until then it is on.
    ///
    /// CDXC:Autopilot 2026-11-13 DECISION:
    /// User: "Make this enabled by default when Autopilot is enabled" for "Answer approval cards", which the 2026-11-07 decision had off by default; anyone who set the switch keeps their choice. A file written before this marker existed always held `answerApprovals: false`, whether or not the user touched it, so its `false` reads as never set (only `true` there was surely a choice). The hard limits keep their own switches, all off, and a read-only thread's cards follow [`AutopilotConfig::read_only_leave_plan`]. The desktop shows this switch on Settings > Autopilot (CDXC:Autopilot 2026-12-24 in tabs/autopilot.rs); a phone shows it for a computer without permission levels.
    pub answer_approvals_set: bool,
    /// "Let read-only threads leave plan mode": a read-only thread's plan exit, edits and commands
    /// are judged like any other thread's instead of keeping it in plan mode. Off by default.
    ///
    /// CDXC:Autopilot 2026-11-18 DECISION:
    /// User: read-only threads must not get stuck on an approval ("agent is getting stuck on this which i dont want to happen", "we need to fix this"), and "yes do this but add a toggle for it in settings that ppl can toggle on if they want". Off (the default), Autopilot never takes a read-only thread out of read-only and never leaves it waiting either: it approves what only reads, answers a plan exit with "No, keep planning" and a note, and declines edits and commands (server/src/server/autopilot_answers.rs). On, it approves the plan exit with the Yes that fits the tier, and the thread's later cards are judged like any thread's. Since 2026-12-06 (CDXC:Permissions) the desktop's switch is under Settings > Agent Permissions > Fine-tune this level.
    pub read_only_leave_plan: bool,
    /// The old switch for [`AutopilotConfig::flagged_removals`], kept so an older client still
    /// reads and sets it: `true` is Leave for me, `false` the supervisor's check. Derived from
    /// `flagged_removals` on every write.
    pub leave_flagged_removals: bool,
    /// What Autopilot does with a removal Claude's safety check (or Ghostex's own reading of the
    /// command) called dangerous, once its card would otherwise be approved. Absent from a file
    /// written before it: then `leave_flagged_removals` names it.
    ///
    /// CDXC:Autopilot 2026-11-30 DECISION:
    /// User (Q248): "Auto pilot should be able to approve these if user selects ″Approve dangerous commands after checking with supervisor model″. We don't click approve right away the supervisor has to approve this command first or here can reply to the agent that the command is dangerous and to use another command instead etc". Settings > Autopilot gets a choice for these cards: Leave for me (the default) or that option. With it, after the card's minute the rules never approve it: the supervisor gets the whole command, its folder, the project folder and Claude's warning, and either approves the card or declines it and tells the agent to do it another way. A supervisor that can't answer (at its limit, failing, not answering in time, Autopilot turned off) leaves the card for the user. The hard limits and the rule for a cut command still decide first, a card Autopilot declines anyway stays declined, and a read-only thread keeps its rule. Supersedes the 2026-11-30 WHY that left every such card for the user until Q248 was answered (the security review of PR #880: `rm -rf .` inside the project crossed no hard limit); there is no more "approve straight away". Since 2026-12-06 (CDXC:Permissions) the desktop no longer offers this choice: Skip permissions' delete check hands every Native agent's delete command to the supervisor, even with Autopilot off (server/src/server/delete_check.rs); gxserver keeps this choice for phones.
    /// SEE-ALSO: server/src/server/autopilot_answers.rs (the verdict), server/src/server/autopilot_judge.rs (the supervisor's check and its deadline), server/src/server/autopilot_http.rs (`decide --approve | --decline`, and turning it on counts as widening), server/src/autopilot/notes.rs (the playbook), server/src/acp/mod.rs `is_claude_flagged_removal`.
    pub flagged_removals: Option<FlaggedRemovals>,
    /// "Use a limit reset when an account hits its limit": while Autopilot is on, a Claude account
    /// that a session Autopilot covers waits on, with no other account that has room, uses one of
    /// its banked limit resets (server/src/accounts/autopilot_reset.rs). Off by default, and only
    /// the user turns it on (server/src/server/autopilot_http.rs refuses an agent).
    ///
    /// CDXC:Autopilot 2026-11-21 DECISION:
    /// User: "please add to sessions in ghostex the ability to see the resets for my claude accounts so i can enable this feature in the auto pilot to auto apply the reset." Settings > Accounts already had "Also use expiring Claude resets at a limit", which waits for a reset's last 24 hours; this one uses any reset Anthropic offers, soonest-expiring first, and only one whose grant clears the limit that is used up, so a Fable-only reset is never spent on the weekly limit (server/src/accounts/reset_watch.rs `decide`). It waits when the limit lifts on its own within 30 minutes. Each use goes to the security log and the bell.
    pub use_limit_resets: bool,
    /// "GitHub commands" under Hard limits: which `gh` commands are held ([`GhCommands`]). A
    /// client or a file from before it never names it, and it stays on Allow all.
    pub gh_commands: GhCommands,
    /// The old two-choice setting, derived from `supervisor_pick` ([`SupervisorModel`]).
    pub supervisor: SupervisorModel,
    /// The agent, model and effort the supervisor starts on. Absent from a file written before
    /// it: then `supervisor` names it.
    pub supervisor_pick: Option<SupervisorPick>,
    /// The user's "When it's at its limit" picks, tried in order when `supervisor_pick` has no room
    /// (its agent's accounts or models are at their limits), before the newest Opus at medium and
    /// the newest GPT Sol at high. Empty is "Automatic": only those two.
    pub supervisor_fallbacks: Vec<SupervisorPick>,
    pub sweep_seconds: u64,
    /// "Supervisor check-up": every this many minutes Ghostex looks for covered sessions that seem
    /// stuck in ways the rules don't settle, and wakes the supervisor only when it finds one. 0 is
    /// Off.
    ///
    /// CDXC:Autopilot 2026-11-18 DECISION:
    /// User: "I wanna wake it up programmatically only when it needs to actually review something, not just all the time. also maybe we can actually run it every 10 mins or something based on a setting so it can nudge threads that need nudging that code doesn't catch or heal them but not every 2 mins for that for sure because that's way too much." Settings > Autopilot "Supervisor check-up": Off, every 10 (the default), 20 or 30 minutes, or every hour. A check-up never wakes the agent blindly: Ghostex's own code first collects the sessions that look stuck or off track (server/src/server/autopilot_checkup.rs), and with none the supervisor isn't woken and no tokens are spent.
    pub checkup_minutes: u64,
    /// "Allowed folders": folders outside the project where changing and deleting files counts as
    /// inside it, while the hard limits on changes and deletes outside the project hold
    /// (allowed_folders.rs). Absent from a file or a client from before it: empty.
    pub allowed_folders: Vec<String>,
    /// By project id; a worktree follows its main project.
    pub projects: BTreeMap<String, Membership>,
    /// By `<projectId>:<sessionId>`.
    pub sessions: BTreeMap<String, Membership>,
}

impl Default for AutopilotConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            enabled_at: None,
            scope: Scope::All,
            tier: Tier::Everything,
            limits: HardLimits::default(),
            answer_questions: false,
            answer_after_minutes: 10,
            answer_live_pages: false,
            answer_live_pages_after_minutes: 10,
            answer_approvals: true,
            answer_approvals_set: false,
            read_only_leave_plan: false,
            leave_flagged_removals: true,
            flagged_removals: None,
            use_limit_resets: false,
            gh_commands: GhCommands::AllowAll,
            supervisor: SupervisorModel::OpusMedium,
            supervisor_pick: None,
            supervisor_fallbacks: Vec::new(),
            sweep_seconds: SWEEP_DEFAULT_SECS,
            checkup_minutes: CHECKUP_DEFAULT_MINUTES,
            allowed_folders: Vec::new(),
            projects: BTreeMap::new(),
            sessions: BTreeMap::new(),
        }
    }
}

pub fn session_key(project_id: &str, session_id: &str) -> String {
    format!("{project_id}:{session_id}")
}

impl AutopilotConfig {
    /// Autopilot off, and as little as it can be set to do: what stands in for saved choices that
    /// can't be read (saved_choices.rs).
    fn strictest() -> Self {
        Self {
            scope: Scope::Sessions,
            tier: Tier::Decide,
            answer_approvals: false,
            answer_approvals_set: true,
            flagged_removals: Some(FlaggedRemovals::LeaveForMe),
            gh_commands: GhCommands::HoldRisky,
            checkup_minutes: 0,
            ..Self::default()
        }
    }

    pub(crate) fn normalized(mut self) -> Self {
        self.sweep_seconds = self.sweep_seconds.clamp(SWEEP_MIN_SECS, SWEEP_MAX_SECS);
        if !ANSWER_WAITS.contains(&self.answer_after_minutes) {
            self.answer_after_minutes = 10;
        }
        if !ANSWER_WAITS.contains(&self.answer_live_pages_after_minutes) {
            self.answer_live_pages_after_minutes = 10;
        }
        if !CHECKUP_MINUTES.contains(&self.checkup_minutes) {
            self.checkup_minutes = CHECKUP_DEFAULT_MINUTES;
        }
        if !self.answer_approvals_set {
            self.answer_approvals = true;
        }
        let pick = self
            .supervisor_pick
            .take()
            .and_then(SupervisorPick::trimmed)
            .or_else(|| self.supervisor.pick())
            .unwrap_or_else(SupervisorPick::default_pick);
        self.supervisor = SupervisorModel::of(&pick);
        self.supervisor_pick = Some(pick);
        let mut fallbacks: Vec<SupervisorPick> = Vec::new();
        for fallback in std::mem::take(&mut self.supervisor_fallbacks)
            .into_iter()
            .filter_map(SupervisorPick::trimmed)
        {
            if !fallbacks.contains(&fallback) {
                fallbacks.push(fallback);
            }
        }
        self.supervisor_fallbacks = fallbacks;
        self.allowed_folders = super::allowed_folders::allowed_folders(&self.allowed_folders);
        let flagged = self.flagged_removals();
        self.flagged_removals = Some(flagged);
        self.leave_flagged_removals = flagged == FlaggedRemovals::LeaveForMe;
        if self.tier == Tier::Heal {
            self.tier = Tier::Decide;
            self.answer_questions = false;
            self.answer_live_pages = false;
            self.answer_approvals = false;
            self.answer_approvals_set = true;
        }
        self
    }

    /// What Autopilot does with a removal Claude flagged as dangerous.
    pub fn flagged_removals(&self) -> FlaggedRemovals {
        self.flagged_removals
            .unwrap_or(if self.leave_flagged_removals {
                FlaggedRemovals::LeaveForMe
            } else {
                FlaggedRemovals::AskSupervisor
            })
    }

    /// The pick the supervisor starts on.
    pub fn supervisor_pick(&self) -> SupervisorPick {
        self.supervisor_pick
            .clone()
            .or_else(|| self.supervisor.pick())
            .unwrap_or_else(SupervisorPick::default_pick)
    }

    /// Every pick the supervisor may start on, each once: the chosen one, then the user's "When
    /// it's at its limit" pick, then Opus at medium and GPT Sol at high, each on the newest version
    /// its agent lists when it starts (agent_model_follow.rs).
    ///
    /// CDXC:Autopilot 2026-11-26 DECISION:
    /// User (mockup Q5009, "fallback row"): Settings > Autopilot gets a "When it's at its limit" row with the same picker, "Automatic" by default. The two built-in choices still follow the user's fallback, so a supervisor whose pick and fallback are both at their limits keeps going on whichever of them has room.
    pub fn supervisor_candidates(&self) -> Vec<SupervisorPick> {
        let mut candidates = vec![self.supervisor_pick()];
        let defaults = [SupervisorModel::OpusMedium, SupervisorModel::SolHigh]
            .into_iter()
            .filter_map(SupervisorModel::pick);
        for fallback in self.supervisor_fallbacks.iter().cloned().chain(defaults) {
            if !candidates.contains(&fallback) {
                candidates.push(fallback);
            }
        }
        candidates
    }

    /// Whether Autopilot covers a session, given its project and, for a worktree, the project it
    /// was made from. Off when the switch is off.
    pub fn covers(
        &self,
        project_id: &str,
        main_project_id: Option<&str>,
        session_id: &str,
    ) -> bool {
        if !self.enabled {
            return false;
        }
        let session = self
            .sessions
            .get(&session_key(project_id, session_id))
            .copied();
        if let Some(own) = session {
            return own == Membership::On;
        }
        let project = self
            .projects
            .get(project_id)
            .or_else(|| main_project_id.and_then(|main| self.projects.get(main)))
            .copied();
        match self.scope {
            Scope::All => project != Some(Membership::Off),
            Scope::Projects => project == Some(Membership::On),
            Scope::Sessions => false,
        }
    }

    /// The project's own setting, or its main project's for a worktree: `true` when it is in.
    pub fn project_in(&self, project_id: &str, main_project_id: Option<&str>) -> bool {
        let project = self
            .projects
            .get(project_id)
            .or_else(|| main_project_id.and_then(|main| self.projects.get(main)))
            .copied();
        match self.scope {
            Scope::All => project != Some(Membership::Off),
            Scope::Projects => project == Some(Membership::On),
            Scope::Sessions => false,
        }
    }

    /// Puts a session in or takes it out. A choice equal to what its project and the scope give
    /// it anyway is forgotten, so the session follows its project again.
    pub fn set_session(
        &mut self,
        project_id: &str,
        main_project_id: Option<&str>,
        session_id: &str,
        on: bool,
    ) {
        let key = session_key(project_id, session_id);
        if self.project_in(project_id, main_project_id) == on && self.scope != Scope::Sessions {
            self.sessions.remove(&key);
        } else if !on && self.scope == Scope::Sessions {
            self.sessions.remove(&key);
        } else {
            self.sessions
                .insert(key, if on { Membership::On } else { Membership::Off });
        }
    }

    /// Puts a project (and its worktrees) in or takes it out; its sessions follow it again.
    pub fn set_project(&mut self, project_id: &str, on: bool) {
        let default_in = self.scope == Scope::All;
        if on == default_in {
            self.projects.remove(project_id);
        } else {
            self.projects.insert(
                project_id.to_string(),
                if on { Membership::On } else { Membership::Off },
            );
        }
        let prefix = format!("{project_id}:");
        self.sessions.retain(|key, _| !key.starts_with(&prefix));
    }
}

/// The choices this process last read or wrote, else the defaults; never a file on disk.
#[cfg(test)]
pub(super) fn cached_or_default() -> AutopilotConfig {
    cached()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| AutopilotConfig::default().normalized())
}

fn cached() -> &'static Mutex<Option<AutopilotConfig>> {
    static CONFIG: Mutex<Option<AutopilotConfig>> = Mutex::new(None);
    &CONFIG
}

/// The saved choices, read from disk once per process (again at each call while the file can't be
/// opened).
pub fn read_config(paths: &GxserverPaths) -> AutopilotConfig {
    let mut cache = cached().lock().unwrap_or_else(PoisonError::into_inner);
    read_into(paths, &mut cache).0
}

/// The saved choices, and whether they may be saved: not while their file can't be opened.
fn read_into(
    paths: &GxserverPaths,
    cache: &mut Option<AutopilotConfig>,
) -> (AutopilotConfig, bool) {
    if let Some(config) = cache.as_ref() {
        return (config.clone(), true);
    }
    let path = paths.app_state_dir.join(CONFIG_FILE);
    let config = match saved_choices::read(&path, || AutopilotConfig::strictest().normalized()) {
        Read::Missing => AutopilotConfig::default(),
        Read::Saved(config) => config,
        Read::Repaired {
            value,
            last_save,
            kept,
        } => {
            let kept = saved_choices::file_name(&kept);
            let body = if last_save {
                format!("Your last saved settings are back, and the damaged file is kept as {kept}. Check them in Settings > Autopilot.")
            } else {
                format!("Autopilot is off, on its strictest settings, and the damaged file is kept as {kept}. Set it up again in Settings > Autopilot.")
            };
            saved_choices::tell(paths, NOTICE_ID, "Autopilot's settings file was damaged", body);
            value
        }
        Read::Unreadable { value, last_save } => {
            let until = if last_save {
                "Ghostex uses your last saved settings until it can."
            } else {
                "Autopilot stays off until it can."
            };
            saved_choices::tell_once(
                paths,
                NOTICE_ID,
                "Couldn't read Autopilot's settings",
                format!("{until} Check that you can open {}.", path.display()),
            );
            return (value.normalized(), false);
        }
    }
    .normalized();
    *cache = Some(config.clone());
    (config, true)
}

/// The Allowed folders of the choices as last read or written, without reading the disk: empty
/// until Autopilot's choices were read once (the hard limits read them before they judge).
pub fn allowed_folders_now() -> Vec<String> {
    cached()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .map(|config| config.allowed_folders.clone())
        .unwrap_or_default()
}

/// Changes the saved choices under one lock and writes them; returns the new choices, or what the
/// person who changed them reads.
pub fn update_config(
    paths: &GxserverPaths,
    change: impl FnOnce(&mut AutopilotConfig),
) -> Result<AutopilotConfig, String> {
    let mut cache = cached().lock().unwrap_or_else(PoisonError::into_inner);
    let path = paths.app_state_dir.join(CONFIG_FILE);
    let (mut next, may_save) = read_into(paths, &mut cache);
    if !may_save {
        return Err(format!(
            "Couldn't save Autopilot's settings. {}",
            saved_choices::cannot_open(&path)
        ));
    }
    let was_enabled = next.enabled;
    change(&mut next);
    let mut next = next.normalized();
    if next.enabled && !was_enabled {
        next.enabled_at = Some(chrono::Utc::now().to_rfc3339());
    }
    saved_choices::save(&path, &next).map_err(|error| {
        eprintln!("Could not save {}: {error}", path.display());
        "Couldn't save Autopilot's settings. Check that your disk isn't full, then try again."
            .to_string()
    })?;
    *cache = Some(next.clone());
    super::bump_presentation_generation();
    Ok(next)
}

/// Applies a partial JSON object of choices (the Settings page's and the CLI's edits).
pub fn apply_patch(config: &mut AutopilotConfig, patch: &Value) {
    let Some(patch) = patch.as_object() else {
        return;
    };
    let mut merged = serde_json::to_value(&*config).unwrap_or_default();
    for (key, value) in patch {
        if matches!(
            key.as_str(),
            "projects" | "sessions" | "enabledAt" | "answerApprovalsSet"
        ) {
            continue;
        }
        if key == "limits" {
            if let (Some(limits), Some(changes)) = (
                merged.get_mut("limits").and_then(Value::as_object_mut),
                value.as_object(),
            ) {
                for (limit, on) in changes {
                    if limits.contains_key(limit) {
                        limits.insert(limit.clone(), on.clone());
                    }
                }
            }
            continue;
        }
        if let Some(slot) = merged.get_mut(key) {
            *slot = value.clone();
        }
    }
    if let Ok(mut next) = serde_json::from_value::<AutopilotConfig>(merged) {
        if patch.get("answerApprovals").is_some_and(Value::is_boolean) {
            next.answer_approvals_set = true;
        }
        // An older client sets the supervisor by its old name only: that names the pick.
        if patch.get("supervisorPick").is_none() {
            if let Some(pick) = patch
                .get("supervisor")
                .and_then(|value| serde_json::from_value::<SupervisorModel>(value.clone()).ok())
                .and_then(SupervisorModel::pick)
            {
                next.supervisor_pick = Some(pick);
            }
        }
        // An older client sets the old switch only: `true` is Leave for me, `false` the
        // supervisor's check.
        if patch.get("flaggedRemovals").is_none() {
            if let Some(leave) = patch.get("leaveFlaggedRemovals").and_then(Value::as_bool) {
                next.flagged_removals = Some(if leave {
                    FlaggedRemovals::LeaveForMe
                } else {
                    FlaggedRemovals::AskSupervisor
                });
            }
        }
        *config = next;
    }
}
