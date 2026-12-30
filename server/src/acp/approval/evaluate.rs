//! Decides one permission request by the session's level.

use super::*;

/// Permission option parsed from ACP `session/request_permission`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpPermissionOption {
    pub option_id: String,
    pub name: String,
    pub kind: String,
}

/// Outcome of evaluating a single ACP `session/request_permission` against the session's live
/// approval level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    AutoApprove {
        option_id: String,
    },
    AskUser {
        /// Plain-language note shown on the approval card when an expected auto-approval could not
        /// run (for example, in Full access or when the agent only offered `allow_always`).
        reason: Option<String>,
    },
}

/// Select ONLY a one-time allow option (`kind == "allow_once"`). Never selects `allow_always`.
pub fn select_allow_once_option(options: &[AcpPermissionOption]) -> Option<String> {
    options
        .iter()
        .find(|opt| opt.kind == "allow_once" && !opt.option_id.trim().is_empty())
        .map(|opt| opt.option_id.clone())
}

/// How [`no_allow_once_reason`] starts below Full permissions.
pub(crate) const NO_ALLOW_ONCE_START: &str = "This agent ";

fn no_allow_once_reason(options: &[AcpPermissionOption], level: AcpApprovalLevel) -> String {
    let has_allow_always = options.iter().any(|opt| opt.kind == "allow_always");
    if has_allow_always {
        if level == AcpApprovalLevel::FullAccess {
            "Full permissions didn't approve this automatically because the agent only offered a saved allow option. Ghostex asked you instead of saving it.".to_string()
        } else {
            "This agent only offered a saved allow option, so Ghostex asked you instead of saving it."
                .to_string()
        }
    } else if level == AcpApprovalLevel::FullAccess {
        "Full permissions didn't approve this automatically because the agent didn't offer a one-time allow option.".to_string()
    } else {
        "This agent didn't offer a one-time allow option, so Ghostex asked you to choose."
            .to_string()
    }
}

/// Evaluate one `session/request_permission` against `level`, `writable_roots`, and `cwd`.
pub fn evaluate_permission(
    level: AcpApprovalLevel,
    params: &Value,
    options: &[AcpPermissionOption],
    writable_roots: &[PathBuf],
    cwd: &Path,
) -> PermissionDecision {
    let category = classify_tool_call(params);
    let wants_auto_approve = match category {
        ToolCategory::ReadOnly => true,
        ToolCategory::FileMutation => match level {
            AcpApprovalLevel::FullAccess => true,
            AcpApprovalLevel::AutoEdits => {
                file_mutation_stays_inside_roots(params, writable_roots, cwd)
            }
            AcpApprovalLevel::Ask | AcpApprovalLevel::Auto => false,
        },
        ToolCategory::Other => matches!(level, AcpApprovalLevel::FullAccess),
    };

    // Skip permissions' delete check (acp/delete_check.rs): at Full permissions a delete command
    // becomes a card that gxserver hands to the supervisor model.
    if wants_auto_approve
        && level == AcpApprovalLevel::FullAccess
        && super::delete_check::request_deletes(params)
        && super::delete_check::delete_check_active()
    {
        return PermissionDecision::AskUser {
            reason: Some(super::delete_check::DELETE_CHECK_NOTE.to_string()),
        };
    }
    if wants_auto_approve {
        if let Some(option_id) = select_allow_once_option(options) {
            return PermissionDecision::AutoApprove { option_id };
        }
        return PermissionDecision::AskUser {
            reason: Some(no_allow_once_reason(options, level)),
        };
    }

    PermissionDecision::AskUser { reason: None }
}
