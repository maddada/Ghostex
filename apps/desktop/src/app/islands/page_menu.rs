//! A page's right-click menu, and the rows an island's own menu has for its page.

use ghostex_islands_core::ContentId;
use gpui::{Context, Entity, Window, point, px};
use serde_json::{Value, json};

use super::page_bar::PageWish;
use super::page_links::Near;
use super::pages::PageKey;
use crate::GhostexGpuiApp;
use crate::app::browser_tab_sound::mute;
use crate::app::element::cef_surface::CefSurface;
use crate::app::open_outside::Closed;
use crate::app::open_outside_notice::OutsideFrom;
use crate::app::window::GpuiTitlebarPopupKind;
use crate::app::workspace_reconcile::browser_page_gpui_context_menu;
use crate::cef;

/// What an island's menu can do with its page, by what a picked row says.
type PageRow = (&'static str, &'static str, &'static str);
/// Only the pane's three dots have it: it is the project's, not that of one tab.
///
/// CDXC:Islands 2026-12-28 DECISION:
/// User, of a tab's right-click menu: "why history in right click on tab? doesn't make sense keep it in 3 dots instead?"
pub(super) const HISTORY: PageRow = ("history", "History", "history");
pub(super) const OPEN_OUTSIDE: &str = "Open in default browser";
/// Only the menu of the page's own tab has it.
pub(super) const DUPLICATE: PageRow = ("duplicate", "Duplicate", "copy-plus");
pub(super) const REOPEN_CLOSED: &str = "reopenClosed";
/// CDXC:Browser 2027-01-01 DECISION:
/// User: "move reopen closed tab to be 3rd in that context menu and dimmed when nothing to reopen / also please call it "Reopen tab"". Classic's menu has it third too.
pub(super) const REOPEN_AT: usize = 2;
const OUTSIDE: PageRow = ("openOutside", OPEN_OUTSIDE, "external-link");

/// `first`: the row that only this menu has. `outside`: the default browser can open the page, and no
/// button in the bar does.
///
/// CDXC:Islands 2026-12-25 DECISION:
/// User, of these rows: "remove open in classic please and copy address and make open in default browser a button".
///
/// CDXC:Islands 2026-12-25 WHY:
/// The button is right after the address, where Classic's toolbar has its own. Where none is drawn (a narrow bar, a tab in the background, the overview) this row is the only way, so it stays there.
pub(super) fn page_rows(
    page: ContentId,
    first: Option<PageRow>,
    muted: bool,
    outside: bool,
    row: impl Fn(&str, &str, Value) -> Value,
) -> Vec<Value> {
    let mute = match muted {
        true => ("toggleMuted", "Unmute tab", "volume"),
        false => ("toggleMuted", "Mute tab", "volume-off"),
    };
    let outside = outside.then_some(OUTSIDE);
    let rows = first.into_iter().chain(outside).chain([mute]);
    rows.map(|(does, label, icon)| row(label, icon, json!({ "do": does, "content": page.0 })))
        .collect()
}

pub(super) fn wish_of_row(does: &str) -> Option<PageWish> {
    Some(match does {
        "findInPage" => PageWish::Find(None),
        "duplicate" => PageWish::Duplicate,
        REOPEN_CLOSED => PageWish::ReopenClosed,
        "history" => PageWish::History,
        "toggleMuted" => PageWish::ToggleMuted,
        "openOutside" => PageWish::OpenOutside {
            from: OutsideFrom::Menu,
            typed: None,
        },
        _ => return None,
    })
}

impl GhostexGpuiApp {
    /// Chromium's rows for a right-click, where the page was clicked.
    pub(super) fn show_island_page_menu(
        &mut self,
        id: ContentId,
        menu: cef::BrowserPageContextMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let surface = self.island_page_surface(id);
        let Some(origin) = surface.and_then(|surface| surface.read(cx).view_origin()) else {
            return;
        };
        let position = origin + menu.place();
        browser_page_gpui_context_menu(menu).show_for_app(cx.entity(), position, window, cx);
    }

    /// Escape, which only the page got (CDXC:ContextMenus 2026-12-15 in cef/shell/lifecycle.rs).
    pub(super) fn close_island_page_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_outside_notice(cx);
        let menu = GpuiTitlebarPopupKind::ContextMenu;
        if self.titlebar_popup_menu_open(menu) {
            self.close_gpui_titlebar_popup(Some(menu), window, cx);
        }
    }

    pub(super) fn duplicate_island_page(
        &mut self,
        id: ContentId,
        page: &PageKey,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.island_page_tab(page).filter(|tab| !tab.has_no_page()) else {
            return;
        };
        let (machine, url, profile) = (
            tab.remote_machine_id.clone(),
            tab.url.clone(),
            tab.profile_id,
        );
        let project = page.project.clone();
        let Some(tab) = self.add_project_page(&project, machine, url) else {
            return;
        };
        // With the sign-ins the page has.
        if let Some(tabs) = self.browser_tabs_of_mut(&project)
            && let Some(copy) = tabs.tabs.iter_mut().find(|copy| copy.id == tab)
        {
            copy.profile_id = profile;
        }
        self.islands_put_page(PageKey { project, tab }, Near::Tab(id), true, cx);
        self.persist_shell_layout_state();
    }

    /// Brings back the tab of this project that closed last, where it was in its pane, or behind
    /// `clicked` when what it was behind is gone.
    pub(super) fn reopen_closed_island_page(
        &mut self,
        clicked: ContentId,
        page: &PageKey,
        cx: &mut Context<Self>,
    ) {
        let project = page.project.clone();
        let Some(closed) = self.browser_closed_tabs.take_last(Some(&project)) else {
            return;
        };
        let (machine, url) = (closed.tab.remote_machine_id.clone(), closed.tab.url.clone());
        let Some(tab) = self.add_project_page(&project, machine, url) else {
            return;
        };
        if let Some(tabs) = self.browser_tabs_of_mut(&project)
            && let Some(back) = tabs.tabs.iter_mut().find(|back| back.id == tab)
        {
            back.come_back_as(&closed.tab);
        }
        let stage = self.islands_stage(cx);
        let lanes = &stage.read(cx).scene.lanes;
        let lane = |id| lanes.place(id).map(|place| place.lane);
        let behind = closed.behind_in_pane;
        let behind = behind.filter(|id| lane(*id).is_some() && lane(*id) == lane(clicked));
        let near = Near::Tab(behind.unwrap_or(clicked));
        self.islands_put_page(PageKey { project, tab }, near, true, cx);
        self.persist_shell_layout_state();
    }

    pub(super) fn toggle_island_page_muted(
        &mut self,
        page: &PageKey,
        surface: Option<&Entity<CefSurface>>,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.browser_tabs_of_mut(&page.project);
        if let Some(muted) = tabs.and_then(|tabs| tabs.toggle_tab_muted(page.tab)) {
            mute(surface, muted, cx);
        }
    }

    /// In the default browser; its tab then closes here, and its pane with its last one
    /// (CDXC:Browser 2026-12-27 DECISION in app/open_outside.rs).
    pub(super) fn open_island_page_outside(
        &mut self,
        page: &PageKey,
        from: OutsideFrom,
        typed: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(mut tab) = self.island_page_tab(page).cloned() else {
            return;
        };
        let id = self.islands.contents.id_of_page(page);
        let surface = id.and_then(|id| self.island_page_surface(id)).cloned();
        let page = page.clone();
        let address = tab.url.clone();
        if let Some(typed) = typed {
            tab.url = typed;
        }
        let project = Some(page.project.clone());
        let surface = surface.as_ref();
        self.open_browser_page_externally(&tab, project, from, surface, cx, move |this, _, cx| {
            let same = this
                .island_page_tab(&page)
                .is_some_and(|tab| tab.url == address);
            if let Some(id) = id.filter(|_| same) {
                this.close_island_page(id, cx);
            }
            Closed::Done
        });
    }

    /// The same tab in today's window.
    pub(super) fn open_island_page_in_classic(&mut self, page: &PageKey, cx: &mut Context<Self>) {
        let Some(tab) = self.island_page_tab(page) else {
            return;
        };
        let target = tab.notification_target;
        self.defer_in_main_window(cx, move |this, window, cx| {
            this.leave_islands_for_todays_window(cx);
            this.show_browser_tab_of_notification(target, window, cx);
        });
    }
}
