//! Scripts handed to `sed` and `perl` as words: whether one only edits the text it reads.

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

/// Whether `awk`'s words hold a program that only reads and prints: no option this does not
/// know, no program kept in a file, and in the program itself no `system`, no pipe, and no
/// `print` or `printf` sent to a file. Words as written.
pub(super) fn awk_only_prints(after: &[crate::server::autopilot_limit_words::Word]) -> bool {
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let raw = word.raw.as_str();
        at += 1;
        if raw == "--" {
            break;
        }
        if !(raw.starts_with('-') && raw.len() > 1) {
            // The first plain word is the program; a variable in it is not text to read.
            return !word.unknown && awk_program_only_prints(raw);
        }
        if word.expands {
            return false;
        }
        match raw.get(..2).unwrap_or_default() {
            // A field separator or a variable: attached, or the next word.
            "-F" | "-v" => at += usize::from(raw.len() == 2),
            _ => return false,
        }
    }
    after
        .get(at)
        .is_none_or(|word| !word.unknown && awk_program_only_prints(&word.raw))
}

fn awk_program_only_prints(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let mut at = 0;
    // Whether a `/` here starts a pattern: after an operator or at the start, not after a value.
    let mut operand_next = true;
    let mut printing = false;
    let mut depth = 0i32;
    while at < chars.len() {
        let c = chars[at];
        match c {
            '"' => {
                at += 1;
                while at < chars.len() && chars[at] != '"' {
                    at += if chars[at] == '\\' { 2 } else { 1 };
                }
                operand_next = false;
            }
            '/' if operand_next => {
                at += 1;
                while at < chars.len() && chars[at] != '/' {
                    at += if chars[at] == '\\' { 2 } else { 1 };
                }
                operand_next = false;
            }
            '#' => {
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
                continue;
            }
            '|' if chars.get(at + 1) == Some(&'|') => {
                at += 1;
                operand_next = true;
            }
            // A pipe to or from a command, or something of gawk's own.
            '|' | '@' | '`' => return false,
            // After `print`, a `>` outside brackets sends the output to a file.
            '>' if printing && depth == 0 => return false,
            '(' => {
                depth += 1;
                operand_next = true;
            }
            ')' => {
                depth -= 1;
                operand_next = false;
            }
            ';' | '}' | '\n' | '{' => {
                printing = false;
                operand_next = true;
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = at;
                while at < chars.len() && (chars[at].is_ascii_alphanumeric() || chars[at] == '_') {
                    at += 1;
                }
                let word: String = chars[start..at].iter().collect();
                match word.as_str() {
                    "system" => return false,
                    "print" | "printf" => {
                        printing = true;
                        operand_next = true;
                    }
                    _ => operand_next = false,
                }
                continue;
            }
            c if c.is_whitespace() => {}
            c if c.is_ascii_digit() || c == '$' => operand_next = false,
            _ => operand_next = true,
        }
        at += 1;
    }
    true
}

/// Whether every script `sed` is given only edits the text it reads ([`sed_only_edits`]), and
/// none is kept in a file. Its options must be its own. Words as written.
pub(super) fn sed_scripts_only_edit(after: &[crate::server::autopilot_limit_words::Word]) -> bool {
    let mut scripts: Vec<&crate::server::autopilot_limit_words::Word> = Vec::new();
    let mut by_option = false;
    let mut plain = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let raw = word.raw.as_str();
        at += 1;
        if let Some(long) = raw.strip_prefix("--") {
            match long.split('=').next().unwrap_or(long) {
                "expression" => {
                    by_option = true;
                    if long.contains('=') {
                        // Attached, the word holds more than the script.
                        return false;
                    }
                    scripts.extend(after.get(at));
                    at += 1;
                }
                "in-place" | "quiet" | "silent" | "regexp-extended" | "posix" | "null-data"
                | "separate" | "unbuffered" => {}
                _ => return false,
            }
        } else if let Some(letters) = raw.strip_prefix('-').filter(|letters| !letters.is_empty()) {
            if word.expands {
                return false;
            }
            for (index, letter) in letters.char_indices() {
                match letter {
                    'n' | 'E' | 'r' | 's' | 'u' | 'z' => {}
                    // What follows is the ending of the copy it keeps.
                    'i' | 'I' => break,
                    'e' if index + 1 == letters.len() => {
                        by_option = true;
                        scripts.extend(after.get(at));
                        at += 1;
                    }
                    _ => return false,
                }
            }
        } else {
            plain.push(word);
        }
    }
    if !by_option {
        // The first word is the script; after an empty one (BSD `sed -i ''`) the next is.
        scripts.extend(plain.iter().filter(|word| !word.raw.is_empty()).take(1));
    }
    scripts
        .iter()
        .all(|script| !script.unknown && sed_only_edits(&script.raw))
}

/// Whether the code `perl` is given with `-e` is nothing but text substitutions (`s/a/b/g`,
/// `tr/a/b/`, several with `;` between them, none with the `e` flag that runs the replacement
/// as code). Without `-e` it runs a script file, which is a script like any other. Words as
/// written.
pub(super) fn perl_code_only_substitutes(
    after: &[crate::server::autopilot_limit_words::Word],
) -> bool {
    for (at, word) in after.iter().enumerate() {
        let raw = word.raw.as_str();
        if !raw.starts_with('-') || raw.starts_with("--") {
            continue;
        }
        let Some(found) = raw[1..].find(['e', 'E']) else {
            continue;
        };
        let attached = &raw[1 + found + 1..];
        let code = if attached.is_empty() {
            match after.get(at + 1) {
                Some(code) if !code.unknown => code.raw.as_str(),
                _ => return false,
            }
        } else if word.unknown {
            return false;
        } else {
            attached
        };
        if !perl_only_substitutes(code) {
            return false;
        }
    }
    true
}

fn perl_only_substitutes(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let mut at = 0;
    loop {
        while chars
            .get(at)
            .is_some_and(|c| c.is_whitespace() || *c == ';')
        {
            at += 1;
        }
        let Some(first) = chars.get(at).copied() else {
            return true;
        };
        let translates = match (first, chars.get(at + 1)) {
            ('t', Some('r')) => {
                at += 2;
                true
            }
            ('y', _) => {
                at += 1;
                true
            }
            ('s', _) => {
                at += 1;
                false
            }
            _ => return false,
        };
        let Some(delimiter) = chars.get(at).copied() else {
            return false;
        };
        // A bracket as the delimiter pairs with another: not read.
        if delimiter.is_alphanumeric() || delimiter.is_whitespace() || "({[<".contains(delimiter) {
            return false;
        }
        at += 1;
        for _ in 0..2 {
            loop {
                match chars.get(at).copied() {
                    None => return false,
                    Some('\\') => at += 2,
                    Some(c) if c == delimiter => {
                        at += 1;
                        break;
                    }
                    Some(_) => at += 1,
                }
            }
        }
        while let Some(flag) = chars.get(at).copied().filter(|c| c.is_ascii_alphabetic()) {
            // `e` runs the replacement as code.
            if flag == 'e' && !translates {
                return false;
            }
            at += 1;
        }
    }
}
