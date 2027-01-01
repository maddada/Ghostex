//! A tool call as the `ghostex` command line it stands for.

use serde_json::{Map, Value};

use super::catalog::{tool_named, Reads, Takes, Tool, ANY_COMMAND_TOOL};

/// A `ghostex` command line: the words after `ghostex`, and what it reads on standard input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Command {
    pub(super) args: Vec<String>,
    pub(super) stdin: Option<String>,
}

/// The command `tool` with `arguments` stands for, or why it can't be built.
pub(super) fn command_of(tool: &str, arguments: &Map<String, Value>) -> Result<Command, String> {
    if tool == ANY_COMMAND_TOOL {
        return any_command(arguments);
    }
    let tool = tool_named(tool).ok_or_else(|| format!("Ghostex has no tool named {tool}."))?;
    named_command(tool, arguments)
}

fn any_command(arguments: &Map<String, Value>) -> Result<Command, String> {
    const SHAPE: &str =
        "args takes the words after `ghostex` as a list of texts, such as [\"agents\", \"list\"].";
    if let Some(unknown) = arguments.keys().find(|key| *key != "args") {
        return Err(format!("The ghostex tool takes only args, not {unknown}."));
    }
    let mut args = arguments
        .get("args")
        .and_then(Value::as_array)
        .ok_or(SHAPE)?
        .iter()
        .map(|arg| arg.as_str().map(str::to_string))
        .collect::<Option<Vec<String>>>()
        .ok_or(SHAPE)?;
    if matches!(args.first().map(String::as_str), Some("ghostex" | "gx")) {
        args.remove(0);
    }
    if args.first().is_none_or(|first| first.trim().is_empty()) {
        return Err(SHAPE.to_string());
    }
    if args.iter().any(|arg| arg.contains('\0')) {
        return Err("args can't hold a NUL character.".to_string());
    }
    // A command left running takes the folder and the environment of the shell tool it is run in.
    if args.first().is_some_and(|first| first == "wait") && leaves_running(&args) {
        return Err("Run `ghostex wait --wake-me` in your own shell tool: the command takes along that tool's folder and environment.".to_string());
    }
    Ok(Command { args, stdin: None })
}

fn leaves_running(args: &[String]) -> bool {
    args.iter()
        .take_while(|arg| *arg != "--")
        .any(|arg| arg == "--wake-me")
}

/// `_` and `-` name the same argument: models write either.
fn spelled(name: &str) -> String {
    name.replace('_', "-")
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn is_on(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(on) => Some(*on),
        Value::String(text) if text == "true" => Some(true),
        Value::String(text) if text == "false" => Some(false),
        _ => None,
    }
}

