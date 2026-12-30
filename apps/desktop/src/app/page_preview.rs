//! What a Live page shows large (a picture, a film in full screen, a dialog of its own) closes
//! before the page does. The page's script answers (`__ghostexPreview` in
//! window/visual_page_modal/page_script.js), and every X and Escape that closes a page asks here.

use std::time::Duration;

use futures::FutureExt as _;
use gpui::{AsyncApp, Context, Entity};

use crate::app::element::CefSurface;

const CLOSE_PREVIEW: &str =
    "(async()=>window.__ghostexPreview&&window.__ghostexPreview.close()?'closed':'none')()";
/// A page that answers takes a few milliseconds; one that hangs still closes.
const ANSWER_WAIT: Duration = Duration::from_millis(300);

/// Closes what `page` shows large. Whether there was something.
async fn close_preview(page: Entity<CefSurface>, cx: &mut AsyncApp) -> bool {
    let asked = page.update(cx, |page, _| page.evaluate_page_script(CLOSE_PREVIEW));
    let Some(mut asked) = asked else {
        return false;
    };
    let late = cx.background_executor().timer(ANSWER_WAIT);
    let answer = futures::select! {
        answer = (&mut asked.settled).fuse() => answer.ok().flatten(),
        _ = late.fuse() => None,
    };
    answer.as_deref() == Some("closed")
}

/// Runs `close` for an X or Escape the reader pressed, unless `page` shows something large: then
/// only that closes, and the next press is the page's.
///
/// CDXC:LivePages 2026-12-30 DECISION:
/// User: "when im in live page and i'm previewing something if i click x we close that thing we dont close the live page, same for clicking escape". A page that closes for another reason (its answers were sent) never comes through here.
pub(crate) fn close_preview_or<T: 'static>(
    page: Option<Entity<CefSurface>>,
    cx: &mut Context<T>,
    close: impl FnOnce(&mut T, &mut Context<T>) + 'static,
) {
    let Some(page) = page else {
        // Later in every case, so a caller never sees it run inside its own call.
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, close);
        })
        .detach();
        return;
    };
    cx.spawn(async move |this, cx| {
        if !close_preview(page, cx).await {
            let _ = this.update(cx, close);
        }
    })
    .detach();
}
