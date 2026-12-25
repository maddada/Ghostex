//! Safe archive sweeps, owner-granted Chief cleanup scopes, and read-only disk cleanup previews
//! for coordinators, Chiefs, and GBots (GitHub #1604).

mod archive;
mod disk_preview;
mod grants;
mod guards;
mod http;

pub use archive::ARCHIVED_META_KEY;
pub use grants::{
    create_grant, find_matching_archive_grant, list_grants, read_policy, revoke_grant,
    write_policy, CleanupPolicy, ScopeGrantRecord,
};
pub(crate) use guards::inspect_session_protection;
pub use guards::{
    inspect_git_worktree_merge_evidence, inspect_path_cloud_and_process_guards, MergeEvidence,
    SessionProtectionReport,
};
pub(crate) use http::{handle_cleanup_grants_http, handle_cleanup_http};
pub use http::{CLEANUP_ENDPOINT, CLEANUP_GRANTS_ENDPOINT};
