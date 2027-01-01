//! Edit Space in Ghostex Flow: the dialog with a list of pages at its left, where Accounts, Connectors
//! and Browser say what the chats of the Space can use. space_editor_modal.rs owns the dialog and its
//! General page; native_sidebar/flow/space_holds.rs reads what is shown here and saves what is picked.
//!
//! CDXC:Spaces 2027-01-01 DECISION:
//! User, of the panel "Accounts and connectors" with its one wall of checkboxes: "make it better please", then picked "Part of Edit Space" from three designs. A Space has one window for everything about it, and its menu one row. What an empty list means is never left to guess: a switch says "Only some …", and its list shows only while it is on. Name, icon and color are saved with Done; the other pages count at once, as the panel did. Home has no name or icon to edit, so its menu keeps Accounts and connectors, which opens this window without General. Supersedes the panel of 2026-12-24 that hung from the Space row, and for Edit Space in Flow the narrow dialog of CDXC:Spaces 2026-09-13 (app/model/app_modal_kind.rs), which New Space and Ghostex Classic keep.
use super::*;
use ghostex_i18n::{tr, tr_args};
use gpui::{Div, SharedString, Stateful, svg};

/// The dialog with its pages. The color swatches still stand on one line.
pub(crate) const SPACE_EDITOR_PAGES_WIDTH: f32 = 580.0;
pub(crate) const SPACE_EDITOR_PAGES_HEIGHT: f32 = 460.0;

const ICON_GENERAL: &str = "modals/settings/pencil.svg";
const ICON_ACCOUNTS: &str = "modals/settings/users.svg";
const ICON_CONNECTORS: &str = "modals/settings/puzzle.svg";
const ICON_BROWSER: &str = "modals/settings/world.svg";

const PAGE_LIST_WIDTH: f32 = 164.0;
/// A list longer than this gets a search field.
const LONG_LIST: usize = 8;

/// What the chats of a Space can use, as the app read it.
#[derive(Clone, Debug, Default)]
pub(crate) struct SpaceHoldsShown {
    pub(crate) accounts: HeldList<ShownAccount>,
    /// `None` while Connectors is off in Settings > Extensions.
    pub(crate) connectors: Option<ShownConnectors>,
    pub(crate) browser: Vec<ShownSignIns>,
}

/// Still being read, read, or the reason it can't be.
#[derive(Clone, Debug, Default)]
pub(crate) enum HeldList<T> {
    #[default]
    Loading,
    Read(Vec<T>),
    Failed(String),
}

