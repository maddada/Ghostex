use crate::agent_hooks::plugin_sources::yaml_double_quote;
use crate::agents::command_word;

/*
CDXC:AgentHooks 2026-12-18 WHY:
Rovo Dev rewrites its config.yml each time it starts. It drops every comment, moves list items to their key's indent and folds a long command onto a second line, so marker comments last only until the next session and Ghostex finds its hooks by their command.
Rovo Dev also runs only the first `eventHooks.events` entry of an event, and YAML keeps only the last `eventHooks:` key. A block of Ghostex's own either silences the user's hooks or is ignored, so the command is added to the user's entry for that event instead.
*/
pub(super) const ROVODEV_HOOK_EVENTS: [&str; 3] = ["on_complete", "on_error", "on_tool_permission"];

type Item = (usize, usize);

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn is_filler(line: &str) -> bool {
    let trimmed = line.trim();
    trimmed.is_empty() || trimmed.starts_with('#')
}

/// The key of `text` (`key: value`, or `key:` alone), when it starts with one.
fn key_of(text: &str) -> Option<&str> {
    let (key, rest) = text.split_once(':')?;
    (rest.is_empty() || rest.starts_with(' ')).then(|| key.trim().trim_matches(['"', '\'']))
}

/// The inline value after `key:` on a line, without a trailing comment.
fn inline_value(text: &str) -> &str {
    let value = text.split_once(':').map_or("", |(_, value)| value.trim());
    if value.starts_with(['"', '\'']) {
        return value;
    }
    value.split(" #").next().unwrap_or("").trim()
}

/// An inline value that means "nothing here yet", which a block below the key can replace.
fn is_empty_inline(value: &str) -> bool {
    matches!(value, "" | "{}" | "[]" | "~" | "null")
}

/// The column where the mapping of a `- ` list item starts (`- name:` → after the dash).
fn item_key_column(line: &str) -> usize {
    let dash = indent_of(line);
    let after = &line[dash + 1..];
    dash + 1 + (after.len() - after.trim_start().len())
}

/// The lines after `key_index` that hold its value: deeper lines and a list at the key's own
/// indent (`events:` then `- name: …` below it, as Rovo Dev writes it). Trailing blank and
/// comment lines are left to what follows.
fn value_end(lines: &[String], key_index: usize, key_column: usize) -> usize {
    let mut end = key_index + 1;
    for (index, line) in lines.iter().enumerate().skip(key_index + 1) {
        if is_filler(line) {
            continue;
        }
        let indent = indent_of(line);
        if indent < key_column || (indent == key_column && !line.trim_start().starts_with('-')) {
            break;
        }
        end = index + 1;
    }
    end
}

/// The items of the list that is the value of the key at `key_index`.
fn list_items(lines: &[String], key_index: usize, key_column: usize) -> Vec<Item> {
    let end = value_end(lines, key_index, key_column);
    let mut starts = Vec::new();
    let mut item_indent = None;
    for (index, line) in lines.iter().enumerate().take(end).skip(key_index + 1) {
        if is_filler(line) || !line.trim_start().starts_with('-') {
            continue;
        }
        let indent = indent_of(line);
        if *item_indent.get_or_insert(indent) == indent {
            starts.push(index);
        }
    }
    let mut items = Vec::new();
    for (position, &start) in starts.iter().enumerate() {
        let mut item_end = starts.get(position + 1).copied().unwrap_or(end);
        while item_end > start + 1 && is_filler(&lines[item_end - 1]) {
            item_end -= 1;
        }
        items.push((start, item_end));
    }
    items
}

/// The line holding `key` in a list item's mapping, and the column the key starts at.
fn item_key_line(lines: &[String], (start, end): Item, key: &str) -> Option<(usize, usize)> {
    let column = item_key_column(&lines[start]);
    (start..end).find_map(|index| {
        let line = &lines[index];
        if index != start && (is_filler(line) || indent_of(line) != column) {
            return None;
        }
        (key_of(&line[column.min(line.len())..]) == Some(key)).then_some((index, column))
    })
}

