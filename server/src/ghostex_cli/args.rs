use std::collections::{BTreeMap, HashSet};

use serde_json::Value;

/*
CDXC:Cli 2026-07-13:
Faithful port of the Node CLI's parseArgs/multiValueFlag. Flag values keep the
JS shape: a flag with no following value (or followed by another --flag) is
boolean true; otherwise it captures the next argument as a string. Short flag
clusters (-ab) set each letter to true. `--` ends flag parsing.
*/

#[derive(Clone, Debug, PartialEq)]
pub enum FlagValue {
    Bool(bool),
    Text(String),
}

impl FlagValue {
    pub fn as_json(&self) -> Value {
        match self {
            FlagValue::Bool(value) => Value::Bool(*value),
            FlagValue::Text(value) => Value::String(value.clone()),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Flags(pub BTreeMap<String, FlagValue>);

impl Flags {
    /// Looks up a flag by either its camelCase key (how `parse_args` stores `--kebab-case`
    /// flags) or its kebab-case spelling, so callers using either form find the same entry.
    pub fn get(&self, key: &str) -> Option<&FlagValue> {
        self.0.get(key).or_else(|| {
            key.contains('-')
                .then(|| to_camel_case(key))
                .and_then(|camel| self.0.get(&camel))
        })
    }

    pub fn contains(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// JS truthiness of `flags.key`: absent → false; boolean true → true;
    /// string → true unless empty.
    pub fn truthy(&self, key: &str) -> bool {
        match self.get(key) {
            None => false,
            Some(FlagValue::Bool(value)) => *value,
            Some(FlagValue::Text(value)) => !value.is_empty(),
        }
    }

    /// String(flags.key) when present, regardless of type.
    pub fn text(&self, key: &str) -> Option<String> {
        self.get(key).map(|value| match value {
            FlagValue::Bool(flag) => flag.to_string(),
            FlagValue::Text(text) => text.clone(),
        })
    }

    /// Only a captured string value (not boolean flags).
    pub fn string_value(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(FlagValue::Text(text)) => Some(text.as_str()),
            _ => None,
        }
    }

    /// Number(flags.key ?? default): JS Number coercion, NaN → None.
    pub fn number(&self, key: &str) -> Option<f64> {
        match self.get(key)? {
            FlagValue::Bool(true) => Some(1.0),
            FlagValue::Bool(false) => Some(0.0),
            FlagValue::Text(text) => js_number(text),
        }
    }

    pub fn insert_bool(&mut self, key: &str, value: bool) {
        self.0
            .insert(normalize_flag_key(key), FlagValue::Bool(value));
    }

    pub fn insert_text(&mut self, key: &str, value: &str) {
        self.0
            .insert(normalize_flag_key(key), FlagValue::Text(value.to_string()));
    }
}

fn normalize_flag_key(key: &str) -> String {
    if key.contains('-') {
        to_camel_case(key)
    } else {
        key.to_string()
    }
}

/// Global flags accepted by RPC-backed CLI commands (read by `rpc.rs`).
pub const RPC_GLOBAL_FLAGS: &[&str] = &[
    "server",
    "computer",
    "port",
    "timeout",
    "token",
    "tokenStdin",
    "tokenFromStdin",
    "baseUrl",
    "localPort",
    "forwardPort",
    "remotePort",
    "noWait",
];

/// Converts a normalized camelCase flag key back to its CLI spelling (`--kebab-case` or `-x`).
pub fn format_flag_name(key: &str) -> String {
    if key.chars().count() == 1 {
        return format!("-{key}");
    }
    let mut out = String::with_capacity(key.len() + 4);
    out.push_str("--");
    for ch in key.chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

/// Refuses any parsed flag whose normalized key is not listed in `allowed`.
pub fn reject_unknown_flags(
    flags: &Flags,
    command: &str,
    allowed: &[&str],
) -> super::rpc::CliResult<()> {
    let allowed_normalized: Vec<String> = allowed.iter().map(|k| normalize_flag_key(k)).collect();
    for key in flags.0.keys() {
        if !allowed_normalized.iter().any(|allowed| allowed == key) {
            return Err(super::rpc::CliError::Other(format!(
                "Unknown flag {} for {command}.",
                format_flag_name(key)
            )));
        }
    }
    Ok(())
}

/// JS Number("...") semantics for the subset the CLI uses: trimmed decimal
/// integers/floats; empty string → 0; otherwise None (NaN).
pub fn js_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some(0.0);
    }
    trimmed.parse::<f64>().ok()
}

#[derive(Clone, Debug, Default)]
pub struct ParsedArgs {
    pub flags: Flags,
    pub rest: Vec<String>,
}

/// `-h` or `--help` anywhere before a `--`.
pub fn asks_for_help(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| matches!(arg.as_str(), "-h" | "--help"))
}

/// `-h` written out as `--help`, so [`parse_args`] never reads it as the value of the flag before
/// it (`agent-hooks install --all -h` installed the hooks).
pub fn spell_out_help(args: &mut [String]) {
    for arg in args.iter_mut().take_while(|arg| *arg != "--") {
        if arg == "-h" {
            *arg = "--help".to_string();
        }
    }
}

pub fn parse_args(args: &[String]) -> ParsedArgs {
    let mut flags = Flags::default();
    let mut rest: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if arg == "--" {
            rest.extend(args.iter().skip(index + 1).cloned());
            break;
        }
        if arg.starts_with('-') && !arg.starts_with("--") && arg.len() > 1 {
            for short_flag in arg[1..].chars() {
                flags
                    .0
                    .insert(short_flag.to_string(), FlagValue::Bool(true));
            }
            index += 1;
            continue;
        }
        if !arg.starts_with("--") {
            rest.push(arg.to_string());
            index += 1;
            continue;
        }
        let body = &arg[2..];
        if let Some(equals_index) = body.find('=') {
            flags.0.insert(
                to_camel_case(&body[..equals_index]),
                FlagValue::Text(body[equals_index + 1..].to_string()),
            );
            index += 1;
            continue;
        }
        let key = to_camel_case(body);
        let next = args.get(index + 1);
        match next {
            Some(next) if !next.starts_with("--") => {
                flags.0.insert(key, FlagValue::Text(next.clone()));
                index += 2;
            }
            _ => {
                flags.0.insert(key, FlagValue::Bool(true));
                index += 1;
            }
        }
    }
    ParsedArgs { flags, rest }
}

