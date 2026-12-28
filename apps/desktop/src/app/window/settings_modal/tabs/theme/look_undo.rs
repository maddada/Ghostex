//! The Themes pop-up's Undo: what the look's settings were before each change, step by step.
//!
//! CDXC:Theming 2026-12-28 WHY:
//! Undo compares the settings a look is made of before and after each change, instead of each control recording itself: a theme gxserver applies, a slider drag and a Go back are then all one step without any of them knowing about Undo.
use super::super::super::store::SettingsValues;
use super::base_theme::SetupThemes;
use super::user_themes::{
    BEFORE_TRYING_KEY, NOT_IN_A_THEME, SAVED_THEMES_KEY, same_value, theme_keys,
};
use ghostex_settings_catalog::setups;
use serde_json::{Map, Value};
use std::time::Duration;
use web_time::Instant;

/// Changes this close together are one Undo step: a slider drag, or a theme's settings arriving.
pub(super) const ONE_STEP: Duration = Duration::from_millis(900);
const MAX_STEPS: usize = 25;
/// A change of more settings than this is a whole theme, which joins the step it arrives in.
const WHOLE_THEME: usize = 5;

/// What Undo puts back: the settings one change replaced, and the themes the setups were made from.
pub(super) struct Step {
    pub(super) before: Map<String, Value>,
    pub(super) themes: SetupThemes,
}

/// What just happened to the look.
pub(super) enum LookChange {
    Nothing,
    /// A theme is about to be applied: the look on screen was kept for Go back.
    TrialStarted,
    /// Keep <name>: the look from before trying was forgotten.
    TrialKept,
    /// Go back: the look from before trying is on screen again.
    WentBack,
    /// A whole theme arrived, changing these settings.
    WholeTheme(Vec<String>),
    /// Some settings changed.
    Tweaked,
}

/// The look's settings before each change, newest last.
pub(super) struct LookUndo {
    keys: Vec<String>,
    seen: SettingsValues,
    steps: Vec<Step>,
    changed_at: Option<Instant>,
    /// While Some, every change is part of one step (Reset saves in more than one go); whether
    /// that step is there yet.
    one_step: Option<bool>,
}

impl LookUndo {
    pub(super) fn new(seen: SettingsValues) -> Self {
        // The rows name a setting kept once per setup by its dark key; its light-mode twin is as
        // much part of the look. So are the pictures and videos picked here, which a saved theme
        // leaves out.
        let mut keys = theme_keys();
        let twins = setups::SETUP_SPLIT_KEYS
            .iter()
            .flat_map(|(dark, light)| [*dark, *light]);
        let files = NOT_IN_A_THEME
            .iter()
            .copied()
            .filter(|key| !matches!(*key, SAVED_THEMES_KEY | "popUpSeconds"));
        for key in twins.chain(files).chain([BEFORE_TRYING_KEY]) {
            if !keys.iter().any(|known| known == key) {
                keys.push(key.to_string());
            }
        }
        Self {
            keys,
            seen,
            steps: Vec::new(),
            changed_at: None,
            one_step: None,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// From here until `end_one_step`, all changes are one step of their own.
    pub(super) fn begin_one_step(&mut self) {
        self.one_step = Some(false);
    }

    pub(super) fn end_one_step(&mut self) {
        self.one_step = None;
    }

    /// The settings are `now`: keeps what the look's settings were, as a step of its own or with
    /// the one still going on. `themes`: what the setups were made from until now.
    pub(super) fn note(&mut self, now: SettingsValues, themes: &SetupThemes) -> LookChange {
        if now.is(&self.seen) {
            return LookChange::Nothing;
        }
        let before: Map<String, Value> = self
            .keys
            .iter()
            .filter_map(|key| {
                let old = self.seen.value(key);
                (!same_value(&old, &now.value(key))).then(|| (key.clone(), old))
            })
            .collect();
        let kept_now = !now.value(BEFORE_TRYING_KEY).is_null();
        if before.len() == 1 && before.contains_key(BEFORE_TRYING_KEY) {
            // The look was kept because a theme is about to be applied: the theme's own settings
            // follow and take this along in their step. Keep <name> alone changes nothing to undo.
            if kept_now {
                return LookChange::TrialStarted;
            }
            self.seen = now;
            return LookChange::TrialKept;
        }
        self.seen = now;
        if before.is_empty() {
            return LookChange::Nothing;
        }
        let change = if before.contains_key(BEFORE_TRYING_KEY) && !kept_now {
            LookChange::WentBack
        } else if before.len() > WHOLE_THEME {
            LookChange::WholeTheme(before.keys().cloned().collect())
        } else {
            LookChange::Tweaked
        };
        let recent = self
            .changed_at
            .replace(Instant::now())
            .is_some_and(|at| at.elapsed() < ONE_STEP);
        let joins = |step: &Step| match self.one_step {
            Some(started) => started,
            None => {
                recent
                    && (before.len() > WHOLE_THEME
                        || before.keys().all(|key| step.before.contains_key(key)))
            }
        };
        if self.steps.last().is_some_and(joins) {
            if let Some(step) = self.steps.last_mut() {
                for (key, value) in before {
                    step.before.entry(key).or_insert(value);
                }
            }
        } else {
            if self.steps.len() == MAX_STEPS {
                self.steps.remove(0);
            }
            self.steps.push(Step {
                before,
                themes: themes.clone(),
            });
        }
        if let Some(started) = &mut self.one_step {
            *started = true;
        }
        change
    }

    /// The newest step that still changes something.
    pub(super) fn take(&mut self) -> Option<Step> {
        self.changed_at = None;
        self.one_step = None;
        while let Some(step) = self.steps.pop() {
            if step
                .before
                .iter()
                .any(|(key, value)| !same_value(value, &self.seen.value(key)))
            {
                return Some(step);
            }
        }
        None
    }

    /// The settings are `now` because of Undo itself.
    pub(super) fn undone(&mut self, now: SettingsValues) {
        self.seen = now;
    }
}