impl<T> HeldList<T> {
    fn rows(&self) -> &[T] {
        match self {
            Self::Read(rows) => rows,
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AccountKind {
    Claude,
    Codex,
}

#[derive(Clone, Debug)]
pub(crate) struct ShownAccount {
    pub(crate) id: String,
    pub(crate) kind: AccountKind,
    pub(crate) icon: Option<(&'static str, Rgba)>,
    pub(crate) name: String,
    /// `None` when it says nothing the name doesn't, and while emails are hidden.
    pub(crate) email: Option<String>,
    pub(crate) on: bool,
    /// Signed in on this computer.
    pub(crate) here: bool,
    /// Paused in Settings > Accounts.
    pub(crate) paused: bool,
    /// Ghostex never picks it by itself.
    pub(crate) manual: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ShownConnectors {
    pub(crate) apps: HeldList<ShownApp>,
    /// Only the picked apps, so one connected later stays off.
    pub(crate) only: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ShownApp {
    pub(crate) id: String,
    pub(crate) name: String,
    /// What the user called this connection, when a service has several.
    pub(crate) label: String,
    pub(crate) logo: SharedString,
    pub(crate) on: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ShownSignIns {
    pub(crate) pick: SignInsPick,
    /// The browser profile's name; the other rows have words of their own.
    pub(crate) name: String,
    pub(crate) on: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SignInsPick {
    Shared,
    Own,
    /// A browser profile, by its id.
    Profile(String),
    /// A browser profile only another computer has.
    Away,
}

/// What the user picked; it counts at once.
#[derive(Clone, Debug)]
pub(crate) enum SpaceHoldsPick {
    Accounts {
        ids: Vec<String>,
        on: bool,
    },
    App {
        id: String,
        on: bool,
    },
    /// Only these apps from now on.
    OnlyApps(Vec<String>),
    EveryApp,
    SignIns(SignInsPick),
    /// Settings > Accounts opens, and what is added there is for this Space.
    AddAccount,
    /// Settings > Connectors opens, and what is connected there is for this Space.
    Connect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SpacePage {
    General,
    Accounts,
    Connectors,
    Browser,
}

/// The searchable lists, which are also the ones a switch opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickList {
    Claude,
    Codex,
    Apps,
}

impl PickList {
    const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Apps];

    fn of(kind: AccountKind) -> Self {
        match kind {
            AccountKind::Claude => Self::Claude,
            AccountKind::Codex => Self::Codex,
        }
    }
}

/// What the dialog keeps about a list while it is open.
struct ListState {
    /// The switch is on though nothing is picked yet.
    picking: bool,
    /// What was picked when the switch went off, for when it goes on again.
    before: Vec<String>,
    find: gpui::Entity<InputState>,
}

pub(super) struct SpacePages {
    pub(super) page: SpacePage,
    shown: SpaceHoldsShown,
    lists: [ListState; 3],
    scroll: ScrollHandle,
}

impl SpacePages {
    pub(super) fn new(
        shown: SpaceHoldsShown,
        mode: SpaceEditorMode,
        window: &mut Window,
        cx: &mut Context<GpuiSpaceEditorModalWindow>,
    ) -> Self {
        let lists = PickList::ALL.map(|list| {
            let placeholder = match list {
                PickList::Apps => "Search connectors",
                _ => "Search accounts",
            };
            ListState {
                picking: false,
                before: Vec::new(),
                find: cx.new(|cx| InputState::new(window, cx).placeholder(tr(placeholder))),
            }
        });
        Self {
            page: match mode {
                SpaceEditorMode::Home => SpacePage::Accounts,
                _ => SpacePage::General,
            },
            shown,
            lists,
            scroll: ScrollHandle::new(),
        }
    }

    pub(super) fn finds(&self) -> impl Iterator<Item = &gpui::Entity<InputState>> {
        self.lists.iter().map(|list| &list.find)
    }

    fn list(&self, list: PickList) -> &ListState {
        &self.lists[list as usize]
    }

    fn of_kind(&self, kind: AccountKind) -> impl Iterator<Item = &ShownAccount> {
        let rows = self.shown.accounts.rows().iter();
        rows.filter(move |account| account.kind == kind)
    }
}

impl GpuiSpaceEditorModalWindow {
    /// What the app read again, or what a pick just changed.
    pub(crate) fn show_holds(&mut self, shown: SpaceHoldsShown, cx: &mut Context<Self>) {
        if let Some(pages) = &mut self.pages {
            if shown.connectors.is_none() && pages.page == SpacePage::Connectors {
                pages.page = SpacePage::Accounts;
            }
            pages.shown = shown;
            cx.notify();
        }
    }

    /// A search field of the open page with something typed in it, the one with the keyboard first.
    pub(super) fn typed_find(&self, window: &Window, cx: &App) -> Option<gpui::Entity<InputState>> {
        let pages = self.pages.as_ref()?;
        let lists: &[PickList] = match pages.page {
            SpacePage::Accounts => &[PickList::Claude, PickList::Codex],
            SpacePage::Connectors => &[PickList::Apps],
            _ => &[],
        };
        let finds = lists.iter().map(|list| &pages.list(*list).find);
        let typed = finds.filter(|find| !find.read(cx).value().is_empty());
        typed
            .max_by_key(|find| find.read(cx).focus_handle(cx).is_focused(window))
            .cloned()
    }

    fn open_page(&mut self, page: SpacePage, cx: &mut Context<Self>) {
        self.picker_open = false;
        self.source_select.close();
        if let Some(pages) = &mut self.pages
            && pages.page != page
        {
            pages.page = page;
            pages.scroll = ScrollHandle::new();
        }
        cx.notify();
    }

    fn pick(&mut self, pick: SpaceHoldsPick, cx: &mut Context<Self>) {
        (self.host)(SpaceEditorModalCommand::Holds(pick), cx);
        cx.notify();
    }

    /// Goes on in Settings, which takes this window's place, so what was typed on General is saved.
    fn leave_for(&mut self, pick: SpaceHoldsPick, window: &mut Window, cx: &mut Context<Self>) {
        let edited = self.edited(cx).unwrap_or(SpaceEditorModalCommand::Cancel);
        self.close_window_and_send(edited, window, cx);
        (self.host)(SpaceEditorModalCommand::Holds(pick), cx);
    }

    /// The switch above a list: off lets the chats use all of them, on only the picked ones.
    fn switch_list(
        &mut self,
        list: PickList,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(pages) = &mut self.pages else {
            return;
        };
        if !on {
            let find = pages.list(list).find.clone();
            find.update(cx, |find, cx| find.set_value("", window, cx));
        }
        let picked: Vec<String> = match list {
            PickList::Claude | PickList::Codex => {
                let accounts = pages.shown.accounts.rows().iter();
                let of_list = accounts.filter(|row| PickList::of(row.kind) == list && row.on);
                of_list.map(|row| row.id.clone()).collect()
            }
            PickList::Apps => {
                let apps = pages.shown.connectors.iter();
                let apps = apps.flat_map(|connectors| connectors.apps.rows());
                let on = apps.filter(|app| app.on);
                on.map(|app| app.id.clone()).collect()
            }
        };
        let state = &mut pages.lists[list as usize];
        state.picking = on;
        let before = match on {
            true => std::mem::take(&mut state.before),
            false => std::mem::replace(&mut state.before, picked.clone()),
        };
        let pick = match (list, on) {
            (PickList::Apps, false) => SpaceHoldsPick::EveryApp,
            // Only the ones they get now, so the switch alone takes none away.
            (PickList::Apps, true) if before.is_empty() => SpaceHoldsPick::OnlyApps(picked),
            (PickList::Apps, true) => SpaceHoldsPick::OnlyApps(before),
            (_, true) if before.is_empty() => return cx.notify(),
            (_, true) => SpaceHoldsPick::Accounts {
                ids: before,
                on: true,
            },
            (_, false) if picked.is_empty() => return cx.notify(),
            (_, false) => SpaceHoldsPick::Accounts {
                ids: picked,
                on: false,
            },
        };
        self.pick(pick, cx);
    }

    fn tick_account(&mut self, kind: AccountKind, id: &str, on: bool, cx: &mut Context<Self>) {
        // The list stays when its last tick goes.
        if let Some(pages) = &mut self.pages {
            pages.lists[PickList::of(kind) as usize].picking = true;
        }
        let ids = vec![id.to_string()];
        self.pick(SpaceHoldsPick::Accounts { ids, on }, cx);
    }

    pub(super) fn render_pages(
        &self,
        pages: &SpacePages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        div()
            .id("ghostex-gpui-space-editor-pages")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(hsla(p.surface))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(p.foreground))
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                v_flex()
                    .size_full()
                    .child(self.render_pages_header(pages, cx))
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .items_stretch()
                            .child(self.render_page_list(pages, cx))
                            .child(self.render_page(pages, window, cx)),
                    ),
            )
    }

    fn render_pages_header(&self, pages: &SpacePages, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let home = self.mode == SpaceEditorMode::Home;
        // General has the name in its field.
        let about = match pages.page {
            SpacePage::General => String::new(),
            _ if home => tr("What its chats can use").to_string(),
            _ => crate::app::screenshot_mode::masked_string(self.trimmed_name(cx)),
        };
        h_flex()
            .flex_shrink_0()
            .w_full()
            .items_center()
            .gap(px(10.0))
            .pl(px(18.0))
            .pr(px(14.0))
            .py(px(12.0))
            .border_b_1()
            .border_color(hsla(p.hairline))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(UI_TEXT_TITLE))
                    .child(tr(if home { "Home" } else { TITLE_EDIT })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(UI_TEXT_BODY))
                    .text_color(hsla(p.muted))
                    .child(about),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .w(px(80.0))
                    .child(modal_action_button(
                        &p,
                        "space-editor-done",
                        "Done",
                        None,
                        ModalButtonTone::Primary,
                        !home && !self.can_submit(cx),
                        |this, window, cx| this.submit(window, cx),
                        cx,
                    )),
            )
            .into_any_element()
    }

    fn render_page_list(&self, pages: &SpacePages, cx: &mut Context<Self>) -> AnyElement {
        let general = self.mode != SpaceEditorMode::Home;
        let connectors = pages.shown.connectors.as_ref();
        let rows = [
            general.then_some((SpacePage::General, "General", ICON_GENERAL, None)),
            Some((
                SpacePage::Accounts,
                "Accounts",
                ICON_ACCOUNTS,
                accounts_in_short(&pages.shown.accounts),
            )),
            connectors.map(|connectors| {
                let short = connectors_in_short(connectors);
                (SpacePage::Connectors, "Connectors", ICON_CONNECTORS, short)
            }),
            Some((
                SpacePage::Browser,
                "Browser",
                ICON_BROWSER,
                browser_in_short(&pages.shown.browser),
            )),
        ];
        let p = self.palette;
        let rows = rows.into_iter().flatten().map(|(page, name, icon, short)| {
            let open = pages.page == page;
            let ink = if open { p.foreground } else { p.muted };
            let row = h_flex()
                .id(SharedString::from(format!("space-editor-page-{page:?}")))
                .role(gpui::Role::Tab)
                .aria_label(tr(name))
                .aria_selected(open)
                .flex_shrink_0()
                .w_full()
                .min_h(px(40.0))
                .items_center()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(UI_RADIUS_SMALL))
                .text_color(hsla(ink))
                .child(modal_icon(icon, 16.0, ink))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(UI_TEXT_BODY))
                                .line_height(px(17.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(tr(name)),
                        )
                        .children(short.map(|short| {
                            div()
                                .truncate()
                                .text_size(px(UI_TEXT_SMALL))
                                .line_height(px(16.0))
                                .text_color(hsla(p.muted))
                                .child(short)
                        })),
                );
            let rest = rgba_of(p.foreground, if open { 0.08 } else { 0.0 });
            self.press_row(row, rest, move |this, _, cx| this.open_page(page, cx), cx)
        });
        v_flex()
            .id("space-editor-pages")
            .role(gpui::Role::TabList)
            .flex_shrink_0()
            .w(px(PAGE_LIST_WIDTH))
            .p(px(10.0))
            .gap(px(3.0))
            .border_r_1()
            .border_color(hsla(p.hairline))
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    fn render_page(
        &self,
        pages: &SpacePages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let content = match pages.page {
            SpacePage::General => vec![self.render_body(window, cx), self.render_delete(cx)],
            SpacePage::Accounts => self.render_accounts_page(pages, window, cx),
            SpacePage::Connectors => self.render_connectors_page(pages, window, cx),
            SpacePage::Browser => self.render_browser_page(pages, cx),
        };
        let gap = match pages.page {
            SpacePage::General => MODAL_SECTION_GAP,
            _ => 4.0,
        };
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                v_flex()
                    .id("space-editor-page")
                    .role(gpui::Role::TabPanel)
                    .size_full()
                    .gap(px(gap))
                    .px(px(18.0))
                    .pt(px(14.0))
                    .pb(px(16.0))
                    .overflow_y_scroll()
                    .track_scroll(&pages.scroll)
                    .children(content.into_iter().map(|part| {
                        // A long page scrolls instead of squeezing its rows.
                        div().flex_shrink_0().w_full().child(part)
                    })),
            )
            .child(app_vertical_scrollbar(&pages.scroll).id("space-editor-page-scroll"))
            .into_any_element()
    }

