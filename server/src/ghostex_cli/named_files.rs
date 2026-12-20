//! Reading a file whose path an agent gave a command (`show <file>`, `visual check <file>`,
//! `--body-file <path>`), outside the folders agents are kept out of (agents/kept_out_files.rs).

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

use crate::agents::KeptOut;

pub(super) fn open(path: &Path) -> io::Result<File> {
    KeptOut::now().open(path)
}

pub(super) fn read(path: &Path) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.read_to_end(&mut bytes)?;
    Ok(bytes)
}

pub(super) fn read_to_string(path: &Path) -> io::Result<String> {
    let mut text = String::new();
    open(path)?.read_to_string(&mut text)?;
    Ok(text)
}
