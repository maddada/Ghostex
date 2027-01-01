//! What a chat going to another computer is told about the code there: it is on another branch.
//! SEE-ALSO: apps/desktop/src/app/gx_store/chat_move.rs (the caller),
//! apps/mobile/app/src/contract/handoff/handoff.ts (the phone's port).

/// The line a chat's move shows before it goes, or `None` when there is nothing to warn about (same
/// branch, or either side's branch unknown).
///
/// CDXC:TranscriptExport 2026-10-25 DECISION:
/// User (Q545): only the conversation goes, the branch on the other computer is not switched, and the person is told when the two branches differ.
pub fn branch_difference_line(
    source_branch: Option<&str>,
    target_branch: Option<&str>,
    target_label: &str,
) -> Option<String> {
    let source = source_branch.map(str::trim).filter(|b| !b.is_empty())?;
    let target = target_branch.map(str::trim).filter(|b| !b.is_empty())?;
    (source != target)
        .then(|| format!("This chat is on {source}; the project on {target_label} is on {target}."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_notice_only_when_both_branches_known_and_different() {
        assert_eq!(
            branch_difference_line(Some("feature-x"), Some("main"), "studio-mac").as_deref(),
            Some("This chat is on feature-x; the project on studio-mac is on main.")
        );
        assert_eq!(
            branch_difference_line(Some("main"), Some("main"), "m"),
            None
        );
        assert_eq!(branch_difference_line(None, Some("main"), "m"), None);
        assert_eq!(branch_difference_line(Some("main"), Some(" "), "m"), None);
    }
}
