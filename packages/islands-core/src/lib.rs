//! The Islands window without any UI framework: which islands exist (`model`), where they rest
//! (`layout`), how they move (`scene`, `spring`) and what fingers and keys do to them (`scene`,
//! `action`). What an island shows is the app's: here it is only a `Content`, an id and a kind.
//!
//! One frame in the app: `scene.tick(now)`, then draw `scene.frame()`.

pub mod action;
pub mod geom;
pub mod layout;
pub mod metrics;
pub mod model;
pub mod scene;
pub mod spring;

pub use action::Action;
pub use geom::{Point, Rect, Size};
pub use model::*;
pub use scene::*;