    fn render_delete(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .child(modal_natural_action_button(
                &self.palette,
                "space-editor-delete",
                "Delete Space",
                ModalButtonTone::Danger,
                |this, window, cx| this.delete(window, cx),
                cx,
            ))
            .into_any_element()
    }

    fn render_accounts_page(
        &self,
        pages: &SpacePages,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let mut parts = Vec::new();
        match &pages.shown.accounts {
            HeldList::Loading => parts.push(modal_hint(&p, "Loading…").into_any_element()),
            HeldList::Failed(reason) => parts.push(modal_error(&p, reason.clone())),
            HeldList::Read(accounts) if accounts.is_empty() => {
                parts.push(modal_hint(&p, "No saved accounts yet.").into_any_element());
            }
            HeldList::Read(_) => {
                for kind in [AccountKind::Claude, AccountKind::Codex] {
                    self.render_accounts_of(pages, kind, &mut parts, window, cx);
                }
                parts.extend(paused_line(&pages.shown.accounts).map(|line| {
                    let line = modal_hint(&p, line);
                    line.px(px(2.0)).pt(px(4.0)).pb(px(2.0)).into_any_element()
                }));
            }
        }
        parts.push(
            self.render_add_row("Add an account", SpaceHoldsPick::AddAccount, cx)
                .into_any_element(),
        );
        parts
    }

