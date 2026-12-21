//! What a Live page linked from a Finished card is for, so the card's footer button can say so.
//!
//! CDXC:Coordinators 2026-12-12 DECISION:
//! User approved four labels for a Finished card's Live page button in place of the generic "Open Live page", each used only when it truthfully names the page the button opens: "View original request" (where the user asked for the work), "View approved design" (the mockup the user chose), "Preview changes" (screenshots of the implementation) and "View report" (findings or results). The purpose is declared by the agent (`ghostex show --purpose`, or `item done --link-purpose <purpose>=<url>`) and kept on the page's record; it is never guessed from an answered page, the page's text or its screenshots, and a page with no declared purpose keeps "Open Live page".
//! SEE-ALSO: server/src/coordinators/done_guard.rs (`classify_link`), server/src/visual_pages/store.rs (`purpose` on the page record), server/src/ghostex_cli/show.rs (`--purpose`), server/src/ghostex_cli/coordinator/item.rs (`--link-purpose`).

/// The declared purpose of a Live page linked from a Finished card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LinkPurpose {
    Request,
    ApprovedDesign,
    Preview,
    Report,
}

/// The words agents pass (`--purpose`, `--link-purpose <word>=<url>`), as listed in help text.
pub(crate) const LINK_PURPOSE_WORDS: &str = "request, approved-design, preview, report";

impl LinkPurpose {
    /// Parses an agent-declared purpose word (case-insensitive); `None` for anything else.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "request" => Some(Self::Request),
            "approved-design" => Some(Self::ApprovedDesign),
            "preview" => Some(Self::Preview),
            "report" => Some(Self::Report),
            _ => None,
        }
    }

    /// The word stored on the page record (`purpose`).
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Request => "request",
            Self::ApprovedDesign => "approved-design",
            Self::Preview => "preview",
            Self::Report => "report",
        }
    }

    /// The Finished card's footer button label.
    pub(crate) fn action_label(self) -> &'static str {
        match self {
            Self::Request => "View original request",
            Self::ApprovedDesign => "View approved design",
            Self::Preview => "Preview changes",
            Self::Report => "View report",
        }
    }

    /// The short link text in the card's Details.
    pub(crate) fn short_label(self) -> &'static str {
        match self {
            Self::Request => "Original request",
            Self::ApprovedDesign => "Approved design",
            Self::Preview => "Preview",
            Self::Report => "Report",
        }
    }
}

/// Splits a `--link-purpose "<purpose>=<url>"` value into its purpose and Live page URL, or says
/// why it cannot be used.
pub(crate) fn parse_link_purpose_arg(raw: &str) -> Result<(LinkPurpose, String), String> {
    let Some((word, url)) = raw.split_once('=') else {
        return Err(format!(
            "--link-purpose takes \"<purpose>=<Live page URL>\" (purpose one of: {LINK_PURPOSE_WORDS}); got \"{raw}\"."
        ));
    };
    let Some(purpose) = LinkPurpose::parse(word) else {
        return Err(format!(
            "--link-purpose purpose \"{}\" is not one of: {LINK_PURPOSE_WORDS}.",
            word.trim()
        ));
    };
    let url = url.trim();
    if !is_live_page_url(url) {
        return Err(format!(
            "--link-purpose only labels Live pages: \"{url}\" is not a /visual/<id> address. Pass other links with --link."
        ));
    }
    Ok((purpose, url.to_string()))
}

/// Whether `url` is an http(s) Live page address (`…/visual/<id>`).
pub(crate) fn is_live_page_url(url: &str) -> bool {
    let trimmed = url.trim();
    (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
        && trimmed
            .split(['?', '#'])
            .next()
            .unwrap_or_default()
            .split('/')
            .any(|segment| segment == "visual")
}