fn named_command(tool: &Tool, arguments: &Map<String, Value>) -> Result<Command, String> {
    let given: Vec<(String, &Value)> = arguments
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(name, value)| (spelled(name), value))
        .collect();
    let value_of = |name: &str| {
        given
            .iter()
            .find(|(given, _)| *given == spelled(name))
            .map(|(_, value)| *value)
    };
    let known = || {
        tool.words
            .iter()
            .map(|word| word.name)
            .chain(tool.body.iter().map(|body| body.name))
            .chain(tool.flags.iter().map(|flag| flag.name))
    };
    if let Some((unknown, _)) = given
        .iter()
        .find(|(name, _)| !known().any(|known| spelled(known) == *name))
    {
        return Err(format!(
            "{} has no {unknown}. It takes: {}.",
            tool.name,
            known().collect::<Vec<_>>().join(", ")
        ));
    }
    let text = |name: &str, value: &Value| {
        as_text(value)
            .filter(|text| !text.contains('\0'))
            .ok_or_else(|| format!("{}: {name} takes a text.", tool.name))
    };

    let mut args: Vec<String> = tool.command.iter().map(|word| word.to_string()).collect();
    let mut words = Vec::new();
    for word in tool.words {
        let value = match value_of(word.name) {
            Some(value) => text(word.name, value)?,
            None => String::new(),
        };
        if value.trim().is_empty() {
            if word.required {
                return Err(format!("{} needs {}: {}", tool.name, word.name, word.about));
            }
            continue;
        }
        if !word.choices.is_empty() && !word.choices.contains(&value.as_str()) {
            return Err(format!(
                "{}: {} is one of {}.",
                tool.name,
                word.name,
                word.choices.join(", ")
            ));
        }
        let flag_like = if tool.reads == Reads::SeparateWithoutDashes {
            value.starts_with('-')
        } else {
            value.starts_with("--")
        };
        if flag_like {
            return Err(format!(
                "{}: {} can't start with a dash.",
                tool.name, word.name
            ));
        }
        if word.choices.is_empty() {
            words.push(value);
        } else {
            // A fixed word is part of the command's name (`work item now`), so it comes before the
            // flags, where the CLI and quiet.rs look for it.
            args.push(value);
        }
    }

    for flag in tool.flags {
        let Some(value) = value_of(flag.name) else {
            continue;
        };
        let name = format!("--{}", flag.name);
        let mut with_value = |value: String| {
            if tool.reads == Reads::Inline {
                args.push(format!("{name}={value}"));
                return Ok(());
            }
            // These commands read the next word, and refuse one that looks like a flag.
            if value.is_empty() || value.starts_with("--") {
                return Err(format!(
                    "{}: {} can't be empty or start with --.",
                    tool.name, flag.name
                ));
            }
            args.extend([name.clone(), value]);
            Ok(())
        };
        match flag.takes {
            Takes::Text | Takes::Number => with_value(text(flag.name, value)?)?,
            Takes::List => match value {
                Value::Array(items) => {
                    for item in items {
                        with_value(text(flag.name, item)?)?;
                    }
                }
                one => with_value(text(flag.name, one)?)?,
            },
            Takes::Switch => match is_on(value) {
                Some(true) => args.push(name),
                Some(false) => {}
                None => return Err(format!("{}: {} is true or false.", tool.name, flag.name)),
            },
            Takes::SwitchOrText => match is_on(value) {
                Some(true) => args.push(name),
                Some(false) => {}
                None => with_value(text(flag.name, value)?)?,
            },
        }
    }

    let mut stdin = None;
    if let Some(body) = &tool.body {
        let given = match value_of(body.name) {
            Some(value) => Some(text(body.name, value)?),
            None => None,
        }
        .filter(|text| !text.trim().is_empty());
        match given {
            Some(text) => {
                if body.flag.is_empty() {
                    if !words.is_empty() {
                        return Err(format!(
                            "{}: give {} or {}, not both.",
                            tool.name, tool.words[0].name, body.name
                        ));
                    }
                    words.push("-".to_string());
                } else {
                    args.extend([body.flag.to_string(), "-".to_string()]);
                }
                stdin = Some(text);
            }
            None if body.required => {
                return Err(format!("{} needs {}: {}", tool.name, body.name, body.about))
            }
            None => {}
        }
    }
    if !words.is_empty() {
        if tool.reads != Reads::SeparateWithoutDashes {
            args.push("--".to_string());
        }
        args.extend(words);
    }
    Ok(Command { args, stdin })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_command_is_left_running_from_these_tools() {
        let wait = |args: &[&str]| {
            let arguments = serde_json::json!({ "args": args });
            any_command(arguments.as_object().unwrap())
        };
        for args in [
            ["wait", "--for", "2h", "--wake-me", "Build", "--", "make"],
            ["ghostex", "wait", "--wake-me", "--for", "2h", "--", "make"],
        ] {
            assert!(wait(&args).is_err(), "{args:?}");
        }
        assert!(wait(&["wait", "--for", "2h", "Look", "--", "ls", "--wake-me"]).is_ok());
    }
}
