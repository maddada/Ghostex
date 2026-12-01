//! A file written and a file run in the same command line (asked.rs).
//!
//! CDXC:Autopilot 2026-12-01 WHY:
//! `echo '…' > f && bash f` runs what was only text when the command was judged, and so does a link made to a shell and run under another name (`ln -s /bin/bash /tmp/ls && /tmp/ls -c '…'`). The files a line writes are compared with what it runs by their names alone, because one file has many paths (`/tmp` and `/private/tmp`, a folder entered with `cd`, a link). What a line runs, for this: its programs, by the names the shell finds them by or the paths they are written with, and every word of a shell's or an interpreter's command, since which of them is the script or a file it loads (`node -r file`, `ruby -I dir`, `bash -o pipefail file`) is not worked out.

use super::words::known_word;
use crate::server::autopilot_limit_words::{is_shell, reads_programs, Command};
use crate::server::autopilot_write_reach::file_key;

/// What one command line runs and writes.
#[derive(Default)]
pub(super) struct Staged {
    /// The command being noted, counted from one: a file is staged when one command writes it
    /// and another runs it (`perl -pi -e … file` edits the file it is handed).
    command: usize,
    /// The programs it runs, each as written (lowercased, folded): paths and bare names.
    ran: Vec<(usize, String)>,
    /// The words of the shells and interpreters it runs: any may be a file run or loaded.
    handed: Vec<(usize, String)>,
    /// An interpreter's own code on the command line, which may open any file.
    code: Vec<(usize, String)>,
    /// A file it runs is not written out.
    open: bool,
    /// The files it writes.
    wrote: Vec<(usize, String)>,
}

/// A path's last part.
fn name_of(key: &str) -> &str {
    key.rsplit('/').next().unwrap_or(key)
}

/// A file's name without its ending (`ruby -r file` loads `file.rb`).
fn stem(name: &str) -> &str {
    name.rsplit_once('.')
        .map_or(name, |(stem, _)| stem)
        .trim_start_matches('.')
}

/// Whether `code` holds `word` with no letter, digit or `_` on either side of it.
fn holds_word(code: &str, word: &str) -> bool {
    let inner = |c: char| c.is_ascii_alphanumeric() || c == '_';
    !word.is_empty()
        && code.match_indices(word).any(|(at, _)| {
            !code[..at].ends_with(inner) && !code[at + word.len()..].starts_with(inner)
        })
}

impl Staged {
    /// Notes what `command` runs.
    pub(super) fn runs(&mut self, command: &Command) {
        self.command += 1;
        let at = self.command;
        let Some(program) = command.words.get(command.program) else {
            return;
        };
        let after = &command.words[command.program..];
        // The program itself: found by its name, or run by its path.
        self.open |= program.open();
        self.ran.push((at, file_key(&program.text)));
        // A shell or an interpreter, the command's own or one among the words of a program
        // the rules do not know: any of its words may be the file it runs or loads.
        let known = known_word(&program.text);
        let runner = (0..after.len())
            .find(|index| (*index == 0 || !known) && reads_programs(&after[*index].text));
        let Some(runner) = runner else {
            return;
        };
        // The script itself (the first word that is no option) must be written out; any
        // other word is judged by what it shows.
        let mut script = false;
        for word in &after[runner + 1..] {
            let text = word.text.as_str();
            if !text.starts_with('-') && !std::mem::replace(&mut script, true) {
                self.open |= word.open();
            }
            let plain = text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "/._-+,@%~:=".contains(c));
            if !plain {
                // An interpreter's own code. (A shell's script is read like the line itself.)
                if !is_shell(&after[runner].text) {
                    self.code.push((at, text.to_ascii_lowercase()));
                }
                continue;
            }
            // (`--require=file`, `-r/tmp/file`: what follows the `=`, and the whole word, by
            // their last parts.)
            self.handed
                .extend(text.split('=').map(|piece| (at, file_key(piece))));
        }
    }

    /// Notes a file the line writes, as placed in the folder its command runs in.
    pub(super) fn writes(&mut self, place: &str) {
        self.wrote.push((self.command, file_key(place)));
    }

    /// Whether a file the line writes may be one it runs.
    pub(super) fn found(&self) -> bool {
        if self.wrote.is_empty() {
            return false;
        }
        self.open
            || self.wrote.iter().any(|(writer, written)| {
                let name = name_of(written);
                let other = |entry: &&(usize, String)| entry.0 != *writer;
                // The folder it runs in, written into by names the line does not show.
                if name.is_empty() {
                    return self.handed.iter().any(|entry| other(&entry))
                        || self
                            .ran
                            .iter()
                            .any(|entry| other(&entry) && entry.1.contains('/'));
                }
                let same =
                    |ran: &String| name_of(ran) == name || ran.starts_with(&format!("{written}/"));
                // A word may name the file without its ending (`ruby -r file`).
                let loaded = |word: &String| !stem(name).is_empty() && name_of(word) == stem(name);
                self.ran.iter().filter(other).any(|(_, ran)| same(ran))
                    || self
                        .handed
                        .iter()
                        .filter(other)
                        .any(|(_, word)| same(word) || loaded(word))
                    // In an interpreter's code: by its name, or as code names a file it
                    // loads, without its ending and as a word of its own (`import file`,
                    // `require("./file")`).
                    || self.code.iter().filter(other).any(|(_, code)| {
                        (name.len() >= 3 && code.contains(name))
                            || holds_word(code, name)
                            || holds_word(code, stem(name))
                    })
            })
    }
}
