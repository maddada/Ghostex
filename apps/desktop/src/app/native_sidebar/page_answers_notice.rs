//! The notice that someone answered a shared Live page: at the sidebar's bottom, or beside the
//! rail and then as a button on it while the sidebar is hidden. gxserver keeps which pages have
//! answers the user has not seen (server/src/visual_pages/answer_notices.rs), so it is there after
//! a restart and goes by itself once they were seen on the page.
//!
//! CDXC:Sharing 2026-12-29 DECISION:
//! User, of answers to a shared page: "we don't show notification about this we need even a toast bottom of the sidebar that stays shown there when answered". It stays until it is clicked or closed, or the answers were seen on the page; a click opens the page at them. It is one card for all pages: the latest page's line, and how many more there are, so they never pile up over the sidebar. Its × closes all it tells of; the Inbox keeps a line for each page.
//!
//! CDXC:Sharing 2026-12-29 WHY:
//! With the sidebar hidden a card that stays would lie over a chat's box, so it comes out beside the rail for as long as other toasts do and then stands as a button at the rail's foot.

use std::sync::Mutex;
use std::time::Duration;

use ghostex_gx_core::PageAnswerNotice;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};

use super::appearance::SidebarAppearance;
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use crate::app::visual_page_hidden::same_page;
use crate::app::window::toast::{
    GPUI_APP_TOAST_DEFAULT_DURATION_MS, PressableToast, pressable_toast,
};
use crate::app::window::visual_page_modal::NEW_ANSWERS_FRAGMENT;

/// How wide the card beside the rail gets.
const BESIDE_RAIL_WIDTH: f32 = 300.0;
const SHOW_NEW: &str = "window.ghostex&&ghostex.__showNew&&ghostex.__showNew();";

/// The card is out beside the rail.
#[derive(Default)]
struct Beside {
    /// Counts the answers that brought it out, so an older one's time does not end a newer one's.
    showing: Option<u64>,
    shown: u64,
    /// The pointer is on it, so it stays.
    held: bool,
}

/// Every window with a hidden sidebar shows the same one.
static BESIDE: Mutex<Beside> = Mutex::new(Beside {
    showing: None,
    shown: 0,
    held: false,
});

fn beside<R>(change: impl FnOnce(&mut Beside) -> R) -> R {
    change(&mut BESIDE.lock().unwrap_or_else(|error| error.into_inner()))
}

impl GhostexGpuiApp {
    /// The pages it tells of, the latest first.
    fn open_page_answer_notices(&self) -> Vec<PageAnswerNotice> {
        let notices = &self.notification_feed_state.page_answers;
        notices
            .iter()
            .filter(|notice| !notice.closed)
            .cloned()
            .collect()
    }

