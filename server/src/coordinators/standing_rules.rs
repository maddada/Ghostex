//! Generic event-triggered Standing Rules for Coordinator v2.
//!
//! CDXC:Coordinators 2026-12-13 DECISION (W181, Live page `7b9c504139d87808eceab3da55adc9a1`):
//! After reviewing the bespoke "Authorized workflows" Control panel tab, the user asked for a
//! generic prompt-driven system with zero new settings pages:
//! "hmm i feel like i don't want 1 more page and ui please.. give live page how to do this in a
//! more generic way that isn't just for merge and rebuild this doesn't make sense. we need to
//! allow the user to prompt to add things and agent follows them always?"
//! They picked:
//! - `generic-model = triggered-rules`: Event-triggered Standing Rules prompted in chat, stored
//!   with a lifecycle trigger (`always`, `after-merge`, `after-done`, `after-approval`,
//!   `before-done`, `when-unowned`) + plain-English instruction, visible and editable inside the
//!   existing Control panel Memory tab and mobile Memory sheet (zero new pages).
//! - `rule-confirmation = smart-confirm`: style/habit rules (`always` without elevated external or
//!   destructive actions) save immediately; event-triggered or action rules post a 1-click Confirm
//!   card right in chat/Inbox (`session_needs_you`) so untrusted text can never silently add an
//!   automated workflow.
//! - `wave1-timing = replace-in-one-pass`: replace the bespoke 9th tab and mobile sheet cleanly on
//!   this branch alongside the 5 Wave 1 universal fixes.
//!
//! Zero SQLite migrations & go-back safety: standing rules live in additive metadata key
//! `coordinatorStandingRules/v1/<pid>/<sid>` (never inside `control::Config`, which uses
//! `deny_unknown_fields`, and never copied into shared `saveProfile` templates). Hard safety
//! guards (real running UI approval before merge, serial health-checked restarts, sign-in safety
//! checks, and Autopilot draft-only locks) remain enforced unconditionally.

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::playbook::{read_metadata, write_metadata};
use super::records::{now_iso, sql_error, SessionKey};
use crate::domain::DomainStateError as Error;

const STANDING_RULES_KEY_PREFIX: &str = "coordinatorStandingRules/v1";
pub const MAX_STANDING_RULES: usize = 15;
pub const MAX_STANDING_RULE_CHARS: usize = 400;

/// Lifecycle trigger deciding when a standing rule fires or is pinned.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum RuleTrigger {
    /// Pinned habit/preference kept visible in status and re-injected after compaction.
    #[default]
    Always,
    /// Wakes the coordinator whenever a work item finishes with `--landed main`.
    AfterMerge,
    /// Wakes the coordinator whenever any work item finishes (code or non-code).
    AfterDone,
    /// Wakes the coordinator when the user's answer to a Live page or ask is a clear yes
    /// (clear_yes.rs); work they hold back waits on a card in its Inbox.
    AfterApproval,
    /// Surfaced as a checklist right before closing work items (`status` / `item done`).
    BeforeDone,
    /// Included inside the 2-minute unowned pipeline wake message.
    WhenUnowned,
}

impl RuleTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Always => "always",
            Self::AfterMerge => "after-merge",
            Self::AfterDone => "after-done",
            Self::AfterApproval => "after-approval",
            Self::BeforeDone => "before-done",
            Self::WhenUnowned => "when-unowned",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "Always",
            Self::AfterMerge => "After merge to main",
            Self::AfterDone => "After any task finishes",
            Self::AfterApproval => "After your approval",
            Self::BeforeDone => "Before marking done",
            Self::WhenUnowned => "When a task sits unowned",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, Error> {
        let norm = raw.trim().to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "" | "always" | "pinned" => Ok(Self::Always),
            "after-merge" | "after-merge-to-main" | "merge" | "on-merge" | "after-main" => {
                Ok(Self::AfterMerge)
            }
            "after-done"
            | "after-any-task-finishes"
            | "after-item-done"
            | "done"
            | "on-done"
            | "after-finish" => Ok(Self::AfterDone),
            "after-approval"
            | "after-your-approval"
            | "approval"
            | "on-approval"
            | "after-answer" => Ok(Self::AfterApproval),
            "before-done" | "before-marking-done" | "pre-done" | "before-close" => {
                Ok(Self::BeforeDone)
            }
            "when-unowned"
            | "when-a-task-sits-unowned"
            | "unowned"
            | "on-unowned"
            | "pipeline" => Ok(Self::WhenUnowned),
            other => Err(bad(format!(
                "Unknown trigger \"{other}\". Use always, after-merge, after-done, after-approval, before-done, or when-unowned."
            ))),
        }
    }
}

/// One standing rule belonging to a single coordinator.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct StandingRule {
    pub id: String,
    pub when: RuleTrigger,
    pub text: String,
    /// `true` once owner-saved or 1-click confirmed in chat/Inbox; `false` while awaiting smart
    /// confirmation. Unconfirmed rules never fire on triggers or pin into prompts.
    pub confirmed: bool,
    /// Question tag (`Q<n>`) of the active 1-click confirmation card while `confirmed == false`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub confirm_tag: String,
    /// Coordinator session ID that owns `confirm_tag` (binds project-shared rule confirmation
    /// cards to the exact originating chat since `Q<n>` tags are per-session, not per-project).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub confirm_session_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub confirmed_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StandingRulesStore {
    next_id: u64,
    rules: Vec<StandingRule>,
}

