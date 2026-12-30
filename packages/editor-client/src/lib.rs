#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(all(test, windows))]
ghostex_paths::isolate_test_process!("ghostex-editor-client");
