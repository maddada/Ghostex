//! Scripts handed to `sed` and `perl` as words: whether one only edits the text it reads.

/// Whether a sed script only edits the text it reads. Only a small shape is read, and it must
/// be read to its end: addresses that are lines, `$` or `/patterns/`, and the commands `s`, `y`,
/// `p`, `d`, `D`, `P`, `n`, `N`, `h`, `H`, `g`, `G`, `x`, `=`, `l`, `z`, `q`, `Q` and braces, each
/// followed by a `;`, a new line, a `}` or the end. Anything else is not read: a command that
/// runs one (`e`, the `e` flag of `s`) or writes a file (`w`, `W`), text to add, a label, a file
/// to read, a pattern whose brackets hold its own delimiter (sed versions disagree on where
/// such a pattern ends).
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
    // The same for a pattern, where `[…]` holds characters as they are: false when a bracket
    // is left open or holds the delimiter or a new line.
    let pattern_to = |at: &mut usize, end: char| -> bool {
        while *at < chars.len() {
            match chars[*at] {
                '\\' => *at += 2,
                '[' => {
                    *at += 1;
                    if chars.get(*at) == Some(&'^') {
                        *at += 1;
                    }
                    // A `]` right at the start is one of its characters.
                    if chars.get(*at) == Some(&']') {
                        *at += 1;
                    }
                    loop {
                        match chars.get(*at).copied() {
                            None | Some('\n') => return false,
                            Some(c) if c == end => return false,
                            Some(']') => {
                                *at += 1;
                                break;
                            }
                            // `[:alpha:]`, `[=a=]`, `[.a.]` inside the brackets.
                            Some('[') if matches!(chars.get(*at + 1), Some(':' | '=' | '.')) => {
                                let kind = chars[*at + 1];
                                *at += 2;
                                loop {
                                    match (chars.get(*at).copied(), chars.get(*at + 1).copied()) {
                                        (None, _) | (Some('\n'), _) => return false,
                                        (Some(c), _) if c == end => return false,
                                        (Some(c), Some(']')) if c == kind => {
                                            *at += 2;
                                            break;
                                        }
                                        _ => *at += 1,
                                    }
                                }
                            }
                            Some(_) => *at += 1,
                        }
                    }
                }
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
                let closed = pattern_to(at, '/');
                while chars
                    .get(*at)
                    .is_some_and(|c| matches!(c, 'i' | 'I' | 'm' | 'M'))
                {
                    *at += 1;
                }
                closed
            }
            // A pattern with a delimiter of its own (`\,x,`) is not read.
            Some('\\') => false,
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
                // A delimiter that means something in a pattern is not read.
                if delimiter.is_alphanumeric()
                    || delimiter.is_whitespace()
                    || matches!(delimiter, '\\' | '[' | ']')
                {
                    return false;
                }
                at += 1;
                let first = if command == 's' {
                    pattern_to(&mut at, delimiter)
                } else {
                    to(&mut at, delimiter)
                };
                if !first || !to(&mut at, delimiter) {
                    return false;
                }
                while let Some(flag) = chars.get(at).copied() {
                    match flag {
                        'g' | 'p' | 'i' | 'I' | 'm' | 'M' if command == 's' => at += 1,
                        flag if flag.is_ascii_digit() && command == 's' => at += 1,
                        _ => break,
                    }
                }
            }
            'p' | 'd' | 'D' | 'P' | 'n' | 'N' | 'h' | 'H' | 'g' | 'G' | 'x' | '=' | 'z' => {}
            '{' | '}' => continue,
            'q' | 'Q' | 'l' => {
                while chars.get(at).is_some_and(|c| c.is_ascii_digit()) {
                    at += 1;
                }
            }
            // Text to add or put in place of the line: every sed takes it to the end of the
            // line, and on over a line that ends with a backslash. Nothing in it is a command.
            'a' | 'i' | 'c' => {
                while let Some(c) = chars.get(at).copied() {
                    if c == '\\' {
                        at += 2;
                    } else if c == '\n' {
                        break;
                    } else {
                        at += 1;
                    }
                }
                at = at.min(chars.len());
            }
            // `e` runs a command, `w` writes a file; a label and a file to read run to the
            // end of a line that sed versions end at different places.
            _ => return false,
        }
        // The command ends here, or it is not one this reads.
        while chars.get(at).is_some_and(|c| matches!(c, ' ' | '\t')) {
            at += 1;
        }
        if !matches!(chars.get(at), None | Some(';' | '\n' | '}')) {
            return false;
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

/// Whether an awk program only reads and prints. It is not parsed into statements, since where
/// a `/` starts a pattern cannot be told for sure; it is searched instead, so that nothing a
/// reading could get wrong decides it. Not read: `system`, `getline`, gawk's `@`, a backtick, a
/// line carried on with a backslash; and from the first `{` on (the actions, where a `print`
/// can stand), a `|` that is not `||`, and a `>` when the program holds a `print`. Text inside
/// `"…"` is left out of the search only when the program holds no `/` at all, so no pattern
/// can hold a quote that hides the rest.
fn awk_program_only_prints(code: &str) -> bool {
    if code.contains(['`', '@']) || code.contains("\\\n") || code.contains("\\\r") {
        return false;
    }
    let patterns = code.contains('/');
    // What is searched: the program without its strings and comments when it holds no `/`.
    let mut searched = String::new();
    if patterns {
        searched.push_str(code);
    } else {
        let chars: Vec<char> = code.chars().collect();
        let mut at = 0;
        while at < chars.len() {
            match chars[at] {
                '"' => {
                    at += 1;
                    loop {
                        match chars.get(at) {
                            // Left open, or over a line's end.
                            None | Some('\n') => return false,
                            Some('\\') => at += 2,
                            Some('"') => break,
                            Some(_) => at += 1,
                        }
                    }
                    searched.push_str("\"\"");
                }
                '#' => {
                    while at < chars.len() && chars[at] != '\n' {
                        at += 1;
                    }
                    continue;
                }
                c => searched.push(c),
            }
            at += 1;
        }
    }
    if searched.contains("system") || searched.contains("getline") {
        return false;
    }
    // Before the first `{` stands a pattern, where nothing prints: a `>` there compares and a
    // `|` there is part of a pattern. (A `{` inside a pattern only makes this start earlier.)
    let action = searched.find('{').unwrap_or(searched.len());
    let acts = &searched.as_bytes()[action..];
    let pipes = acts.iter().enumerate().any(|(at, byte)| {
        *byte == b'|' && acts.get(at + 1) != Some(&b'|') && (at == 0 || acts[at - 1] != b'|')
    });
    if pipes {
        return false;
    }
    !(searched.contains("print") && acts.contains(&b'>'))
}

/// Whether the `sed` here is BSD's, whose `-i` takes the next word as the ending of the copy
/// it keeps (`sed -i '' script file`); GNU's takes one only attached (`-i.bak`).
pub(in crate::server) const BSD_SED: bool = cfg!(any(
    target_os = "macos",
    target_os = "ios",
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
));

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
                    // What follows in the word is the ending of the copy it keeps. BSD sed
                    // takes the next word for it when nothing follows: that word is no script.
                    'i' | 'I' => {
                        if BSD_SED && index + letter.len_utf8() == letters.len() {
                            if after.get(at).is_none() {
                                return false;
                            }
                            at += 1;
                        }
                        break;
                    }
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
/// `tr/a/b/`, several with `;` between them). Its options must be the few read here (`-p`, `-n`,
/// `-l`, `-a`, `-i` with an ending, `-0`, `-w`, `-e`); a module to load, a folder to search or
/// any other option is not read. Without `-e` it runs a script file, which is a script like any
/// other. Words as written.
pub(super) fn perl_code_only_substitutes(
    after: &[crate::server::autopilot_limit_words::Word],
) -> bool {
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let raw = word.raw.as_str();
        at += 1;
        if !raw.starts_with('-') || raw == "-" || raw == "--" {
            // The script file, or the files the code reads.
            at -= usize::from(raw != "--");
            break;
        }
        if raw.starts_with("--") || word.expands {
            return false;
        }
        let mut letters = raw[1..].chars().peekable();
        let mut coded = false;
        while let Some(letter) = letters.next() {
            match letter {
                'p' | 'n' | 'l' | 'a' | 'w' | '0' => {}
                // The ending of the copy it keeps runs to the end of the word.
                'i' => {
                    let ending: String = letters.by_ref().collect();
                    if !ending.is_empty()
                        && !(ending.starts_with(['.', '~'])
                            && ending
                                .chars()
                                .all(|c| c.is_alphanumeric() || ".~_-".contains(c)))
                    {
                        return false;
                    }
                }
                'e' | 'E' if letters.peek().is_none() => coded = true,
                _ => return false,
            }
        }
        if coded {
            match after.get(at) {
                Some(code) if !code.unknown && perl_only_substitutes(&code.raw) => at += 1,
                _ => return false,
            }
        }
    }
    // The files it reads: Perl opens each the old way, where a name that starts with `|`, `<`,
    // `>` or `+>` or ends with `|` is a command to run or a file to write. Only a name made of
    // plain characters is a file for sure.
    after[at.min(after.len())..].iter().all(|file| {
        let name = file.raw.as_str();
        !file.open()
            && !name.is_empty()
            && !name.starts_with(['-', '+'])
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_./~-+,=:@%".contains(c))
    })
}

