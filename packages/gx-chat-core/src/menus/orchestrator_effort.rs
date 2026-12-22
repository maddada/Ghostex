//! The effort level an orchestrator starts on: in the New Orchestrator dialog (desktop and phone)
//! and from `ghostex orchestrator create`. Its effort pickers list every level its agent and model
//! have, like any other chat's.
//!
//! CDXC:Coordinators 2026-12-22 DECISION:
//! User: "please we need to show max and ultracode here in ghostex like claude code does", of the Reasoning list in a coordinator's chat. A coordinator is offered every level the agent and model have, Max, Ultra and Ultracode included, and still starts on High. Supersedes the 2026-10-17 decision to hide the levels above XHigh from coordinators ("no low/max/ultracode here in this pop up or in the effort level selection inside the orchestrator chat composer"), with its 2026-10-29 (Medium) and 2026-10-31 (Low) extensions, and the 2026-10-20 setting that brought them back (Every effort level in coordinator pickers, `orchestratorAllEfforts`), which had nothing left to do and is gone: a saved value is ignored.
//!
//! CDXC:Coordinators 2026-10-29 DECISION:
//! User: "allow picking medium here but default to high". An orchestrator starts on High.
//! SEE-ALSO: server/src/coordinators/setup_options.rs (`ghostex orchestrator options`, which the dialogs and the phone's sheet use), server/src/coordinators/role.rs (`default_orchestrator_effort`), server/src/session_chat_read.rs (`allOrchestratorEfforts`, which tells phones on an older chat core to list every level).

/// Levels an orchestrator is offered but never starts on.
const NEVER_A_START: [&str; 3] = ["max", "ultra", "ultracode"];

/// The level an orchestrator starts on out of `efforts` (an agent's levels, in any order): High,
/// or Medium when it has no High, else its highest level below Max.
///
/// CDXC:Coordinators 2026-12-04 WHY:
/// GitHub #1165: OpenCode lists a model's variants in its own order (`[high, low, max]`), so the highest level is found by rank; a list with a level of unknown rank keeps its order.
pub fn default_orchestrator_effort<T: AsRef<str>>(efforts: &[T]) -> Option<String> {
    let mut starts: Vec<&str> = efforts
        .iter()
        .map(AsRef::as_ref)
        .filter(|effort| !NEVER_A_START.contains(effort))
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