/// Hard safety invariants enforced unconditionally regardless of any standing rule.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StandingRuleHardGuards {
    pub require_ui_approval_before_merge: bool,
    pub serial_health_checked_restarts: bool,
    pub autopilot_draft_only: bool,
}

pub const STANDING_RULE_HARD_GUARDS: StandingRuleHardGuards = StandingRuleHardGuards {
    require_ui_approval_before_merge: true,
    serial_health_checked_restarts: true,
    autopilot_draft_only: true,
};

fn bad(message: impl Into<String>) -> Error {
    Error::bad_request(message.into())
}

fn storage_key(k: &SessionKey) -> String {
    format!("{STANDING_RULES_KEY_PREFIX}/{}/{}", k.0, k.1)
}

fn read_store(db: &Connection, k: &SessionKey) -> StandingRulesStore {
    if k.0.is_empty() || k.1.is_empty() {
        return StandingRulesStore::default();
    }
    let Ok(val) = read_metadata(db, &storage_key(k)) else {
        return StandingRulesStore::default();
    };
    serde_json::from_value::<StandingRulesStore>(val).unwrap_or_default()
}

fn write_store(db: &Connection, k: &SessionKey, store: &StandingRulesStore) -> Result<(), Error> {
    write_metadata(db, &storage_key(k), &json!(store))
}

fn clean_rule_text(raw: &str) -> Result<String, Error> {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return Err(bad("Write the standing rule text."));
    }
    if collapsed.chars().count() > MAX_STANDING_RULE_CHARS {
        return Err(bad(format!(
            "Keep each standing rule under {MAX_STANDING_RULE_CHARS} characters."
        )));
    }
    Ok(collapsed)
}

/// Smart confirmation classifier (`rule-confirmation = smart-confirm`):
/// - Any event-triggered rule (`when != Always`) requires 1-click owner confirmation because it
///   wakes and acts automatically.
/// - Any `Always` rule mentioning elevated, external, credential, or destructive actions also
///   requires 1-click owner confirmation (matched on word boundaries to avoid false positives).
/// - Plain style/quality habits (`Always` with no elevated action) save immediately.
pub fn rule_needs_confirmation(when: RuleTrigger, text: &str) -> bool {
    if when != RuleTrigger::Always {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    const PHRASE_MARKERS: &[&str] = &["sign in", "log in", "fast forward", "auto merge"];
    if PHRASE_MARKERS.iter().any(|p| lower.contains(p)) {
        return true;
    }
    const WORD_MARKERS: &[&str] = &[
        "merge",
        "merges",
        "merged",
        "automerge",
        "auto-merge",
        "push",
        "pushes",
        "pushed",
        "land",
        "lands",
        "landed",
        "fast-forward",
        "ff",
        "commit",
        "commits",
        "rebase",
        "reset",
        "force",
        "rebuild",
        "rebuilds",
        "restart",
        "restarts",
        "reboot",
        "deploy",
        "deploys",
        "release",
        "releases",
        "ssh",
        "slack",
        "email",
        "emails",
        "mail",
        "send",
        "sends",
        "post",
        "posts",
        "publish",
        "publishes",
        "upload",
        "uploads",
        "share",
        "shares",
        "delete",
        "deletes",
        "rm",
        "kill",
        "kills",
        "drop",
        "approve",
        "approves",
        "accept",
        "accepts",
        "answer",
        "answers",
        "sign-in",
        "signin",
        "login",
        "password",
        "passwords",
        "token",
        "tokens",
        "secret",
        "secrets",
        "pay",
        "purchase",
        "purchases",
        "github",
        "linear",
        "jira",
        "webhook",
        "curl",
        "shell",
        "script",
        "execute",
        "run",
        "command",
        "commands",
        "terminal",
        "ota",
        "testflight",
        "install",
    ];
    lower
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty())
        .any(|w| WORD_MARKERS.contains(&w))
}

/// Whether `tag` (`Q<n>`) belongs to a pending (unconfirmed) standing rule confirmation card
/// (either coordinator-scoped or project-shared, MEM-1).
pub fn is_pending_confirm_tag(db: &Connection, coord: &SessionKey, tag: &str) -> bool {
    let tag_upper = tag.trim().to_ascii_uppercase();
    if tag_upper.is_empty() {
        return false;
    }
    read_store(db, coord)
        .rules
        .iter()
        .any(|r| !r.confirmed && r.confirm_tag.eq_ignore_ascii_case(&tag_upper))
        || super::project_shared::is_pending_shared_confirm_tag(db, &coord.0, &coord.1, &tag_upper)
}

/// Reads all standing rules (active + pending confirmation) for `coord`.
pub fn read_standing_rules(db: &Connection, coord: &SessionKey) -> Vec<StandingRule> {
    read_store(db, coord).rules
}

