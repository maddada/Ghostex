//! The Two-Mode Customize Coordinator modal opened from Settings > Coordinators:
//! - Scope selector: `All projects (default)` or any non-worktree project (worktrees inherit
//!   their parent repo).
//! - 2-way Mode switch: `Ghostex Coordinator` (override shipped v2 playbook sections in place,
//!   append extra & worker rules, tune guards while untouched sections keep v2 updates) vs
//!   `Custom Coordinator` (write your own coordinator + worker prompts, opt into Work items,
//!   Inbox & Live pages, Auto-heal, and guards; wire/protocol framing always stays protected).
//! - Inline editing plus optional `"Edit as files"` markdown sync (`~/.config/ghostex/coordinator/`
//!   or `<project>/.ghostex/coordinator/`) with live reload.
//!
//! CDXC:Coordinators 2026-12-12 DECISION (Q1108-Q1111):
//! User chose `two-mode-modal`, `inline-plus-files`, `minimal-opt-in`, and
//! `consolidate-into-modal`, replacing the split Playbook sheets and buried Power User Flags >
//! Checks per project section with one consolidated "Customize coordinator" row in
//! Settings > Coordinators.
use super::super::super::super::new_coordinator_modal::old_copy_places;
use super::super::super::catalog::SettingOption;
use super::super::super::fields::SettingsPage;
use gpui::{Entity, FocusHandle, Subscription};
use gpui_component::input::TextareaState;
use serde_json::Value;
use std::collections::BTreeMap;
use std::time::Duration;

pub(super) const RPC_TIMEOUT: Duration = Duration::from_secs(15);
pub(super) const SWITCH_ARM_TIMEOUT: Duration = Duration::from_secs(4);
pub(super) const USE_GHOSTEX: &str = "Use Ghostex's Playbook";
pub(super) const USE_GHOSTEX_CONFIRM: &str = "Click again to switch";
pub(super) const ALL_PROJECTS_VALUE: &str = "__all_projects__";
pub(super) const LINE_CHOICES: [usize; 6] = [8, 12, 16, 24, 40, 60];
pub(super) const CHAR_CHOICES: [usize; 7] = [600, 1_000, 1_500, 2_000, 3_000, 5_000, 8_000];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CoordinatorModeKind {
    Ghostex,
    Custom,
}

