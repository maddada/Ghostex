//! Native `codex app-server --stdio` JSON-RPC driver for `ghostex acp-host --agent codex`.
//!
//! Speaks Codex's structured app-server protocol directly in Rust (zero Node/Bun wrapper),
//! enforcing Ghostex's four live approval levels (`Ask`, `Auto-edits`, `Auto`, `Full access`) with
//! one-time `"accept"` decisions (never `"acceptForSession"`), supporting `requestUserInput`
//! questions, local image attachments, models & reasoning efforts, live streaming/thinking/tool
//! progress, token usage, `gxserver` reload survival inside `zmx`, and Switch to Terminal
//! (`codex resume <threadId>`).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Map, Value};

use super::approval::{
    canonicalize_writable_roots, evaluate_permission, AcpApprovalLevel, AcpPermissionOption,
    PermissionDecision,
};
use super::host::{
    append_bounded, end_live_segment, exec_interactive_cli, now_iso_rfc3339, now_ms,
    GxserverEndpoint, HostArgs, PendingPermission, SpoolWriter, TerminationSignalGuard,
    LIVE_STREAM_MAX_CHARS, POLL_RETRY_DELAY,
};
use super::spec::{
    account_codex_bin, build_acp_server_argv, is_allowed_connector_env_key,
    transcript_path_for_session, AcpAgentSpec,
};
use super::{
    activity_report, channel, child_lifetime, codex_share, driver_claude, host, live_rate_limits,
    screen_input, startup_error, validate_acp_image_path, CODEX_NETWORK_ASK_REASON,
};

#[path = "../driver_codex_rewind.rs"]
mod rewind;

#[path = "../driver_codex_clear.rs"]
mod clear;

#[path = "../driver_codex_keep_default.rs"]
mod keep_default;

#[path = "../driver_codex_turn_options.rs"]
mod turn_options;

#[path = "../driver_codex_notices.rs"]
mod notices;

#[path = "../driver_codex_recovery.rs"]
mod recovery;

#[path = "../driver_codex_standing_role.rs"]
mod standing_role;

mod errors;
mod permissions;
mod process;
mod reader;
mod requests;
mod run;
mod start;
mod state;
mod transport;

use errors::*;
use permissions::*;
pub(in crate::acp) use process::initialize_params;
use process::*;
use reader::*;
use requests::*;
pub(super) use run::*;
use start::*;
use state::*;
use transport::*;