/// Reads confirmed (active) standing rules effective for `coord`: project-shared active rules
/// (`PSR<n>`) first, followed by coordinator-specific active rules (`SR<n>`), deduplicated by
/// `(when, text)` (MEM-1).
pub fn active_standing_rules(db: &Connection, coord: &SessionKey) -> Vec<StandingRule> {
    let mut merged = super::project_shared::active_shared_standing_rules(db, &coord.0);
    for rule in read_store(db, coord)
        .rules
        .into_iter()
        .filter(|r| r.confirmed)
    {
        if !merged.iter().any(|existing| {
            existing.when == rule.when && existing.text.eq_ignore_ascii_case(&rule.text)
        }) {
            merged.push(rule);
        }
    }
    merged
}

/// Reads confirmed standing rules matching `trigger` for `coord` (including project-shared rules).
pub fn active_rules_for_trigger(
    db: &Connection,
    coord: &SessionKey,
    trigger: RuleTrigger,
) -> Vec<StandingRule> {
    active_standing_rules(db, coord)
        .into_iter()
        .filter(|r| r.when == trigger)
        .collect()
}

/// Copies standing rules from `from` onto a handoff successor `to` while keeping `from` intact
/// until commit. Never promotes unconfirmed rules and clears stale `confirm_tag` pointers since
/// the successor is a fresh chat without the old confirmation card. Deduplicates by `(when, text)`
/// so handoff `resume` is idempotent. Returns `(copied_count, fingerprint)`.
pub fn copy_standing_rules_for_handoff(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    dry_run: bool,
) -> Result<(usize, String), Error> {
    let source = read_store(db, from);
    if source.rules.is_empty() {
        return Ok((0, String::new()));
    }
    let serialized = serde_json::to_string(&source.rules).unwrap_or_default();
    let fp = super::handoff::handoff_item_fingerprint(&["standing_rules", &serialized]);
    let mut target = read_store(db, to);
    let mut copied = 0usize;
    for mut rule in source.rules {
        let already = target
            .rules
            .iter()
            .any(|r| r.when == rule.when && r.text.eq_ignore_ascii_case(rule.text.trim()));
        if already {
            continue;
        }
        rule.confirm_tag.clear();
        rule.confirm_session_id.clear();
        if !rule.confirmed {
            rule.confirmed_at.clear();
        }
        target.next_id += 1;
        rule.id = format!("SR{}", target.next_id);
        target.rules.push(rule);
        copied += 1;
    }
    if copied > 0 && !dry_run && from != to {
        write_store(db, to, &target)?;
    }
    Ok((copied, fp))
}

