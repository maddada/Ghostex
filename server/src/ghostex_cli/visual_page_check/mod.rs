//! `ghostex visual check <page.html>`: opens a page the way `ghostex show` would publish it in a
//! headless Chrome at a phone's width, a large phone's or tablet's, a foldable's and a computer's,
//! and again with large text, saves a screenshot of each and says what does not fit, so an agent
//! sees its page on a phone before the user does. `ghostex show` runs the narrow half (no
//! screenshots) after publishing and prints what it found.
//!
//! CDXC:SessionChat 2026-10-28 WHY:
//! The page kit (server/src/visual_pages/fit.rs) fits a too-wide page to the phone, but a page that needs fitting still reads worse than one written for a phone: a stacked comparison loses its side-by-side, a scrolled mockup hides its right half. The check reports what the kit had to fit (`window.__ghostexFit`) and anything still past the screen's edge, so the agent fixes its CSS before sending. Chrome is driven over the DevTools protocol because a headless Chrome window cannot be narrower than 500px, and the phone's width only comes from device emulation.
//! CDXC:SessionChat 2026-11-15 DECISION:
//! User, with a screenshot of a page on their Android foldable (two option cards side by side where they did not fit, mockups cut at their card's edge, stat boxes drawn over each other, the answered pill over a card): "Please also make sure inline htmls don't look like this where stuff is over flowing and overlapping." That page had passed the check at 390 and 1280px, but the foldable's screen is about 750 to 900 CSS px with large text, a width neither run saw. So the check now opens every page at 360, 600, 900 and 1280px and again at 360 and 900px with text at 130% (Android's font size setting scales text, not boxes), and inspects the page itself rather than only what the kit fitted: a box whose own content spills past its edge or is cut off by `overflow:hidden` without an ellipsis, content a sideways scroller cannot scroll back to, text drawn over other text, and fixed boxes over text. (2026-11-15: the answered pill shows always, the user's "Always show", so it is checked only with the page scrolled to its end, where it must cover no text or control.) Each problem names its CSS selector and the width it showed at.
//! SEE-ALSO: server/src/visual_pages/fit.rs (`window.__ghostexFit`), server/src/visual_pages/kit.rs (the safe layout defaults), server/src/ghostex_cli/visual_guide.md (tells agents to run the check).

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{json, Value};

pub(crate) use self::card_picture::{can_picture_cards, card_pictures};
pub(crate) use self::request::{
    handle_check_visual_page_http, CHECK_VISUAL_PAGE_BODY_LIMIT_BYTES, CHECK_VISUAL_PAGE_ENDPOINT,
};
use self::{browser::Browser, gate::Gate};
use super::{named_files, show, visual_choice_mix, visual_page_fill, visual_page_media};
use crate::ghostex_cli::{
    args::Flags,
    rpc::{CliError, CliResult},
};
#[cfg(test)]
use crate::visual_pages::prepare_page;

mod browser;

mod card_picture;

mod gate;

mod limits;

#[cfg(unix)]
mod link_pipe;

#[cfg(windows)]
mod link_port;

mod request;

mod before_publish;
mod command;
mod example_screens;
mod find_chrome;
mod fit_findings;
mod open_page;
mod page_script;
mod pick_findings;
mod problem_findings;
mod scratch;
mod screenshot_path;
mod sizes;

pub(crate) use before_publish::*;
pub use command::*;
pub(crate) use example_screens::*;
use find_chrome::*;
pub(crate) use fit_findings::*;
pub(crate) use open_page::*;
use page_script::*;
pub(crate) use pick_findings::*;
pub(crate) use problem_findings::*;
use scratch::*;
pub(crate) use screenshot_path::*;
pub(crate) use sizes::*;