/// Whether Perl code is only `s`, `tr` and `y` with plain text in them. Perl runs code inside
/// a pattern (`(?{…})`) and puts values and the results of code into both parts (`$name`,
/// `@{[…]}`), with or without the `e` flag, so a part that holds an `@`, a backtick, a `(?{`
/// or a `$` before anything but a digit, an `&` or the end of a group is not read.
fn perl_only_substitutes(code: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let plain = |part: &[char]| -> bool {
        let mut at = 0;
        while at < part.len() {
            match part[at] {
                '\\' => at += 1,
                '@' | '`' => return false,
                '(' if part.get(at + 1) == Some(&'?')
                    && matches!(part.get(at + 2), Some('{' | '?' | 'p' | 'P' | '&' | 'R')) =>
                {
                    return false
                }
                '$' if !matches!(part.get(at + 1), None | Some('0'..='9' | '&' | ')' | '|')) => {
                    return false
                }
                _ => {}
            }
            at += 1;
        }
        true
    };
    let mut at = 0;
    let mut statements = 0;
    loop {
        while chars
            .get(at)
            .is_some_and(|c| c.is_whitespace() || *c == ';')
        {
            at += 1;
        }
        let Some(first) = chars.get(at).copied() else {
            // One substitution, no more.
            return statements == 1;
        };
        statements += 1;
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
        // A bracket as the delimiter pairs with another, a quote stops values being put in,
        // a `?` matches once: not read.
        if delimiter.is_alphanumeric()
            || delimiter.is_whitespace()
            || "({[<'\"?\\$@`".contains(delimiter)
        {
            return false;
        }
        at += 1;
        for _ in 0..2 {
            let start = at;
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
            if !translates && !plain(&chars[start..(at - 1).min(chars.len())]) {
                return false;
            }
        }
        while let Some(flag) = chars.get(at).copied().filter(|c| c.is_ascii_alphabetic()) {
            // `e` runs the replacement as code; any flag but the usual ones is not read.
            let known = if translates {
                "cdsr".contains(flag)
            } else {
                "gimsxr".contains(flag)
            };
            if !known {
                return false;
            }
            at += 1;
        }
        // The next statement, or the end.
        if !matches!(chars.get(at), None | Some(';'))
            && !chars.get(at).is_some_and(|c| c.is_whitespace())
        {
            return false;
        }
    }
}
