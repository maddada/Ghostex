//! The parts of Send Bug / Feedback that the downgrade window's report shares.

#[path = "../../app/window/feedback_modal/images.rs"]
mod images;
#[path = "../../app/window/feedback_modal/username.rs"]
mod username;

pub(crate) use images::{AttachedImages, TakesImages};
pub(crate) use username::github_username;