impl CoordinatorModeKind {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Ghostex => "ghostex",
            Self::Custom => "custom",
        }
    }

    pub(super) fn parse(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case("custom") {
            Self::Custom
        } else {
            Self::Ghostex
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CustomizePane {
    Section(String),
    ExtraRules,
    WorkerRules,
    Guards,
    CustomCoordinator,
    CustomWorker,
    FeaturesAndGuards,
    Preview,
}

impl CustomizePane {
    pub(super) fn is_text_pane(&self) -> bool {
        matches!(
            self,
            Self::Section(_)
                | Self::ExtraRules
                | Self::WorkerRules
                | Self::CustomCoordinator
                | Self::CustomWorker
        )
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct PlaybookSectionItem {
    pub(super) id: String,
    pub(super) heading: String,
    pub(super) default_text: String,
    pub(super) text: String,
    pub(super) overridden: bool,
    pub(super) default_changed: bool,
    pub(super) orphaned: bool,
}

impl PlaybookSectionItem {
    pub(super) fn from_value(value: &Value) -> Option<Self> {
        let id = value.get("id")?.as_str()?.trim().to_string();
        if id.is_empty() {
            return None;
        }
        let heading = value
            .get("heading")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .unwrap_or(&id)
            .to_string();
        Some(Self {
            id,
            heading,
            default_text: value
                .get("defaultText")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            text: value
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            overridden: value.get("overridden").and_then(Value::as_bool) == Some(true),
            default_changed: value.get("defaultChanged").and_then(Value::as_bool) == Some(true),
            orphaned: value.get("orphaned").and_then(Value::as_bool) == Some(true),
        })
    }
}

#[derive(Clone, Debug)]
pub(super) struct CustomizeLoaded {
    pub(super) scope_project_id: Option<String>,
    pub(super) customized_project_ids: Vec<String>,
    pub(super) sections: Vec<PlaybookSectionItem>,
    pub(super) old_copies: Vec<String>,
    pub(super) mode: CoordinatorModeKind,
    pub(super) inherits_mode: bool,
    pub(super) has_project_overrides: bool,
    pub(super) custom_coordinator_prompt: String,
    pub(super) worker_rules: String,
    pub(super) extra_rules: String,
    pub(super) reply_length_check: bool,
    pub(super) reply_max_lines: Option<usize>,
    pub(super) reply_max_chars: Option<usize>,
    pub(super) reminders: bool,
    pub(super) block_subagents: bool,
    pub(super) work_items: bool,
    pub(super) inbox_and_pages: bool,
    pub(super) auto_heal: bool,
    pub(super) files_dir: String,
    pub(super) files_enabled: bool,
    pub(super) files_exists: bool,
    pub(super) effective_preview: String,
    pub(super) summary_badge: String,
    pub(super) minimal_coordinator_starter: String,
    pub(super) minimal_worker_starter: String,
    pub(super) shipped_full_playbook: String,
}

impl CustomizeLoaded {
    pub(super) fn from_view(view: &Value) -> Self {
        let sections: Vec<PlaybookSectionItem> = view["sections"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(PlaybookSectionItem::from_value)
                    .collect()
            })
            .unwrap_or_default();
        let cust = &view["customize"];
        let mode = cust["mode"]
            .as_str()
            .map(CoordinatorModeKind::parse)
            .unwrap_or(CoordinatorModeKind::Ghostex);
        let mode_default_guard = mode == CoordinatorModeKind::Ghostex;
        let guards = &cust["guards"];
        let features = &cust["features"];
        let files = &cust["files"];
        let extra_rules = cust["extraRules"]
            .as_str()
            .or_else(|| view["overrides"]["text"].as_str())
            .unwrap_or_default()
            .trim()
            .to_string();
        let summary_badge = cust["summaryBadge"]
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| {
                let overridden = sections.iter().filter(|s| s.overridden).count();
                if mode == CoordinatorModeKind::Custom {
                    "Custom Coordinator · All projects".to_string()
                } else if overridden > 0 {
                    if overridden == 1 {
                        ghostex_i18n::tr("Ghostex Coordinator v2 · 1 section edited").to_string()
                    } else {
                        ghostex_i18n::tr_args(
                            "Ghostex Coordinator v2 · {count} sections edited",
                            &[("count", &overridden.to_string())],
                        )
                    }
                } else if !extra_rules.is_empty() {
                    "Ghostex Coordinator v2 · extra rules".to_string()
                } else {
                    "Ghostex Coordinator v2 · Default".to_string()
                }
            });
        let shipped_full_playbook = sections
            .iter()
            .filter(|s| !s.orphaned)
            .map(|s| {
                let body = if s.default_text.is_empty() {
                    s.text.as_str()
                } else {
                    s.default_text.as_str()
                };
                format!("## {}\n\n{}", s.heading, body.trim())
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let effective_preview = cust["effectivePreview"]
            .as_str()
            .or_else(|| view["effectiveText"].as_str())
            .unwrap_or_default()
            .to_string();
        let customized_project_ids = cust["customizedProjectIds"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let parse_usize = |val: &Value| {
            val.as_u64()
                .or_else(|| {
                    val.as_f64()
                        .filter(|n| n.is_finite() && *n >= 1.0)
                        .map(|n| n.round() as u64)
                })
                .map(|n| n as usize)
        };
        Self {
            scope_project_id: cust["projectId"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            customized_project_ids,
            sections,
            old_copies: old_copy_places(view),
            mode,
            inherits_mode: cust["inheritsMode"].as_bool() == Some(true),
            has_project_overrides: cust["hasProjectOverrides"].as_bool() == Some(true),
            custom_coordinator_prompt: cust["customCoordinatorPrompt"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_string(),
            worker_rules: cust["workerRules"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_string(),
            extra_rules,
            reply_length_check: guards["replyLengthCheck"]
                .as_bool()
                .unwrap_or(mode_default_guard),
            reply_max_lines: parse_usize(&guards["replyMaxLines"]),
            reply_max_chars: parse_usize(&guards["replyMaxChars"]),
            reminders: guards["reminders"].as_bool().unwrap_or(mode_default_guard),
            block_subagents: guards["blockSubagents"]
                .as_bool()
                .unwrap_or(mode_default_guard),
            work_items: features["workItems"].as_bool().unwrap_or(true),
            inbox_and_pages: features["inboxAndPages"].as_bool().unwrap_or(true),
            auto_heal: features["autoHeal"].as_bool().unwrap_or(true),
            files_dir: files["dir"].as_str().unwrap_or_default().to_string(),
            files_enabled: files["enabled"].as_bool() == Some(true),
            files_exists: files["exists"].as_bool() == Some(true),
            effective_preview,
            summary_badge,
            minimal_coordinator_starter: cust["starters"]["minimalCoordinator"]
                .as_str()
                .unwrap_or(
                    "# Custom Coordinator\n\nYou coordinate work for this project. Answer short questions directly, start worker threads (`ghostex coordinator start-thread`) for larger coding or research tasks, and keep replies concise and direct.",
                )
                .to_string(),
            minimal_worker_starter: cust["starters"]["minimalWorker"]
                .as_str()
                .unwrap_or(
                    "Finish the assigned task cleanly, verify your changes, and return a concise summary of what changed, what you checked, and any caveats.",
                )
                .to_string(),
            shipped_full_playbook,
        }
    }

    pub(super) fn section(&self, id: &str) -> Option<&PlaybookSectionItem> {
        self.sections.iter().find(|s| s.id == id)
    }
}

#[derive(Clone, Debug)]
pub(super) struct CustomizeDraft {
    pub(super) mode: CoordinatorModeKind,
    pub(super) section_texts: BTreeMap<String, String>,
    pub(super) extra_rules: String,
    pub(super) worker_rules: String,
    pub(super) custom_coordinator_prompt: String,
    pub(super) reply_length_check: bool,
    pub(super) reply_max_lines: Option<usize>,
    pub(super) reply_max_chars: Option<usize>,
    pub(super) reminders: bool,
    pub(super) block_subagents: bool,
    pub(super) guards_touched: bool,
    pub(super) work_items: bool,
    pub(super) inbox_and_pages: bool,
    pub(super) auto_heal: bool,
}

impl Default for CustomizeDraft {
    fn default() -> Self {
        Self {
            mode: CoordinatorModeKind::Ghostex,
            section_texts: BTreeMap::new(),
            extra_rules: String::new(),
            worker_rules: String::new(),
            custom_coordinator_prompt: String::new(),
            reply_length_check: true,
            reply_max_lines: None,
            reply_max_chars: None,
            reminders: true,
            block_subagents: true,
            guards_touched: false,
            work_items: true,
            inbox_and_pages: true,
            auto_heal: true,
        }
    }
}

impl CustomizeDraft {
    pub(super) fn from_loaded(loaded: &CustomizeLoaded) -> Self {
        let mut section_texts = BTreeMap::new();
        for section in &loaded.sections {
            section_texts.insert(section.id.clone(), section.text.clone());
        }
        Self {
            mode: loaded.mode,
            section_texts,
            extra_rules: loaded.extra_rules.clone(),
            worker_rules: loaded.worker_rules.clone(),
            custom_coordinator_prompt: loaded.custom_coordinator_prompt.clone(),
            reply_length_check: loaded.reply_length_check,
            reply_max_lines: loaded.reply_max_lines,
            reply_max_chars: loaded.reply_max_chars,
            reminders: loaded.reminders,
            block_subagents: loaded.block_subagents,
            guards_touched: false,
            work_items: loaded.work_items,
            inbox_and_pages: loaded.inbox_and_pages,
            auto_heal: loaded.auto_heal,
        }
    }

    pub(super) fn text_for(&self, pane: &CustomizePane) -> String {
        match pane {
            CustomizePane::Section(id) => self.section_texts.get(id).cloned().unwrap_or_default(),
            CustomizePane::ExtraRules => self.extra_rules.clone(),
            CustomizePane::WorkerRules | CustomizePane::CustomWorker => self.worker_rules.clone(),
            CustomizePane::CustomCoordinator => self.custom_coordinator_prompt.clone(),
            CustomizePane::Guards | CustomizePane::FeaturesAndGuards | CustomizePane::Preview => {
                String::new()
            }
        }
    }

    pub(super) fn set_text_for(&mut self, pane: &CustomizePane, value: String) {
        match pane {
            CustomizePane::Section(id) => {
                self.section_texts.insert(id.clone(), value);
            }
            CustomizePane::ExtraRules => self.extra_rules = value,
            CustomizePane::WorkerRules | CustomizePane::CustomWorker => self.worker_rules = value,
            CustomizePane::CustomCoordinator => self.custom_coordinator_prompt = value,
            CustomizePane::Guards | CustomizePane::FeaturesAndGuards | CustomizePane::Preview => {}
        }
    }

    pub(super) fn live_preview(&self, loaded: Option<&CustomizeLoaded>) -> String {
        match self.mode {
            CoordinatorModeKind::Custom => {
                let starter = loaded
                    .map(|l| l.minimal_coordinator_starter.as_str())
                    .unwrap_or("# Custom Coordinator");
                let base = if self.custom_coordinator_prompt.trim().is_empty() {
                    starter
                } else {
                    self.custom_coordinator_prompt.trim()
                };
                let mut tools = vec![
                    "- Start worker threads with `ghostex coordinator start-thread --title \"<3 to 6 words>\" --task \"<brief>\"` and message running threads with `ghostex agents send <ref> \"<message>\"`."
                        .to_string(),
                ];
                if self.work_items {
                    tools.push(
                        "- Work items enabled: track work with `ghostex coordinator item now|step|wait|done|list` (`ghostex coordinator status`)."
                            .to_string(),
                    );
                }
                if self.inbox_and_pages {
                    tools.push(
                        "- Inbox & Live pages enabled: ask decisions with `ghostex needs-you add` or `ghostex visual build` + `ghostex show <file.html>`."
                            .to_string(),
                    );
                }
                format!("{base}\n\n## Ghostex tools\n{}", tools.join("\n"))
            }
            CoordinatorModeKind::Ghostex => {
                let Some(loaded) = loaded else {
                    return String::new();
                };
                let sections_unchanged = loaded.sections.iter().all(|s| {
                    self.section_texts
                        .get(&s.id)
                        .is_none_or(|draft| draft.trim() == s.text.trim())
                });
                if loaded.mode == CoordinatorModeKind::Ghostex
                    && sections_unchanged
                    && self.extra_rules.trim() == loaded.extra_rules.trim()
                    && !loaded.effective_preview.is_empty()
                {
                    return loaded.effective_preview.clone();
                }
                let mut parts: Vec<String> = Vec::new();
                for section in &loaded.sections {
                    if section.orphaned {
                        continue;
                    }
                    let text = self
                        .section_texts
                        .get(&section.id)
                        .map(String::as_str)
                        .unwrap_or(section.text.as_str())
                        .trim();
                    if !text.is_empty() {
                        parts.push(format!("## {}\n\n{}", section.heading, text));
                    }
                }
                if !self.extra_rules.trim().is_empty() {
                    parts.push(format!(
                        "## The user's overrides\n\n{}",
                        self.extra_rules.trim()
                    ));
                }
                if !self.worker_rules.trim().is_empty() {
                    parts.push(format!(
                        "## Worker thread rules\n\n{}",
                        self.worker_rules.trim()
                    ));
                }
                parts.join("\n\n")
            }
        }
    }
}

/// The text box grows up to this many lines, then it scrolls.
pub(super) const MOST_LINES: usize = 18;

pub(crate) struct CustomizeSheet {
    pub(super) focus: FocusHandle,
    pub(super) scope_project_id: Option<String>,
    pub(super) pane: CustomizePane,
    pub(super) loaded: Option<CustomizeLoaded>,
    pub(super) draft: CustomizeDraft,
    pub(super) input: Option<(Entity<TextareaState>, Subscription)>,
    pub(super) pending_text: Option<String>,
    pub(super) show_default_diff: bool,
    pub(super) loading: bool,
    pub(super) saving: bool,
    pub(super) error: Option<String>,
    pub(super) saved_note: Option<String>,
    pub(super) switch_armed: bool,
    pub(super) switch_generation: u64,
    pub(super) initial_preview_pane: Option<CustomizePane>,
    pub(super) initial_preview_mode: Option<CoordinatorModeKind>,
}

#[derive(Default)]
pub(crate) struct CustomizeCoordinatorState {
    pub(super) summary_badge: Option<String>,
    pub(super) old_copies: Vec<String>,
    pub(super) requested: bool,
    pub(super) sheet: Option<CustomizeSheet>,
}

impl CustomizeCoordinatorState {
    pub(crate) fn is_open(&self) -> bool {
        self.sheet.is_some()
    }
}

pub(crate) trait HasCustomizeCoordinator: SettingsPage + Sized {
    fn customize_coordinator(&mut self) -> &mut CustomizeCoordinatorState;
}

/// Non-worktree projects offered in the Scope dropdown (`hud["projectSettingsProjects"]`).
pub(super) fn scope_projects(hud: Option<&Value>) -> Vec<(String, String)> {
    hud.and_then(|hud| hud.get("projectSettingsProjects"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|project| {
            project
                .get("worktreeParentProjectId")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
        })
        .filter_map(|project| {
            let id = project.get("projectId")?.as_str()?.trim().to_string();
            let name = project
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .unwrap_or(&id)
                .to_string();
            (!id.is_empty()).then_some((id, name))
        })
        .collect()
}

pub(super) fn with_commas(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub(super) fn limit_options(
    choices: &[usize],
    current: Option<usize>,
    unit: &str,
) -> Vec<SettingOption> {
    let mut values: Vec<usize> = choices.to_vec();
    if let Some(current) = current.filter(|v| !values.contains(v)) {
        values.push(current);
        values.sort_unstable();
    }
    let mut options = vec![SettingOption {
        label: "Ghostex's limit".to_string(),
        value: "default".to_string(),
    }];
    options.extend(values.into_iter().map(|v| SettingOption {
        label: format!("{} {unit}", with_commas(v)),
        value: v.to_string(),
    }));
    options
}