    fn page_answers_card(
        &self,
        id: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let notices = self.open_page_answer_notices();
        let first = notices.first()?.clone();
        let line = first.line();
        // Two short lines like every other toast, so neither is cut in a narrow sidebar.
        let (title, page) = match first.title.is_empty() {
            true => (line.clone(), String::new()),
            false => (format!("{} answered", first.who), first.title.clone()),
        };
        let more = match notices.len() - 1 {
            0 => String::new(),
            1 => "1 more page".to_string(),
            count => format!("{count} more pages"),
        };
        let detail = [page, more]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" + ");
        let press = cx.listener(move |app, _: &(), _, cx| app.open_page_answers(&first, cx));
        let on_close = cx.listener(move |app, _: &(), _, cx| app.close_page_answers(&notices, cx));
        Some(pressable_toast(PressableToast {
            id,
            tooltip: format!("{line}\n\nOpen the answers"),
            title,
            detail: Some(detail).filter(|detail| !detail.is_empty()),
            close: "Close",
            frosted: floating_glass_active(window),
            press: Box::new(move |window, cx| press(&(), window, cx)),
            on_close: Box::new(move |window, cx| on_close(&(), window, cx)),
        }))
    }

    pub(crate) fn render_native_sidebar_page_answers(
        &self,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let card = self.page_answers_card("native-sidebar-page-answers", window, cx)?;
        let insets = self.native_sidebar_side_insets(appearance.scale);
        Some(
            div()
                .flex_shrink_0()
                .pl(px(insets.left))
                .pr(px(insets.right))
                .py(px(6.0 * appearance.scale))
                .child(card)
                .into_any_element(),
        )
    }

    /// Whether the sidebar's own bottom is out of sight.
    fn page_answers_on_rail(&self) -> bool {
        let floating = self.floating_reveal.panel.as_ref();
        self.sidebar_layout_collapsed() && !floating.is_some_and(|panel| panel.content.sidebar)
    }

    /// New answers came: with the sidebar hidden the card comes out beside the rail for a while.
    pub(crate) fn show_page_answers_beside_rail(&self, cx: &mut Context<Self>) {
        let turn = beside(|beside| {
            beside.shown += 1;
            beside.showing = Some(beside.shown);
            beside.shown
        });
        cx.refresh_windows();
        cx.spawn(async move |this, cx| {
            let time = Duration::from_millis(GPUI_APP_TOAST_DEFAULT_DURATION_MS);
            loop {
                cx.background_executor().timer(time).await;
                if beside(|beside| !beside.held || beside.showing != Some(turn)) {
                    break;
                }
            }
            beside(|beside| {
                if beside.showing == Some(turn) {
                    beside.showing = None;
                    beside.held = false;
                }
            });
            let _ = this.update(cx, |_, cx| cx.refresh_windows());
        })
        .detach();
    }

    pub(crate) fn render_page_answers_beside_rail(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.page_answers_on_rail() || beside(|beside| beside.showing.is_none()) {
            return None;
        }
        let card = self.page_answers_card("page-answers-beside-rail", window, cx)?;
        Some(
            div()
                .absolute()
                .left(px(self.sidebar_outer_edge() + 12.0))
                .bottom(px(12.0))
                .w(px(BESIDE_RAIL_WIDTH))
                .child(card.on_hover(|on, _, _| beside(|beside| beside.held = *on)))
                .into_any_element(),
        )
    }

    /// Opens the latest page at its new answers, wherever pages open: one that is open already is
    /// not loaded again.
    pub(crate) fn open_page_answers(&mut self, notice: &PageAnswerNotice, cx: &mut Context<Self>) {
        self.close_page_answers(std::slice::from_ref(notice), cx);
        let remote = notice
            .machine
            .remote_id()
            .map(|machine_id| GpuiRemoteProjectReference {
                remote_machine_id: machine_id.to_string(),
                project_id: notice.project_id.clone(),
            });
        let machine = notice.machine.remote_id().unwrap_or_default();
        let resolved =
            self.resolve_machine_visual_page_url(machine, &notice.project_id, &notice.url);
        if let crate::app::visual_page_modal_lifecycle::ResolvedVisualPageUrl::Ready { url, .. } =
            resolved
            && self.show_new_answers_on_open_page(&url, cx)
        {
            return;
        }
        let url = format!("{}#{NEW_ANSWERS_FRAGMENT}", notice.url);
        self.open_visual_page_link(url, remote, cx);
    }

    fn show_new_answers_on_open_page(&mut self, url: &str, cx: &mut Context<Self>) -> bool {
        let shown = self.native_app_modal.as_ref().and_then(|modal| {
            let view = modal.view.clone();
            view.downcast::<crate::app::window::visual_page_modal::GpuiVisualPageModalWindow>()
                .ok()
        });
        let shown = shown
            .into_iter()
            .chain(self.gx_air_page_shown(cx))
            .find(|view| same_page(view.read(cx).url(), url));
        let view = shown.or_else(|| {
            let key = self.hidden_visual_page_showing(url, cx)?;
            let hidden = self
                .hidden_visual_pages
                .iter()
                .find(|page| page.key == key)?;
            let view = hidden.view();
            self.show_hidden_visual_page(key, cx);
            Some(view)
        });
        let Some(surface) = view.and_then(|view| view.read(cx).page_surface().cloned()) else {
            return false;
        };
        surface.update(cx, |surface, _| surface.execute_app_owned_script(SHOW_NEW));
        true
    }

    /// The click on the system notification, which names the page as
    /// `notification_feed::page_answer_banners` wrote it. One seen meanwhile opens nothing.
    pub(crate) fn open_page_answers_of(&mut self, page: &str, cx: &mut Context<Self>) {
        let notices = &self.notification_feed_state.page_answers;
        let notice = notices.iter().find(|notice| page_key(notice) == page);
        if let Some(notice) = notice.cloned() {
            self.open_page_answers(&notice, cx);
        }
    }

    fn close_page_answers(&mut self, notices: &[PageAnswerNotice], cx: &mut Context<Self>) {
        beside(|beside| beside.held = false);
        let mut pages = std::collections::BTreeMap::<_, Vec<String>>::new();
        for notice in notices {
            let of = pages.entry(notice.machine.clone()).or_default();
            of.push(notice.page_id.clone());
        }
        for (machine, pages) in pages {
            self.gx_store_close_page_answers(machine, pages, cx);
        }
        cx.refresh_windows();
    }

    /// The button at the rail's foot, once the card beside it is gone.
    pub(crate) fn render_page_answers_rail_button(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.page_answers_on_rail() {
            return None;
        }
        let first = self.open_page_answer_notices().into_iter().next()?;
        Some(self.sidebar_rail_notice_button(
            "page-answers",
            "titlebar/message-circle.svg",
            first.line(),
            appearance,
            move |app, cx| app.open_page_answers(&first, cx),
            cx,
        ))
    }
}

/// `notice`'s page on its computer, for the system notification's click.
pub(crate) fn page_key(notice: &PageAnswerNotice) -> String {
    let machine = notice
        .machine
        .remote_id()
        .unwrap_or(ghostex_gx_core::LOCAL_MACHINE_ID);
    format!("{}:{machine}", notice.page_id)
}
