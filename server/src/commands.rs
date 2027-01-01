//! CDXC:Build 2026-12-24 WHY:
//! Both binaries use the same CLI dispatch. Keep it downstream of the daemon so editing a
//! command doesn't rebuild the server. The daemon also uses some CLI helpers directly. Those
//! live in gxserver-core (ghostex_cli/shared.rs) to keep one copy of shared process state.
pub use gxserver_core::*;
pub mod ghostex_cli;

#[cfg(test)]
ghostex_paths::isolate_test_process!("gxserver-cli");
