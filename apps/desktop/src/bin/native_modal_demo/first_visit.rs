//! What the app asks at its start for a page nobody opened here yet (settings_modal/first_shapes.rs)
//! is asked of the made-up gxserver before the page opens, so its first visit looks as in the app.
//! `GHOSTEX_NATIVE_MODAL_DEMO_NOT_ASKED=1`: the page is opened sooner than that.
use super::super::settings_modal::first_shapes::{Answered, FIRST_READS, FirstRead};
use super::super::settings_modal::model::{
    SettingsModalCommand, SettingsModalHost, SettingsOpenRequest, SettingsTabId,
};
use super::super::settings_modal::palette::SettingsPalette;
use super::super::settings_modal::restore::OpenFormMemory;
use super::super::settings_modal::store::SettingsStore;
use super::late_answers;
use gpui::{App, AppContext as _, Entity};
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

/// A made-up answer that never comes doesn't keep the page closed.
const LONGEST: Duration = Duration::from_secs(2);

type Settings = Rc<RefCell<Map<String, Value>>>;

struct Asking {
    host: SettingsModalHost,
    settings: Settings,
    open: RefCell<Option<Box<dyn FnOnce(&mut App)>>>,
}

/// Runs `open` once everything about `page` was asked; at once without a page.
pub(super) fn ask(
    page: Option<SettingsTabId>,
    host: SettingsModalHost,
    settings: Settings,
    open: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let mut reads = VecDeque::new();
    if let Some(page) = page
        && super::super::env("GHOSTEX_NATIVE_MODAL_DEMO_NOT_ASKED") != "1"
    {
        // A project's page goes by the services Cloud Boxes knows.
        let of_page = |read: &&FirstRead| {
            read.page == page
                || (page == SettingsTabId::Projects && read.page == SettingsTabId::CloudBoxes)
                || (page.is_devices_page() && read.page == SettingsTabId::Remote)
        };
        let store = quiet_settings(&settings, cx);
        let store = store.read(cx);
        let wanted = |read: &&FirstRead| read.wanted(store);
        reads.extend(FIRST_READS.iter().filter(of_page).filter(wanted));
    }
    let asking = Rc::new(Asking {
        host,
        settings,
        open: RefCell::new(Some(Box::new(open))),
    });
    if !reads.is_empty() {
        let asking = asking.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(LONGEST).await;
            cx.update(|cx| asking.open(cx));
        })
        .detach();
    }
    asking.next(reads, Vec::new(), cx);
}

impl Asking {
    fn open(&self, cx: &mut App) {
        let open = self.open.borrow_mut().take();
        if let Some(open) = open {
            open(cx);
        }
    }

    fn next(
        self: Rc<Self>,
        mut reads: VecDeque<&'static FirstRead>,
        mut answered: Vec<Answered>,
        cx: &mut App,
    ) {
        let Some(read) = reads.front().copied() else {
            self.open(cx);
            return;
        };
        let Some((path, params)) = (read.next)(&answered) else {
            self.keep(read, &answered, cx);
            reads.pop_front();
            self.next(reads, Vec::new(), cx);
            return;
        };
        if late_answers::never(path, &params) {
            reads.pop_front();
            self.next(reads, Vec::new(), cx);
            return;
        }
        let host = self.host.clone();
        let asked = params.clone();
        let command = SettingsModalCommand::GxserverRpc {
            path: path.to_string(),
            params,
            timeout: LONGEST,
            reply: Box::new(move |answer, cx| {
                match answer {
                    Ok(answer) => answered.push((path, asked, Some(answer))),
                    Err(_) => {
                        reads.pop_front();
                        answered.clear();
                    }
                }
                self.next(reads, answered, cx);
            }),
        };
        late_answers::ahead(|| host(command, cx));
    }

    fn keep(&self, read: &FirstRead, answered: &[Answered], cx: &mut App) {
        let store = quiet_settings(&self.settings, cx);
        let store = store.read(cx);
        let memory = store.keep_first_shape((read.shape)(store, answered));
        if let Some(memory) = memory {
            let mut settings = self.settings.borrow_mut();
            settings.insert("settingsModalNavigation".to_string(), memory);
        }
    }
}

fn quiet_settings(settings: &Settings, cx: &mut App) -> Entity<SettingsStore> {
    let state = super::sidebar_state(&settings.borrow());
    let palette = super::super::native_modal_kit::ModalPalette::resolve(false, None);
    let request = SettingsOpenRequest {
        drawn_by_app: true,
        ..Default::default()
    };
    cx.new(|_| {
        SettingsStore::new(
            Rc::new(|_, _| {}),
            SettingsPalette::resolve(&palette),
            request,
            state,
            OpenFormMemory::default(),
        )
    })
}