/// The style of a block scalar header, `>` (folded) or `|` (literal), with optional chomping
/// and indentation indicators.
fn block_scalar_style(value: &str) -> Option<char> {
    let style = value
        .chars()
        .next()
        .filter(|&style| style == '>' || style == '|')?;
    value[1..]
        .chars()
        .all(|character| matches!(character, '-' | '+' | '1'..='9'))
        .then_some(style)
}

/// Joins a scalar's lines as YAML folds them: the line break between two lines becomes a space,
/// and each blank line (an empty part) a line break.
fn fold_lines(parts: &[String]) -> String {
    let mut value = String::new();
    let mut at_line_start = true;
    for part in parts {
        if part.is_empty() {
            value.push('\n');
            at_line_start = true;
            continue;
        }
        if !at_line_start {
            value.push(' ');
        }
        value.push_str(part);
        at_line_start = false;
    }
    value
}

/// The end of the quoted scalar that starts `value`, so a comment after it isn't read as part of it.
fn quoted_scalar_end(value: &str) -> Option<usize> {
    let quote = value
        .chars()
        .next()
        .filter(|&quote| quote == '"' || quote == '\'')?;
    let mut characters = value.char_indices().skip(1).peekable();
    while let Some((index, character)) = characters.next() {
        if quote == '"' && character == '\\' {
            characters.next();
        } else if character == quote {
            if quote == '\'' && characters.peek().is_some_and(|&(_, next)| next == '\'') {
                characters.next();
                continue;
            }
            return Some(index + 1);
        }
    }
    None
}

/// A scalar value that may be quoted, a block scalar, or folded over several lines as Rovo Dev
/// writes long commands. The lines are joined as YAML joins them: folded, or keeping every line
/// break in a `|` block. A blank line between them is part of the value. Trailing line breaks
/// are dropped.
fn scalar_value(lines: &[String], (index, column): (usize, usize), end: usize) -> String {
    let first = inline_value(&lines[index][column..]);
    let block = block_scalar_style(first);
    let mut parts = if block.is_some() || first.is_empty() {
        Vec::new()
    } else {
        vec![first.to_string()]
    };
    let mut blank_lines = 0;
    for line in &lines[index + 1..end] {
        if line.trim().is_empty() {
            blank_lines += 1;
            continue;
        }
        if indent_of(line) <= column {
            break;
        }
        parts.extend(std::iter::repeat_n(String::new(), blank_lines));
        blank_lines = 0;
        parts.push(line.trim().to_string());
    }
    if block == Some('|') {
        return parts.join("\n");
    }
    let mut value = fold_lines(&parts);
    if block == Some('>') {
        return value;
    }
    if let Some(end) = quoted_scalar_end(&value) {
        value.truncate(end);
    }
    if let Some(inner) = value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    {
        let mut unescaped = String::new();
        let mut characters = inner.chars();
        while let Some(character) = characters.next() {
            match (character, character == '\\') {
                (_, true) => match characters.next() {
                    Some('n') => unescaped.push('\n'),
                    Some('t') => unescaped.push('\t'),
                    Some(other) => unescaped.push(other),
                    None => {}
                },
                (character, false) => unescaped.push(character),
            }
        }
        return unescaped;
    }
    if let Some(inner) = value
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
    {
        return inner.replace("''", "'");
    }
    value
}

fn item_name(lines: &[String], item: Item) -> Option<String> {
    item_key_line(lines, item, "name").map(|key| scalar_value(lines, key, item.1))
}

fn command_value(lines: &[String], item: Item) -> Option<String> {
    item_key_line(lines, item, "command").map(|key| scalar_value(lines, key, item.1))
}

fn shell_words(command: &str) -> Vec<String> {
    std::iter::successors(command_word(command, 0), |(_, end, _)| {
        command_word(command, *end)
    })
    .map(|(_, _, word)| word)
    .collect()
}

/// The last component of a path word, lowercase.
fn file_name(word: &str) -> String {
    word.rsplit(['/', '\\'])
        .next()
        .unwrap_or(word)
        .to_ascii_lowercase()
}

/// A program word's file name, lowercase and without `.exe`.
fn program_name(word: &str) -> String {
    let name = file_name(word);
    name.strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(name)
}