    /// One agent's accounts: the switch, and while it is on the ones to pick from.
    fn render_accounts_of(
        &self,
        pages: &SpacePages,
        kind: AccountKind,
        parts: &mut Vec<AnyElement>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if pages.of_kind(kind).next().is_none() {
            return;
        }
        let list = PickList::of(kind);
        let on = pages.list(list).picking || pages.of_kind(kind).any(|account| account.on);
        let title = match kind {
            AccountKind::Claude => "Only some Claude accounts",
            AccountKind::Codex => "Only some Codex accounts",
        };
        let note = accounts_note(pages, kind, on);
        parts.push(self.render_switch(list, title, note, on, cx));
        if !on {
            return;
        }
        // A paused one stays among them while it is picked, so it can be unpicked.
        let rows: Vec<&ShownAccount> = pages
            .of_kind(kind)
            .filter(|account| account.on || !account.paused)
            .collect();
        let typed = self.render_find(pages, list, rows.len(), parts, window, cx);
        let found = rows.into_iter().filter(|account| {
            let email = account.email.as_deref().unwrap_or_default();
            modal_select_filter_matches(&typed, &format!("{} {email}", account.name))
        });
        let before = parts.len();
        parts.extend(found.map(|account| {
            let id = account.id.clone();
            let on = account.on;
            let icon = account
                .icon
                .map(|(path, color)| modal_icon(path, 15.0, color).into_any_element());
            let note = match account {
                account if !account.here => "Not on this computer",
                account if account.paused => "Paused",
                account if account.manual => "Only when you pick it",
                _ => "",
            };
            self.render_pick_row(
                PickRow {
                    id: format!("space-editor-account-{id}"),
                    one_of: false,
                    on,
                    icon,
                    name: account.name.clone(),
                    below: account.email.clone(),
                    note: tr(note).to_string(),
                },
                move |this, _, cx| this.tick_account(kind, &id, !on, cx),
                cx,
            )
        }));
        self.render_nothing_found(before, parts);
    }

