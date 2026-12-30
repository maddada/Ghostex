//! The Settings modal's shared state: the settings draft and how it is saved
//! (packages/core-ui/settings-modal/settings-persistence.ts (deleted 2026-10-01)), the search results every page reads,
//! the latest hydrate and host payloads, page and scroll memory
//! (settings-modal/navigation-memory.ts (deleted 2026-10-01)), and the scroll anchors each page registers.
//!
//! Every page is its own entity holding an `Entity<SettingsStore>`; it reads values here and
//! writes through `update_setting` / `update_setting_debounced` / `apply_patch`, and it re-renders
//! when the store notifies (`cx.observe`).
use super::catalog::settings_catalog;
use super::first_shapes::FirstShape;
use super::model::{
    RailTier, SettingsModalCommand, SettingsModalHost, SettingsOpenRequest, SettingsTabId,
};
use super::palette::SettingsPalette;
use super::restore::{OpenFormMemory, request_deep_links};
use super::search::{GeneralSearch, SectionSearch, TabSearch, extra_tab_search, js_trim};
use gpui::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, Pixels, ScrollHandle, Task, px,
};
use serde_json::{Map, Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::time::Duration;

/// The most rows a list's skeleton has (`skeleton_rows`).
const MAX_SKELETON_ROWS: usize = 24;

/// `NUMERIC_SETTINGS_DEBOUNCE_MS`.
const NUMERIC_SETTINGS_DEBOUNCE: Duration = Duration::from_millis(180);
/// `SETTINGS_MODAL_NAVIGATION_SCROLL_DEBOUNCE_MS`.
const NAVIGATION_SCROLL_DEBOUNCE: Duration = Duration::from_millis(220);
/// Settings keys only the Settings window reads back: where it reopens, saved as the reader
/// scrolls and changes pages.
pub(crate) const SETTINGS_WINDOW_MEMORY_KEYS: &[&str] = &["settingsModalNavigation"];
/// `MAX_SETTINGS_MODAL_SCROLL_TOP`.
const MAX_SCROLL_TOP: f32 = 1_000_000.0;
/// `.settings-section-anchor { scroll-margin-top: 1rem }`.
const SECTION_SCROLL_MARGIN: f32 = 16.0;

thread_local! {
    /// `rememberedSettingsModalTab`: the page for the rest of this app run.
    static REMEMBERED_TAB: Cell<Option<SettingsTabId>> = const { Cell::new(None) };
    /// `rememberedSettingsModalScrollTopByTab`.
    static REMEMBERED_SCROLL_TOPS: RefCell<HashMap<SettingsTabId, f32>> = RefCell::new(HashMap::new());
    /// `remember_rows` of this app run. One for all stores: the Devices pages have one of their own.
    static REMEMBERED_ROWS: RefCell<BTreeMap<String, usize>> = const { RefCell::new(BTreeMap::new()) };
}

/// A test begins like a fresh start of the app.
#[cfg(all(test, feature = "modal-demo-snapshot"))]
pub(crate) fn forget_remembered_rows() {
    REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
}

fn remembered_scroll_top(tab: SettingsTabId) -> Option<f32> {
    REMEMBERED_SCROLL_TOPS.with(|tops| tops.borrow().get(&tab).copied())
}

fn remember_scroll_top(tab: SettingsTabId, top: f32) {
    REMEMBERED_SCROLL_TOPS.with(|tops| {
        tops.borrow_mut().insert(tab, top);
    });
}

/// Events for pages that want more than a re-render.
pub(crate) enum SettingsStoreEvent {
    /// A host payload of this `type` arrived (`agentHookStatus`, `ghostexCliStatus`, ...).
    HostPayload(String),
}

/// A page's scroll anchors: the ids of the scroll container's children that are section
/// anchors (`None` for a child that is not one), and the anchor mostly in view.
#[derive(Default)]
pub(crate) struct SectionTracker {
    pub(crate) children: Vec<Option<String>>,
    pub(crate) active: Option<String>,
    /// A section to scroll to once its bounds are known (a deep link or a rail click).
    pub(crate) pending_scroll: Option<String>,
    /// The scroll offset of the last frame: the active section is measured only after the page
    /// actually scrolled, as React measures on scroll events.
    pub(crate) last_offset: Option<f32>,
    /// The section scroll in flight (`scrollIntoView({ behavior: 'smooth' })`).
    pub(crate) smooth: Option<SmoothScroll>,
    /// The remembered scroll position still being restored.
    pub(crate) restoring: Option<ScrollRestore>,
    /// Measured block heights from the last layout at `block_width` and `content_epoch`, used by
    /// `settings_page` to skip offscreen section subtrees while scrolling.
    pub(crate) block_heights: Vec<f32>,
    pub(crate) block_width: f32,
    pub(crate) content_epoch: u64,
}

/// How long a page may take to grow tall enough for its remembered scroll position.
const SCROLL_RESTORE_WAIT: Duration = Duration::from_secs(3);

/// A remembered scroll top being restored. A page whose content arrives after its first frame
/// (the daemon's answers on Remote, the catalog on Extensions, the accounts list) is too short to
/// reach it at first, so the page follows its content down to it until it gets there, the user
/// scrolls, a section scroll starts, or `SCROLL_RESTORE_WAIT` runs out.
#[derive(Clone, Copy)]
pub(crate) struct ScrollRestore {
    pub(crate) top: f32,
    pub(crate) until: web_time::Instant,
    /// The offset this restore set last, to notice the user scrolling over it.
    pub(crate) last: Option<f32>,
}

impl ScrollRestore {
    pub(crate) fn new(top: f32) -> Self {
        Self {
            top,
            until: web_time::Instant::now() + SCROLL_RESTORE_WAIT,
            last: None,
        }
    }
}

/// A programmatic smooth scroll the way Chromium runs `scrollIntoView({ behavior: 'smooth' })`:
/// cc's `ScrollOffsetAnimationCurve` with `DurationBehavior::kDeltaBased`, lasting
/// sqrt(|distance|) frames at 60Hz and at most 12 (200ms), on the ease-in-out curve
/// `cubic-bezier(0.42, 0, 0.58, 1)`. A scroll the user makes meanwhile cancels it.
#[derive(Clone, Copy)]
pub(crate) struct SmoothScroll {
    from: f32,
    to: f32,
    start: web_time::Instant,
    duration: f32,
    /// The offset this animation set last, to notice the user scrolling over it.
    pub(crate) last: f32,
}

impl SmoothScroll {
    /// `from` and `to` are scroll tops (positive, content pixels).
    pub(crate) fn new(from: f32, to: f32) -> Self {
        let duration = (to - from).abs().sqrt().min(12.0) / 60.0;
        Self {
            from,
            to,
            start: web_time::Instant::now(),
            duration,
            last: from,
        }
    }

    /// The scroll top for now, and whether the animation has finished.
    pub(crate) fn sample(&self) -> (f32, bool) {
        let elapsed = self.start.elapsed().as_secs_f32();
        if self.duration <= 0.0 || elapsed >= self.duration {
            return (self.to, true);
        }
        let progress = ease_in_out(elapsed / self.duration);
        (self.from + (self.to - self.from) * progress, false)
    }
}

/// `cubic-bezier(0.42, 0, 0.58, 1)` at `x` (bisection on the curve's x, then its y).
fn ease_in_out(x: f32) -> f32 {
    let bezier = |t: f32, p1: f32, p2: f32| {
        let u = 1.0 - t;
        3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
    };
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    let mut t = x;
    for _ in 0..24 {
        let value = bezier(t, 0.42, 0.58);
        if (value - x).abs() < 1e-5 {
            break;
        }
        if value < x {
            low = t;
        } else {
            high = t;
        }
        t = (low + high) / 2.0;
    }
    bezier(t, 0.0, 1.0)
}

/// The settings draft: stored values with `DEFAULT_ghostex_SETTINGS` behind them.
#[derive(Clone, Default)]
pub(crate) struct SettingsValues {
    settings: Rc<Map<String, Value>>,
}

impl SettingsValues {
    pub(crate) fn from_map(settings: Map<String, Value>) -> Self {
        Self {
            settings: Rc::new(settings),
        }
    }

    /// Whether this is the same snapshot, so nothing in it changed.
    pub(crate) fn is(&self, other: &SettingsValues) -> bool {
        Rc::ptr_eq(&self.settings, &other.settings)
    }

    /// The stored object.
    pub(crate) fn map(&self) -> &Map<String, Value> {
        &self.settings
    }

    fn set(&mut self, key: &str, value: Value) {
        Rc::make_mut(&mut self.settings).insert(key.to_string(), value);
    }

    /// The values as the `light` setup (or the dark one) shows them: each split look setting reads
    /// its own setup's value under its dark key, and Transparency reads `frosted` (on) or `opaque`
    /// (off) for that setup.
    ///
    /// CDXC:Theming 2026-12-03 WHY:
    /// The Themes page, the Theme editor and General's pane outline row read and save the look under the keys they always used; the store gives them the shown setup's values and saves to that setup (`setup_patch`), so every row edits one setup without each row knowing about the light-mode twins (packages/settings-catalog/src/setups.rs).
    pub(crate) fn setup_view(&self, light: bool) -> SettingsValues {
        use ghostex_settings_catalog::setups;
        let mut map = (*self.settings).clone();
        if light {
            for (dark, twin) in setups::SETUP_SPLIT_KEYS {
                match self.settings.get(*twin).cloned() {
                    Some(value) => {
                        map.insert((*dark).to_string(), value);
                    }
                    None => {
                        map.remove(*dark);
                    }
                }
            }
        }
        let on =
            setups::window_glass_on(setups::window_glass_saved(&self.settings).as_deref(), light);
        map.insert(
            "windowGlass".to_string(),
            Value::String(
                if on {
                    setups::WINDOW_GLASS_BOTH
                } else {
                    setups::WINDOW_GLASS_OFF
                }
                .to_string(),
            ),
        );
        SettingsValues::from_map(map)
    }

    /// The draft value of `key`, or its default (`normalizeghostexSettings` falls back the same way).
    pub(crate) fn value(&self, key: &str) -> Value {
        self.settings
            .get(key)
            .cloned()
            .or_else(|| settings_catalog().default_value(key).cloned())
            .unwrap_or(Value::Null)
    }

    pub(crate) fn bool(&self, key: &str) -> bool {
        match self.settings.get(key).and_then(Value::as_bool) {
            Some(value) => value,
            None => settings_catalog()
                .default_value(key)
                .and_then(Value::as_bool)
                .unwrap_or(false),
        }
    }

    pub(crate) fn f64(&self, key: &str) -> f64 {
        match self.settings.get(key).and_then(Value::as_f64) {
            Some(value) if value.is_finite() => value,
            _ => settings_catalog()
                .default_value(key)
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
        }
    }

    pub(crate) fn string(&self, key: &str) -> String {
        match self.settings.get(key).and_then(Value::as_str) {
            Some(value) => value.to_string(),
            None => settings_catalog()
                .default_value(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        }
    }

    /// A string setting constrained to its options (the normalizers' fallback to the default).
    pub(crate) fn choice(&self, key: &str, allowed: &[String]) -> String {
        let value = self.string(key);
        if allowed.contains(&value) {
            return value;
        }
        settings_catalog()
            .default_value(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    /// `String(draft[key])` for the numeric selects.
    pub(crate) fn number_string(&self, key: &str) -> String {
        super::catalog::js_number_string(self.f64(key))
    }

    /// `!Object.is(draft[key], DEFAULT_ghostex_SETTINGS[key])`. For arrays and objects this compares
    /// contents: the normalizers hand back the default's own array when a list is empty, and the
    /// rows that care about a list's order pass their own comparison.
    pub(crate) fn is_modified(&self, key: &str) -> bool {
        let Some(default) = self.reset_value(key) else {
            return false;
        };
        let value = self.value(key);
        match (&value, &default) {
            (Value::Number(left), Value::Number(right)) => left.as_f64() != right.as_f64(),
            _ => value != default,
        }
    }

    /// What resetting `key` saves here: off for Unsend on an install that started without it.
    fn reset_value(&self, key: &str) -> Option<Value> {
        use ghostex_settings_catalog::unsend::{STARTED_OFF_KEY, SWITCH_KEY};
        if key == SWITCH_KEY && self.bool(STARTED_OFF_KEY) {
            return Some(Value::Bool(false));
        }
        settings_catalog().reset_value(key)
    }
}

pub(crate) struct SettingsStore {
    host: SettingsModalHost,
    palette: SettingsPalette,
    request: SettingsOpenRequest,
    settings: SettingsValues,
    /// The last `sidebarState` hydrate (the React modal's `useSidebarStore` view): `hud.agents`,
    /// `hud.projects`, `customSessionTags`, and so on.
    sidebar_state: Value,
    /// The latest transient payload per `type` (`agentHookStatus`, `ghostexCliStatus`, ...).
    host_payloads: HashMap<String, Value>,
    active_tab: SettingsTabId,
    /// The pages this open has visited, newest last, and where Back/Forward stand in them.
    page_history: Vec<SettingsTabId>,
    page_history_index: usize,
    search_query: String,
    opened_by_search: Option<super::search::OpenedBySearch>,
    general_search: GeneralSearch,
    tab_searches: HashMap<String, TabSearch>,
    hotkey_searches: Vec<(String, String, SectionSearch)>,
    hidden_search_hits: Vec<super::search_hits::HiddenSearchHit>,
    /// The row this search names that is hidden with agents in the terminal (search_hits.rs).
    hidden_terminal_row: Option<String>,
    search_cache_debugging_mode: bool,
    search_cache_collab_installed: bool,
    scroll_handles: HashMap<SettingsTabId, ScrollHandle>,
    trackers: HashMap<SettingsTabId, Rc<RefCell<SectionTracker>>>,
    /// `pendingSettingsPatchRef`: debounced numeric edits not yet posted.
    pending_patch: Option<Map<String, Value>>,
    /// Which setup the Themes page shows while Ghostex uses Auto, once its sun or moon button
    /// flipped it (`None`: the one the computer shows). CDXC:Theming 2026-12-03 in
    /// packages/settings-catalog/src/setups.rs.
    auto_setup: Option<bool>,
    /// `values()` for the shown setup, kept until the settings or the setup change.
    setup_view_cache: RefCell<Option<(bool, SettingsValues)>>,
    pending_patch_task: Option<Task<()>>,
    navigation_task: Option<Task<()>>,
    /// The scroll top restored for each page on its first frame, so it is applied once.
    restored_scroll: HashMap<SettingsTabId, bool>,
    /// The page last open in each icon-rail group during this Settings window visit
    /// (in-memory only; never persisted).
    group_last_tab: HashMap<RailTier, SettingsTabId>,
    /// The scroll top last seen on each page during this Settings window visit (in-memory only),
    /// restored when returning to a group or page in the same Settings window.
    window_scroll_tops: HashMap<SettingsTabId, f32>,
    /// The pages whose Power User Flags fold (Cloud Boxes: Advanced fold) is open (CDXC:Settings
    /// 2026-11-27 in search.rs). Kept here,
    /// not on the page view, so opening it re-renders the whole modal like a setting change: a
    /// page-only notify left the scroll area's reach at the pre-fold height until the next
    /// store change (the fast layers' tracked scroll handle), so the opened rows could not be
    /// scrolled to.
    advanced_folds: HashMap<SettingsTabId, bool>,
    /// Which pages' Power User Flags folds are open (`power_user_fold_open`).
    power_user_folds: HashMap<SettingsTabId, bool>,
    /// The optional page left last, until gxserver's next answer says whether it is set up now, and
    /// whether that was asked already (page_listing.rs).
    optional_page_left: Option<(SettingsTabId, bool)>,
    /// What turning "Use <main>'s settings" on would change, once it was pressed (tabs/follow_main.rs).
    pub(crate) follow_question: Option<Entity<super::tabs::follow_main::FollowQuestion>>,
    closed: bool,
    /// The dialogs and forms the last visit left open (settings_modal/restore.rs).
    open_forms: OpenFormMemory,
    /// The remote machine Agents and Integrations show (tabs/machine_picker.rs); `None` is this
    /// computer. Shared by both pages and forgotten when Settings closes.
    picked_machine: Option<String>,
    /// Settings > Connectors shows its Sign-ins, the one view with a computer to pick.
    connectors_sign_ins: bool,
    /// Shared Chats was asked for, and this window hasn't heard yet whether Collab is installed
    /// (`follow_collab`).
    collab_asked: bool,
    /// This window has heard it.
    collab_read: bool,
    /// The machines whose Windows Developer Mode notice (Agents and Integrations) was hidden with
    /// its X (`windowsLinkNoticeHiddenMachines` in `settingsModalNavigation`, keys from
    /// tabs/windows_link_notice.rs `machine_key`).
    windows_link_notice_hidden: Vec<String>,
    /// The setting warnings whose card was dismissed into the row's yellow i
    /// (`dismissedRowCards` in `settingsModalNavigation`; keys from fields/row_card.rs).
    dismissed_row_cards: Vec<String>,
    /// Row cards reopened from their yellow i during this visit (not saved).
    reopened_row_cards: Vec<String>,
    /// Error cards whose Details are open during this visit (fields/row_card.rs).
    row_card_details_open: Vec<String>,
    /// The Extensions page's open tab (`extensionsTab` in `settingsModalNavigation`; ids from
    /// tabs/extensions/page_tabs.rs), reopened next time (User, Q2044).
    extensions_tab: String,
    /// Settings > Cloud Boxes (`cloudServices` in `settingsModalNavigation`): the services the last
    /// visit found set up, and whether the user opened or closed the fold of the others during this
    /// one (not saved, tabs/cloud_boxes/service_groups.rs).
    cloud_services_on: Option<Vec<String>>,
    cloud_services_open: Option<bool>,
    /// Bumped whenever page content may have changed (never on scroll-only updates), so
    /// `settings_page` knows when cached offscreen section heights must be remeasured.
    content_epoch: u64,
    /// The category Settings > Hotkeys was last asked for (`hotkey_category`).
    hotkey_category: String,
    /// A page switch the app asked for (`show_tab_quietly`), which must not ask it again.
    quiet_switch: bool,
    /// A search matches several Devices pages, whose results show together (`devices_results`).
    devices_results: bool,
}

impl EventEmitter<SettingsStoreEvent> for SettingsStore {}

impl SettingsStore {
    pub(crate) fn new(
        host: SettingsModalHost,
        palette: SettingsPalette,
        request: SettingsOpenRequest,
        sidebar_state: Value,
        open_forms: OpenFormMemory,
    ) -> Self {
        let settings = SettingsValues {
            settings: Rc::new(
                sidebar_state
                    .get("hud")
                    .and_then(|hud| hud.get("settings"))
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default(),
            ),
        };
        let mut store = Self {
            host,
            palette,
            request,
            settings,
            sidebar_state,
            host_payloads: HashMap::new(),
            active_tab: SettingsTabId::Chat,
            page_history: Vec::new(),
            page_history_index: 0,
            search_query: String::new(),
            opened_by_search: None,
            general_search: GeneralSearch::default(),
            tab_searches: HashMap::new(),
            hotkey_searches: Vec::new(),
            hidden_search_hits: Vec::new(),
            hidden_terminal_row: None,
            search_cache_debugging_mode: false,
            search_cache_collab_installed: false,
            scroll_handles: HashMap::new(),
            trackers: HashMap::new(),
            pending_patch: None,
            auto_setup: None,
            setup_view_cache: RefCell::new(None),
            pending_patch_task: None,
            navigation_task: None,
            restored_scroll: HashMap::new(),
            group_last_tab: HashMap::new(),
            window_scroll_tops: HashMap::new(),
            advanced_folds: HashMap::new(),
            power_user_folds: HashMap::new(),
            optional_page_left: None,
            follow_question: None,
            closed: false,
            open_forms,
            picked_machine: None,
            connectors_sign_ins: false,
            collab_asked: false,
            collab_read: false,
            windows_link_notice_hidden: Vec::new(),
            dismissed_row_cards: Vec::new(),
            reopened_row_cards: Vec::new(),
            row_card_details_open: Vec::new(),
            extensions_tab: String::new(),
            cloud_services_on: None,
            cloud_services_open: None,
            content_epoch: 0,
            hotkey_category: super::rail::MOST_USED_HOTKEYS.to_string(),
            quiet_switch: false,
            devices_results: false,
        };
        // What the app knows already stands there from the first frame, and says which page opens;
        // the reads in `new_settings_store` replace it in place (CDXC:Settings 2026-12-29 in
        // fields/steady.rs).
        for kind in [UPDATES_PAYLOAD, COLLAB_COMPONENT_PAYLOAD] {
            if let Some(payload) = super::fields::last_answer(ANSWERS, None, kind) {
                store.host_payloads.insert(kind.to_string(), payload);
            }
        }
        store.picked_machine = store.request.initial_machine_id.clone();
        // The retired `windowsLinkNoticeCollapsed` (one fold for every machine) is not read, and
        // the next navigation save drops it.
        store.windows_link_notice_hidden = store
            .value("settingsModalNavigation")
            .get("windowsLinkNoticeHiddenMachines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        store.dismissed_row_cards = store
            .value("settingsModalNavigation")
            .get("dismissedRowCards")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let cloud_services = store.value("settingsModalNavigation")["cloudServices"].clone();
        store.cloud_services_on = cloud_services["on"].as_array().map(|on| {
            (on.iter().filter_map(Value::as_str))
                .map(str::to_string)
                .collect()
        });
        store.extensions_tab = store
            .value("settingsModalNavigation")
            .get("extensionsTab")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let Some(tab) = store.request.initial_extensions_tab.clone() {
            store.extensions_tab = tab;
        }
        store.active_tab = match store.request.devices_page() {
            Some(page) => page,
            None => {
                let asked = store.initial_tab();
                store.collab_asked = asked == SettingsTabId::Collab;
                store.resolve_tab(asked)
            }
        };
        store
            .group_last_tab
            .insert(store.active_tab.tier(), store.active_tab);
        if request_deep_links(&store.request) {
            store.open_forms.defer(store.active_tab);
        }
        store.page_history = vec![store.active_tab];
        let clears_search = store.request.initial_agents_section.is_some()
            || store.request.initial_custom_view_id.is_some()
            || store.request.initial_view_scope_key.is_some();
        let query = store
            .request
            .initial_search_query
            .as_deref()
            .map(js_trim)
            .filter(|query| !query.is_empty() && !clears_search)
            .unwrap_or_default()
            .to_string();
        store.search_query = query;
        store.refresh_search();
        // Opened on Devices with words searched (`ghostex settings open <key>`): the page they are on.
        if store.active_tab == SettingsTabId::Remote && !store.request.drawn_by_app {
            match store.devices_landing() {
                Some(page) => store.active_tab = page,
                None => store.devices_results = true,
            }
            store.page_history = vec![store.active_tab];
            store
                .group_last_tab
                .insert(RailTier::Devices, store.active_tab);
        }
        // The page the app draws for Devices must not change where Settings reopens.
        if !store.request.leaves_no_memory() {
            REMEMBERED_TAB.with(|tab| tab.set(Some(store.active_tab)));
        }
        store
    }

    pub(crate) fn content_epoch(&self) -> u64 {
        self.content_epoch
    }

    /// The page drew other blocks than last time (a page opened from a row, or back from it), so
    /// the measured heights no longer fit.
    pub(crate) fn blocks_changed(&mut self) {
        self.content_epoch = self.content_epoch.wrapping_add(1);
    }

    fn notify_content(&mut self, cx: &mut Context<Self>) {
        self.content_epoch = self.content_epoch.wrapping_add(1);
        cx.notify();
    }

    /// A page opened a row or got new rows of its own, so its sections have new heights.
    pub(crate) fn content_resized(&mut self, cx: &mut Context<Self>) {
        self.notify_content(cx);
    }

    // ---- settings values -------------------------------------------------------------------

    /// A cheap snapshot of the draft for a page's render (the store cannot stay borrowed while
    /// the page builds its listeners).
    ///
    /// The look settings read as the shown setup has them (`SettingsValues::setup_view`).
    pub(crate) fn values(&self) -> SettingsValues {
        let light = self.setup_light();
        if let Some((cached_light, view)) = self.setup_view_cache.borrow().as_ref()
            && *cached_light == light
        {
            return view.clone();
        }
        let view = self.settings.setup_view(light);
        *self.setup_view_cache.borrow_mut() = Some((light, view.clone()));
        view
    }

    /// The saved settings as they are, both setups under their own keys (a whole look's snapshot,
    /// Your themes).
    pub(crate) fn raw_values(&self) -> SettingsValues {
        self.settings.clone()
    }

    pub(crate) fn value(&self, key: &str) -> Value {
        self.values().value(key)
    }

    pub(crate) fn bool(&self, key: &str) -> bool {
        self.values().bool(key)
    }

    pub(crate) fn f64(&self, key: &str) -> f64 {
        self.values().f64(key)
    }

    pub(crate) fn string(&self, key: &str) -> String {
        self.values().string(key)
    }

    pub(crate) fn is_modified(&self, key: &str) -> bool {
        self.values().is_modified(key)
    }

    // ---- the Dark and Light setups (CDXC:Theming 2026-12-03 in the settings catalog's setups.rs)

    /// What Ghostex uses: `dark-2`, `plain-light` or `system` (Auto).
    pub(crate) fn appearance_mode(&self) -> String {
        self.settings.string("sidebarTheme")
    }

    /// Whether Ghostex uses Auto, where the Themes page offers its sun or moon button.
    pub(crate) fn appearance_is_auto(&self) -> bool {
        !matches!(self.appearance_mode().as_str(), "dark-2" | "plain-light")
    }

    /// Whether the look settings read and save the Light setup: Light uses it, Dark the Dark
    /// setup, and Auto the one the computer shows until the Themes page flips it.
    pub(crate) fn setup_light(&self) -> bool {
        match self.appearance_mode().as_str() {
            "plain-light" => true,
            "dark-2" => false,
            _ => self
                .auto_setup
                .unwrap_or_else(crate::app::helpers::real_system_uses_light_appearance),
        }
    }

    /// The Themes page's sun or moon button (Auto only): shows the other setup, and the app draws
    /// it while it is not the one the computer shows (Q5956 "Show it while you edit it").
    pub(crate) fn flip_setup(&mut self, cx: &mut Context<Self>) {
        if !self.appearance_is_auto() {
            return;
        }
        let next = !self.setup_light();
        let system_light = crate::app::helpers::real_system_uses_light_appearance();
        self.auto_setup = Some(next);
        self.setup_view_cache.borrow_mut().take();
        (self.host)(
            SettingsModalCommand::PreviewAppearance((next != system_light).then_some(next)),
            cx,
        );
        self.notify_content(cx);
    }

    /// Back to the setup the computer shows, and the app back to what the computer asks for:
    /// leaving Themes, closing Settings, or picking what Ghostex uses.
    pub(crate) fn end_setup_preview(&mut self, cx: &mut Context<Self>) {
        if self.auto_setup.take().is_some() {
            self.setup_view_cache.borrow_mut().take();
            (self.host)(SettingsModalCommand::PreviewAppearance(None), cx);
        }
    }

    /// A control's patch in the shown setup's keys: a split look setting goes to its light-mode
    /// twin in the Light setup (unless the patch names the twin itself), Transparency turns on or
    /// off in the shown setup only, and a glass setting of light mode keeps Same as dark off.
    fn setup_patch(&self, patch: Map<String, Value>) -> Map<String, Value> {
        use ghostex_settings_catalog::setups;
        let light = self.setup_light();
        let mut out = Map::new();
        for (key, value) in &patch {
            if key == "windowGlass" {
                let on = setups::window_glass_on(value.as_str(), light);
                out.insert(
                    key.clone(),
                    Value::String(
                        setups::window_glass_with(self.settings.map(), light, on).to_string(),
                    ),
                );
                continue;
            }
            let target = setups::setup_key(key, light);
            if target != key.as_str() && patch.contains_key(target) {
                out.insert(key.clone(), value.clone());
            } else {
                out.insert(target.to_string(), value.clone());
            }
        }
        if !self
            .settings
            .map()
            .contains_key("windowGlassSameForLightAndDark")
            && out.keys().any(|key| {
                ghostex_settings_catalog::WINDOW_GLASS_LIGHT_DARK_PAIRS
                    .iter()
                    .any(|(_, light_key)| key == light_key)
            })
        {
            out.insert(
                "windowGlassSameForLightAndDark".to_string(),
                Value::Bool(false),
            );
        }
        out
    }

    /// The whole draft (for `applySettings` callers that start from it).
    pub(crate) fn settings(&self) -> &Map<String, Value> {
        self.settings.map()
    }

    /// `updateDraft(key, value)`: saves one setting now.
    pub(crate) fn update_setting(&mut self, key: &str, value: Value, cx: &mut Context<Self>) {
        let mut patch = Map::new();
        patch.insert(key.to_string(), value);
        self.apply_patch(patch, "settings:control", cx);
    }

    /// `applySettingsPatch(patch, source)`: merges and saves a patch now, together with any
    /// debounced edit still waiting.
    pub(crate) fn apply_patch(
        &mut self,
        patch: Map<String, Value>,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        // A control saves to the shown setup; a bulk save (a whole look, an import) is kept as it is.
        let patch = if source == "settings:control" {
            self.setup_patch(patch)
        } else {
            patch
        };
        if source == "settings:control" && self.refuses_while_main_offline(&patch, cx) {
            return;
        }
        if patch.contains_key("sidebarTheme") {
            self.end_setup_preview(cx);
        }
        // A debounced edit still waiting is saved with this patch instead of being dropped.
        let mut patch = patch;
        if let Some(pending) = self.pending_patch.take() {
            for (key, value) in pending {
                patch.entry(key).or_insert(value);
            }
        }
        for (key, value) in &patch {
            self.settings.set(key, value.clone());
        }
        self.setup_view_cache.borrow_mut().take();
        self.pending_patch_task = None;
        self.refresh_search();
        self.notify_content(cx);
        if patch.is_empty() {
            return;
        }
        (self.host)(
            SettingsModalCommand::SavePatch {
                patch,
                source: source.to_string(),
            },
            cx,
        );
    }

    /// A Settings edit of a setting that follows the main computer while it is offline: refused
    /// (the page's banner says why) (CDXC:SettingsSync 2026-12-19 in fields/primary_line.rs).
    fn refuses_while_main_offline(
        &mut self,
        patch: &Map<String, Value>,
        cx: &mut Context<Self>,
    ) -> bool {
        let keys: Vec<&str> = patch.keys().map(String::as_str).collect();
        // The page's banner already says why (Q1979: no toast on every click).
        if super::fields::primary_line::followed_while_main_offline(&keys, cx).is_none() {
            return false;
        }
        self.notify_content(cx);
        true
    }

    /// `updateDraftDebounced(key, value)`: shows the value now and saves it after 180ms without
    /// further edits.
    pub(crate) fn update_setting_debounced(
        &mut self,
        key: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        let key = ghostex_settings_catalog::setups::setup_key(key, self.setup_light());
        let mut probe = Map::new();
        probe.insert(key.to_string(), Value::Null);
        if self.refuses_while_main_offline(&probe, cx) {
            return;
        }
        self.settings.set(key, value.clone());
        self.setup_view_cache.borrow_mut().take();
        self.pending_patch
            .get_or_insert_with(Map::new)
            .insert(key.to_string(), value);
        self.notify_content(cx);
        self.pending_patch_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(NUMERIC_SETTINGS_DEBOUNCE)
                .await;
            let _ = this.update(cx, |this, cx| this.flush_pending_patch(cx));
        }));
    }

    pub(crate) fn flush_pending_patch(&mut self, cx: &mut Context<Self>) {
        self.pending_patch_task = None;
        let Some(patch) = self.pending_patch.take() else {
            return;
        };
        if patch.is_empty() {
            return;
        }
        (self.host)(
            SettingsModalCommand::SavePatch {
                patch,
                source: "settings:control".to_string(),
            },
            cx,
        );
    }

    /// `applySettings(nextSettings, source)`: a whole-settings save.
    pub(crate) fn apply_settings(
        &mut self,
        settings: Map<String, Value>,
        source: &str,
        cx: &mut Context<Self>,
    ) {
        self.settings = SettingsValues::from_map(settings.clone());
        self.setup_view_cache.borrow_mut().take();
        self.pending_patch = None;
        self.pending_patch_task = None;
        self.refresh_search();
        self.notify_content(cx);
        (self.host)(
            SettingsModalCommand::SaveSettings {
                settings,
                source: source.to_string(),
            },
            cx,
        );
    }

    /// Shows `values` again without saving them: a save the owner didn't confirm (GitHub #495,
    /// app/owner_security/settings.rs) leaves the settings as they were.
    pub(crate) fn revert_settings(&mut self, values: Map<String, Value>, cx: &mut Context<Self>) {
        for (key, value) in values {
            self.settings.set(&key, value);
            self.setup_view_cache.borrow_mut().take();
        }
        self.refresh_search();
        self.notify_content(cx);
    }

    /// `resetSetting(key)`: back to `DEFAULT_ghostex_SETTINGS[key]`.
    pub(crate) fn reset_setting(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(default) = self.settings.reset_value(key) else {
            return;
        };
        self.update_setting(key, default, cx);
    }

    /// `vscode.postMessage(message)`.
    pub(crate) fn post_message(&self, message: Value, cx: &mut App) {
        (self.host)(SettingsModalCommand::PostMessage(message), cx);
    }

    /// Opens the system colour panel for a colour setting (see `SettingsModalCommand::PickSystemColor`).
    pub(crate) fn pick_system_color(&self, key: &str, initial: &str, cx: &mut App) {
        (self.host)(
            SettingsModalCommand::PickSystemColor {
                key: key.to_string(),
                initial: initial.to_string(),
            },
            cx,
        );
    }

    /// A notice over the window. A page gives whole sentences in English; what it puts together from
    /// pieces it translates itself. Never a name of the user's alone, which could be one of Ghostex's
    /// own words.
    pub(crate) fn toast(&self, level: &str, title: &str, description: &str, cx: &mut App) {
        (self.host)(
            SettingsModalCommand::Toast {
                level: level.to_string(),
                title: ghostex_i18n::tr(title).to_string(),
                description: ghostex_i18n::tr(description).to_string(),
                undo: None,
            },
            cx,
        );
    }

    /// Says what was done, with an Undo button. The notice outlasts a Settings window that closes,
    /// so `undo` must work without its page. A newer one takes its place.
    pub(crate) fn toast_with_undo(
        &self,
        title: &str,
        description: &str,
        undo: impl Fn(&mut App) + 'static,
        cx: &mut App,
    ) {
        (self.host)(
            SettingsModalCommand::Toast {
                level: "success".to_string(),
                title: title.to_string(),
                description: description.to_string(),
                undo: Some(std::rc::Rc::new(undo)),
            },
            cx,
        );
    }

    /// Closes Settings and opens the compact floating Theme Editor window (Q4386).
    pub(crate) fn open_theme_editor(&mut self, cx: &mut Context<Self>) {
        (self.host)(SettingsModalCommand::OpenThemeEditor, cx);
    }

    /// Closes the floating Theme Editor and opens Settings > Themes (Q4386).
    pub(crate) fn open_theme_settings(&mut self, cx: &mut Context<Self>) {
        (self.host)(SettingsModalCommand::OpenThemeSettings, cx);
    }

    pub(crate) fn switch_to_gx_max(&self, cx: &mut App) {
        (self.host)(SettingsModalCommand::SwitchToGxMax, cx);
    }

    // ---- what the app pushes -----------------------------------------------------------------

    /// Updates the cached macOS Read Aloud voice choices when warmed asynchronously after open.
    pub(crate) fn set_read_aloud_voices(
        &mut self,
        voices: Vec<(String, String)>,
        cx: &mut Context<Self>,
    ) {
        if self.request.read_aloud_voices == voices {
            return;
        }
        self.request.read_aloud_voices = voices;
        self.notify_content(cx);
    }

    /// A new `sidebarState` hydrate (after a save anywhere): the settings the modal shows follow
    /// it, keeping a debounced edit that has not been posted yet.
    pub(crate) fn receive_sidebar_state(&mut self, message: Value, cx: &mut Context<Self>) {
        let mut settings_changed = false;
        if let Some(settings) = message
            .get("hud")
            .and_then(|hud| hud.get("settings"))
            .and_then(Value::as_object)
        {
            let mut merged = settings.clone();
            if let Some(pending) = &self.pending_patch {
                for (key, value) in pending {
                    merged.insert(key.clone(), value.clone());
                }
            }
            if self.settings.settings.as_ref() != &merged {
                self.settings = SettingsValues::from_map(merged);
                self.setup_view_cache.borrow_mut().take();
                settings_changed = true;
            }
        }
        if !settings_changed && self.sidebar_state == message {
            return;
        }
        self.sidebar_state = message;
        if settings_changed {
            self.refresh_search();
        }
        self.notify_content(cx);
    }

    /// The palette of a new appearance or theme (after a save anywhere, or the system appearance
    /// flipping under the System theme): the open window repaints in it.
    pub(crate) fn receive_palette(&mut self, palette: SettingsPalette, cx: &mut Context<Self>) {
        self.palette = palette;
        self.notify_content(cx);
    }

    /// A transient `sidebarState` payload or a modal message for this modal.
    pub(crate) fn receive_host_payload(&mut self, payload: Value, cx: &mut Context<Self>) {
        let Some(kind) = payload
            .get("type")
            .and_then(Value::as_str)
            .map(str::to_string)
        else {
            return;
        };
        if kind == "settingsSyncChanged" {
            // Deferred: `refresh_followed_settings` reads this store, which is mid-update here
            // (GitHub #1405, "cannot read SettingsStore while it is already being updated").
            let store = cx.entity();
            cx.defer(move |cx| super::fields::primary_line::refresh_followed_settings(&store, cx));
        }
        if kind == super::page_listing::PAGES_IN_USE_PAYLOAD
            && self.optional_page_left.is_some_and(|(_, asked)| asked)
        {
            self.optional_page_left = None;
        }
        self.apply_host_answer(&kind, &payload, cx);
        if kind == CLAUDE_ROWS_PAYLOAD {
            for field in CLAUDE_ROWS_FIELDS {
                let rows = usize::from(payload[field].as_bool() != Some(false));
                self.remember_rows(&claude_rows_list(field), rows, cx);
            }
        }
        self.host_payloads.insert(kind.clone(), payload);
        if kind == COLLAB_COMPONENT_PAYLOAD {
            self.follow_collab(cx);
        }
        // An uninstall or install of the built-in browser hides or shows its rows at once.
        if kind == "pluginSettingsStatus"
            || kind == "extensionComponents"
            || kind == CLAUDE_ROWS_PAYLOAD
        {
            self.refresh_search();
        }
        cx.emit(SettingsStoreEvent::HostPayload(kind));
        self.notify_content(cx);
    }

    /// The answers the React modal applied at the modal level (use-app-icon-settings.ts (deleted 2026-10-01)), whatever
    /// page is open: a picked terminal background image or glass picture or video lands in the
    /// draft like a typed path (a refused video's error stays in its payload for the Theme page),
    /// and an `appIconState` confirms the icon a `setAppIcon` (Reset all settings) asked for.
    fn apply_host_answer(&mut self, kind: &str, payload: &Value, cx: &mut Context<Self>) {
        let light = payload.get("appearance").and_then(Value::as_str) == Some("light");
        let path = payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(str::to_string);
        let has_error = payload
            .get("error")
            .and_then(Value::as_str)
            .is_some_and(|error| !error.is_empty());
        let key = match kind {
            "terminalBackgroundImageFilePicked" => "terminalBackgroundImage",
            "windowGlassImageFilePicked" if light => "windowGlassImageLight",
            "windowGlassImageFilePicked" => "windowGlassImageDark",
            "windowGlassVideoFilePicked" if has_error => return,
            "windowGlassVideoFilePicked" if light => "windowGlassVideoLight",
            "windowGlassVideoFilePicked" => "windowGlassVideoDark",
            // Your image… in Themes > Artwork: gxserver keeps a copy and shows it as one theme
            // change (`setYourImage` in server/src/theme/endpoint.rs).
            "windowArtImageFilePicked" => {
                if let Some(path) = path {
                    let store = cx.entity();
                    cx.defer(move |cx| {
                        let notice = store.clone();
                        store_gxserver_rpc(
                            &store,
                            "/api/theme",
                            json!({ "op": "setYourImage", "path": path, "light": light }),
                            std::time::Duration::from_secs(30),
                            move |result, cx| {
                                if let Err(reason) = result {
                                    notice.update(cx, |store, cx| {
                                        store.toast("warning", "Picture not used", &reason, cx)
                                    });
                                }
                            },
                            cx,
                        );
                    });
                }
                return;
            }
            "appIconState" => {
                if payload.get("ok").and_then(Value::as_bool) == Some(true)
                    && let Some(source) = payload.get("selectedId").and_then(Value::as_str)
                    && self.string("appIconSourceId") != source
                {
                    self.update_setting("appIconSourceId", Value::String(source.to_string()), cx);
                }
                return;
            }
            _ => return,
        };
        if let Some(path) = path {
            self.update_setting(key, Value::String(path), cx);
        }
    }

    pub(crate) fn host_payload(&self, kind: &str) -> Option<&Value> {
        self.host_payloads.get(kind)
    }

    /// The remote machine Agents and Integrations show; `None` is this computer.
    pub(crate) fn picked_machine(&self) -> Option<&str> {
        self.picked_machine.as_deref()
    }

    pub(crate) fn connectors_sign_ins(&self) -> bool {
        self.connectors_sign_ins
    }

    pub(crate) fn set_connectors_sign_ins(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.connectors_sign_ins != shown {
            self.connectors_sign_ins = shown;
            cx.notify();
        }
    }

    pub(crate) fn set_picked_machine(
        &mut self,
        machine_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.picked_machine != machine_id {
            self.picked_machine = machine_id;
            self.notify_content(cx);
        }
    }

    pub(crate) fn sidebar_state(&self) -> &Value {
        &self.sidebar_state
    }

    /// `hud` of the hydrate (agents, projects, commands, ...).
    pub(crate) fn hud(&self) -> Option<&Value> {
        self.sidebar_state.get("hud")
    }

    pub(crate) fn request(&self) -> &SettingsOpenRequest {
        &self.request
    }

    /// Clears a one-shot deep-link field once a page has acted on it.
    pub(crate) fn request_mut(&mut self) -> &mut SettingsOpenRequest {
        &mut self.request
    }

    pub(crate) fn palette(&self) -> SettingsPalette {
        self.palette
    }

    // ---- search -----------------------------------------------------------------------------

    pub(crate) fn search_query(&self) -> &str {
        &self.search_query
    }

    /// `isSettingsSearching`.
    pub(crate) fn is_searching(&self) -> bool {
        !js_trim(&self.search_query).is_empty()
    }

    pub(crate) fn set_search_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.search_query == query {
            return;
        }
        let step = super::search::SearchStep::between(&self.search_query, &query);
        self.search_query = query;
        self.refresh_search();
        self.open_page_of_named_row(step, cx);
        self.notify_content(cx);
    }

    /// CDXC:Settings 2026-12-20 WHY: typing only filters the page that is open, so "default agent"
    /// stayed on Chat, whose "Default view for compatible agents" holds the same words, and the row
    /// with that very name went unseen on Agents ("when i search i can't find the option"). A query
    /// that is a row's whole name opens that row's page; every other query stays where it is.
    ///
    /// CDXC:Settings 2026-12-29 WHY: names are typed letter by letter, so "worktree command" passed
    /// the Extensions row "Work" and stayed on Extensions, which has nothing by those words, even
    /// when typed on Projects, which has. A page opened by a name the words only pass is left again
    /// for the one before, once that one matches or the opened one no longer does. Turning around at
    /// the name (typed, then deleted) is no passing: the page found stays open.
    fn open_page_of_named_row(&mut self, step: super::search::SearchStep, cx: &mut Context<Self>) {
        let shown = |tab: SettingsTabId, section: &str, key: &str| {
            self.resolve_tab(tab) == tab
                && (tab != SettingsTabId::Collab || self.collab_installed())
                && self.page_turned_off(tab).is_none()
                && if settings_catalog().extra_tab(tab.id()).is_some() {
                    self.tab_searches
                        .get(tab.id())
                        .and_then(|search| search.sections.get(section))
                        .is_some_and(|result| result.visible_keys.contains(key))
                } else {
                    self.general_search
                        .section(section)
                        .visible_keys
                        .contains(key)
                }
        };
        let pages = super::search::pages_with_row_named(&self.search_query, shown);
        let opened = self.opened_by_search.take().filter(|opened| {
            opened.page == self.active_tab
                && opened.step == step
                && step != super::search::SearchStep::Replaced
        });
        if pages.is_empty() {
            let Some(opened) = opened else {
                return;
            };
            let matching = super::rail::rail_pages(self);
            let matches = |tab: SettingsTabId| matching.iter().any(|page| page.tab == tab);
            if matches(opened.from) || !matches(opened.page) {
                self.leave_page_opened_by_search(opened, cx);
            } else {
                self.opened_by_search = Some(opened);
            }
            return;
        }
        // Devices is the app's own page and hears the words another way (`forward_devices_search`).
        if let Some(page) = pages.first().copied()
            && !pages.contains(&self.active_tab)
            && !page.is_devices_page()
        {
            let from = opened.map_or(self.active_tab, |opened| opened.from);
            self.set_active_tab_from_group(page, true, cx);
            self.opened_by_search = (!from.is_devices_page())
                .then_some(super::search::OpenedBySearch { from, page, step });
        } else {
            self.opened_by_search = opened;
        }
    }

    /// Shows the page before again and takes the opened one out of the Back and Forward history.
    fn leave_page_opened_by_search(
        &mut self,
        opened: super::search::OpenedBySearch,
        cx: &mut Context<Self>,
    ) {
        if let Some(before) = self.page_history_index.checked_sub(1)
            && self.page_history.get(before) == Some(&opened.from)
            && self.page_history.get(self.page_history_index) == Some(&opened.page)
        {
            self.page_history.truncate(self.page_history_index);
            self.page_history_index = before;
        }
        self.set_active_tab_from_group(opened.from, true, cx);
    }

    fn refresh_search(&mut self) {
        let mut hidden_keys =
            ghostex_settings_catalog::built_in_extensions::hidden_setting_keys_with(|key| {
                Some(self.bool(key))
            });
        hidden_keys.extend(ghostex_settings_catalog::availability::hidden_row_keys(
            ghostex_settings_catalog::Platform::current(),
            |key| Some(self.string(key)),
        ));
        // CDXC:CefRuntime 2026-12-08: the rows that only matter with the built-in browser, while it
        // is uninstalled (tabs/general/web_runtime.rs `BUILT_IN_BROWSER_SETTING_KEYS`).
        if super::tabs::general::web_runtime::built_in_browser_removed() {
            hidden_keys.extend(super::tabs::general::web_runtime::BUILT_IN_BROWSER_SETTING_KEYS);
        }
        hidden_keys.extend(self.hidden_keep_awake_keys());
        hidden_keys.extend(self.hidden_claude_rows());
        // The mesh card is drawn by the desktop app only (device_checks.rs).
        if cfg!(ghostex_web) {
            hidden_keys.extend(["computerMesh", "computerMeshAgentAccess"]);
        }
        let tab_hidden_keys = hidden_keys.clone();
        let debugging_mode = self.bool("debuggingMode");
        let collab_installed = self.collab_installed();
        let general_changed = self.general_search.query != self.search_query
            || self.general_search.hidden_keys != hidden_keys
            || self.general_search.sections.is_empty();
        if general_changed {
            self.general_search = GeneralSearch::new(&self.search_query, hidden_keys);
        }
        if general_changed
            || self.tab_searches.is_empty()
            || self.search_cache_debugging_mode != debugging_mode
            || self.search_cache_collab_installed != collab_installed
        {
            self.search_cache_debugging_mode = debugging_mode;
            self.search_cache_collab_installed = collab_installed;
            self.tab_searches = settings_catalog()
                .extra_tabs
                .iter()
                .map(|tab| {
                    (
                        tab.id.clone(),
                        extra_tab_search(
                            &self.search_query,
                            &tab.id,
                            debugging_mode,
                            &tab_hidden_keys,
                        ),
                    )
                })
                .collect();
            self.hotkey_searches =
                super::rail::hotkey_section_searches(&self.search_query, &|id| {
                    !self.general_search.hidden_keys.contains(&id)
                        && ghostex_settings_catalog::built_in_extensions::hotkey_shown_with(
                            id,
                            |key| Some(self.bool(key)),
                        )
                });
        }
        // CDXC:Settings 2026-12-15 WHY: not cached with the searches above. Turn on in a search
        // (Default Apps) flips a built-in extension that changes no hidden row key, so a cached
        // list kept its "is off" row until the query changed (Q1592: it goes away at once).
        self.hidden_search_hits = super::search_hits::hidden_search_hits(self);
        let nothing_else = self.hidden_search_hits.is_empty()
            && !self.tab_searches.values().any(TabSearch::has_matches)
            && !self
                .general_search
                .sections
                .values()
                .any(SectionSearch::has_visible)
            && !self
                .hotkey_searches
                .iter()
                .any(|(_, _, search)| search.has_visible());
        self.hidden_terminal_row = super::search_hits::hidden_terminal_row(self, nothing_else);
    }

    /// Cached `hotkey_section_searches` for the current query and built-in extension flags, so
    /// `rail_pages` never clones the hotkey catalog or rescans on every hover/scroll frame.
    pub(crate) fn cached_hotkey_searches(&self) -> &[(String, String, SectionSearch)] {
        &self.hotkey_searches
    }

    pub(crate) fn cached_hidden_terminal_row(&self) -> Option<&str> {
        self.hidden_terminal_row.as_deref()
    }

    /// Cached hidden-extension search hits for the current query and flags.
    pub(crate) fn cached_hidden_search_hits(&self) -> &[super::search_hits::HiddenSearchHit] {
        &self.hidden_search_hits
    }

    /// The search and visibility of the pages General split into (and Theme).
    pub(crate) fn general_search(&self) -> &GeneralSearch {
        &self.general_search
    }

    /// `extraSettingsTabSearches[tab]` for Integrations, Extensions, OS Integration, Remote,
    /// Projects, Agents, Accounts, Actions, Open In, Debugging and About.
    pub(crate) fn tab_search(&self, tab: SettingsTabId) -> TabSearch {
        self.tab_searches.get(tab.id()).cloned().unwrap_or_default()
    }

    /// `result.isSearching ? mainSettingVisible(result, key) : true` for the Theme page.
    pub(crate) fn theme_row_visible(&self, section: &str, key: &str) -> bool {
        let result: SectionSearch = self.general_search.section(section);
        !result.is_searching || self.general_search.setting_visible(section, key)
    }

    // ---- pages, scrolling, navigation memory -------------------------------------------------

    pub(crate) fn active_tab(&self) -> SettingsTabId {
        self.active_tab
    }

    /// `showOSIntegrationSettingsTab`.
    pub(crate) fn os_integration_visible(&self) -> bool {
        self.built_in_extension_on(ghostex_settings_catalog::built_in_extensions::OS_INTEGRATION)
    }

    /// Whether built-in extension `id` is on here (its switch, this platform).
    pub(crate) fn built_in_extension_on(&self, id: &str) -> bool {
        ghostex_settings_catalog::built_in_extensions::enabled_with(id, |key| Some(self.bool(key)))
    }

    /// The Power rows that change nothing while one of its two switches is on
    /// (os_integration/keep_awake_always.rs).
    fn hidden_keep_awake_keys(&self) -> Vec<&'static str> {
        let mut keys = Vec::new();
        if self.bool("keepAwakeAlways") && !self.bool("keepAwakePreventLidSleep") {
            keys.push("keepAwakeWhileWorkingSessions");
        }
        if self.bool("keepAwakeScreenUnlocked") {
            keys.push("keepAwakeAllowDisplaySleep");
        }
        keys
    }

    /// The Claude rows this computer has no use for (CDXC:Settings 2026-12-24 DECISION in
    /// server/src/agents/claude_rows_shown.rs): Use a 1-hour prompt cache on a subscription, and
    /// Read live status while nothing runs Claude Terminal-based, and Use agent hooks while
    /// nothing runs Claude, Codex or OpenCode Terminal-based. gxserver's answer decides
    /// ([`refresh_claude_rows`]); one that predates it hides neither. Until it is there the rows are
    /// those of the last time, at first none, as most people have. A changed row stays.
    fn hidden_claude_rows(&self) -> Vec<&'static str> {
        let answer = self.host_payload(CLAUDE_ROWS_PAYLOAD);
        let no = |field: &str| match answer {
            Some(answer) => answer.get(field).and_then(Value::as_bool) == Some(false),
            None => self.skeleton_rows(&claude_rows_list(field), 0) == 0,
        };
        let (modes, acp_modes) = (self.value("agentSessionMode"), self.value("agentAcpMode"));
        let native = |agent: &str| {
            super::tabs::agents::model::session_mode_native(&modes, &acp_modes, agent)
        };
        let mut keys = Vec::new();
        if no("paysByToken") && !self.is_modified("claudeOneHourPromptCache") {
            keys.push("claudeOneHourPromptCache");
        }
        if native("claude") && no("terminalChatOpen") && !self.is_modified("readAgentLiveStatus") {
            keys.push("readAgentLiveStatus");
        }
        if ["claude", "codex", "opencode"].into_iter().all(native)
            && no("hookFreeTerminalChatOpen")
            && !self.is_modified("useAgentHooks")
        {
            keys.push("useAgentHooks");
        }
        keys
    }

    /// CDXC:Connectors 2026-10-16 DECISION:
    /// User: Connectors is experimental, so "hide all these under 'experimental' until i test it well and tell you": the Connectors page shows only while its switch is on, the same switch gxserver's Connectors routes follow (server/src/connectors/gate.rs). Since 2026-11-09 that is its own switch in Settings > Extensions > Experimental, off by default, not Enable Experimental Features (gone).
    pub(crate) fn connectors_visible(&self) -> bool {
        self.built_in_extension_on(ghostex_settings_catalog::built_in_extensions::CONNECTORS)
    }

    /// A page a whole-feature built-in extension owns (Actions, Open In) leaves the rail and the
    /// search while that extension is off (`built_in_extensions::page_shown_with`).
    pub(crate) fn built_in_extension_allows_page(&self, tab: SettingsTabId) -> bool {
        // Setting up a cloud box in Gx Air turns its extension on.
        if self.request.air && tab == SettingsTabId::CloudBoxes {
            return true;
        }
        ghostex_settings_catalog::built_in_extensions::page_shown_with(tab.id(), |key| {
            Some(self.bool(key))
        })
    }

    /// Collab's component as gxserver last reported it (`/api/extensionComponents`,
    /// [`refresh_collab_component`]).
    pub(crate) fn collab_component(&self) -> Value {
        self.host_payload(COLLAB_COMPONENT_PAYLOAD)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// CDXC:Collab 2026-11-08 DECISION:
    /// User (#495, Q1732): Collab is an extension; Settings > Shared Chats shows only once it is installed on this computer (Settings > Extensions installs it).
    pub(crate) fn collab_installed(&self) -> bool {
        self.collab_component()["installed"] == true
    }

    /// Whether anybody has said yet if Collab is installed.
    pub(crate) fn collab_known(&self) -> bool {
        self.host_payload(COLLAB_COMPONENT_PAYLOAD).is_some()
    }

    /// Collab was installed or removed since the app last heard of it, or it never had: whoever
    /// asked for Shared Chats is led there, or to Extensions, by this window's first own answer.
    /// Not by a later one, or installing Collab on Extensions would leave that page.
    fn follow_collab(&mut self, cx: &mut Context<Self>) {
        self.collab_read = true;
        // The rail has Shared Chats from its first frame at the next start (page_listing.rs).
        let list = super::page_listing::rail_list(SettingsTabId::Collab);
        self.remember_rows(&list, usize::from(self.collab_installed()), cx);
        if !std::mem::take(&mut self.collab_asked) {
            return;
        }
        let tab = self.resolve_tab(SettingsTabId::Collab);
        if tab != self.active_tab {
            if let Some(open) = self.page_history.get_mut(self.page_history_index) {
                *open = tab;
            }
            self.show_tab(tab, false, cx);
        }
    }

    /// Where asking for page `tab` leads: itself, whether or not the rail lists it (one whose
    /// extension is off offers to turn it on, off_page.rs), but Extensions for Shared Chats when
    /// Collab isn't installed, and Chat for a page this kind of computer doesn't have.
    pub(crate) fn resolve_tab(&self, tab: SettingsTabId) -> SettingsTabId {
        if tab == SettingsTabId::Collab && self.collab_known() && !self.collab_installed() {
            return SettingsTabId::Extensions;
        }
        if !self.built_in_extension_allows_page(tab) && self.page_turned_off(tab).is_none() {
            SettingsTabId::Chat
        } else {
            tab
        }
    }

    pub(crate) fn optional_page_left(&self) -> Option<SettingsTabId> {
        self.optional_page_left.map(|(tab, _)| tab)
    }

    /// An optional page was left and nobody asked gxserver about it since; the caller does.
    pub(crate) fn take_optional_page_read(&mut self) -> bool {
        match &mut self.optional_page_left {
            Some((_, asked)) if !*asked => {
                *asked = true;
                true
            }
            _ => false,
        }
    }

    /// `getInitialSettingsModalTab`: an explicit page wins; a plain Settings open returns to the
    /// page remembered this app run, else the one saved in `settingsModalNavigation`. Where it
    /// leads is `resolve_tab`'s; a Devices page is found before (`SettingsOpenRequest::devices_page`).
    ///
    /// CDXC:Settings 2026-10-05 WHY:
    /// An open that names General (`initialTab: "settings"`, as `ghostex settings open <key>` sends for every General setting) or carries a General deep link (`initialSection`, the Sidebar Tags `createTag` action) used to read as a plain open and returned to the remembered page, so the prefilled search ran on Agents or Accounts and said "No settings on this page match your search" for rows that exist under General. Only an open that names no page returns to the remembered one.
    ///
    /// CDXC:Settings 2026-10-29 WHY (in model.rs): General is several pages now, so a General
    /// section deep link (`initialSection: "power"`, `"sidebarTags"` with `createTag`) opens the
    /// page that renders that section, whichever General page (or `settings`) the message named.
    /// A Terminal section wins over any page named: Terminal colours was on Themes and Terminal
    /// text on General (then Text & Fonts) until 2026-12-27, and links that name them still work.
    fn initial_tab(&self) -> SettingsTabId {
        let section_page = self
            .request
            .initial_section
            .as_deref()
            .and_then(super::search::general_page_of_section)
            .or_else(|| {
                self.request
                    .initial_sidebar_tags_action
                    .as_ref()
                    .map(|_| SettingsTabId::Sidebar)
            });
        if let Some(requested) = self.request.initial_tab {
            return match section_page {
                Some(page) if requested.is_general_page() || page == SettingsTabId::Terminal => {
                    page
                }
                _ => requested,
            };
        }
        if let Some(page) = section_page {
            return page;
        }
        let requested = self.request.requested_tab();
        let remembered = REMEMBERED_TAB.with(Cell::get).or_else(|| {
            self.value("settingsModalNavigation")
                .get("activeTab")
                .and_then(Value::as_str)
                .and_then(SettingsTabId::from_id)
        });
        // The page open last whose extension was turned off since is not asked for by anybody.
        let remembered = remembered.filter(|tab| self.page_turned_off(*tab).is_none());
        remembered.unwrap_or(requested)
    }

    /// The page last open in icon-rail group `tier` during this Settings window visit, if any.
    pub(crate) fn group_last_tab(&self, tier: RailTier) -> Option<SettingsTabId> {
        self.group_last_tab.get(&tier).copied()
    }

    /// `setActiveTab(nextTab)`: remembers where the page was scrolled, switches, and saves the
    /// navigation right away.
    pub(crate) fn set_active_tab(&mut self, tab: SettingsTabId, cx: &mut Context<Self>) {
        self.set_active_tab_inner(tab, false, cx);
    }

    /// Switches to `tab` from an icon-rail group click. When `start_at_top` is true (a group
    /// never opened yet in this Settings window), the page starts at scroll top 0.0 instead of
    /// restoring a scroll offset from an earlier Settings open.
    pub(crate) fn set_active_tab_from_group(
        &mut self,
        tab: SettingsTabId,
        start_at_top: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_active_tab_inner(tab, start_at_top, cx);
    }

    /// Asks the app, which draws the Devices pages, for page `tab`, with the search
    /// words it is narrowed to.
    fn forward_devices_page(&mut self, tab: SettingsTabId, cx: &mut Context<Self>) {
        let Some(section) = tab.devices_section() else {
            return;
        };
        if self.request.preview_state.is_some() {
            return;
        }
        self.persist_navigation(cx);
        self.post_message(
            serde_json::json!({
                "type":"openRemoteGraph", "initialTab":"remote",
                "initialRemoteSection":section,
                "initialSearchQuery":self.search_query,
            }),
            cx,
        );
    }

    /// Whether the app draws this store's Devices pages (every Settings window but a preview's).
    fn app_draws_devices(&self) -> bool {
        self.request.preview_state.is_none() && !self.request.drawn_by_app
    }

    /// The Devices page a search opens by itself: the only one it matches, or the open one while
    /// nothing is searched or nothing matches; `None` when it matches several.
    fn devices_landing(&self) -> Option<SettingsTabId> {
        let open = if self.active_tab.is_devices_page() {
            self.active_tab
        } else {
            SettingsTabId::Remote
        };
        match super::tabs::remote::search_pages(self).as_deref() {
            None | Some([]) => Some(open),
            Some([only]) => Some(*only),
            Some(_) => None,
        }
    }

    /// Whether Devices shows a search's results from several of its pages, so none is selected.
    pub(crate) fn devices_results(&self) -> bool {
        self.devices_results && self.is_searching()
    }

    /// The app shows Devices on `page`, or on what the search words match when it names none.
    pub(crate) fn show_devices_quietly(
        &mut self,
        page: Option<SettingsTabId>,
        cx: &mut Context<Self>,
    ) {
        let page = page.or_else(|| self.devices_landing());
        let tab = page.unwrap_or(if self.active_tab.is_devices_page() {
            self.active_tab
        } else {
            SettingsTabId::Remote
        });
        self.quiet_switch = true;
        self.set_active_tab_inner(tab, false, cx);
        self.quiet_switch = false;
        self.devices_results = page.is_none();
    }

    /// Hands the search words to the Devices pages as they change; without words, the open page is
    /// shown whole again. Unlike `forward_devices_page` it saves no navigation: a save per
    /// keystroke came back after newer keystrokes and overwrote them.
    pub(crate) fn forward_devices_search(&mut self, cx: &mut Context<Self>) {
        if self.request.preview_state.is_some() {
            return;
        }
        self.post_message(
            serde_json::json!({
                "type":"openRemoteGraph", "initialTab":"remote",
                "initialRemoteSection":(!self.is_searching())
                    .then(|| self.active_tab.devices_section())
                    .flatten(),
                "initialSearchQuery":self.search_query,
            }),
            cx,
        );
    }

    fn set_active_tab_inner(
        &mut self,
        tab: SettingsTabId,
        start_at_top: bool,
        cx: &mut Context<Self>,
    ) {
        // The Devices pages belong to the app, which draws the one asked for.
        if !self.quiet_switch {
            self.forward_devices_page(tab, cx);
        }
        self.devices_results = false;
        let asked = tab;
        let tab = self.resolve_tab(asked);
        if self.page_history.get(self.page_history_index) != Some(&tab) {
            self.page_history.truncate(self.page_history_index + 1);
            self.page_history.push(tab);
            let overflow = self.page_history.len().saturating_sub(100);
            self.page_history.drain(..overflow);
            self.page_history_index = self.page_history.len() - 1;
        }
        self.show_tab(tab, start_at_top, cx);
        self.collab_asked = asked == SettingsTabId::Collab && !self.collab_read;
    }

    /// CDXC:Settings 2026-09-28 DECISION:
    /// User: keep the current close behavior and use the mouse Back/Forward buttons to navigate between Settings pages.
    /// Pages hidden since they were visited (OS Integration, Connectors, a switched-off extension's page) are skipped, and the search clears.
    pub(crate) fn navigate_page_history(&mut self, back: bool, cx: &mut Context<Self>) {
        let mut index = self.page_history_index;
        loop {
            index = match (back, index) {
                (true, 0) => return,
                (true, index) => index - 1,
                (false, index) if index + 1 >= self.page_history.len() => return,
                (false, index) => index + 1,
            };
            let tab = self.page_history[index];
            let hidden = !self.built_in_extension_allows_page(tab);
            if tab != self.active_tab && !hidden {
                self.page_history_index = index;
                self.set_search_query(String::new(), cx);
                self.devices_results = false;
                self.show_tab(tab, false, cx);
                self.forward_devices_page(tab, cx);
                return;
            }
        }
    }

    fn show_tab(&mut self, tab: SettingsTabId, start_at_top: bool, cx: &mut Context<Self>) {
        let prev = self.active_tab;
        self.collab_asked = false;
        self.remember_active_scroll();
        if prev != tab {
            if super::page_listing::asks_gxserver(prev) {
                self.optional_page_left = Some((prev, false));
            }
            // The other setup's preview lasts while the page that shows it (Themes, or Terminal's
            // Colors) stays open.
            self.end_setup_preview(cx);
            // Re-arm scroll restoration for both the page being unmounted and the incoming page:
            // GPUI drops an unmounted scroll element's live offset, so returning to a page within
            // the same Settings window must run `take_scroll_restore` again.
            self.restored_scroll.remove(&prev);
            self.restored_scroll.remove(&tab);
            for reset_tab in [prev, tab] {
                if let Some(tracker) = self.trackers.get(&reset_tab) {
                    let mut tracker = tracker.borrow_mut();
                    tracker.restoring = None;
                    tracker.smooth = None;
                    tracker.last_offset = None;
                }
            }
        }
        if start_at_top {
            self.window_scroll_tops.insert(tab, 0.0);
            if let Some(handle) = self.scroll_handles.get(&tab) {
                handle.set_offset(gpui::point(px(0.0), px(0.0)));
            }
        }
        self.group_last_tab.insert(tab.tier(), tab);
        if !self.request.leaves_no_memory() {
            REMEMBERED_TAB.with(|remembered| remembered.set(Some(tab)));
        }
        if self.active_tab != tab {
            // Its list of changes would be an old one by the time the page comes back.
            self.follow_question = None;
        }
        self.active_tab = tab;
        self.schedule_navigation_persist(cx);
        self.notify_content(cx);
    }

    fn schedule_navigation_persist(&mut self, cx: &mut Context<Self>) {
        self.navigation_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(NAVIGATION_SCROLL_DEBOUNCE)
                .await;
            let _ = this.update(cx, |this, cx| this.persist_navigation(cx));
        }));
    }

    /// The page's scroll container handle.
    pub(crate) fn scroll_handle(&mut self, tab: SettingsTabId) -> ScrollHandle {
        self.scroll_handles.entry(tab).or_default().clone()
    }

    /// The page's scroll anchors.
    pub(crate) fn tracker(&mut self, tab: SettingsTabId) -> Rc<RefCell<SectionTracker>> {
        self.trackers.entry(tab).or_default().clone()
    }

    /// The General or Hotkeys section mostly in view (`activeMainSettingsSectionId`).
    pub(crate) fn active_section(&self, tab: SettingsTabId) -> Option<String> {
        self.trackers
            .get(&tab)
            .and_then(|tracker| tracker.borrow().active.clone())
    }

    /// Selects a page's section from the rail or a deep link: remembers it as active and scrolls
    /// it to the top of the page (under its 16px scroll margin) once it is laid out.
    pub(crate) fn scroll_to_section(
        &mut self,
        tab: SettingsTabId,
        section: &str,
        cx: &mut Context<Self>,
    ) {
        // Devices' sections are its pages.
        if tab.is_devices_page() && self.app_draws_devices() {
            self.set_active_tab(SettingsTabId::devices_page_of(section).unwrap_or(tab), cx);
            return;
        }
        // Hotkeys shows one category at a time, from the page's top; a search shows every match.
        if tab == SettingsTabId::Hotkeys && !self.is_searching() && self.is_hotkey_category(section)
        {
            self.show_hotkey_category(section, cx);
            self.set_active_tab(tab, cx);
            return;
        }
        let tracker = self.tracker(tab);
        let anchor = if tab.is_general_page() {
            super::search::general_scroll_anchor(section)
        } else {
            section
        };
        {
            let mut tracker = tracker.borrow_mut();
            tracker.active = Some(section.to_string());
            tracker.pending_scroll = Some(anchor.to_string());
        }
        if self.active_tab != tab {
            self.set_active_tab(tab, cx);
        }
        cx.notify();
    }

    fn remember_active_scroll(&mut self) {
        let tab = self.active_tab;
        // A page still growing toward its remembered position keeps that position.
        if self
            .trackers
            .get(&tab)
            .is_some_and(|tracker| tracker.borrow().restoring.is_some())
        {
            return;
        }
        if let Some(handle) = self.scroll_handles.get(&tab) {
            let top = (-f32::from(handle.offset().y)).max(0.0);
            self.window_scroll_tops.insert(tab, top);
            remember_scroll_top(tab, top);
        }
    }

    /// Where page `tab` should open scrolled to: this run's memory, else the saved navigation.
    pub(crate) fn initial_scroll_top(&self, tab: SettingsTabId) -> f32 {
        remembered_scroll_top(tab).unwrap_or_else(|| {
            self.value("settingsModalNavigation")
                .get("scrollTopByTab")
                .and_then(|tops| tops.get(tab.id()))
                .and_then(Value::as_f64)
                .unwrap_or_default() as f32
        })
    }

    /// Restores page `tab`'s scroll position when it is mounted: prefers the scroll offset from
    /// this Settings window visit (`window_scroll_tops`), else falls back to `initial_scroll_top`.
    pub(crate) fn take_scroll_restore(&mut self, tab: SettingsTabId) -> Option<f32> {
        if self.restored_scroll.insert(tab, true).is_some() {
            return None;
        }
        // An explicit Agents section owns the scroll target for this open.
        if tab == SettingsTabId::Agents && self.request.initial_agents_section.is_some() {
            return None;
        }
        Some(
            self.window_scroll_tops
                .get(&tab)
                .copied()
                .unwrap_or_else(|| self.initial_scroll_top(tab)),
        )
    }

    /// A page scrolled: remember it and save the navigation once scrolling settles.
    pub(crate) fn page_scrolled(&mut self, tab: SettingsTabId, cx: &mut Context<Self>) {
        if tab != self.active_tab {
            return;
        }
        self.remember_active_scroll();
        self.navigation_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(NAVIGATION_SCROLL_DEBOUNCE)
                .await;
            let _ = this.update(cx, |this, cx| this.persist_navigation(cx));
        }));
    }

    /// Whether page `tab` shows its Power User Flags section (the settings catalog's
    /// power_user_flags.rs): it has a flag this platform shows.
    pub(crate) fn power_user_flags_shown(&self, tab: SettingsTabId) -> bool {
        ghostex_settings_catalog::power_user_flags::page_shown(
            tab.id(),
            ghostex_settings_catalog::Platform::current(),
            &|key| Some(self.string(key)),
        )
    }

    /// The category Settings > Hotkeys shows while nothing is searched: Most used, or a section of
    /// `HOTKEY_SETTINGS_SECTIONS` that has hotkeys now.
    pub(crate) fn hotkey_category(&self) -> &str {
        if self.is_hotkey_category(&self.hotkey_category) {
            &self.hotkey_category
        } else {
            super::rail::MOST_USED_HOTKEYS
        }
    }

    fn is_hotkey_category(&self, id: &str) -> bool {
        id == super::rail::MOST_USED_HOTKEYS
            || self
                .cached_hotkey_searches()
                .iter()
                .any(|(section, _, _)| section == id)
    }

    /// Opens Settings > Hotkeys on `category`, at its top.
    pub(crate) fn show_hotkey_category(&mut self, category: &str, cx: &mut Context<Self>) {
        self.hotkey_category = category.to_string();
        let tab = SettingsTabId::Hotkeys;
        self.scroll_handle(tab)
            .set_offset(gpui::point(gpui::px(0.0), gpui::px(0.0)));
        // Each category starts at its top, so the page's remembered position means nothing.
        self.take_scroll_restore(tab);
        self.tracker(tab).borrow_mut().restoring = None;
        self.notify_content(cx);
    }

    /// Whether page `tab`'s Advanced fold (a General page's, Autopilot's or Cloud Boxes') is open.
    pub(crate) fn advanced_fold_open(&self, tab: SettingsTabId) -> bool {
        self.advanced_folds.get(&tab).copied().unwrap_or(false)
    }

    /// Opens page `tab`'s Advanced fold without a re-render (a deep link found its section there
    /// while the page was already rendering).
    pub(crate) fn open_advanced_fold(&mut self, tab: SettingsTabId) {
        self.advanced_folds.insert(tab, true);
    }

    pub(crate) fn toggle_advanced_fold(&mut self, tab: SettingsTabId, cx: &mut Context<Self>) {
        let open = !self.advanced_fold_open(tab);
        self.advanced_folds.insert(tab, open);
        self.notify_content(cx);
    }

    /// Whether page `tab`'s Power User Flags fold is open.
    pub(crate) fn power_user_fold_open(&self, tab: SettingsTabId) -> bool {
        self.power_user_folds.get(&tab).copied().unwrap_or(false)
    }

    /// Opens page `tab`'s Power User Flags fold without a re-render (a deep link found its section
    /// there while the page was already rendering).
    pub(crate) fn open_power_user_fold(&mut self, tab: SettingsTabId) {
        self.power_user_folds.insert(tab, true);
    }

    pub(crate) fn toggle_power_user_fold(&mut self, tab: SettingsTabId, cx: &mut Context<Self>) {
        let open = !self.power_user_fold_open(tab);
        self.power_user_folds.insert(tab, open);
        self.notify_content(cx);
    }

    /// `getRememberedSettingsModalNavigationState(activeTab, stored)`.
    fn navigation_state(&self) -> Value {
        let stored = self.value("settingsModalNavigation");
        let mut tops = Map::new();
        for tab in SettingsTabId::RAIL_ORDER {
            let top = remembered_scroll_top(tab).or_else(|| {
                stored
                    .get("scrollTopByTab")
                    .and_then(|tops| tops.get(tab.id()))
                    .and_then(Value::as_f64)
                    .map(|top| top as f32)
            });
            if let Some(top) = top.filter(|top| top.is_finite() && *top > 0.0) {
                tops.insert(
                    tab.id().to_string(),
                    json!(top.clamp(0.0, MAX_SCROLL_TOP).round()),
                );
            }
        }
        let mut state = json!({
            "activeTab": self.active_tab.id(),
            "extensionsTab": self.extensions_tab,
            "scrollTopByTab": Value::Object(tops),
            "version": 1,
        });
        if !self.windows_link_notice_hidden.is_empty() {
            state["windowsLinkNoticeHiddenMachines"] = json!(self.windows_link_notice_hidden);
        }
        if !self.dismissed_row_cards.is_empty() {
            state["dismissedRowCards"] = json!(self.dismissed_row_cards);
        }
        if self.cloud_services_on.is_some() {
            state["cloudServices"] = json!({
                "on": self.cloud_services_on,
            });
        }
        if let Some(icon) = super::computer_title::icon_to_keep(&stored) {
            state["computerIcon"] = json!(icon);
        }
        let mut rows = stored["listRows"].as_object().cloned().unwrap_or_default();
        REMEMBERED_ROWS.with_borrow(|new| {
            rows.extend(new.iter().map(|(list, rows)| (list.clone(), json!(rows))));
        });
        if !rows.is_empty() {
            state["listRows"] = Value::Object(rows);
        }
        state
    }

    /// How many rows `list` had when it was drawn last (`listRows` in `settingsModalNavigation`), so
    /// its skeleton is as long on the first visit after a start (fields/steady.rs).
    pub(crate) fn known_rows(&self, list: &str) -> Option<usize> {
        let new = REMEMBERED_ROWS.with_borrow(|new| new.get(list).copied());
        new.or_else(|| {
            let rows = self.value("settingsModalNavigation")["listRows"][list].as_u64()?;
            usize::try_from(rows).ok()
        })
    }

    /// How many rows the skeleton of `list` gets: as many as the list had the last time, else
    /// `guess`. At most [`MAX_SKELETON_ROWS`]: more than fits is never seen.
    pub(crate) fn skeleton_rows(&self, list: &str, guess: usize) -> usize {
        let rows = self.known_rows(list).unwrap_or(guess);
        rows.min(MAX_SKELETON_ROWS)
    }

    #[cfg(test)]
    pub(crate) fn remembered_lists(&self) -> Vec<String> {
        REMEMBERED_ROWS.with_borrow(|new| new.keys().cloned().collect())
    }

    /// `list` has this many rows by this visit's own answer. Only the number is kept. `list` names
    /// the page and the list, such as `accounts/list`; one of a picked computer isn't kept.
    pub(crate) fn remember_rows(&mut self, list: &str, rows: usize, cx: &mut Context<Self>) {
        let rows = rows.min(MAX_SKELETON_ROWS);
        if self.known_rows(list) == Some(rows) {
            return;
        }
        REMEMBERED_ROWS.with_borrow_mut(|new| new.insert(list.to_string(), rows));
        self.schedule_navigation_persist(cx);
    }

    /// Keeps what the app was told about a page nobody opened yet, only where nothing is known: what
    /// a visit remembered is newer or knows more. Gives the `settingsModalNavigation` to save.
    pub(crate) fn keep_first_shape(&self, shape: FirstShape) -> Option<Value> {
        let saved = self.value("settingsModalNavigation");
        let mut memory = saved.as_object()?.clone();
        let mut lists = saved["listRows"].as_object().cloned().unwrap_or_default();
        let unknown = shape.rows.into_iter();
        let unknown = unknown.filter(|(list, _)| self.known_rows(list).is_none());
        let new: Vec<(String, usize)> = unknown
            .map(|(list, rows)| (list, rows.min(MAX_SKELETON_ROWS)))
            .collect();
        let services_on = shape
            .services_on
            .filter(|_| self.cloud_services_on.is_none());
        if new.is_empty() && services_on.is_none() {
            return None;
        }
        lists.extend(new.iter().map(|(list, rows)| (list.clone(), json!(rows))));
        memory.insert("listRows".to_string(), Value::Object(lists));
        if let Some(on) = services_on {
            memory.insert("cloudServices".to_string(), json!({ "on": on }));
        }
        REMEMBERED_ROWS.with_borrow_mut(|known| known.extend(new));
        Some(Value::Object(memory))
    }

    /// Saves the numbers of rows alone. The host adds them to the memory as it is saved by then:
    /// this store's copy can be old, since the open pages aren't told of a save that changes only
    /// the memory (modals/settings_save.rs).
    fn save_list_rows(&mut self, cx: &mut Context<Self>) {
        let memory = self.value("settingsModalNavigation");
        let rows: Map<String, Value> = REMEMBERED_ROWS.with_borrow(|known| {
            let saved = &memory["listRows"];
            let new = known
                .iter()
                .filter(|(list, rows)| saved[list.as_str()] != **rows);
            new.map(|(list, rows)| (list.clone(), json!(rows)))
                .collect()
        });
        if rows.is_empty() {
            return;
        }
        let memory = with_list_rows(&memory, &rows);
        self.settings.set("settingsModalNavigation", memory);
        self.setup_view_cache.borrow_mut().take();
        (self.host)(SettingsModalCommand::SaveListRows(rows), cx);
    }

    /// `persistSettingsModalNavigation`: posts the debounced edit and the page/scroll memory when
    /// either changed, as one patch.
    pub(crate) fn persist_navigation(&mut self, cx: &mut Context<Self>) {
        self.navigation_task = None;
        self.pending_patch_task = None;
        let pending = self.pending_patch.take();
        // The page the app draws for Devices saves its edits and how many rows it has, never where
        // Settings reopens.
        let next = if self.request.leaves_no_memory() {
            self.save_list_rows(cx);
            self.value("settingsModalNavigation")
        } else {
            self.navigation_state()
        };
        let navigation_changed = self.value("settingsModalNavigation") != next;
        if pending.is_none() && !navigation_changed {
            return;
        }
        let source = if pending.is_some() {
            "settings:control"
        } else {
            "settings:navigation"
        };
        let mut patch = pending.unwrap_or_default();
        if navigation_changed {
            self.settings.set("settingsModalNavigation", next.clone());
            self.setup_view_cache.borrow_mut().take();
            patch.insert("settingsModalNavigation".to_string(), next);
        }
        (self.host)(
            SettingsModalCommand::SavePatch {
                patch,
                source: source.to_string(),
            },
            cx,
        );
    }

    /// The Extensions page's open tab id (empty: the first tab).
    pub(crate) fn extensions_tab(&self) -> &str {
        &self.extensions_tab
    }

    /// Opens Extensions tab `id` and saves it for the next visit.
    pub(crate) fn set_extensions_tab(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.extensions_tab == id {
            return;
        }
        self.extensions_tab = id.to_string();
        self.persist_navigation(cx);
        self.notify_content(cx);
    }

    /// The cloud services the last visit found set up; `None` before the first one.
    pub(crate) fn cloud_services_on(&self) -> Option<&[String]> {
        self.cloud_services_on.as_deref()
    }

    pub(crate) fn set_cloud_services_on(&mut self, on: &[&str], cx: &mut Context<Self>) {
        self.cloud_services_on = Some(on.iter().map(|id| id.to_string()).collect());
        self.persist_navigation(cx);
    }

    /// The fold of the other services as the user left it since Settings opened; `None` until they
    /// touch it.
    pub(crate) fn cloud_services_open(&self) -> Option<bool> {
        self.cloud_services_open
    }

    pub(crate) fn set_cloud_services_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.cloud_services_open = Some(open);
        self.notify_content(cx);
    }

    /// Whether the Windows Developer Mode notice was hidden for machine `key`
    /// (tabs/windows_link_notice.rs `machine_key`).
    pub(crate) fn windows_link_notice_hidden(&self, key: &str) -> bool {
        self.windows_link_notice_hidden
            .iter()
            .any(|hidden| hidden == key)
    }

    /// Hides the Windows Developer Mode notice for machine `key` on both pages, and saves it.
    pub(crate) fn hide_windows_link_notice(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.windows_link_notice_hidden(key) {
            return;
        }
        self.windows_link_notice_hidden.push(key.to_string());
        self.persist_navigation(cx);
        self.notify_content(cx);
    }

    /// Whether the warning card `key` shows folded into its row's yellow i: dismissed, and not
    /// reopened from the i during this visit (fields/row_card.rs).
    pub(crate) fn row_card_folded(&self, key: &str) -> bool {
        self.dismissed_row_cards
            .iter()
            .any(|dismissed| dismissed == key)
            && !self
                .reopened_row_cards
                .iter()
                .any(|reopened| reopened == key)
    }

    /// Whether the card `key` was reopened from its yellow i during this visit.
    pub(crate) fn row_card_reopened(&self, key: &str) -> bool {
        self.reopened_row_cards
            .iter()
            .any(|reopened| reopened == key)
    }

    /// Folds the warning card `key` into its row's yellow i, and saves it.
    pub(crate) fn dismiss_row_card(&mut self, key: &str, cx: &mut Context<Self>) {
        self.reopened_row_cards.retain(|reopened| reopened != key);
        if !self
            .dismissed_row_cards
            .iter()
            .any(|dismissed| dismissed == key)
        {
            self.dismissed_row_cards.push(key.to_string());
            self.persist_navigation(cx);
        }
        self.notify_content(cx);
    }

    /// Shows the dismissed warning card `key` again until it is dismissed again (its yellow i).
    pub(crate) fn reopen_row_card(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self
            .reopened_row_cards
            .iter()
            .any(|reopened| reopened == key)
        {
            self.reopened_row_cards.push(key.to_string());
        }
        self.notify_content(cx);
    }

    /// Whether the card `key` shows its raw error (its Details button is open).
    pub(crate) fn row_card_details_open(&self, key: &str) -> bool {
        self.row_card_details_open.iter().any(|open| open == key)
    }

    /// The card `key`'s Details button: shows or hides its raw error.
    pub(crate) fn toggle_row_card_details(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.row_card_details_open(key) {
            self.row_card_details_open.retain(|open| open != key);
        } else {
            self.row_card_details_open.push(key.to_string());
        }
        self.notify_content(cx);
    }

    /// The dialogs and forms the last visit left open, for the pages to take back.
    pub(crate) fn open_forms_mut(&mut self) -> &mut OpenFormMemory {
        &mut self.open_forms
    }

    /// The app's handler of this modal's commands, which outlives the modal window.
    pub(crate) fn host(&self) -> SettingsModalHost {
        self.host.clone()
    }

    /// The window is gone, however it was closed: no page is seen any more.
    pub(crate) fn window_gone(&mut self) {
        self.closed = true;
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed
    }

    /// `closeSettingsModal`: saves the navigation and any pending edit, then tells the host.
    pub(crate) fn close(&mut self, cx: &mut Context<Self>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.end_setup_preview(cx);
        self.remember_active_scroll();
        self.persist_navigation(cx);
        (self.host)(SettingsModalCommand::Close, cx);
    }
}