/// Whether a command runs Ghostex's notify script, in a shape every Rovo Dev hook Ghostex has
/// written has: `GHOSTEX_AGENT=… [/bin/bash] …/agent-shell-notify.sh`, or on Windows
/// `powershell … -Command "& gxserver agent-hook-notify-native …"`. A user's command that only
/// names the script or a Ghostex folder, such as `tail ~/.ghostexterm/agent-shell-notify.sh`, or
/// runs another program or script, stays theirs.
fn runs_ghostex_notify(command: &str) -> bool {
    let words = shell_words(command);
    let mut words = words
        .iter()
        .skip_while(|word| {
            word.split_once('=')
                .is_some_and(|(name, _)| !name.contains('/'))
        })
        .map(String::as_str);
    let Some(program) = words.next() else {
        return false;
    };
    let rest = words.collect::<Vec<_>>();
    match program_name(program).as_str() {
        "bash" | "sh" => rest.first().is_some_and(|word| is_notify_script(word)),
        "powershell" | "pwsh" => rest
            .iter()
            .position(|word| word.eq_ignore_ascii_case("-command"))
            .and_then(|index| rest.get(index + 1))
            .is_some_and(|inner| {
                let inner = shell_words(inner);
                let inner = inner.iter().map(String::as_str).collect::<Vec<_>>();
                let inner = inner.strip_prefix(&["&"]).unwrap_or(&inner);
                inner.first().is_some_and(|program| is_gxserver(program))
                    && runs_notify_native(&inner[1..])
            }),
        _ => is_notify_script(program),
    }
}

fn is_notify_script(word: &str) -> bool {
    file_name(word) == "agent-shell-notify.sh"
}

/// gxserver at any path, or the executable that is running: `windows::command` writes
/// `current_exe()` into the hook, and a test or dev build has another name.
fn is_gxserver(word: &str) -> bool {
    let name = program_name(word);
    name == "gxserver"
        || std::env::current_exe().is_ok_and(|path| {
            path.file_name()
                .is_some_and(|current| program_name(&current.to_string_lossy()) == name)
        })
}

/// gxserver's arguments when it runs the notify script for a Windows hook:
/// `agent-hook-notify-native <notify script> <agent>`.
fn runs_notify_native(arguments: &[&str]) -> bool {
    arguments.first() == Some(&"agent-hook-notify-native")
        && arguments.get(1).is_some_and(|word| is_notify_script(word))
}

fn text_lines(text: &str) -> Vec<String> {
    text.replace("\r\n", "\n")
        .split('\n')
        .map(ToString::to_string)
        .collect()
}

/// The top-level `eventHooks:` key Rovo Dev reads: the last one, as YAML keeps the last
/// duplicate.
fn event_hooks_line(lines: &[String]) -> Option<usize> {
    lines
        .iter()
        .rposition(|line| indent_of(line) == 0 && key_of(line) == Some("eventHooks"))
}

/// `eventHooks.events`: its line and key column.
fn events_line(lines: &[String], hooks_index: usize) -> Option<(usize, usize)> {
    let end = value_end(lines, hooks_index, 0);
    let column = lines[hooks_index + 1..end]
        .iter()
        .find(|line| !is_filler(line))
        .map(|line| indent_of(line))?;
    (hooks_index + 1..end)
        .find(|&index| {
            let line = &lines[index];
            !is_filler(line)
                && indent_of(line) == column
                && key_of(line.trim_start()) == Some("events")
        })
        .map(|index| (index, column))
}

fn event_items(lines: &[String]) -> Vec<Item> {
    let Some(hooks_index) = event_hooks_line(lines) else {
        return Vec::new();
    };
    events_line(lines, hooks_index)
        .map(|(index, column)| list_items(lines, index, column))
        .unwrap_or_default()
}

/// The commands of an event entry, each as its `- ` item.
fn command_items(lines: &[String], event: Item) -> Option<((usize, usize), Vec<Item>)> {
    let key = item_key_line(lines, event, "commands")?;
    Some((key, list_items(lines, key.0, key.1)))
}

