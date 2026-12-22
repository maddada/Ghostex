//! The effort levels a coordinator may run on, and the one it starts on: in its chat's effort
//! pickers, in `ghostex orchestrator options` and from `ghostex orchestrator create`.
//!
//! CDXC:Coordinators 2026-12-22 DECISION:
//! User, on the page showing Max and Ultracode opened up to coordinators: "ah it was just coordinators couldn't use these 2? ok please dim them when in coordinator and hover should explain not possible to use in a coordinator". A coordinator's Reasoning list shows the levels above XHigh (Max, Ultra, Ultracode) dimmed, a hover (a tap on the phone) says why, and they can't be picked. Supersedes hiding them (2026-10-17, 2026-10-29 and 2026-10-31) and the 2026-10-20 setting that brought them back (Every effort level in coordinator pickers, `orchestratorAllEfforts`), which is gone: a saved value is ignored.
//!
//! CDXC:Coordinators 2026-10-29 DECISION:
//! User: "allow picking medium here but default to high". An orchestrator starts on High.
//! SEE-ALSO: server/src/coordinators/setup_options.rs (`ghostex orchestrator options`), server/src/coordinators/role.rs (`default_orchestrator_effort`), server/src/session_chat_read.rs (`allOrchestratorEfforts`, which phones on an older chat core read: off, they hide these levels), server/src/agent_model_pins.rs (`apply_coordinator_choice`).

/// Levels no orchestrator may run on.
const BEYOND_ORCHESTRATOR: [&str; 3] = ["max", "ultra", "ultracode"];

/// What a level's row says on hover when an orchestrator can't run on it.
pub const UNAVAILABLE_TEXT: &str = "Can't be used in a coordinator.";

/// True when an orchestrator may run on `effort`.
pub fn orchestrator_may_use(effort: &str) -> bool {
    !BEYOND_ORCHESTRATOR.contains(&effort)
}

/// The level an orchestrator starts on out of `efforts` (an agent's levels, in any order): High,
/// or Medium when it has no High, else its highest level below Max.
///
/// CDXC:Coordinators 2026-12-04 WHY:
/// GitHub #1165: OpenCode lists a model's variants in its own order (`[high, low, max]`), so the highest level is found by rank; a list with a level of unknown rank keeps its order.
pub fn default_orchestrator_effort<T: AsRef<str>>(efforts: &[T]) -> Option<String> {
    let mut starts: Vec<&str> = efforts
        .iter()
        .map(AsRef::as_ref)
        .filter(|effort| orchestrator_may_use(effort))
        .collect();
    if let Some(level) = ["high", "medium"]
        .into_iter()
        .find(|level| starts.contains(level))
    {
        return Some(level.to_string());
    }
    if starts.iter().all(|effort| effort_rank(effort).is_some()) {
        starts.sort_by_key(|effort| effort_rank(effort));
    }
    starts.last().map(|effort| effort.to_string())
}

/// Where a level below Max sits, lowest first; `None` for a level Ghostex does not know.
fn effort_rank(effort: &str) -> Option<usize> {
    ["none", "off", "minimal", "low", "medium", "high", "xhigh"]
        .iter()
        .position(|level| *level == effort)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_on_high_or_the_highest_level_at_or_below_it() {
        let start = |efforts: &[&str]| default_orchestrator_effort(efforts);
        let high = Some("high".to_string());
        assert_eq!(
            start(&["low", "medium", "high", "xhigh", "max", "ultracode"]),
            high
        );
        assert_eq!(start(&["low", "medium", "high", "xhigh", "ultra"]), high);
        assert_eq!(start(&["low", "medium", "high"]), high);
        // OpenCode's own order (GitHub #1165).
        assert_eq!(start(&["high", "low", "max"]), high);
        // No High: Medium; no Medium or High: the highest level below Max.
        assert_eq!(
            start(&["low", "medium", "xhigh"]).as_deref(),
            Some("medium")
        );
        assert_eq!(start(&["xhigh", "low", "max"]).as_deref(), Some("xhigh"));
        assert_eq!(start(&["max", "ultracode"]), None);
        assert_eq!(start(&[]), None);
    }
}