    fn render_connectors_page(
        &self,
        pages: &SpacePages,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let p = self.palette;
        let mut parts = Vec::new();
        let Some(connectors) = &pages.shown.connectors else {
            return parts;
        };
        match &connectors.apps {
            HeldList::Loading => parts.push(modal_hint(&p, "Loading…").into_any_element()),
            HeldList::Failed(reason) => parts.push(modal_error(&p, reason.clone())),
            HeldList::Read(apps) => {
                if apps.is_empty() {
                    parts.push(modal_hint(&p, "Nothing is connected yet.").into_any_element());
                }
                // A Space with a choice has the switch also when all its apps are gone.
                if !apps.is_empty() || connectors.only {
                    let (title, on) = ("Only some connectors", connectors.only);
                    let note = connectors_note(apps, on);
                    parts.push(self.render_switch(PickList::Apps, title, note, on, cx));
                }
                if connectors.only {
                    let typed =
                        self.render_find(pages, PickList::Apps, apps.len(), &mut parts, window, cx);
                    let found = apps.iter().filter(|app| {
                        modal_select_filter_matches(&typed, &format!("{} {}", app.name, app.label))
                    });
                    let before = parts.len();
                    parts.extend(found.map(|app| {
                        let (id, on) = (app.id.clone(), app.on);
                        self.render_pick_row(
                            PickRow {
                                id: format!("space-editor-app-{id}"),
                                one_of: false,
                                on,
                                icon: Some(
                                    svg()
                                        .path(app.logo.clone())
                                        .size(px(15.0))
                                        .text_color(hsla(p.foreground))
                                        .into_any_element(),
                                ),
                                name: app.name.clone(),
                                below: None,
                                note: app.label.clone(),
                            },
                            move |this, _, cx| {
                                let id = id.clone();
                                this.pick(SpaceHoldsPick::App { id, on: !on }, cx);
                            },
                            cx,
                        )
                    }));
                    if !apps.is_empty() {
                        self.render_nothing_found(before, &mut parts);
                    }
                }
            }
        }
        parts.push(self.render_add_row("Connect something", SpaceHoldsPick::Connect, cx));
        parts
    }