/// The scroll top that puts `child` (its window bounds this frame) `SECTION_SCROLL_MARGIN` below
/// the top of the viewport (`scrollIntoView({ block: 'start' })` with the anchors' scroll margin).
pub(crate) fn scroll_top_for_child(handle: &ScrollHandle, child: Bounds<Pixels>) -> f32 {
    let viewport: Bounds<Pixels> = handle.bounds();
    let offset = handle.offset();
    let content_top = child.origin.y - viewport.origin.y - offset.y;
    let max = handle.max_offset().y;
    f32::from(
        (content_top - px(SECTION_SCROLL_MARGIN))
            .max(px(0.0))
            .min(max),
    )
}

/// `vscode.postMessage(message)` from a page holding the store's entity.
pub(crate) fn post_store_message(store: &Entity<SettingsStore>, message: Value, cx: &mut App) {
    let host = store.read(cx).host.clone();
    host(SettingsModalCommand::PostMessage(message), cx);
}

/// A POST to the local gxserver from a page (`RemoteSetupRpc`, `AgentCliConnection.request`);
/// `reply` runs on the main thread with the result or the error message.
pub(crate) fn store_gxserver_rpc(
    store: &Entity<SettingsStore>,
    path: &str,
    params: Value,
    timeout: Duration,
    reply: impl FnOnce(Result<Value, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let host = store.read(cx).host.clone();
    host(
        SettingsModalCommand::GxserverRpc {
            path: path.to_string(),
            params,
            timeout,
            reply: Box::new(reply),
        },
        cx,
    );
}

/// [`SettingsModalCommand::ApproveRequest`]: `reply` runs on the main thread once it is approved
/// or with why not.
pub(crate) fn store_approve_request(
    store: &Entity<SettingsStore>,
    id: String,
    reply: impl FnOnce(Result<Value, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let host = store.read(cx).host.clone();
    host(
        SettingsModalCommand::ApproveRequest {
            id,
            reply: Box::new(reply),
        },
        cx,
    );
}

/// [`store_gxserver_rpc`] on the machine the page shows: this computer's gxserver for `None`, else
/// that remote machine's (`SettingsModalCommand::RemoteGxserverRpc`).
pub(crate) fn store_machine_gxserver_rpc(
    store: &Entity<SettingsStore>,
    machine_id: Option<&str>,
    path: &str,
    params: Value,
    timeout: Duration,
    reply: impl FnOnce(Result<Value, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(machine_id) = machine_id else {
        store_gxserver_rpc(store, path, params, timeout, reply, cx);
        return;
    };
    let host = store.read(cx).host.clone();
    host(
        SettingsModalCommand::RemoteGxserverRpc {
            machine_id: machine_id.to_string(),
            path: path.to_string(),
            params,
            timeout,
            reply: Box::new(reply),
        },
        cx,
    );
}

/// Copies `text` with the app's copy feedback (`playCopySound` and the "Copied!" bubble).
pub(crate) fn store_copy_to_clipboard(store: &Entity<SettingsStore>, text: String, cx: &mut App) {
    let host = store.read(cx).host.clone();
    host(SettingsModalCommand::CopyToClipboard(text), cx);
}

/// A picture of the app's main window (see `SettingsModalCommand::CaptureAppWindow`); `reply`
/// runs on the main thread with the PNG bytes.
pub(crate) fn store_capture_app_window(
    store: &Entity<SettingsStore>,
    reply: impl FnOnce(Result<Vec<u8>, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let host = store.read(cx).host.clone();
    host(
        SettingsModalCommand::CaptureAppWindow {
            reply: Box::new(reply),
        },
        cx,
    );
}

/// Puts PNG `bytes` on the clipboard (see `SettingsModalCommand::CopyImageToClipboard`).
pub(crate) fn store_copy_image(store: &Entity<SettingsStore>, bytes: Vec<u8>, cx: &mut App) {
    let host = store.read(cx).host.clone();
    host(SettingsModalCommand::CopyImageToClipboard(bytes), cx);
}

/// A plain HTTP GET (see `SettingsModalCommand::HttpGet`); `reply` runs on the main thread.
pub(crate) fn store_http_get(
    store: &Entity<SettingsStore>,
    url: String,
    reply: impl FnOnce(Result<Vec<u8>, String>, &mut App) + 'static,
    cx: &mut App,
) {
    let host = store.read(cx).host.clone();
    host(
        SettingsModalCommand::HttpGet {
            url,
            reply: Box::new(reply),
        },
        cx,
    );
}

/// `postAppModalHostMessage(message)`: a message for the app-modal host itself.
pub(crate) fn store_host_message(store: &Entity<SettingsStore>, message: Value, cx: &mut App) {
    let host = store.read(cx).host.clone();
    host(SettingsModalCommand::HostMessage(message), cx);
}

/// The name the window's own answers are kept under while the app runs (fields/steady.rs).
const ANSWERS: &str = "window";

/// The app's list of updates (app/updates/), as Settings > Updates and the rail's count read it.
const UPDATES_PAYLOAD: &str = "updatesState";

/// Keeps the app's latest list of updates for the first frame of the next Settings window.
pub(crate) fn keep_updates(list: &Value) {
    super::fields::keep_answer(ANSWERS, None, UPDATES_PAYLOAD, list.clone());
}

/// Keeps what the app asked before Settings was ever opened: Collab's component and the pages in
/// use (page_listing.rs), so the first window's rail is complete too.
pub(crate) fn keep_rail_answers(components: Option<&Value>, pages_in_use: Option<Value>) {
    if let Some(item) = components.and_then(collab_payload)
        && super::fields::last_answer::<Value>(ANSWERS, None, COLLAB_COMPONENT_PAYLOAD).is_none()
    {
        super::fields::keep_answer(ANSWERS, None, COLLAB_COMPONENT_PAYLOAD, item);
    }
    if let Some(answer) = pages_in_use {
        super::page_listing::keep_pages_in_use(answer);
    }
}

/// Collab's component in a `/api/extensionComponents` list, as the payload the store reads.
fn collab_payload(answer: &Value) -> Option<Value> {
    let mut item = answer["components"]
        .as_array()?
        .iter()
        .find(|component| component["name"] == "collab")?
        .clone();
    item["type"] = Value::String(COLLAB_COMPONENT_PAYLOAD.to_string());
    Some(item)
}

/// The host payload kind [`refresh_collab_component`] keeps Collab's component under.
pub(crate) const COLLAB_COMPONENT_PAYLOAD: &str = "collabComponent";

/// Reads Collab's component from this computer's gxserver (installed, version, an update, an
/// install under way) into the store.
pub(crate) fn refresh_collab_component(store: &Entity<SettingsStore>, cx: &mut App) {
    if !store.read(cx).request().gxserver_rpc_available {
        return;
    }
    let weak = store.downgrade();
    store_gxserver_rpc(
        store,
        "/api/extensionComponents",
        serde_json::json!({ "op": "list" }),
        Duration::from_secs(10),
        move |result, cx| {
            let Some(item) = result.ok().as_ref().and_then(collab_payload) else {
                return;
            };
            super::fields::keep_answer(ANSWERS, None, COLLAB_COMPONENT_PAYLOAD, item.clone());
            let _ = weak.update(cx, |store, cx| store.receive_host_payload(item, cx));
        },
        cx,
    );
}

/// The host payload kind [`refresh_claude_rows`] keeps its answer under.
const CLAUDE_ROWS_PAYLOAD: &str = "claudeRows";
/// What decides there about a row each (`hidden_claude_rows`).
const CLAUDE_ROWS_FIELDS: [&str; 3] = [
    "paysByToken",
    "terminalChatOpen",
    "hookFreeTerminalChatOpen",
];

/// The list whose one row `field` decides about, for `remember_rows`.
fn claude_rows_list(field: &str) -> String {
    format!("claudeRows/{field}")
}

/// Asks this computer's gxserver which Claude rows matter here (`hidden_claude_rows`).
fn refresh_claude_rows(store: &Entity<SettingsStore>, cx: &mut App) {
    if !store.read(cx).request().gxserver_rpc_available {
        return;
    }
    let weak = store.downgrade();
    store_gxserver_rpc(
        store,
        "/api/readClaudeCompaction",
        serde_json::json!({}),
        Duration::from_secs(10),
        move |result, cx| {
            let Ok(mut answer) = result else {
                return;
            };
            answer["type"] = Value::String(CLAUDE_ROWS_PAYLOAD.to_string());
            let _ = weak.update(cx, |store, cx| store.receive_host_payload(answer, cx));
        },
        cx,
    );
}

/// `saved`, the `settingsModalNavigation` of the settings, with these numbers of rows in it.
pub(crate) fn with_list_rows(saved: &Value, rows: &Map<String, Value>) -> Value {
    let mut memory = saved.as_object().cloned().unwrap_or_default();
    let mut lists = saved["listRows"].as_object().cloned().unwrap_or_default();
    lists.extend(rows.clone());
    memory.insert("listRows".to_string(), Value::Object(lists));
    Value::Object(memory)
}

/// Creates the store entity.
pub(crate) fn new_settings_store(
    host: SettingsModalHost,
    palette: SettingsPalette,
    request: SettingsOpenRequest,
    sidebar_state: Value,
    open_forms: OpenFormMemory,
    cx: &mut App,
) -> Entity<SettingsStore> {
    let refresh_updates = host.clone();
    let store = cx.new(|_| SettingsStore::new(host, palette, request, sidebar_state, open_forms));
    // The rail's Updates count needs the list before the Updates page is ever opened.
    refresh_updates(
        SettingsModalCommand::PostMessage(
            serde_json::json!({ "type": "updates", "op": "refresh" }),
        ),
        cx,
    );
    // The rail lists Settings > Shared Chats only while Collab is installed.
    refresh_collab_component(&store, cx);
    refresh_claude_rows(&store, cx);
    super::page_listing::refresh_pages_in_use(&store, cx);
    // The rows' "From <primary>" line (fields/primary_line.rs).
    super::fields::primary_line::refresh_followed_settings(&store, cx);
    store
}

// `test` on its own line: tooling/i18n/extract-strings.mjs takes no words from there on.
#[cfg(test)]
#[cfg(feature = "modal-demo-snapshot")]
mod tests {
    use super::super::super::native_modal_kit::ModalPalette;
    use super::*;
    use ghostex_i18n::Language;

    fn opened_on_shared_chats(cx: &mut gpui::TestAppContext) -> Entity<SettingsStore> {
        cx.new(|_| {
            SettingsStore::new(
                Rc::new(|_, _| {}),
                SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                SettingsOpenRequest {
                    initial_tab: Some(SettingsTabId::Collab),
                    ..Default::default()
                },
                Value::Null,
                OpenFormMemory::from_stored(&Value::Null),
            )
        })
    }

    fn says(store: &Entity<SettingsStore>, installed: bool, cx: &mut gpui::TestAppContext) {
        let answer = json!({ "type": COLLAB_COMPONENT_PAYLOAD, "installed": installed });
        store.update(cx, |store, cx| store.receive_host_payload(answer, cx));
    }

    fn page(store: &Entity<SettingsStore>, cx: &mut gpui::TestAppContext) -> SettingsTabId {
        store.read_with(cx, |store, _| store.active_tab())
    }

    /// `ghostex settings open --tab collab`.
    #[gpui::test]
    fn a_link_to_shared_chats_opens_it_where_collab_is_installed(cx: &mut gpui::TestAppContext) {
        super::super::fields::forget_answers();
        // The app hasn't heard of Collab yet.
        let store = opened_on_shared_chats(cx);
        assert_eq!(page(&store, cx), SettingsTabId::Collab);
        assert!(store.read_with(cx, |store, _| store.page_listed(SettingsTabId::Collab)));
        says(&store, true, cx);
        assert_eq!(page(&store, cx), SettingsTabId::Collab);

        let kept = |installed: bool| json!({ "components": [{ "name": "collab", "installed": installed }] });
        keep_rail_answers(Some(&kept(true)), None);
        assert_eq!(page(&opened_on_shared_chats(cx), cx), SettingsTabId::Collab);

        // It was installed since the app last heard: this window's own answer leads there.
        super::super::fields::forget_answers();
        keep_rail_answers(Some(&kept(false)), None);
        let store = opened_on_shared_chats(cx);
        assert_eq!(page(&store, cx), SettingsTabId::Extensions);
        says(&store, true, cx);
        assert_eq!(page(&store, cx), SettingsTabId::Collab);
    }

    #[gpui::test]
    fn without_collab_a_link_to_shared_chats_leads_to_extensions(cx: &mut gpui::TestAppContext) {
        super::super::fields::forget_answers();
        let store = opened_on_shared_chats(cx);
        says(&store, false, cx);
        assert_eq!(page(&store, cx), SettingsTabId::Extensions);
        // Installing it there doesn't leave the page.
        says(&store, true, cx);
        assert_eq!(page(&store, cx), SettingsTabId::Extensions);

        // Nor does an answer that comes after another page was opened.
        let store = opened_on_shared_chats(cx);
        store.update(cx, |store, cx| {
            store.set_active_tab(SettingsTabId::Chat, cx)
        });
        says(&store, false, cx);
        assert_eq!(page(&store, cx), SettingsTabId::Chat);
    }

    #[gpui::test]
    fn a_notice_uses_the_translation_there_is(cx: &mut gpui::TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let host: SettingsModalHost = Rc::new(move |command, _| {
            if let SettingsModalCommand::Toast {
                title, description, ..
            } = command
            {
                seen.borrow_mut().push((title, description));
            }
        });
        let store = cx.new(|_| {
            SettingsStore::new(
                host,
                SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                SettingsOpenRequest::default(),
                Value::Null,
                OpenFormMemory::from_stored(&Value::Null),
            )
        });
        let mut lines = Map::new();
        for (english, german) in [
            ("Not saved", "Nicht gespeichert"),
            ("Try again.", "Versuchen Sie es erneut."),
        ] {
            lines.insert(ghostex_i18n::string_key(english), json!(german));
        }
        let lines = Value::Object(lines).to_string();
        ghostex_i18n::install_table(Language::German, "test", &lines).expect("a readable file");

        // The language is one for the whole program, and another test can set it back meanwhile.
        let told = loop {
            ghostex_i18n::set_language(Language::German);
            store.update(cx, |store, cx| {
                store.toast("error", "Not saved", "Try again.", cx);
                store.toast("error", "shop stopped", "The disk is full.", cx);
            });
            let told = std::mem::take(&mut *told.borrow_mut());
            if ghostex_i18n::set_language(Language::English) {
                break told;
            }
        };
        let words = |title: &str, text: &str| (title.to_string(), text.to_string());
        assert_eq!(
            told,
            [
                words("Nicht gespeichert", "Versuchen Sie es erneut."),
                words("shop stopped", "The disk is full."),
            ]
        );
    }

    /// AgentBox is never in what the app asks ahead, so somebody who has it would lose it.
    #[gpui::test]
    fn what_a_visit_remembered_stays_when_the_page_is_asked_ahead(cx: &mut gpui::TestAppContext) {
        REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
        let opened = |memory: Value, cx: &mut gpui::TestAppContext| {
            let host: SettingsModalHost = Rc::new(|_, _| {});
            cx.new(|_| {
                SettingsStore::new(
                    host,
                    SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                    SettingsOpenRequest::default(),
                    json!({ "hud": { "settings": { "settingsModalNavigation": memory } } }),
                    OpenFormMemory::from_stored(&Value::Null),
                )
            })
        };
        let shape = || FirstShape {
            rows: vec![
                ("cloudBoxes/awake".to_string(), 2),
                ("cloudBoxes/asleep".to_string(), 1),
            ],
            services_on: Some(vec!["instabox".to_string()]),
        };
        let on = json!({ "on": ["agentbox", "instabox"] });
        let visited = json!({
            "activeTab": "chat", "cloudServices": on, "listRows": { "cloudBoxes/awake": 5 },
        });
        let store = opened(visited, cx);
        let saved = store
            .read_with(cx, |store, _| store.keep_first_shape(shape()))
            .expect("one count was unknown");
        let lists = json!({ "cloudBoxes/awake": 5, "cloudBoxes/asleep": 1 });
        assert_eq!(saved["cloudServices"], on);
        assert_eq!(saved["listRows"], lists);
        assert_eq!(saved["activeTab"], "chat");

        let store = opened(saved, cx);
        let again = store.read_with(cx, |store, _| store.keep_first_shape(shape()));
        assert_eq!(again, None, "everything is known");

        REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
        let store = opened(json!({ "activeTab": "chat" }), cx);
        let saved = store.read_with(cx, |store, _| store.keep_first_shape(shape()));
        let saved = saved.expect("nothing was known");
        assert_eq!(saved["cloudServices"], json!({ "on": ["instabox"] }));
        assert_eq!(saved["listRows"]["cloudBoxes/awake"], 2);
    }

    /// The Devices pages' own store isn't told where the Settings window went meanwhile.
    #[gpui::test]
    fn the_devices_pages_save_their_rows_but_not_where_settings_reopens(
        cx: &mut gpui::TestAppContext,
    ) {
        REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let host: SettingsModalHost = Rc::new(move |command, _| match command {
            SettingsModalCommand::SaveListRows(rows) => seen.borrow_mut().push(rows),
            SettingsModalCommand::SavePatch { patch, .. } => panic!("{patch:?} is saved"),
            _ => {}
        });
        let memory = json!({ "activeTab": "chat", "listRows": { "devices/phones": 1 } });
        let request = SettingsOpenRequest {
            drawn_by_app: true,
            ..Default::default()
        };
        let store = cx.new(|_| {
            SettingsStore::new(
                host,
                SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                request,
                json!({ "hud": { "settings": { "settingsModalNavigation": memory } } }),
                OpenFormMemory::from_stored(&Value::Null),
            )
        });
        // What is saved already, a new number, and the same again.
        for rows in [1, 2, 2] {
            store.update(cx, |store, cx| {
                store.remember_rows("devices/phones", rows, cx);
                store.schedule_navigation_persist(cx);
            });
            cx.executor().advance_clock(NAVIGATION_SCROLL_DEBOUNCE);
            cx.run_until_parked();
        }
        let told = told.take();
        assert_eq!(told.len(), 1);
        assert_eq!(json!(told[0]), json!({ "devices/phones": 2 }));

        let saved = json!({
            "activeTab": "accounts", "listRows": { "devices/phones": 1, "accounts/claude": 3 },
        });
        assert_eq!(
            with_list_rows(&saved, &told[0]),
            json!({
                "activeTab": "accounts", "listRows": { "devices/phones": 2, "accounts/claude": 3 },
            })
        );
        REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
    }

    /// They are drawn from the first frame as the last answer left them, not all and then fewer.
    #[gpui::test]
    fn the_claude_rows_begin_as_the_last_answer_left_them(cx: &mut gpui::TestAppContext) {
        REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
        let opened = |cx: &mut gpui::TestAppContext| {
            let host: SettingsModalHost = Rc::new(|_, _| {});
            let store = cx.new(|_| {
                SettingsStore::new(
                    host,
                    SettingsPalette::resolve(&ModalPalette::resolve(false, None)),
                    SettingsOpenRequest::default(),
                    Value::Null,
                    OpenFormMemory::from_stored(&Value::Null),
                )
            });
            store.update(cx, |store, cx| {
                store.update_setting("agentSessionMode", json!({ "claude": "non-cli" }), cx);
            });
            store
        };
        let hidden = |store: &Entity<SettingsStore>, cx: &gpui::TestAppContext| {
            store.read_with(cx, |store, _| store.hidden_claude_rows())
        };
        let first = opened(cx);
        assert_eq!(
            hidden(&first, cx),
            ["claudeOneHourPromptCache", "readAgentLiveStatus"]
        );
        first.update(cx, |store, cx| {
            let answer = json!({
                "type": CLAUDE_ROWS_PAYLOAD, "paysByToken": true, "terminalChatOpen": false,
            });
            store.receive_host_payload(answer, cx);
        });
        assert_eq!(hidden(&first, cx), ["readAgentLiveStatus"]);
        let next = opened(cx);
        assert_eq!(hidden(&next, cx), ["readAgentLiveStatus"]);
        REMEMBERED_ROWS.with_borrow_mut(BTreeMap::clear);
    }
}
