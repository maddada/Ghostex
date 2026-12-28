//! Ghostex's terminal config on macOS, in Ghostty's syntax: fonts, colours, cell sizes and the other
//! settings the composited terminal takes from it.

pub(crate) mod config_file;
pub(crate) mod runtime_config;

pub(crate) use config_file::*;
pub(crate) use runtime_config::*;