    fn render_browser_page(&self, pages: &SpacePages, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let rows = pages.shown.browser.iter().enumerate();
        let mut parts: Vec<AnyElement> = rows
            .map(|(index, row)| {
                let (name, below) = match &row.pick {
                    SignInsPick::Shared => (
                        tr("Shared sign-ins").to_string(),
                        "Signed in to the same sites as everywhere else",
                    ),
                    SignInsPick::Own => (
                        tr("Its own sign-ins").to_string(),
                        "You sign in again here, apart from other Spaces",
                    ),
                    SignInsPick::Profile(_) => (row.name.clone(), "A browser profile you made"),
                    SignInsPick::Away => (row.name.clone(), "Not on this computer"),
                };
                let (pick, on) = (row.pick.clone(), row.on);
                self.render_pick_row(
                    PickRow {
                        id: format!("space-editor-sign-ins-{index}"),
                        one_of: true,
                        on,
                        icon: Some(modal_icon(ICON_BROWSER, 15.0, p.muted).into_any_element()),
                        name,
                        below: Some(tr(below).to_string()),
                        note: String::new(),
                    },
                    move |this, _, cx| {
                        if !on {
                            this.pick(SpaceHoldsPick::SignIns(pick.clone()), cx);
                        }
                    },
                    cx,
                )
            })
            .collect();
        let hint = modal_hint(&p, "Open pages load again when you change this.");
        parts.push(hint.px(px(2.0)).pt(px(4.0)).into_any_element());
        parts
    }

    fn render_switch(
        &self,
        list: PickList,
        title: &'static str,
        note: String,
        on: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let press = bind_press(cx, move |this: &mut Self, window, cx| {
            this.switch_list(list, !on, window, cx);
        });
        modal_panel_row(&p, title, Some(note), modal_switch(&p, on, false), false)
            .id(SharedString::from(format!("space-editor-only-{list:?}")))
            .rounded(px(UI_RADIUS_SMALL))
            .switch_row_press(
                switch_row_wash(p.foreground),
                false,
                RowToggle {
                    press,
                    switch: Some(RowSwitchA11y {
                        label: tr(title).to_string().into(),
                        checked: on,
                        accessibility_id: None,
                    }),
                },
            )
            .into_any_element()
    }

    /// The search field of a long list. Says what is typed in it.
    fn render_find(
        &self,
        pages: &SpacePages,
        list: PickList,
        rows: usize,
        parts: &mut Vec<AnyElement>,
        window: &Window,
        cx: &Context<Self>,
    ) -> String {
        if rows <= LONG_LIST {
            return String::new();
        }
        let p = self.palette;
        let find = &pages.list(list).find;
        let focused = find.read(cx).focus_handle(cx).is_focused(window);
        let input = Input::new(find)
            .with_size(ComponentSize::Small)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .w_full()
            .px(px(0.0))
            .py(px(0.0))
            .text_size(px(UI_TEXT_BODY))
            .text_color(hsla(p.foreground));
        parts.push(
            modal_filter_field(p.light, p.solid_surface, focused)
                .child(modal_icon(ICON_SEARCH, 14.0, p.muted))
                .child(div().flex_1().min_w_0().child(input))
                .into_any_element(),
        );
        find.read(cx).value().trim().to_string()
    }

