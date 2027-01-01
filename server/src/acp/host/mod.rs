//! `ghostex acp-host`: runs inside a session's `zmx` PTY, owns the agent's stdio
//! ACP subprocess (`agy acp --stdio`, etc.), spools every ACP event to an
//! append-only per-session file, bridges commands/approvals/state over
//! `/api/agentChatChannel`, survives `gxserver` reloads without dropping the
//! agent, and can switch in-place into the interactive CLI terminal on request.

use std::collections::{HashMap, VecDeque};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{json, Value};

use crate::constants::{
    GXSERVER_LOCAL_API_HOST, GXSERVER_PROTOCOL_HEADER, GXSERVER_PROTOCOL_VERSION,
};

use super::approval::{
    canonicalize_writable_roots, evaluate_permission, find_advertised_auto_mode_id,
    find_advertised_default_mode_id, is_auto_or_bypass_mode_id, AcpApprovalLevel,
    AcpPermissionOption, PermissionDecision,
};
use super::spec::{
    build_acp_server_argv, build_cli_switch_argv_with_options, spec_for_family,
    transcript_path_for_session, AcpAccountWrapper, AcpAgentSpec, AcpLaunchProfile,
};
use super::{
    acp_mirror, activity_report, agent_updating, agy_share, antigravity_profile,
    antigravity_review, antigravity_rules, approval, channel, child_lifetime, claude_config_dir,
    cli_default, custom_command, driver_claude, driver_codex, driver_grok, driver_muse,
    driver_opencode, driver_pi, elicitation, family_options, hermes, host_lock, omp_elicitation,
    read_validated_acp_image, screen_input, spec, startup_error, turn_quiet,
    validate_acp_image_path, FX_HELD_BACK_ASK_REASON, OPEN_NOW_FLAG,
};

mod approval_mode;
mod args;
mod endpoint;
mod entry;
mod held_id;
mod live_stream;
mod permissions;
mod prompt;
mod run_generic;
mod session_config;
mod signals;
mod spool;
mod state;
mod transport;

use approval_mode::*;
pub(super) use args::*;
pub(super) use endpoint::*;
pub use entry::*;
pub(crate) use live_stream::*;
pub(super) use permissions::*;
use prompt::*;
pub(in crate::acp) use run_generic::acp_initialize_params;
use run_generic::*;
use session_config::*;
pub(super) use signals::*;
pub(crate) use spool::*;
use state::*;
use transport::*;
