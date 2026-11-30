//! Reads a shell command into the commands and words in it, for Autopilot's hard limits.
//! reader.rs holds the reader and says why it reads as it does.

mod braces;
mod folders;
mod reader;
mod variables;

pub(super) use folders::Cwd;
pub(super) use reader::{assignment, program, read, Command, Word};