/// Whether the first entry of each of Ghostex's events, the only one Rovo Dev runs, runs
/// `command`.
pub(crate) fn rovodev_hooks_are_current(text: &str, command: &str) -> bool {
    let lines = text_lines(text);
    let events = event_items(&lines);
    ROVODEV_HOOK_EVENTS.iter().all(|event| {
        events
            .iter()
            .find(|&&item| item_name(&lines, item).as_deref() == Some(*event))
            .and_then(|&item| command_items(&lines, item))
            .is_some_and(|(_, commands)| {
                commands.iter().any(|&command_item| {
                    command_value(&lines, command_item).as_deref() == Some(command)
                })
            })
    })
}

/// Whether any `eventHooks.events` command runs Ghostex's notify script.
pub(crate) fn rovodev_ghostex_hook_present(text: &str) -> bool {
    let lines = text_lines(text);
    event_items(&lines).into_iter().any(|event| {
        command_items(&lines, event).is_some_and(|(_, commands)| {
            commands.into_iter().any(|command| {
                command_value(&lines, command).is_some_and(|value| runs_ghostex_notify(&value))
            })
        })
    })
}

/// Removes every command that runs Ghostex's notify script from the `eventHooks.events` entries,
/// and the entries that held nothing else. With `keep_entries`, the first entry of each of
/// Ghostex's events stays, without commands, for install to fill again: it keeps its place and
/// any other keys Rovo Dev wrote into it. A user's own commands and entries stay as they are.
/// Returns whether anything was removed.
pub(super) fn remove_rovodev_ghostex_commands(lines: &mut Vec<String>, keep_entries: bool) -> bool {
    let mut removed = false;
    'scan: loop {
        let events = event_items(lines);
        for (position, &event) in events.iter().enumerate() {
            let Some((_, commands)) = command_items(lines, event) else {
                continue;
            };
            for &(start, end) in commands.iter().rev() {
                if !command_value(lines, (start, end))
                    .is_some_and(|value| runs_ghostex_notify(&value))
                {
                    continue;
                }
                removed = true;
                let name = item_name(lines, event);
                let refilled = keep_entries
                    && name
                        .as_deref()
                        .is_some_and(|name| ROVODEV_HOOK_EVENTS.contains(&name))
                    && events[..position]
                        .iter()
                        .all(|&other| item_name(lines, other) != name);
                if commands.len() == 1 && !refilled {
                    lines.drain(event.0..event.1);
                } else {
                    lines.drain(start..end);
                }
                continue 'scan;
            }
        }
        break;
    }
    if removed {
        if let Some(hooks_index) = event_hooks_line(lines) {
            if let Some((index, column)) = events_line(lines, hooks_index) {
                if list_items(lines, index, column).is_empty() {
                    lines[index] = format!("{}events: []", " ".repeat(column));
                }
            }
        }
    }
    removed
}

