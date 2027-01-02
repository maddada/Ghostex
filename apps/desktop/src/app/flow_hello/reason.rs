//! Sends what keeps someone on Classic to the Ghostex feedback relay, by way of gxserver, as Send
//! Bug / Feedback does (server/src/feedback/).
//!
//! CDXC:Feedback 2026-12-29 DECISION:
//! User, on the window that leads from Classic to Flow: "I want a button there in this. So they can type in whatever they want. And we send that as an issue to GitHub, okay, for them. So I know if there is any issues that they want to keep classic mode for." Nobody needs a GitHub account for it, so it asks for no username. The issue holds the text as it was typed, and the relay's line with the Ghostex version and the system. The relay gives every issue its one label (`feedback`), so these are found by how their title starts, in English in every language.

use std::rc::Rc;
use std::time::Duration;

use gpui::{App, ClipboardItem};
use serde_json::json;

use crate::app::feedback_modal_lifecycle::feedback_scrub_context;
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::helpers::gpui_open_external_url;
use crate::app::window::feedback_modal::issue_with_note;
use crate::app::window::{ReasonPost, SentReason};

/// How the title of each of these issues starts.
const TITLE_START: &str = "Classic feedback: ";
/// The relay's limit, in UTF-16 units like its JavaScript (`LIMITS` in its src/validate.ts).
const TITLE_MAX: usize = 120;
/// gxserver gives the relay 170 seconds.
const SEND_TIMEOUT: Duration = Duration::from_secs(180);

/// The first line that says something, as far as a title goes.
fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_default();
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let units = |text: &str| text.encode_utf16().count();
    let mut title = format!("{TITLE_START}{line}");
    if units(&title) <= TITLE_MAX {
        return title;
    }
    while units(&title) >= TITLE_MAX {
        title.pop();
    }
    format!("{}…", title.trim_end())
}

pub(super) fn reason_post() -> ReasonPost {
    ReasonPost {
        send: Rc::new(|text, cx: &mut App| {
            let params = json!({ "app": "desktop", "title": title_of(&text), "body": text });
            cx.spawn(async move |_| {
                let issue = gx_rpc_with_timeout(None, "/api/sendFeedback", params, SEND_TIMEOUT)
                    .await
                    .map_err(|error| error.message)?;
                if issue["waiting"] == true {
                    let message = issue["message"].as_str().unwrap_or_default();
                    return Ok(SentReason::Kept(message.to_string()));
                }
                match (issue["issueNumber"].as_u64(), issue["issueUrl"].as_str()) {
                    (Some(number), Some(url)) => Ok(SentReason::Posted {
                        number,
                        url: url.to_string(),
                    }),
                    _ => Err("The issue was sent, but no link came back.".to_string()),
                }
            })
        }),
        in_browser: Rc::new(|text, cx: &mut App| {
            let note = format!(
                "Sent from Check out Flow mode in Ghostex {} on {} ({}).",
                env!("GHOSTEX_BUILD_MARKETING_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
            );
            let context = feedback_scrub_context();
            let issue = issue_with_note(&title_of(text), text, &note, None, &context);
            gpui_open_external_url(&issue.url, cx);
            match issue.clipboard {
                Some(body) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(body));
                    "GitHub opened in your browser. The report was too long for a link, so it is on your clipboard: paste it into the issue, check it, then press Create."
                }
                None => {
                    "GitHub opened in your browser with your report filled in, with personal data removed. Check it, then press Create there."
                }
            }
        }),
        open_issue: Rc::new(|url, cx: &mut App| gpui_open_external_url(url, cx)),
    }
}
