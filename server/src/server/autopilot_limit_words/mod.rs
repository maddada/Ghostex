//! Reads a shell command into the commands and words in it, for Autopilot's hard limits.
//! reader.rs holds the reader and says why it reads as it does.

mod braces;
mod folders;
mod grammar;
mod names;
mod quotes;
mod reader;
mod shells;
mod unread;
mod variables;
mod wrappers;

pub(super) use folders::Cwd;
pub(in crate::server) use grammar::grammar;
pub(super) use names::{is_shell, names_input, reads_programs, runs_its_own_code, trusted_place};
pub(super) use reader::{assignment, program, read_knowing, same_shapes, Command, Word};
pub(in crate::server) use unread::{Unread, Unreads};
pub(super) use wrappers::{head, word_options, Read};
