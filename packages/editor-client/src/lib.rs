#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(test)]
ghostex_paths::isolate_test_process!("ghostex-editor-client");
