//! A shell on the line: the few shapes in which one is read, and the script it is handed
//! (reader.rs says why the reader reads as it does).
//!
//! CDXC:Autopilot 2026-12-01 WHY:
//! Which word of `bash -c -o errexit '…'`, `sh +e`, `dash -c -s '…'` or `csh -c '--a=;…'` is the script, and whether the shell also reads what it is given, was worked out option by option, the way each shell reads its own words. Two security reviews in a row found a word that was read wrongly, each time with a command hidden behind it. So the options are no longer read: a shell is approved in the shapes below, where there is nothing to work out, and declined in every other. The shapes are the ones agents use (measured on this computer's transcripts: `bash file.sh`, `bash -c '…'`, `bash -lc '…'`, `bash -n file`, `bash --version`). Shells that read their words another way (the ksh family, csh, tcsh, fish, PowerShell, cmd and the rest) are declined whatever their words.

use super::names::{is_shell, names_input, program};
use super::reader::{assignment, Reader, Runs, Word};
use super::unread::Unread;

/// The shells that read their words the POSIX way and take a word that is no option for a
/// file to run: the others are declined outright. (The ksh family is not among them: ksh93
/// runs such a word as a command line when no file bears its name.)
const POSIX: [&str; 5] = ["bash", "sh", "zsh", "dash", "ash"];

/// The option words a shell may be given before its script or its file, each written out.
/// Letters: login, stop at an error, unset names are errors, print each command, read
/// without running. `-o pipefail` is the one named option.
const OPTIONS: [&str; 16] = [
    "-l", "-e", "-u", "-x", "-n", "-eu", "-ue", "-ex", "-xe", "-eux", "-el", "-le", "-lx", "-xl",
    "--login", "--norc",
];

/// The same with `-o` last, which takes `pipefail` as the next word.
const OPTIONS_NAMED: [&str; 6] = ["-o", "-eo", "-uo", "-euo", "-exo", "-euxo"];

/// The words after which the next word is the script.
const COMMAND: [&str; 12] = [
    "-c", "-lc", "-ec", "-xc", "-uc", "-euc", "-exc", "-elc", "-lec", "-ce", "-cx", "-cl",
];

/// How a shell on the line is used, where that is one of the shapes read.
pub(super) enum ShellUse {
    /// `bash --version`, `bash --help`: it prints and runs nothing.
    Prints,
    /// `SHELL [options] -c SCRIPT [words]`: the script stands at this place among the words.
    Script(usize),
    /// `SHELL [options] FILE [words]`: it runs a script file, which is no stream.
    File,
}

/// The shape `words` have, the shell first; `None` when it is none of the shapes read: a
/// shell that is not a POSIX one, an option outside the list or filled in, a word after the
/// flag that is not the script, a script or a file that starts with `-`, `+` or `=` or is
/// filled in, no script and no file at all.
pub(super) fn shell_use(words: &[Word]) -> Option<ShellUse> {
    let shell = words.first()?;
    let name = program(&shell.text).to_ascii_lowercase();
    if shell.expands || !POSIX.contains(&name.as_str()) {
        return None;
    }
    let written = |word: &&Word| !word.expands;
    let mut at = 1;
    let mut command = false;
    while let Some(word) = words.get(at).filter(written) {
        let text = word.text.as_str();
        if words.len() == 2 && matches!(text, "--version" | "--help") {
            return Some(ShellUse::Prints);
        }
        if COMMAND.contains(&text) {
            command = true;
            at += 1;
            break;
        }
        if OPTIONS_NAMED.contains(&text) {
            let named = words.get(at + 1).filter(written)?;
            if named.text != "pipefail" {
                return None;
            }
            at += 2;
        } else if OPTIONS.contains(&text) {
            at += 1;
        } else {
            break;
        }
    }
    // The script or the file: written out, and no option of any kind.
    let word = words.get(at)?;
    if word.expands || word.text.is_empty() || word.text.starts_with(['-', '+', '=']) {
        return None;
    }
    if command {
        // What it is handed as `$0`, `$1` is written out too.
        return words[at + 1..]
            .iter()
            .all(|word| !word.expands)
            .then_some(ShellUse::Script(at));
    }
    // A file's name, as plainly written as a path is: nothing a shell could take for a
    // command line.
    let plain = word
        .text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+,@%~:".contains(c));
    (plain && !names_input(&word.text)).then_some(ShellUse::File)
}

impl<'a> Reader<'a> {
    /// Judges every shell among `words` by its shape and reads the script each is handed as
    /// a command line of its own. `at`: where the command's program stands; `known`: that
    /// program is one whose words are what it reads or prints (`grep bash "$F"` names a
    /// shell and runs none), so only a shell that is the program itself counts.
    pub(super) fn shell_scripts(&mut self, words: &[Word], at: usize, known: bool) {
        let mut shells: Vec<usize> = Vec::new();
        if words.get(at).is_some_and(|word| is_shell(&word.text)) {
            shells.push(at);
        } else if !known {
            // A program the rules do not know may run the shell that stands after it.
            shells.extend((at + 1..words.len()).filter(|index| is_shell(&words[*index].text)));
        }
        let mut scripts: Vec<usize> = Vec::new();
        for shell in shells {
            match shell_use(&words[shell..]) {
                Some(ShellUse::Script(script)) => scripts.push(shell + script),
                Some(ShellUse::Prints | ShellUse::File) => {}
                None => {
                    self.whole = false;
                    self.shared.unread(Unread::Shell);
                }
            }
        }
        for (index, word) in words.iter().enumerate() {
            let text = word.text.as_str();
            if scripts.contains(&index) {
                self.nested(text, Runs::NewShell);
            } else if text.chars().any(char::is_whitespace) {
                // Any other text with blanks in it is read for a limit written out in it.
                // Of `NAME='some text'`, the text: the name is set by this command, not in it.
                let text = assignment(text).map_or(text, |(_, _, value)| value);
                self.nested(text, Runs::Maybe);
            }
        }
    }
}
