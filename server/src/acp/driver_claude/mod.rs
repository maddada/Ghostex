//! Bidirectional `claude --output-format stream-json --input-format stream-json --permission-prompt-tool=stdio`
//! driver for `ghostex acp-host --agent claude`.
//!
//! Runs Claude Code natively over NDJSON stdio with zero Node/Bun wrapper dependency, keeping
//! `cswap run <N> --share-history -- ...` wrappers intact, enforcing Ghostex's four live approval
//! levels (`Ask`, `Auto-edits`, `Auto`, `Full access`) with one-time `allow` decisions (never
//! sending `updatedPermissions`), handling `AskUserQuestion` and `ExitPlanMode` interactively,
//! streaming text/thinking/tool progress and context usage, surviving `gxserver` reloads inside
//! `zmx`, and supporting in-place Switch to Terminal (`claude --resume <id>`).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::approval::{
    canonicalize_writable_roots, classify_tool_call, evaluate_permission, AcpApprovalLevel,
    AcpPermissionOption, PermissionDecision, ToolCategory,
};
use super::claude_ask_rules::{check as check_ask_rules, shell_rules};
use super::claude_flagged::{
    decide as decide_claude_ask, glob_pattern_escapes_base, read_stays_inside, ClaudeAsk,
    ClaudeAskDecision, ClaudeFlag, ShellFacts,
};
use super::claude_removal::scan as scan_removal;
use super::host::{
    append_bounded, end_live_segment, exec_interactive_cli, now_iso_rfc3339, now_ms,
    GxserverEndpoint, HostArgs, PendingPermission, SpoolWriter, TerminationSignalGuard,
    LIVE_STREAM_MAX_CHARS, POLL_RETRY_DELAY,
};
use super::spec::{
    build_acp_server_argv, build_ghostex_claude_settings_json, transcript_path_for_session,
    validated_ghostex_prompt_file, AcpAgentSpec,
};
use super::{
    activity_report, allowed_acp_image_dirs, channel, child_lifetime, claude_add_dirs,
    claude_chrome, claude_in_place_compaction, claude_last_size, custom_command, host,
    live_rate_limits, options_changed, read_validated_acp_image, screen_input, startup_error,
};
use crate::model_switch_question;

#[path = "../driver_claude_background_compaction.rs"]
mod background;

#[path = "../driver_claude_model_switch.rs"]
mod model_switch;

#[path = "../driver_claude_rewind.rs"]
mod rewind;

mod approval_level;
mod elicitation;
mod launch;
mod messages;
mod requests;
mod run;
mod start;
mod state;
mod stop;
mod transport;
mod unrecorded;

use approval_level::*;
pub(super) use launch::*;
use messages::*;
use requests::*;
pub(super) use run::*;
use start::*;
use state::*;
use stop::*;
use transport::*;