/// Removes characters (`"`, `]`, line breaks) from a coordinator title so it can never break a
/// `[From "<title>" (<ref>)]` attribution prefix or duplicate detection.
pub(super) fn sanitize_attribution_title(raw: &str) -> String {
    raw.chars()
        .map(|c| match c {
            '\r' | '\n' | '\t' | ']' | '[' | '"' => ' ',
            other => other,
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Returns `true` when `token` looks like a Ghostex session ID (e.g. `G1abc`, `G7y7e`,
/// `sess-...`, or a global ref `S...:P...:G...`) rather than an arbitrary human name like `Bob`.
fn is_attribution_session_id(token: &str) -> bool {
    if token.is_empty() || token.chars().any(char::is_whitespace) {
        return false;
    }
    if token.starts_with('G')
        && token.len() >= 4
        && token.bytes().all(|b| b.is_ascii_alphanumeric())
        && token.bytes().any(|b| b.is_ascii_digit())
    {
        return true;
    }
    if token.starts_with("sess") && token.len() >= 5 {
        return true;
    }
    // Global ref `S<server>:P<proj>:G<sess>`
    token.starts_with('S') && token.matches(':').count() == 2
}

/// Strips ONLY our two own attribution prefixes (`[From "<title>" (<ref>)] ` and
/// `[From <sessionId>] `) so deduplication compares the underlying text without ever conflating
/// user notes like `[From Bob] call back` vs `[From Ann] call back`.
pub(super) fn strip_from_attribution(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("[From \"") {
        if let Some(end) = rest.find(")] ") {
            if rest[..end].contains("\" (") {
                return rest[end + 3..].trim();
            }
        }
    } else if let Some(rest) = trimmed.strip_prefix("[From ") {
        if let Some(end) = rest.find("] ") {
            if is_attribution_session_id(&rest[..end]) {
                return rest[end + 2..].trim();
            }
        }
    }
    trimmed
}

/// Attaches `full_prefix` (or `short_prefix` when `full_prefix` would exceed `max_chars`) to
/// `body` without ever cutting a single character of `body`. Returns `None` if even `short_prefix`
/// + `body` exceeds `max_chars` so callers leave the item behind whole instead of truncating it.
pub(super) fn fit_with_attribution(
    full_prefix: &str,
    short_prefix: &str,
    body: &str,
    max_chars: usize,
) -> Option<String> {
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return None;
    }
    let body_len = trimmed.chars().count();
    if (trimmed.starts_with(full_prefix) || trimmed.starts_with(short_prefix))
        && body_len <= max_chars
    {
        return Some(trimmed.to_string());
    }
    if full_prefix.chars().count() + body_len <= max_chars {
        return Some(format!("{full_prefix}{trimmed}"));
    }
    if short_prefix.chars().count() + body_len <= max_chars {
        return Some(format!("{short_prefix}{trimmed}"));
    }
    None
}

/// Result of per-rule standing-rule merging into a project's main coordinator.
#[derive(Default)]
pub(super) struct StandingRuleMergeOutcome {
    pub added: Vec<(String, String)>,
    pub already_owned: Vec<(String, String)>,
    pub skipped_too_long: Vec<(String, String)>,
    pub skipped_cap: Vec<(String, String)>,
}

/// Merges standing rules from `from` into `to` per rule:
/// - Checks `handoff_imported_items` BEFORE touching `to` so a rule the user deleted from main
///   after an earlier import is never re-added.
/// - Never shortens a rule: tries `full_prefix`, falls back to `short_prefix`, and leaves the rule
///   behind whole if neither fits within `MAX_STANDING_RULE_CHARS`.
/// - Keeps unconfirmed rules unconfirmed and clears `confirm_tag` / `confirm_session_id`.
/// - Updates the in-memory `target` store during `dry_run` too so limits near `MAX_STANDING_RULES`
///   predict the exact same result as a real run, writing to SQLite only when `!dry_run`.
#[allow(clippy::too_many_arguments)]
pub(super) fn merge_standing_rules_per_rule(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    dest_ref: &str,
    full_prefix: &str,
    short_prefix: &str,
    handoff_id: Option<&str>,
    dry_run: bool,
) -> Result<StandingRuleMergeOutcome, Error> {
    let source = read_store(db, from);
    if source.rules.is_empty() {
        return Ok(StandingRuleMergeOutcome::default());
    }
    let mut target = read_store(db, to);
    let mut outcome = StandingRuleMergeOutcome::default();
    let mut newly_recorded: Vec<(String, String)> = Vec::new();
    for mut rule in source.rules {
        let trimmed = rule.text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let base_body = strip_from_attribution(trimmed);
        let fp = super::handoff::handoff_item_fingerprint(&[
            "main_merge_standing_rule",
            rule.when.as_str(),
            base_body,
        ]);
        let preview: String = base_body.chars().take(90).collect();
        let already_recorded =
            super::handoff::find_imported_item(db, from, to, "main_merge_standing_rule", &fp)
                .is_some();
        let already_in_target = target.rules.iter().any(|r| {
            r.when == rule.when && strip_from_attribution(&r.text).eq_ignore_ascii_case(base_body)
        });
        if already_recorded || already_in_target {
            if !already_recorded && !dry_run {
                newly_recorded.push((fp, dest_ref.to_string()));
            }
            outcome.already_owned.push((rule.id.clone(), preview));
            continue;
        }
        if target.rules.len() >= MAX_STANDING_RULES {
            outcome.skipped_cap.push((rule.id.clone(), preview));
            continue;
        }
        let Some(fitted) =
            fit_with_attribution(full_prefix, short_prefix, trimmed, MAX_STANDING_RULE_CHARS)
        else {
            outcome.skipped_too_long.push((rule.id.clone(), preview));
            continue;
        };
        let src_id = rule.id.clone();
        rule.text = fitted;
        rule.confirm_tag.clear();
        rule.confirm_session_id.clear();
        if !rule.confirmed {
            rule.confirmed_at.clear();
        }
        target.next_id += 1;
        rule.id = format!("SR{}", target.next_id);
        target.rules.push(rule);
        outcome.added.push((src_id, preview));
        newly_recorded.push((fp, dest_ref.to_string()));
    }
    if !dry_run && from != to {
        if !outcome.added.is_empty() {
            write_store(db, to, &target)?;
        }
        for (fp, target_ref) in newly_recorded {
            super::handoff::record_imported_item(
                db,
                from,
                to,
                "main_merge_standing_rule",
                &fp,
                &target_ref,
                handoff_id,
            )?;
        }
    }
    Ok(outcome)
}

/// Moves standing rules onto a restored or handed-over coordinator session (`restore.rs`,
/// `chief/session.rs`), replacing any stale row at `to` and removing `from`'s row.
/// Never promotes pending rules to confirmed, and clears stale confirmation card tags on any
/// unconfirmed rule so a closed session's `Q<n>` tag can never collide with a new card on the
/// restored session.
pub fn carry_standing_rules(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), Error> {
    carry_standing_rules_inner(db, from, to, false)
}

/// Moves standing rules with an in-place chat move (`agents/drafts.rs`, `no_project/upgrade.rs`),
/// replacing any stale row at `to` and removing `from`'s row while keeping active `confirm_tag`
/// pointers so open confirmation cards that moved with the chat stay clickable.
pub fn move_standing_rules(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
) -> Result<(), Error> {
    carry_standing_rules_inner(db, from, to, true)
}

fn carry_standing_rules_inner(
    db: &Connection,
    from: &SessionKey,
    to: &SessionKey,
    keep_confirm_tags: bool,
) -> Result<(), Error> {
    if from == to {
        return Ok(());
    }
    let mut existing = read_store(db, from);
    db.execute("DELETE FROM metadata WHERE key = ?1", [storage_key(to)])
        .map_err(sql_error)?;
    db.execute("DELETE FROM metadata WHERE key = ?1", [storage_key(from)])
        .map_err(sql_error)?;
    if existing.rules.is_empty() {
        return Ok(());
    }
    for rule in &mut existing.rules {
        if !rule.confirmed {
            if keep_confirm_tags {
                if !rule.confirm_session_id.is_empty() && rule.confirm_session_id == from.1 {
                    rule.confirm_session_id = to.1.clone();
                }
            } else {
                rule.confirm_tag.clear();
                rule.confirmed_at.clear();
            }
        }
    }
    write_store(db, to, &existing)?;
    Ok(())
}

/// Sanitizes a standing rules list submitted inside an agent Control Panel proposal (`op:
/// "propose"`), so an agent can never flip an existing pending rule to `confirmed: true` or
/// smuggle an elevated/triggered rule as pre-confirmed.
pub fn sanitize_agent_proposed_rules(
    db: &Connection,
    coord: &SessionKey,
    proposed: &mut [StandingRule],
) {
    let existing = read_store(db, coord).rules;
    for rule in proposed.iter_mut() {
        let matched = existing.iter().find(|e| {
            (!rule.id.trim().is_empty() && e.id.eq_ignore_ascii_case(rule.id.trim()))
                || (e.when == rule.when && e.text.eq_ignore_ascii_case(rule.text.trim()))
        });
        match matched {
            Some(prev) if !prev.confirmed => {
                rule.confirmed = false;
                rule.confirm_tag = prev.confirm_tag.clone();
                rule.confirmed_at.clear();
            }
            Some(prev)
                if prev.when == rule.when && prev.text.eq_ignore_ascii_case(rule.text.trim()) =>
            {
                rule.confirmed = prev.confirmed;
                rule.confirm_tag = prev.confirm_tag.clone();
                rule.confirmed_at = prev.confirmed_at.clone();
            }
            _ => {
                let needs = rule_needs_confirmation(rule.when, &rule.text);
                rule.confirmed = !needs;
                rule.confirm_tag.clear();
                if needs {
                    rule.confirmed_at.clear();
                }
            }
        }
    }
}

/// Validates and normalizes an owner-submitted rule list (from Control panel or mobile Memory
/// sheet).
///
/// CDXC:Coordinators 2026-12-13 FIX (W218 review B2):
/// Unchanged pending rules (`!existing.confirmed`, same trigger and text, incoming `confirmed ==
/// false`) MUST stay pending with their `confirm_tag` intact so unrelated Control Panel saves or
/// applying an agent proposal never silently activates unshown pending rules. Editing a pending
/// rule's text/trigger, explicitly setting `confirmed: true`, or adding a new owner rule activates
/// it and drops any stale confirmation card. Returns `(saved_rules, stale_confirm_tags)`.
pub fn save_owner_standing_rules(
    db: &Connection,
    coord: &SessionKey,
    incoming: Vec<StandingRule>,
    from_proposal: bool,
) -> Result<(Vec<StandingRule>, Vec<String>), Error> {
    let mut store = read_store(db, coord);
    let old_rules = store.rules.clone();
    let now = now_iso();
    let mut next_rules: Vec<StandingRule> = Vec::new();
    let mut kept_pending_tags: std::collections::HashSet<String> = std::collections::HashSet::new();
    for raw in incoming {
        let trimmed = raw.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().count() > MAX_STANDING_RULE_CHARS {
            return Err(bad(format!(
                "Keep each standing rule under {MAX_STANDING_RULE_CHARS} characters."
            )));
        }
        // Deduplicate exact `(when, text)` pairs case-insensitively.
        if next_rules
            .iter()
            .any(|e| e.when == raw.when && e.text.eq_ignore_ascii_case(&trimmed))
        {
            continue;
        }
        let existing_match = if !raw.id.trim().is_empty() {
            old_rules
                .iter()
                .find(|e| e.id.eq_ignore_ascii_case(raw.id.trim()))
        } else {
            old_rules
                .iter()
                .find(|e| e.when == raw.when && e.text.eq_ignore_ascii_case(&trimmed))
        };
        let id = if let Some(prev) = existing_match {
            prev.id.clone()
        } else if raw.id.trim().is_empty() {
            store.next_id = store.next_id.saturating_add(1).max(1);
            format!("SR{}", store.next_id)
        } else {
            let clean_id = raw.id.trim().to_ascii_uppercase();
            if let Some(num) = clean_id
                .strip_prefix("SR")
                .and_then(|n| n.parse::<u64>().ok())
            {
                store.next_id = store.next_id.max(num);
            }
            clean_id
        };
        let created_at = if let Some(prev) = existing_match {
            if prev.created_at.trim().is_empty() {
                now.clone()
            } else {
                prev.created_at.clone()
            }
        } else if raw.created_at.trim().is_empty() {
            now.clone()
        } else {
            raw.created_at
        };
        let unchanged_pending = existing_match.is_some_and(|prev| {
            !prev.confirmed
                && prev.when == raw.when
                && prev.text.eq_ignore_ascii_case(&trimmed)
                && !raw.confirmed
        });
        let proposal_unconfirmed_new = from_proposal
            && existing_match.is_none()
            && !raw.confirmed
            && rule_needs_confirmation(raw.when, &trimmed);
        if unchanged_pending {
            let tag = existing_match
                .map(|prev| prev.confirm_tag.clone())
                .unwrap_or_default();
            if !tag.is_empty() {
                kept_pending_tags.insert(tag.to_ascii_uppercase());
            }
            next_rules.push(StandingRule {
                id,
                when: raw.when,
                text: trimmed,
                confirmed: false,
                confirm_tag: tag,
                confirm_session_id: String::new(),
                created_at,
                confirmed_at: String::new(),
            });
        } else if proposal_unconfirmed_new {
            next_rules.push(StandingRule {
                id,
                when: raw.when,
                text: trimmed,
                confirmed: false,
                confirm_tag: String::new(),
                confirm_session_id: String::new(),
                created_at,
                confirmed_at: String::new(),
            });
        } else {
            let confirmed_at = existing_match
                .filter(|prev| prev.confirmed && !prev.confirmed_at.trim().is_empty())
                .map(|prev| prev.confirmed_at.clone())
                .unwrap_or_else(|| now.clone());
            next_rules.push(StandingRule {
                id,
                when: raw.when,
                text: trimmed,
                confirmed: true,
                confirm_tag: String::new(),
                confirm_session_id: String::new(),
                created_at,
                confirmed_at,
            });
        }
    }
    if next_rules.len() > MAX_STANDING_RULES.max(old_rules.len()) {
        return Err(bad(format!(
            "At most {MAX_STANDING_RULES} standing rules are allowed per coordinator so every rule stays sharp."
        )));
    }
    let stale_confirm_tags: Vec<String> = old_rules
        .iter()
        .filter(|r| !r.confirmed && !r.confirm_tag.is_empty())
        .filter(|r| !kept_pending_tags.contains(&r.confirm_tag.to_ascii_uppercase()))
        .map(|r| r.confirm_tag.clone())
        .collect();
    store.rules = next_rules.clone();
    write_store(db, coord, &store)?;
    Ok((next_rules, stale_confirm_tags))
}

/// Validates a draft standing rules list without writing (used by Control Panel `Draft::parse`).
/// `now` is how many there are: one that came from another computer can have more than fit, with
/// those its project shared there, and has to stay savable (coordinator_move/records.rs).
pub fn validate_standing_rules(
    incoming: &[StandingRule],
    now: usize,
) -> Result<Vec<StandingRule>, Error> {
    let mut out = Vec::new();
    for raw in incoming {
        let trimmed = raw.text.split_whitespace().collect::<Vec<_>>().join(" ");
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().count() > MAX_STANDING_RULE_CHARS {
            return Err(bad(format!(
                "Keep each standing rule under {MAX_STANDING_RULE_CHARS} characters."
            )));
        }
        let mut item = raw.clone();
        item.text = trimmed;
        out.push(item);
    }
    if out.len() > MAX_STANDING_RULES.max(now) {
        return Err(bad(format!(
            "At most {MAX_STANDING_RULES} standing rules are allowed per coordinator."
        )));
    }
    Ok(out)
}

/// Adds one standing rule (`ghostex coordinator rule add`).
/// Returns `(rule, needs_confirmation)`.
pub fn add_standing_rule(
    db: &Connection,
    coord: &SessionKey,
    when: RuleTrigger,
    raw_text: &str,
    owner_caller: bool,
) -> Result<(StandingRule, bool), Error> {
    let text = clean_rule_text(raw_text)?;
    let mut store = read_store(db, coord);
    if let Some(existing) = store
        .rules
        .iter()
        .find(|r| r.when == when && r.text.eq_ignore_ascii_case(&text))
    {
        return Ok((existing.clone(), !existing.confirmed));
    }
    if store.rules.len() >= MAX_STANDING_RULES {
        return Err(bad(format!(
            "At most {MAX_STANDING_RULES} standing rules are allowed. Remove or edit an older rule first."
        )));
    }
    let needs_confirm = !owner_caller && rule_needs_confirmation(when, &text);
    store.next_id = store.next_id.saturating_add(1).max(1);
    let now = now_iso();
    let rule = StandingRule {
        id: format!("SR{}", store.next_id),
        when,
        text,
        confirmed: !needs_confirm,
        confirm_tag: String::new(),
        confirm_session_id: String::new(),
        created_at: now.clone(),
        confirmed_at: if needs_confirm { String::new() } else { now },
    };
    store.rules.push(rule.clone());
    write_store(db, coord, &store)?;
    Ok((rule, needs_confirm))
}

/// Description of a pending rule's "Save standing rule?" card. `restore_rejected_rule` reads the
/// `When:`, `Rule:`, and optional `Scope:` lines back, so each stays on one line of its own.
pub fn confirm_card_detail(rule: &StandingRule) -> String {
    confirm_card_detail_for(rule, false)
}

pub fn confirm_card_detail_for(rule: &StandingRule, shared: bool) -> String {
    if shared {
        format!(
            "{}\n\nWhen: {}\n\nRule: {}\n\nClick Confirm rule to activate this standing rule for every coordinator in this project, or Reject to discard it. Hard safety guards (real running UI approval before merge, serial health-checked restarts, sign-in safety checks, and Autopilot draft-only locks) always stay enforced.",
            super::project_shared::SHARED_RULE_SCOPE_LINE,
            rule.when.label(),
            rule.text
        )
    } else {
        format!(
            "When: {}\n\nRule: {}\n\nClick Confirm rule to activate this standing rule for this coordinator, or Reject to discard it. Hard safety guards (real running UI approval before merge, serial health-checked restarts, sign-in safety checks, and Autopilot draft-only locks) always stay enforced.",
            rule.when.label(),
            rule.text
        )
    }
}

/// Stores the 1-click confirmation card tag (`Q<n>`) on a newly added pending rule.
pub fn attach_confirm_tag(db: &Connection, coord: &SessionKey, rule_id: &str, tag: &str) {
    let mut store = read_store(db, coord);
    if let Some(rule) = store
        .rules
        .iter_mut()
        .find(|r| r.id.eq_ignore_ascii_case(rule_id))
    {
        rule.confirm_tag = tag.to_ascii_uppercase();
        let _ = write_store(db, coord, &store);
    }
}

/// Removes one standing rule by ID (`SR1`) or 1-based index.
/// Agents may only remove their own unconfirmed (pending) rules; removing an active
/// owner-confirmed rule requires an owner caller (W218 review L2).
pub fn remove_standing_rule(
    db: &Connection,
    coord: &SessionKey,
    selector: &str,
    owner_caller: bool,
) -> Result<Option<StandingRule>, Error> {
    let sel = selector.trim();
    if sel.is_empty() {
        return Err(bad(
            "Name the standing rule ID to remove (for example SR1).",
        ));
    }
    let mut store = read_store(db, coord);
    let pos = store
        .rules
        .iter()
        .position(|r| r.id.eq_ignore_ascii_case(sel))
        .or_else(|| {
            let num = sel.parse::<usize>().ok().filter(|n| *n > 0)?;
            if store.rules.iter().any(|r| !r.id.trim().is_empty()) {
                let sr = format!("SR{num}");
                store
                    .rules
                    .iter()
                    .position(|r| r.id.eq_ignore_ascii_case(&sr))
            } else {
                num.checked_sub(1).filter(|idx| *idx < store.rules.len())
            }
        });
    let Some(idx) = pos else {
        return Ok(None);
    };
    if store.rules[idx].confirmed && !owner_caller {
        return Err(Error {
            code: "forbidden",
            message: "Only the user can remove an active standing rule. Ask the user or edit it in Control panel > Memory.".to_string(),
        });
    }
    let removed = store.rules.remove(idx);
    write_store(db, coord, &store)?;
    Ok(Some(removed))
}

/// Restores a rejected/dismissed standing rule back to pending when the owner presses Inbox Undo
/// (`op: "restore"`) on a `"Save standing rule?"` card (W218 review L3).
pub fn restore_rejected_rule(
    db: &Connection,
    coord: &SessionKey,
    tag: &str,
    title: &str,
    detail: &str,
) -> bool {
    if title.trim() != "Save standing rule?" {
        return false;
    }
    let tag_upper = tag.trim().to_ascii_uppercase();
    if tag_upper.is_empty() {
        return false;
    }
    let mut when_raw = None;
    let mut rule_text = None;
    let mut is_shared = false;
    for line in detail.lines() {
        let trimmed = line.trim();
        if trimmed == super::project_shared::SHARED_RULE_SCOPE_LINE {
            is_shared = true;
        } else if let Some(rest) = trimmed.strip_prefix("When:") {
            when_raw = Some(rest.trim());
        } else if let Some(rest) = trimmed.strip_prefix("Rule:") {
            rule_text = Some(rest.trim());
        }
    }
    let (Some(w_raw), Some(r_text)) = (when_raw, rule_text) else {
        return false;
    };
    let Ok(when) = RuleTrigger::parse(w_raw) else {
        return false;
    };
    let Ok(clean) = clean_rule_text(r_text) else {
        return false;
    };
    if is_shared {
        return super::project_shared::restore_rejected_shared_rule(
            db, &coord.0, &coord.1, &tag_upper, when, clean,
        );
    }
    let mut store = read_store(db, coord);
    if store.rules.iter().any(|r| {
        r.confirm_tag.eq_ignore_ascii_case(&tag_upper)
            || (r.when == when && r.text.eq_ignore_ascii_case(&clean))
    }) {
        return false;
    }
    if store.rules.len() >= MAX_STANDING_RULES {
        return false;
    }
    store.next_id = store.next_id.saturating_add(1).max(1);
    store.rules.push(StandingRule {
        id: format!("SR{}", store.next_id),
        when,
        text: clean,
        confirmed: false,
        confirm_tag: tag_upper,
        confirm_session_id: String::new(),
        created_at: now_iso(),
        confirmed_at: String::new(),
    });
    write_store(db, coord, &store).is_ok()
}

/// Whether an answer on a rule's card saves the rule. A `note` beside Confirm that is no yes itself
/// asks for another rule, so this one is not saved and the coordinator reads the note.
pub(super) fn confirms_rule(outcome: &str, answer: &str, note: &str) -> bool {
    let answer = answer.trim().to_ascii_lowercase();
    outcome == "answered"
        && (answer.starts_with("confirm")
            || answer.starts_with("approve")
            || answer.starts_with("yes")
            || answer == "ok"
            || answer == "done")
        && super::note_agrees(note)
}

/// Handles a 1-click Confirm / Reject / Dismiss answer on a standing-rule confirmation card.
/// Activating (`confirmed = true`) is strictly limited to `owner_caller == true` (W218 review B1);
/// non-owner callers can only dismiss/reject a pending rule.
/// Returns `Some((rule_id, activated))` if `tag` belonged to a pending standing rule.
pub fn handle_confirm_answer(
    db: &Connection,
    coord: &SessionKey,
    tag: &str,
    outcome: &str,
    answer: &str,
    note: &str,
    owner_caller: bool,
) -> Option<(String, bool)> {
    let tag_upper = tag.trim().to_ascii_uppercase();
    if tag_upper.is_empty() {
        return None;
    }
    let mut store = read_store(db, coord);
    let Some(idx) = store
        .rules
        .iter()
        .position(|r| !r.confirmed && r.confirm_tag.eq_ignore_ascii_case(&tag_upper))
    else {
        return super::project_shared::handle_shared_confirm_answer(
            db,
            &coord.0,
            &coord.1,
            &tag_upper,
            outcome,
            answer,
            note,
            owner_caller,
        );
    };
    let wants_confirm = confirms_rule(outcome, answer, note);
    if wants_confirm && !owner_caller {
        return None;
    }
    let confirmed = wants_confirm && owner_caller;
    let rule_id = store.rules[idx].id.clone();
    let kept = confirmed.then(|| {
        let rule = &mut store.rules[idx];
        rule.confirmed = true;
        rule.confirm_tag.clear();
        rule.confirmed_at = now_iso();
        rule.clone()
    });
    if kept.is_none() {
        store.rules.remove(idx);
    }
    let saved = super::playbook::in_write_transaction(db, |db| {
        write_store(db, coord, &store)?;
        if let Some(rule) = &kept {
            // The rule counts also when Latest changes can't list it.
            let _ = super::control::note_kept_rule(db, coord, rule, false);
        }
        Ok(())
    });
    Some((rule_id, confirmed && saved.is_ok()))
}

/// Formats the active standing-rule block injected right inside a trigger wakeup message so the
/// coordinator sees ONLY the matching rule(s) at the exact moment the event fires.
pub fn matching_wakeup_block(
    db: &Connection,
    coord: &SessionKey,
    trigger: RuleTrigger,
    item_ref: Option<&str>,
    item_title: Option<&str>,
    requested_target: Option<&str>,
) -> Option<String> {
    let rules = active_rules_for_trigger(db, coord, trigger);
    let unmet_target = matches!(trigger, RuleTrigger::AfterMerge)
        .then(|| {
            requested_target
                .map(str::trim)
                .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("main"))
        })
        .flatten();
    if rules.is_empty() && unmet_target.is_none() {
        return None;
    }
    let subject = match (item_ref, item_title) {
        (Some(r), Some(t)) if !r.is_empty() && !t.is_empty() => format!(" for {r} (\"{t}\")"),
        (Some(r), _) if !r.is_empty() => format!(" for {r}"),
        _ => String::new(),
    };
    let mut lines: Vec<String> = Vec::new();
    if !rules.is_empty() {
        lines.push(format!(
            "Standing rules triggered ({}){subject}:",
            trigger.label()
        ));
        for rule in &rules {
            lines.push(format!("- [{}] {}", rule.id, rule.text));
        }
    }
    if let Some(target) = unmet_target {
        lines.push(format!(
            "Outcome target still unmet after merge to main{subject}: prioritize {target} first; do not hold {target} behind other machines or unrelated late fixes."
        ));
    }
    lines.push(
        "Follow these confirmed rules now while keeping real UI approval before merge, serial health-checked restarts, sign-in safety checks, and Autopilot draft-only locks intact."
            .to_string(),
    );
    Some(lines.join("\n"))
}

/// Formats active pinned rules (`always` and `before-done`) for `status` output and post-compaction
/// re-injection so compaction never erases standing rules.
pub fn pinned_rules_block(db: &Connection, coord: &SessionKey) -> Option<String> {
    let rules = active_standing_rules(db, coord);
    let pinned: Vec<&StandingRule> = rules
        .iter()
        .filter(|r| matches!(r.when, RuleTrigger::Always | RuleTrigger::BeforeDone))
        .collect();
    if pinned.is_empty() {
        return None;
    }
    let mut lines = vec!["Active standing rules (pinned):".to_string()];
    for rule in pinned {
        lines.push(format!(
            "- [{} | {}] {}",
            rule.id,
            rule.when.label(),
            rule.text
        ));
    }
    Some(lines.join("\n"))
}

/// Formats active `before-done` checklist lines for `item done` advisories.
pub fn before_done_checklist(db: &Connection, coord: &SessionKey) -> Vec<String> {
    active_rules_for_trigger(db, coord, RuleTrigger::BeforeDone)
        .into_iter()
        .map(|r| format!("[{}] {}", r.id, r.text))
        .collect()
}

/// Parses an optional JSON array of standing rules (from `/api/updateCoordinator` or
/// `/api/coordinatorControlPanel`).
pub fn parse_standing_rules_value(raw: &Value, now: usize) -> Result<Vec<StandingRule>, Error> {
    let list: Vec<StandingRule> = serde_json::from_value(raw.clone())
        .map_err(|e| bad(format!("Invalid standingRules list: {e}")))?;
    validate_standing_rules(&list, now)
}