/// Adds `command` to the `eventHooks.events` entry of each of Ghostex's events, creating the
/// keys and entries that are missing. An `eventHooks` or `events` written inline with
/// content is left alone and reported as `Err` with the key's name.
pub(super) fn merge_rovodev_event_hooks(
    lines: &mut Vec<String>,
    command: &str,
) -> Result<(), &'static str> {
    remove_rovodev_ghostex_commands(lines, true);
    let command_line = |indent: usize| {
        format!(
            "{}- command: {}",
            " ".repeat(indent),
            yaml_double_quote(command)
        )
    };
    let new_event = |indent: usize, event: &str| {
        vec![
            format!("{}- name: {event}", " ".repeat(indent)),
            format!("{}commands:", " ".repeat(indent + 2)),
            command_line(indent + 4),
        ]
    };

    let Some(hooks_index) = event_hooks_line(lines) else {
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push("eventHooks:".to_string());
        lines.push("  events:".to_string());
        for event in ROVODEV_HOOK_EVENTS {
            lines.extend(new_event(4, event));
        }
        return Ok(());
    };
    if !is_empty_inline(inline_value(&lines[hooks_index])) {
        return Err("eventHooks");
    }
    lines[hooks_index] = "eventHooks:".to_string();

    let (events_index, events_column) = match events_line(lines, hooks_index) {
        Some((index, column)) => {
            if !is_empty_inline(inline_value(&lines[index])) {
                return Err("events");
            }
            lines[index] = format!("{}events:", " ".repeat(column));
            (index, column)
        }
        None => {
            lines.insert(hooks_index + 1, "  events:".to_string());
            (hooks_index + 1, 2)
        }
    };

    let events = list_items(lines, events_index, events_column);
    let item_indent = events
        .first()
        .map_or(events_column + 2, |&(start, _)| indent_of(&lines[start]));
    let mut insertions: Vec<(usize, Vec<String>)> = Vec::new();
    let mut missing = Vec::new();
    for event in ROVODEV_HOOK_EVENTS {
        let Some(&item) = events
            .iter()
            .find(|&&item| item_name(lines, item).as_deref() == Some(event))
        else {
            missing.push(event);
            continue;
        };
        match command_items(lines, item) {
            Some(((key_index, key_column), commands)) => {
                if !is_empty_inline(inline_value(&lines[key_index][key_column..])) {
                    return Err("commands");
                }
                lines[key_index] = format!("{}commands:", &lines[key_index][..key_column]);
                let command_indent = commands
                    .first()
                    .map_or(key_column + 2, |&(start, _)| indent_of(&lines[start]));
                let at = commands.last().map_or(key_index + 1, |&(_, end)| end);
                insertions.push((at, vec![command_line(command_indent)]));
            }
            None => {
                let column = item_key_column(&lines[item.0]);
                insertions.push((
                    item.1,
                    vec![
                        format!("{}commands:", " ".repeat(column)),
                        command_line(column + 2),
                    ],
                ));
            }
        }
    }
    if !missing.is_empty() {
        let at = value_end(lines, events_index, events_column);
        let block = missing
            .into_iter()
            .flat_map(|event| new_event(item_indent, event))
            .collect();
        insertions.push((at, block));
    }
    // Bottom-up so the earlier indexes stay valid. Two blocks at one line (the last entry's
    // command and the new entries after it) go in reverse, which keeps them in order.
    insertions.sort_by_key(|(at, _)| *at);
    for (at, block) in insertions.into_iter().rev() {
        lines.splice(at..at, block);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMAND: &str =
        "GHOSTEX_AGENT='rovodev' /bin/bash '/Users/me/Library/Application Support/Ghostex/hooks/agent-shell-notify.sh'";

    fn lines(text: &str) -> Vec<String> {
        text.split('\n').map(ToString::to_string).collect()
    }

    fn merged(text: &str) -> String {
        let mut lines = lines(text);
        merge_rovodev_event_hooks(&mut lines, COMMAND).expect("merge");
        lines.join("\n")
    }

    fn removed(text: &str) -> String {
        let mut lines = lines(text);
        remove_rovodev_ghostex_commands(&mut lines, false);
        lines.join("\n")
    }

    fn quoted_command() -> String {
        yaml_double_quote(COMMAND)
    }

    #[test]
    fn a_config_without_event_hooks_gets_every_event() {
        let text = merged("agent:\n  modelId: auto");
        let command = quoted_command();
        assert_eq!(
            text,
            format!(
                "agent:\n  modelId: auto\n\neventHooks:\n  events:\n    - name: on_complete\n      commands:\n        - command: {command}\n    - name: on_error\n      commands:\n        - command: {command}\n    - name: on_tool_permission\n      commands:\n        - command: {command}"
            )
        );
        assert!(rovodev_hooks_are_current(&text, COMMAND));
        assert_eq!(merged(&text), text, "reinstalling changes nothing");
    }

    #[test]
    fn the_users_entries_keep_their_commands_and_run_ghostexs_too() {
        let user = "eventHooks:\n  logFile: ~/.rovo/event_hooks.log\n  events:\n    - name: on_complete\n      commands:\n        - command: afplay /System/Library/Sounds/Glass.aiff\n    - name: on_session_start\n      commands:\n        - command: echo started\nsessions:\n  persistenceDir: ~/.rovo/sessions";
        let text = merged(user);
        let command = quoted_command();
        assert_eq!(
            text,
            format!(
                "eventHooks:\n  logFile: ~/.rovo/event_hooks.log\n  events:\n    - name: on_complete\n      commands:\n        - command: afplay /System/Library/Sounds/Glass.aiff\n        - command: {command}\n    - name: on_session_start\n      commands:\n        - command: echo started\n    - name: on_error\n      commands:\n        - command: {command}\n    - name: on_tool_permission\n      commands:\n        - command: {command}\nsessions:\n  persistenceDir: ~/.rovo/sessions"
            )
        );
        assert_eq!(text.matches("eventHooks:").count(), 1);
        assert!(rovodev_hooks_are_current(&text, COMMAND));
        assert_eq!(
            removed(&text),
            user,
            "uninstalling restores the user's config"
        );
    }

    /// The layout Rovo Dev 202612.17.1 rewrites config.yml to on startup: comments gone, list
    /// items at their key's indent, and the command folded at the space in the path.
    const REWRITTEN: &str = "eventHooks:\n  logFile: /Users/me/.rovo/event_hooks.log\n  events:\n  - name: on_complete\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: afplay /System/Library/Sounds/Glass.aiff\n    - command: GHOSTEX_AGENT='rovodev' /bin/bash '/Users/me/Library/Application\n        Support/Ghostex/hooks/agent-shell-notify.sh'\n  - name: on_error\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: GHOSTEX_AGENT='rovodev' /bin/bash '/Users/me/Library/Application\n        Support/Ghostex/hooks/agent-shell-notify.sh'\n  - name: on_tool_permission\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: GHOSTEX_AGENT='rovodev' /bin/bash '/Users/me/Library/Application\n        Support/Ghostex/hooks/agent-shell-notify.sh'\nsessions:\n  autoRestore: false";

    #[test]
    fn hooks_rewritten_by_rovo_dev_are_still_current() {
        assert!(rovodev_hooks_are_current(REWRITTEN, COMMAND));
        assert!(!rovodev_hooks_are_current(
            REWRITTEN,
            &COMMAND.replace("Ghostex", "Other")
        ));
    }

    #[test]
    fn reinstalling_into_a_rewritten_config_keeps_one_command_per_event() {
        let text = merged(REWRITTEN);
        let command = quoted_command();
        assert_eq!(
            text,
            format!(
                "eventHooks:\n  logFile: /Users/me/.rovo/event_hooks.log\n  events:\n  - name: on_complete\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: afplay /System/Library/Sounds/Glass.aiff\n    - command: {command}\n  - name: on_error\n    handlesSessionTranscriptUpload: false\n    commands:\n      - command: {command}\n  - name: on_tool_permission\n    handlesSessionTranscriptUpload: false\n    commands:\n      - command: {command}\nsessions:\n  autoRestore: false"
            )
        );
        assert!(rovodev_hooks_are_current(&text, COMMAND));
    }

    #[test]
    fn uninstalling_a_rewritten_config_keeps_only_the_users_hooks() {
        assert_eq!(
            removed(REWRITTEN),
            "eventHooks:\n  logFile: /Users/me/.rovo/event_hooks.log\n  events:\n  - name: on_complete\n    handlesSessionTranscriptUpload: false\n    commands:\n    - command: afplay /System/Library/Sounds/Glass.aiff\nsessions:\n  autoRestore: false"
        );
        let only_ghostex = merged("eventHooks:\n  logFile: x.log");
        assert_eq!(
            removed(&only_ghostex),
            "eventHooks:\n  events: []\n  logFile: x.log"
        );
    }

    #[test]
    fn empty_inline_values_become_lists() {
        for user in [
            "eventHooks: {}",
            "eventHooks:\n  events: []",
            "eventHooks:\n  events:\n    - name: on_complete\n      commands: []",
        ] {
            let text = merged(user);
            assert!(
                rovodev_hooks_are_current(&text, COMMAND),
                "{user:?} -> {text}"
            );
            assert_eq!(text.matches("eventHooks:").count(), 1, "{user:?}");
        }
    }

    #[test]
    fn inline_values_with_content_are_left_alone() {
        for (user, key) in [
            ("eventHooks: {logFile: x.log}", "eventHooks"),
            ("eventHooks:\n  events: [{name: on_complete, commands: []}]", "events"),
            ("eventHooks:\n  events:\n    - name: on_error\n      commands: [{command: say oops}]", "commands"),
        ] {
            let mut lines = lines(user);
            assert_eq!(merge_rovodev_event_hooks(&mut lines, COMMAND), Err(key), "{user:?}");
        }
    }

    #[test]
    fn only_the_first_entry_of_an_event_counts() {
        // Rovo Dev runs only the first `on_complete` entry, so a command in a second one never runs.
        let user = format!(
            "eventHooks:\n  events:\n    - name: on_complete\n      commands:\n        - command: afplay done.aiff\n    - name: on_complete\n      commands:\n        - command: {}\n    - name: on_error\n      commands:\n        - command: {0}\n    - name: on_tool_permission\n      commands:\n        - command: {0}",
            quoted_command()
        );
        assert!(!rovodev_hooks_are_current(&user, COMMAND));
        let text = merged(&user);
        assert!(rovodev_hooks_are_current(&text, COMMAND));
        assert_eq!(text.matches("- name: on_complete").count(), 1);
        assert!(text.contains("afplay done.aiff"));
    }

    #[test]
    fn a_users_command_that_mentions_a_ghostex_folder_stays_theirs() {
        let user = "eventHooks:\n  events:\n    - name: on_complete\n      commands:\n        - command: tail -n 5 ~/.ghostexterm/log.txt\n    - name: on_session_end\n      commands:\n        - command: ls ~/.ghostex/hooks";
        let text = merged(user);
        assert!(text.contains("tail -n 5 ~/.ghostexterm/log.txt"), "{text}");
        assert!(text.contains("ls ~/.ghostex/hooks"), "{text}");
        assert_eq!(
            removed(&text),
            user,
            "uninstalling keeps the user's commands"
        );
        assert_eq!(removed(user), user);
        assert!(
            !rovodev_ghostex_hook_present(user),
            "nothing for repair to fix"
        );
        assert!(rovodev_ghostex_hook_present(&text));

        // On Windows, Ghostex's command runs the notify script through gxserver.
        let windows = format!(
            r#"{user}
        - command: powershell.exe -NoLogo -Command "& 'C:/gx/gxserver.exe' agent-hook-notify-native 'C:/gx/hooks/agent-shell-notify.sh' 'rovodev'""#
        );
        assert!(rovodev_ghostex_hook_present(&windows));
        assert_eq!(removed(&windows), user);
    }

    #[test]
    fn a_users_command_that_only_reads_the_notify_script_stays_theirs() {
        let user = "eventHooks:\n  events:\n    - name: on_complete\n      commands:\n        - command: tail -n 5 ~/.ghostexterm/agent-shell-notify.sh\n    - name: on_session_end\n      commands:\n        - command: echo agent-hook-notify-native";
        assert!(!rovodev_ghostex_hook_present(user));
        assert_eq!(removed(user), user);
        let text = merged(user);
        assert!(
            text.contains("tail -n 5 ~/.ghostexterm/agent-shell-notify.sh"),
            "{text}"
        );
        assert!(rovodev_hooks_are_current(&text, COMMAND), "{text}");
        assert_eq!(removed(&text), user);
    }

    #[test]
    fn every_command_ghostex_has_written_is_its_own() {
        for command in [
            COMMAND,
            // Before 2026-12-17 the script was started by its own path.
            "GHOSTEX_AGENT='rovodev' '/Users/me/.ghostexterm/hooks/agent-shell-notify.sh'",
            // Windows paths are written with forward slashes here because this test runs with
            // each platform's quoting rules: POSIX reads a backslash in double quotes as an escape.
            r#"powershell.exe -NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -Command "& 'C:/gx/gxserver.exe' agent-hook-notify-native 'C:/gx/hooks/agent-shell-notify.sh' 'rovodev'""#,
        ] {
            assert!(runs_ghostex_notify(command), "{command}");
        }
        for command in [
            "cat ~/.ghostexterm/agent-shell-notify.sh",
            "bash -c 'tail ~/.ghostexterm/agent-shell-notify.sh'",
            "echo agent-hook-notify-native ~/.ghostexterm/agent-shell-notify.sh",
            "/bin/bash /tmp/my-agent-shell-notify.sh",
            r#"powershell.exe -Command "& Write-Output agent-hook-notify-native '/tmp/agent-shell-notify.sh'""#,
            r#"powershell.exe -Command "& echo agent-hook-notify-native 'C:/gx/hooks/agent-shell-notify.sh'""#,
        ] {
            assert!(!runs_ghostex_notify(command), "{command}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn ghostexs_windows_command_with_backslash_paths_is_its_own() {
        assert!(runs_ghostex_notify(
            r#"powershell.exe -NoLogo -NoProfile -NonInteractive -WindowStyle Hidden -Command "& 'C:\Program Files\Ghostex\gxserver.exe' agent-hook-notify-native 'C:\Users\me\AppData\Roaming\Ghostex\hooks\agent-shell-notify.sh' 'rovodev'""#
        ));
        assert!(!runs_ghostex_notify(
            r#"powershell.exe -NoLogo -Command "& 'C:\Tools\echo.exe' agent-hook-notify-native 'C:\gx\hooks\agent-shell-notify.sh'""#
        ));
    }

    #[test]
    fn a_blank_line_inside_a_command_does_not_end_it() {
        let base = merged("agent:\n  modelId: auto");
        let script = "/bin/bash /tmp/agent-shell-notify.sh";
        for (written, value) in [
            (
                format!(">-\n            GHOSTEX_AGENT=rovodev\n\n            {script}"),
                format!("GHOSTEX_AGENT=rovodev\n{script}"),
            ),
            (
                format!("|-\n            GHOSTEX_AGENT=rovodev\n\n            {script}"),
                format!("GHOSTEX_AGENT=rovodev\n\n{script}"),
            ),
            (
                format!("GHOSTEX_AGENT=rovodev\n\n            {script}"),
                format!("GHOSTEX_AGENT=rovodev\n{script}"),
            ),
        ] {
            let text = base.replace(&quoted_command(), &written);
            assert!(rovodev_hooks_are_current(&text, &value), "{text}");
            assert!(rovodev_ghostex_hook_present(&text), "{text}");
        }

        // YAML keeps a blank line before a block's first line as a line break, so this isn't
        // Ghostex's current command. It is still Ghostex's, so repair puts the current one back.
        let leading = base.replace(&quoted_command(), &format!(">-\n\n            {COMMAND}"));
        assert!(!rovodev_hooks_are_current(&leading, COMMAND), "{leading}");
        assert!(rovodev_ghostex_hook_present(&leading), "{leading}");
        assert_eq!(merged(&leading), base);
        assert_eq!(removed(&leading), removed(&base));
    }

    #[test]
    fn a_quoted_commands_key_is_written_back_as_a_plain_key() {
        for user in [
            "eventHooks:\n  events:\n    - name: on_complete\n      \"commands\": []",
            "eventHooks:\n  events:\n    - name: on_complete\n      'commands':\n        - command: say done",
        ] {
            let text = merged(user);
            assert!(text.contains("\n      commands:\n"), "{user:?} -> {text}");
            assert!(!text.contains("\"commands:") && !text.contains("'commands:"), "{text}");
            assert!(rovodev_hooks_are_current(&text, COMMAND), "{text}");
        }
    }

    #[test]
    fn a_comment_after_a_quoted_command_is_not_part_of_it() {
        let text = merged("agent:\n  modelId: auto").replace(
            &format!("- command: {}", quoted_command()),
            &format!("- command: {} # Ghostex", quoted_command()),
        );
        assert_eq!(text.matches("# Ghostex").count(), 3);
        assert!(rovodev_hooks_are_current(&text, COMMAND), "{text}");
    }

    #[test]
    fn block_scalar_commands_are_read() {
        let (agent, script) = COMMAND.split_once(" /bin/bash ").expect("command");
        let folded = format!("\n            {agent} /bin/bash\n            {script}");
        let literal = format!("\n            {COMMAND}");
        for block in [
            format!(">{folded}"),
            format!(">-{folded}"),
            format!(">- # Ghostex{folded}"),
            format!("|-{literal}"),
        ] {
            let text = merged("agent:\n  modelId: auto").replace(&quoted_command(), &block);
            assert!(rovodev_hooks_are_current(&text, COMMAND), "{text}");
        }
    }

    #[test]
    fn keys_in_any_order_and_quoted_names_are_read() {
        let user = "eventHooks:\n  events:\n    - commands:\n        - command: say done\n      name: 'on_complete'";
        let text = merged(user);
        assert!(rovodev_hooks_are_current(&text, COMMAND), "{text}");
        assert_eq!(text.matches("on_complete").count(), 1);
        assert!(text.contains("say done"));
    }
}