    /// Says so when the search left no row since `before`.
    fn render_nothing_found(&self, before: usize, parts: &mut Vec<AnyElement>) {
        if parts.len() == before {
            let hint = modal_hint(&self.palette, "Nothing found.");
            parts.push(hint.px(px(2.0)).py(px(6.0)).into_any_element());
        }
    }

    fn render_pick_row(
        &self,
        row: PickRow,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let on = row.on;
        let ink = if on { p.foreground } else { p.muted };
        let mark = match row.one_of {
            true => radio_mark(&p, on),
            false => modal_checkbox(&p, on),
        };
        let element = h_flex()
            .id(SharedString::from(row.id))
            .role(match row.one_of {
                true => gpui::Role::RadioButton,
                false => gpui::Role::CheckBox,
            })
            .aria_label(row.name.clone())
            .aria_toggled(a11y_toggled(on))
            .w_full()
            .min_h(px(if row.below.is_some() { 44.0 } else { 34.0 }))
            .items_center()
            .gap(px(9.0))
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(UI_RADIUS_SMALL))
            .text_color(hsla(ink))
            .child(mark)
            .children(row.icon.map(|icon| {
                let icon = div().flex_shrink_0().child(icon);
                icon.when(!on, |icon| icon.opacity(0.6))
            }))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(UI_TEXT_BODY))
                            .line_height(px(17.0))
                            .child(row.name),
                    )
                    .children(row.below.map(|below| {
                        div()
                            .truncate()
                            .text_size(px(UI_TEXT_SMALL))
                            .line_height(px(16.0))
                            .text_color(hsla(p.muted))
                            .child(below)
                    })),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(UI_TEXT_SMALL))
                    .text_color(hsla(p.muted))
                    .child(row.note),
            );
        self.press_row(element, rgba_of(p.foreground, 0.045), press, cx)
            .into_any_element()
    }

    /// The dashed row that opens Settings.
    fn render_add_row(
        &self,
        name: &'static str,
        pick: SpaceHoldsPick,
        cx: &Context<Self>,
    ) -> AnyElement {
        let p = self.palette;
        let row = h_flex()
            .id(name)
            .role(gpui::Role::Button)
            .aria_label(tr(name))
            .mt(px(4.0))
            .w_full()
            .h(px(34.0))
            .items_center()
            .gap(px(9.0))
            .px(px(10.0))
            .rounded(px(UI_RADIUS_SMALL))
            .border_1()
            .border_dashed()
            .border_color(hsla(p.hairline))
            .text_size(px(UI_TEXT_BODY))
            .text_color(hsla(p.muted))
            .child(modal_icon("modals/settings/plus.svg", 14.0, p.muted))
            .child(tr(name));
        let press = move |this: &mut Self, window: &mut Window, cx: &mut Context<Self>| {
            this.leave_for(pick.clone(), window, cx);
        };
        self.press_row(row, rgba_of(p.foreground, 0.0), press, cx)
            .into_any_element()
    }

    /// A row to click, or to reach with Tab or the arrow keys and press with Space or Enter.
    fn press_row(
        &self,
        row: Stateful<Div>,
        rest: Rgba,
        press: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let ring = self.palette.focus_border;
        let hover = rgba_of(rest, rest.a + UI_HOVER_WASH_ALPHA);
        row.bg(hsla(rest))
            .cursor_pointer()
            .hover(move |row| row.bg(hsla(hover)))
            .focusable()
            .tab_stop(true)
            .focus_visible(move |row| row.shadow(ui_focus_ring_inset(ring)))
            .on_press(cx, press)
            .on_key_down(|event: &KeyDownEvent, _, cx| {
                // GPUI presses the focused row; Enter must not be the dialog's Done as well.
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                {
                    cx.stop_propagation();
                }
            })
    }
}

/// A row with a mark in front: a box to tick, or one of several.
struct PickRow {
    id: String,
    one_of: bool,
    on: bool,
    icon: Option<AnyElement>,
    name: String,
    below: Option<String>,
    /// At the right, quietly.
    note: String,
}

