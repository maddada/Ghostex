//! "Say hello to Ghostex Flow", for people who update and for new users (app/flow_hello.rs opens it
//! once), and whenever someone in Classic asks for it (native_sidebar/check_out_flow.rs).
mod gesture;
mod picture;
mod reason;
mod scene;
mod shortcuts;
mod story;
mod window;

pub(crate) use reason::{ReasonPost, SentReason};
pub(crate) use shortcuts::FlowHelloShortcuts;
pub(crate) use window::*;
