//! Links and whole folders a shell command puts somewhere: where a link's relative target lies,
//! and which commands copy or move folders as they are.

use super::{program, Command, Word, Writes};

/// Records `ln`'s relative targets with the folders its links may be made in: the folder after
/// `-t`; with one word, the folder it runs in; with two, the folder the second names and the one
/// it lies in (it may be the link or the folder the link is made in); with more, the last.
pub(super) fn link_targets<'a>(
    operands: &[&'a Word],
    target_folder: Option<&'a str>,
    writes: &mut Writes<'a>,
) {
    let (targets, folders): (&[&'a Word], Vec<String>) = match (target_folder, operands.len()) {
        (Some(folder), _) => (operands, vec![folder.to_string()]),
        (None, 0) => return,
        (None, 1) => (operands, vec![".".to_string()]),
        (None, count) => {
            let link = operands[count - 1].text.trim_end_matches('/');
            let mut folders = vec![if link.is_empty() { "/" } else { link }.to_string()];
            if count == 2 {
                folders.push(match link.rsplit_once('/') {
                    Some(("", _)) => "/".to_string(),
                    Some((folder, _)) => folder.to_string(),
                    None => ".".to_string(),
                });
            }
            (&operands[..count - 1], folders)
        }
    };
    for target in targets {
        let text = target.text.as_str();
        let relative = !text.is_empty()
            && !text.starts_with(['/', '\\', '~', '$', '%'])
            && text.as_bytes().get(1) != Some(&b':');
        if relative {
            writes.link_targets.push((target, folders.clone()));
        }
    }
}

/// Whether a command copies or moves folders as they are, with any links in them (`cp -r`,
/// `cp -a`, `scp -r`, `rsync`, `mv`): what lands has names the command line does not show.
pub(in crate::server) fn copies_trees(command: &Command) -> bool {
    let Some(word) = command.words.get(command.program) else {
        return false;
    };
    let name = program(&word.text).to_ascii_lowercase();
    let after = &command.words[command.program + 1..];
    let letters = |letters: &[char]| {
        after.iter().any(|word| {
            let text = word.text.as_str();
            (text.starts_with('-') && !text.starts_with("--") && text.contains(letters))
                || matches!(text, "--recursive" | "--archive")
        })
    };
    match name.as_str() {
        "rsync" | "mv" => true,
        "cp" => letters(&['r', 'R', 'a']),
        "scp" => letters(&['r']),
        _ => false,
    }
}
