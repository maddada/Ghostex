//! The first message of a new chat that goes on from another one: a lead-in naming where it comes
//! from, and the link to the conversation's file.
//!
//! CDXC:TranscriptExport 2026-10-31 DECISION:
//! User (Q863): "put may caret 2 lines below the handoff document pls" and "please put some text before the handoff document that say something about 'you are continuing from xyz'". Every such message reads the same: a lead-in naming the session and project it came from, the document's link, a blank line, and the caret on the line after it.
//!
//! SEE-ALSO: server/src/agents/fork_handover.rs and server/src/chat_import/continued.rs (the callers).

/// `You are continuing from "<session>" in <project>.`
pub fn handoff_lead_in(session_title: &str, project_title: &str) -> String {
    let session_title = one_line(session_title);
    let project_title = one_line(project_title);
    match (session_title.is_empty(), project_title.is_empty()) {
        (false, false) => {
            format!("You are continuing from \"{session_title}\" in {project_title}.")
        }
        (false, true) => format!("You are continuing from \"{session_title}\"."),
        (true, false) => format!("You are continuing from a session in {project_title}."),
        (true, true) => "You are continuing from another session.".to_string(),
    }
}

/// What the new chat's message box holds: the lead-in, the document's link, and the two line
/// breaks that leave the caret two lines below it. Never sent for the user.
///
/// CDXC:SessionChat 2026-09-06 DECISION:
/// User: Ghostex-generated file references use descriptive Markdown links instead of @filepath,
/// with a purpose and reference number or a session-title Handoff label.
/// SEE-ALSO: packages/shared/session-chat-file-references.ts.
pub fn handoff_draft(path: &str, session_title: &str, project_title: &str) -> String {
    let label = one_line(&format!("{session_title} Handoff"));
    let mut escaped_label = String::new();
    for ch in label.chars() {
        if matches!(ch, '\\' | '[' | ']') {
            escaped_label.push('\\');
        }
        escaped_label.push(ch);
    }
    let destination = if path
        .chars()
        .any(|ch| ch.is_whitespace() || ch == '<' || ch == '>')
    {
        let mut escaped = String::from("<");
        for ch in path.chars() {
            if matches!(ch, '\\' | '<' | '>') {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        escaped.push('>');
        escaped
    } else {
        let mut escaped = String::new();
        for ch in path.chars() {
            if matches!(ch, '\\' | '(' | ')') {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        escaped
    };
    let lead_in = handoff_lead_in(session_title, project_title);
    // The line breaks must survive untrimmed all the way to the daemon.
    format!("{lead_in}\n\n[{escaped_label}]({destination})\n\n")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_draft_holds_the_lead_in_then_the_link_with_the_caret_two_lines_below() {
        let draft = handoff_draft("/tmp/a.md", "Landing page ideas", "Scratch");
        assert_eq!(
            draft,
            "You are continuing from \"Landing page ideas\" in Scratch.\n\n\
             [Landing page ideas Handoff](/tmp/a.md)\n\n"
        );
        // The text after the link is two line breaks and nothing else: the caret, at the end of
        // the text, sits two lines below the link.
        let after_link = draft.rsplit_once(')').expect("a link").1;
        assert_eq!(after_link, "\n\n");
    }

    #[test]
    fn the_lead_in_never_names_what_it_does_not_know() {
        assert_eq!(
            handoff_lead_in("  A\n title ", ""),
            "You are continuing from \"A title\"."
        );
        assert_eq!(
            handoff_lead_in("", "Scratch"),
            "You are continuing from a session in Scratch."
        );
        assert_eq!(
            handoff_lead_in(" ", " "),
            "You are continuing from another session."
        );
    }

    #[test]
    fn the_link_stays_a_link_whatever_the_title_and_path_hold() {
        let draft = handoff_draft("/a b/(c).md", "Fix [x]", "P");
        assert!(
            draft.contains("[Fix \\[x\\] Handoff](</a b/(c).md>)"),
            "{draft}"
        );
        let draft = handoff_draft("/a/(c).md", "T", "P");
        assert!(draft.contains("[T Handoff](/a/\\(c\\).md)"), "{draft}");
    }
}
