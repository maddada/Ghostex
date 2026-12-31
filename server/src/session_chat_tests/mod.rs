//! Session Chat transcript tests, split by concern (decoders, prompt state, successor
//! adoption, readers, real-transcript checks). Test-only module.

use std::fs;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::resume_lookup::home_dir;
use crate::session_chat::*;

mod antigravity_sign_in;
mod claude_command_menu;
mod claude_compact_offer;
mod claude_plan_dialog;
mod codex_hooks_review;
mod decoders;
mod expected_rows;
mod omp_input_rows;
pub(crate) mod omp_tool_approval;
mod pictures;
mod prompt_state;
mod question_rows;
mod readers;
mod real_transcripts;
mod successor;

use readers::*;