pub fn multi_value_flag(args: &[String], names: &[&str]) -> Vec<String> {
    let normalized_names: HashSet<String> = names
        .iter()
        .map(|name| {
            name.chars()
                .flat_map(|letter| {
                    if letter.is_ascii_uppercase() {
                        vec!['-', letter.to_ascii_lowercase()]
                    } else {
                        vec![letter]
                    }
                })
                .collect::<String>()
        })
        .collect();
    let mut values: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        if !arg.starts_with("--") {
            index += 1;
            continue;
        }
        let body = &arg[2..];
        let (name, inline_value) = match body.find('=') {
            Some(equals_index) => (&body[..equals_index], Some(&body[equals_index + 1..])),
            None => (body, None),
        };
        if !normalized_names.contains(name) {
            index += 1;
            continue;
        }
        if let Some(inline_value) = inline_value {
            for value in inline_value.split(',') {
                let value = value.trim();
                if !value.is_empty() && seen.insert(value.to_string()) {
                    values.push(value.to_string());
                }
            }
            index += 1;
            continue;
        }
        index += 1;
        while index < args.len() && !args[index].starts_with("--") {
            for value in args[index].split(',') {
                let value = value.trim();
                if !value.is_empty() && seen.insert(value.to_string()) {
                    values.push(value.to_string());
                }
            }
            index += 1;
        }
    }
    values
}

pub fn to_camel_case(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut chars = value.chars().peekable();
    while let Some(character) = chars.next() {
        if character == '-' {
            if let Some(next) = chars.peek() {
                if next.is_ascii_lowercase() {
                    let next = chars.next().expect("peeked char");
                    output.push(next.to_ascii_uppercase());
                    continue;
                }
            }
            output.push(character);
            continue;
        }
        output.push(character);
    }
    output
}

pub fn parse_boolean(value: &FlagValue) -> bool {
    match value {
        FlagValue::Bool(flag) => *flag,
        FlagValue::Text(text) => text == "true" || text == "1" || text == "yes",
    }
}

pub fn parse_json_value(value: &str) -> Option<Value> {
    serde_json::from_str(value).ok()
}

pub fn named_body_file(path: Option<&str>) -> bool {
    path.is_some_and(|path| !matches!(path, "-" | "/dev/stdin" | "/dev/fd/0"))
}

