//! The script a shell on the line runs: which of its words that is (reader.rs says why the reader
//! reads as it does).

use super::names::{is_command_flag, runs_its_flag};
use super::reader::{assignment, program, Reader, Runs, Word};
use super::unread::Unread;

/// Whether a word is written as an option: a `-` or a `+` and letters, or `--name` with or
/// without a value after a `=`. `--` and `-` alone are not.
fn option_shaped(text: &str) -> bool {
    match text.strip_prefix("--") {
        Some(rest) => {
            let name = rest.split('=').next().unwrap_or_default();
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        }
        None => text
            .strip_prefix(['-', '+'])
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphabetic())),
    }
}

impl<'a> Reader<'a> {
    /// Reads the script every shell among `words` is handed, as a command line of its own.
    /// `at`: where the command's program stands; `known`: that program is one whose words are
    /// what it reads or prints (`grep bash "$F"` names a shell and runs none).
    pub(super) fn shell_scripts(&mut self, words: &[Word], at: usize, known: bool) {
        // The words after a shell's `-c` are commands themselves. Which word that is, is read
        // the way the shell reads its own words: after the flag, the first word that is no
        // written-out option, also one that starts with a `-` (after `--`, or no option at
        // all). And a word the shell fills in where an option may stand may be that flag.
        let mut shell = false;
        let mut power_shell = false;
        let mut fish = false;
        let mut after_flag = false;
        // The shell's own options are still being read.
        let mut options = false;
        // `--` or `-` stood right before: the next word is no option, whatever it looks like.
        let mut ended = false;
        // The word is the value of the option before it (`-o pipefail`).
        let mut valued = false;
        // The script was found: for the shells that read their words the POSIX way, the words
        // after it are what it is handed as `$0`, `$1`, and no scripts.
        let mut scripted = false;
        // The shell among the words is the program the command runs, or stands after one that
        // may run it: a word the shell fills in where its options stand is then held to be one.
        let mut run = false;
        for (index, word) in words.iter().enumerate() {
            let text = word.text.as_str();
            let lower = text.to_ascii_lowercase();
            let was_ended = std::mem::take(&mut ended);
            let was_valued = std::mem::take(&mut valued);
            let option = !word.expands && option_shaped(text);
            let mark = shell && !was_ended && !word.expands && matches!(text, "--" | "-");
            let runs = shell && after_flag && !scripted && !mark && (was_ended || !option);
            // A value the shell fills in may be more words than one, the `-c` among them.
            if shell && options && was_valued && word.expands && run {
                self.whole = false;
                self.shared.unread(Unread::Shell);
            }
            if shell && options && !was_ended && !was_valued {
                let may_be_option = word.expands
                    && (text.starts_with(['-', '+'])
                        || (word.starts_open && (word.splits || !text.contains(['/', '.']))));
                if may_be_option && run {
                    // Which option it is, the shell says when it runs: it may be the `-c`.
                    self.whole = false;
                    self.shared.unread(Unread::Shell);
                    after_flag = true;
                } else if mark {
                    ended = true;
                } else if option {
                    valued = (!text.starts_with("--") && text.ends_with(['o', 'O']))
                        || matches!(lower.as_str(), "--rcfile" | "--init-file");
                } else if !(power_shell || fish) {
                    // The first word that is no option ends them, for the shells that read
                    // their words the POSIX way.
                    options = false;
                }
            } else if shell && was_ended && !(power_shell || fish) {
                options = false;
            }
            // PowerShell reads its `-Command` however it is cased or shortened; fish runs
            // what follows `-C` before anything else.
            let init = fish && (text == "-C" || lower == "--init-command");
            if shell && (is_command_flag(text) || (power_shell && is_command_flag(&lower)) || init)
            {
                after_flag = true;
            }
            // PowerShell takes a command that cannot be read: base64 after `-EncodedCommand`,
            // however it is shortened (`-e`, `-enc`, `-ec`).
            if power_shell
                && ((lower.len() >= 2 && "-encodedcommand".starts_with(&lower)) || lower == "-ec")
            {
                self.whole = false;
                self.shared.unread(Unread::Shell);
            }
            for attached in ["--command=", "--init-command="] {
                if let Some(rest) = lower.strip_prefix(attached) {
                    let script = text[text.len() - rest.len()..].to_string();
                    self.nested(&script, Runs::NewShell);
                }
            }
            if runs_its_flag(text) {
                shell = true;
                options = true;
                scripted = false;
                run = index == at || (index > at && !known);
            }
            power_shell |= matches!(program(&lower), "pwsh" | "powershell");
            fish |= program(&lower) == "fish";
            if runs {
                scripted = !(power_shell || fish);
                self.nested(text, Runs::NewShell);
                // The shell fills the word in before the new one reads it.
                if word.unknown {
                    self.whole = false;
                    self.shared.unread(Unread::Shell);
                }
            } else if text.chars().any(char::is_whitespace) {
                // Of `NAME='some text'`, the text: the name is set by this command, not in it.
                let text = assignment(text).map_or(text, |(_, _, value)| value);
                self.nested(text, Runs::Maybe);
            }
        }
    }
}
