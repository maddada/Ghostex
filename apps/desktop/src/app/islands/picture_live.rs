//! `picture` where the engine has no pictures of views (Linux, Windows): the live view moves, and
//! the overview shows the islands without it.

use std::time::Duration;

use ghostex_islands_core::{ContentId, TileId};
use gpui::{
    AnyElement, Bounds, Context, IntoElement as _, Pixels, Size, StyleRefinement, Styled as _,
    Window, div,
};

use super::bar::BarLook;
use super::body::Body;
use super::stage::IslandsStage;
use crate::GhostexGpuiApp;

#[allow(dead_code)]
pub(super) struct Look<'a> {
    pub(super) id: ContentId,
    pub(super) body: &'a Body,
    pub(super) place: Bounds<Pixels>,
    pub(super) scale: f32,
    pub(super) opacity: f32,
}

#[allow(dead_code)]
pub(super) struct Coming {
    pub(super) id: ContentId,
    pub(super) size: Size<Pixels>,
    pub(super) opacity: f32,
    pub(super) keyboard: bool,
}

/// Whether the overview has pictures of what the islands show.
pub(super) const PICTURED: bool = false;

#[derive(Default)]
pub(super) struct Pictures;

impl Pictures {
    pub(super) fn begin(&mut self, _: bool, _: Option<ContentId>, _: &[Coming]) {}

    pub(super) fn end(&mut self) -> Option<Duration> {
        None
    }

    pub(super) fn has(&self, _: ContentId) -> bool {
        false
    }

    pub(super) fn bar(
        &mut self,
        _: TileId,
        _: BarLook,
        _: Size<Pixels>,
        _: f32,
        _: impl FnOnce() -> AnyElement,
    ) -> Option<AnyElement> {
        None
    }

    pub(super) fn draw(
        &mut self,
        look: Look,
        _: &mut Window,
        _: &mut Context<IslandsStage>,
    ) -> AnyElement {
        if look.scale != 1.0 {
            return div().size_full().into_any_element();
        }
        match look.body {
            Body::Chat(chat) => GhostexGpuiApp::cached_native_chat(chat.clone()).into_any_element(),
            body => body
                .view()
                .cached(StyleRefinement::default().size_full())
                .into_any_element(),
        }
    }
}

impl IslandsStage {
    pub(super) fn draw_again_in(&self, _: Duration, _: &mut Context<Self>) {}
}
