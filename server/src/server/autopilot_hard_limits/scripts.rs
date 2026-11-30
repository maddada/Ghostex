//! Scripts handed to `sed` and `perl` as words: whether one only edits the text it reads.

/// What a perl one-liner uses to run a command, or to change a file other than the ones it
/// is given.
pub(super) const PERL_RUNS: [&str; 18] = [
    "system", "exec", "qx", "`", "open", "fork", "unlink", "rename", "socket", "syscall",
    "require", "eval", "kill", "symlink", "mkdir", "rmdir", "chmod", "truncate",
];

/// Whether a sed script only edits the text it reads: every command in it is one this knows,
/// none runs a command (`e`, the `e` flag of `s`) or writes a file of its own (`w`, `W`).
pub(super) fn sed_only_edits(script: &str) -> bool {
    let chars: Vec<char> = script.chars().collect();
    let mut at = 0;
    // Reads up to the next `end` no backslash stands before; false when there is none.
    let to = |at: &mut usize, end: char| -> bool {
        while *at < chars.len() {
            match chars[*at] {
                '\\' => *at += 2,
                c if c == end => {
                    *at += 1;
                    return true;
                }
                _ => *at += 1,
            }
        }
        false
    };
    let address = |at: &mut usize| -> bool {
        match chars.get(*at) {
            // A line, `first~step`, or `+lines` after a comma.
            Some(c) if c.is_ascii_digit() || matches!(c, '+' | '~') => {
                while chars
                    .get(*at)
                    .is_some_and(|c| c.is_ascii_digit() || matches!(c, '~' | '+'))
                {
                    *at += 1;
                }
                true
            }
            Some('$') => {
                *at += 1;
                true
            }
            Some('/') => {
                *at += 1;
                // The pattern's own flags (`/x/I`).
                let closed = to(at, '/');
                while chars
                    .get(*at)
                    .is_some_and(|c| matches!(c, 'i' | 'I' | 'm' | 'M'))
                {
                    *at += 1;
                }
                closed
            }
            _ => true,
        }
    };
    while at < chars.len() {
        match chars[at] {
            ' ' | '\t' | '\n' | ';' | '{' | '}' => {
                at += 1;
                continue;
            }
            _ => {}
        }
        if !address(&mut at) {
            return false;
        }
        if chars.get(at) == Some(&',') {
            at += 1;
            if !address(&mut at) {
                return false;
            }
        }
        while chars.get(at).is_some_and(|c| matches!(c, ' ' | '!')) {
            at += 1;
        }
        let Some(command) = chars.get(at).copied() else {
            return true;
        };
        at += 1;
        match command {
            's' | 'y' => {
                let Some(delimiter) = chars.get(at).copied() else {
                    return false;
                };
                at += 1;
                if !to(&mut at, delimiter) || !to(&mut at, delimiter) {
                    return false;
                }
                while let Some(flag) = chars.get(at).copied() {
                    match flag {
                        'g' | 'p' | 'i' | 'I' | 'm' | 'M' => at += 1,
                        flag if flag.is_ascii_digit() => at += 1,
                        ';' | '}' | ' ' | '\n' => break,
                        // `e` runs the result as a command, `w` writes a file.
                        _ => return false,
                    }
                }
            }
            'p' | 'd' | 'D' | 'P' | 'n' | 'N' | 'h' | 'H' | 'g' | 'G' | 'x' | '=' | 'l' | 'F'
            | 'z' | '{' | '}' => {}
            'q' | 'Q' => {
                while chars.get(at).is_some_and(|c| c.is_ascii_digit()) {
                    at += 1;
                }
            }
            // Text to add, a label to go to, a file to read: the rest of the line.
            'a' | 'i' | 'c' | 'b' | 't' | 'T' | ':' | 'r' | 'R' => {
                while chars.get(at).is_some_and(|c| {
                    *c != '\n' && (*c != ';' || matches!(command, 'a' | 'i' | 'c'))
                }) {
                    at += 1;
                }
            }
            _ => return false,
        }
    }
    true
}