/// The text a message or task `--body-file` names, `what` saying what it is in an error ("message",
/// "task"); `-` reads standard input to its end. A leading byte order mark is dropped.
///
/// CDXC:AgentMessaging 2026-11-19 WHY: on m7-arch a coordinator put a backtick-quoted command
/// inside the double-quoted text of `ghostex agents send <ref> "..."`; bash ran it as a command
/// substitution before ghostex started (`ops.sh --stdin`, which read the Bash tool's stdin that
/// never closes), so the call hung 80 seconds and the user's messages waited behind it. A quoted
/// heredoc (`--body-file - <<'EOF'`) is the one form no shell expands, and it needs no file. An
/// interactive terminal is refused rather than waited on. Windows PowerShell 5.1 writes a byte
/// order mark at the start of a UTF-8 file or pipe, which would otherwise open the message.
pub fn read_body_file(path: &str, what: &str) -> Result<String, String> {
    use std::io::{IsTerminal, Read};
    let text = if path == "-" {
        let mut stdin = std::io::stdin();
        if stdin.is_terminal() {
            return Err(format!(
                "--body-file - reads the {what} from standard input, and nothing was piped in. Use a heredoc (<<'EOF' ... EOF), a pipe, or --body-file <path>."
            ));
        }
        let mut text = String::new();
        stdin
            .read_to_string(&mut text)
            .map_err(|error| format!("Could not read the {what} from standard input: {error}"))?;
        text
    } else {
        super::named_files::read_to_string(std::path::Path::new(path))
            .map_err(|error| format!("Could not read {what} file {path}: {error}"))?
    };
    Ok(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_string(),
        None => text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    #[test]
    fn parse_args_matches_node_cli_shapes() {
        let parsed = parse_args(&args(&[
            "one",
            "--json",
            "--project-id",
            "P1",
            "--title=My Title",
            "-ab",
            "--",
            "--not-a-flag",
        ]));
        assert_eq!(parsed.rest, vec!["one", "--not-a-flag"]);
        assert_eq!(parsed.flags.text("json"), Some("true".to_string()));
        assert_eq!(parsed.flags.string_value("projectId"), Some("P1"));
        assert_eq!(parsed.flags.string_value("title"), Some("My Title"));
        assert!(parsed.flags.truthy("a"));
        assert!(parsed.flags.truthy("b"));
    }

    #[test]
    fn a_short_help_flag_is_never_a_value() {
        let mut words = args(&["install", "--all", "-h", "--", "-h"]);
        spell_out_help(&mut words);
        let parsed = parse_args(&words);
        assert!(parsed.flags.truthy("all") && parsed.flags.truthy("help"));
        assert_eq!(parsed.rest, vec!["install", "-h"]);
    }

    #[test]
    fn parse_args_flag_consumes_next_non_flag() {
        let parsed = parse_args(&args(&["--lines", "40", "session-name"]));
        assert_eq!(parsed.flags.string_value("lines"), Some("40"));
        assert_eq!(parsed.rest, vec!["session-name"]);
    }

    #[test]
    fn multi_value_flag_collects_comma_and_repeat_values() {
        let values = multi_value_flag(
            &args(&["--agent=a,b", "--agent", "c", "d", "--other", "x"]),
            &["agent"],
        );
        assert_eq!(values, vec!["a", "b", "c", "d"]);
    }

    #[test]
    fn camel_case_matches_js_regex() {
        assert_eq!(to_camel_case("project-id"), "projectId");
        assert_eq!(to_camel_case("token-from-stdin"), "tokenFromStdin");
        assert_eq!(to_camel_case("a--b"), "a-B");
        assert_eq!(to_camel_case("trailing-"), "trailing-");
    }

    #[test]
    fn reject_unknown_flags_reports_kebab_and_short_names() {
        let parsed = parse_args(&args(&["--json", "--project-id", "P1"]));
        assert!(
            reject_unknown_flags(&parsed.flags, "ghostex test", &["json", "project-id"]).is_ok()
        );
        assert!(
            reject_unknown_flags(&parsed.flags, "ghostex test", &["json", "projectId"]).is_ok()
        );

        let parsed = parse_args(&args(&["--json", "--bogus-flag", "1"]));
        let err = reject_unknown_flags(&parsed.flags, "ghostex test", &["json"])
            .unwrap_err()
            .to_string();
        assert_eq!(err, "Unknown flag --bogus-flag for ghostex test.");

        let parsed = parse_args(&args(&["-z"]));
        let err = reject_unknown_flags(&parsed.flags, "ghostex test", &["json"])
            .unwrap_err()
            .to_string();
        assert_eq!(err, "Unknown flag -z for ghostex test.");
    }
}