fn radio_mark(p: &ModalPalette, on: bool) -> AnyElement {
    let ink = if p.light { rgb(0x5c5c5c) } else { p.primary };
    div()
        .flex_shrink_0()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(hsla(if on { ink } else { p.hairline }))
        .when(on, |mark| {
            mark.child(div().size(px(8.0)).rounded_full().bg(hsla(ink)))
        })
        .into_any_element()
}

/// What the switch of an agent's accounts means now, in one line, so a tick moves no row under the
/// pointer.
fn accounts_note(pages: &SpacePages, kind: AccountKind, on: bool) -> String {
    let usable = |account: &&ShownAccount| account.here && !account.paused;
    if on {
        let mut picked = pages.of_kind(kind).filter(|account| account.on).peekable();
        let none = picked.peek().is_none();
        return tr(match picked.filter(usable).any(|account| !account.manual) {
            _ if none => "Pick at least one. Until then, chats can use any.",
            true => "When these run out, the chat waits and asks you",
            false => "Chats ask you each time which to use",
        })
        .to_string();
    }
    match pages.of_kind(kind).filter(usable).count() {
        0 => tr("Off: all of them are paused").to_string(),
        1 => tr("Off: chats can use the one you have").to_string(),
        count => tr_args(
            "Off: chats can use all {count}",
            &[("count", &count.to_string())],
        ),
    }
}

/// The paused accounts that are not picked, so they need no row.
fn paused_line(accounts: &HeldList<ShownAccount>) -> Option<String> {
    let paused = accounts.rows().iter();
    let mut names: Vec<&str> = paused
        .filter(|account| account.paused && !account.on)
        .map(|account| account.name.as_str())
        .collect();
    let count = names.len();
    // One person's Claude and Codex accounts often have the same name.
    names.sort_unstable();
    names.dedup();
    let args = [("names", &*names.join(", "))];
    match count {
        0 => None,
        1 => Some(tr_args("Paused, so no chat uses it: {names}", &args)),
        _ => Some(tr_args("Paused, so no chat uses them: {names}", &args)),
    }
}

/// The same for the connectors, where picking none means none.
fn connectors_note(apps: &[ShownApp], only: bool) -> String {
    // With its label: of two Slacks only one may be off.
    let named = |app: &ShownApp| match app.label.as_str() {
        "" => app.name.clone(),
        label => format!("{} · {label}", app.name),
    };
    let off: Vec<String> = apps.iter().filter(|app| !app.on).map(named).collect();
    if only {
        return tr(match off.len() == apps.len() {
            true => "None picked, so chats get none of them",
            false => "Apps you connect later stay off here",
        })
        .to_string();
    }
    match (off.len(), apps.len()) {
        (0, 1) => tr("Off: chats get it, and any you connect later").to_string(),
        (0, count) => tr_args(
            "Off: chats get all {count}, and any you connect later",
            &[("count", &count.to_string())],
        ),
        // Connected from another Space, which keeps it out of the others.
        _ => tr_args(
            "Off: chats get all but {names}, connected for another Space",
            &[("names", &off.join(", "))],
        ),
    }
}

fn accounts_in_short(accounts: &HeldList<ShownAccount>) -> Option<String> {
    let HeldList::Read(accounts) = accounts else {
        return None;
    };
    let limited = accounts.iter().any(|account| account.on);
    Some(tr(if limited { "Limited" } else { "Any" }).to_string())
}

fn connectors_in_short(connectors: &ShownConnectors) -> Option<String> {
    let apps = connectors.apps.rows();
    let on = apps.iter().filter(|app| app.on).count();
    match apps.len() {
        0 => None,
        all if on == all && !connectors.only => Some(tr("All").to_string()),
        all => Some(tr_args(
            "{on} of {all}",
            &[("on", &on.to_string()), ("all", &all.to_string())],
        )),
    }
}

fn browser_in_short(browser: &[ShownSignIns]) -> Option<String> {
    let row = browser.iter().find(|row| row.on)?;
    Some(match row.pick {
        SignInsPick::Shared => tr("Shared sign-ins").to_string(),
        SignInsPick::Own => tr("Its own sign-ins").to_string(),
        SignInsPick::Profile(_) | SignInsPick::Away => row.name.clone(),
    })
}
