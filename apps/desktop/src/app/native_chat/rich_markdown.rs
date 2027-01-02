use super::{appearance::ChatAppearance, state::NativeChatView};
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClipboardItem, Element, ElementId, Entity,
    FontWeight, GlobalElementId, InspectorElementId, InteractiveElement as _, IntoElement,
    LayoutId, ParentElement as _, Pixels, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, px, rgb, svg,
};
use gpui_component::text::{
    TextView, TextViewLayoutState, TextViewPrepaintState, TextViewState, TextViewStyle,
};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

/*
 * Rich Markdown in the native transcript.
 *
 * Everything that needs a decision about the Markdown (which fence names a
 * file, which quote is a GitHub alert, where a table starts, which typed word
 * is a path) is decided in the shared projection and arrives marked with a
 * private-use character. This module only splits on those marks and lays the
 * pieces out.
 *
 * CDXC:SessionChat 2026-09-18 SEE-ALSO:
 * The marks are written by the core's native Markdown pass
 * (packages/gx-chat-core/src/transcript/native_markdown.rs); a marked Mermaid
 * fence is drawn by mermaid.rs, a marked visual block by visual.rs. Alert colours
 * mirror the --alert-* families the React chat's theme rules defined in
 * packages/core-ui/styles/chat.css until 2026-09-25.
 */

/// The transcript's prose size at 100% zoom, which the text inside a visual block takes too
/// (`gxv::Theme::text_size`, `visual.rs`).
pub(super) const PROSE_SIZE: f32 = super::chat_text_look::PROSE_SIZE;
/// The transcript's prose line height, which a fenced block's code lines take too.
pub(super) const PROSE_LINE_HEIGHT: f32 = super::chat_text_look::PROSE_LINE_HEIGHT;
/// The padding a fenced block's code sits in under its header (GPUI Kit's `p_3`).
const CODE_PADDING: f32 = 12.0;

const ALERT_OPEN: &str = "\u{E000}alert:";
const ALERT_CLOSE: &str = "\u{E000}/alert";
const TABLE_OPEN: &str = "\u{E000}table";
const TABLE_CLOSE: &str = "\u{E000}/table";

const IMAGE_OPEN: &str = "\u{E000}image:";
const MARK: char = '\u{E000}';

/// How many bodies [`escaped_raw_html`] and [`parsed_segments`] remember.
const ESCAPED_BODIES: usize = 256;
/// Maximum number of `TextViewState` entities kept warm per chat view across scroll/overdraw.
const MAX_CACHED_TEXT_VIEWS: usize = 320;
/// `TextViewState::markdown` parses synchronously up to 4 KB (`MAX_SYNC_FULL_REPLACE_BYTES` in
/// `gpui-component`); larger brand-new chunks fall back to `TextView::markdown().parse_synchronously(true)`
/// so first-layout height stays exact.
pub(super) const MAX_SYNC_TEXT_VIEW_BYTES: usize = 4 * 1024;

#[derive(Default)]
struct BoundedCache<K, V> {
    map: HashMap<K, V>,
    order: VecDeque<K>,
}

impl<K: Eq + std::hash::Hash + Clone, V: Clone> BoundedCache<K, V> {
    fn get<Q>(&self, key: &Q) -> Option<V>
    where
        K: std::borrow::Borrow<Q>,
        Q: ?Sized + Eq + std::hash::Hash,
    {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: K, value: V, limit: usize) {
        if self.map.contains_key(&key) {
            self.map.insert(key, value);
            return;
        }
        if self.map.len() >= limit
            && let Some(oldest) = self.order.pop_front()
        {
            self.map.remove(&oldest);
        }
        self.order.push_back(key.clone());
        self.map.insert(key, value);
    }
}

struct TextViewCacheEntry {
    state: Entity<TextViewState>,
    text: SharedString,
    last_used: u64,
    /// Latest transcript row where this cached text view was drawn, so async parse completions
    /// remeasure only that row (`list.remeasure_items(row..row+1)`).
    row: Rc<Cell<Option<super::row_details::RowRef>>>,
    /// Suppresses redundant deferred remeasures for synchronous parses occurring during layout.
    in_layout: Rc<Cell<bool>>,
    /// Set when the `TextViewState` was captured from a `Seeded` frame-1 synchronous parse; cleared
    /// once `TextView::new(&state).parse_synchronously(false)` lays out once so a frame-2
    /// non-prefix `Replace` over 4 KB still runs asynchronously instead of inheriting
    /// `state.parse_synchronously == true`.
    seeded_sync: bool,
    /// Automatically unregisters when the entry is LRU-evicted, cleared on pause, or dropped.
    _observer: Option<gpui::Subscription>,
}

struct CachedTextHandle {
    state: Entity<TextViewState>,
    in_layout: Rc<Cell<bool>>,
    seeded_sync: bool,
    update: Option<TextUpdate>,
}

enum TextUpdate {
    /// Incremental prefix append (`TextViewState::push_str`, async `ParseMode::Compatible`).
    Append(usize),
    /// Non-prefix replacement (`TextViewState::set_text`).
    Replace,
}

struct LayoutGuard(Rc<Cell<bool>>);

impl LayoutGuard {
    fn enter(flag: Rc<Cell<bool>>) -> Self {
        flag.set(true);
        Self(flag)
    }
}

impl Drop for LayoutGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Bounded LRU of `TextViewState` entities on `NativeChatView` so rows that scroll out of
/// `gpui::list`'s drawn range (viewport + overdraw) keep their parsed Markdown AST and
/// Tree-sitter highlights instead of re-parsing on the UI thread when scrolled back into view.
#[derive(Default)]
pub(super) struct TextViewCache {
    seq: u64,
    entries: HashMap<String, TextViewCacheEntry>,
}

impl TextViewCache {
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }

    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn prepare_cached(
        &mut self,
        id: &str,
        content: &SharedString,
        row: Option<super::row_details::RowRef>,
    ) -> Option<CachedTextHandle> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        let entry = self.entries.get_mut(id)?;
        entry.last_used = seq;
        entry.row.set(row);
        let same_ptr = entry.text.as_ptr() == content.as_ptr() && entry.text.len() == content.len();
        let update = if !same_ptr && entry.text != *content {
            let prev_len = entry.text.len();
            let update = if !entry.text.is_empty() && content.starts_with(entry.text.as_str()) {
                TextUpdate::Append(prev_len)
            } else {
                TextUpdate::Replace
            };
            entry.text = content.clone();
            Some(update)
        } else {
            None
        };
        let seeded_sync = std::mem::replace(&mut entry.seeded_sync, false);
        Some(CachedTextHandle {
            state: entry.state.clone(),
            in_layout: entry.in_layout.clone(),
            seeded_sync,
            update,
        })
    }

    fn evict_if_full(&mut self) {
        if self.entries.len() >= MAX_CACHED_TEXT_VIEWS
            && let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest_key);
        }
    }

    fn insert(
        &mut self,
        id: String,
        state: Entity<TextViewState>,
        content: SharedString,
        row: Option<super::row_details::RowRef>,
        chat: Option<gpui::WeakEntity<NativeChatView>>,
        seeded_sync: bool,
        cx: &mut App,
    ) -> Rc<Cell<bool>> {
        self.seq = self.seq.wrapping_add(1);
        let seq = self.seq;
        if !self.entries.contains_key(&id) {
            self.evict_if_full();
        }
        let row_cell = Rc::new(Cell::new(row));
        let in_layout = Rc::new(Cell::new(false));
        let observer = chat.map(|chat| {
            let row_cell = row_cell.clone();
            let last_rendered = Rc::new(RefCell::new(state.read(cx).rendered_text()));
            let in_layout = in_layout.clone();
            let remeasure_pending = Rc::new(Cell::new(false));
            cx.observe(&state, move |state, cx| {
                let rendered = state.read(cx).rendered_text();
                if in_layout.get() {
                    *last_rendered.borrow_mut() = rendered;
                    return;
                }
                if rendered == *last_rendered.borrow() {
                    return;
                }
                *last_rendered.borrow_mut() = rendered;
                if remeasure_pending.replace(true) {
                    return;
                }
                let chat = chat.clone();
                let row_cell = row_cell.clone();
                let remeasure_pending = remeasure_pending.clone();
                cx.defer(move |cx| {
                    remeasure_pending.set(false);
                    let row = row_cell.get();
                    let _ = chat.update(cx, |chat, cx| {
                        chat.remeasure_text_view_row(row, cx);
                    });
                });
            })
        });
        self.entries.insert(
            id,
            TextViewCacheEntry {
                state,
                text: content,
                last_used: seq,
                row: row_cell,
                in_layout: in_layout.clone(),
                seeded_sync,
                _observer: observer,
            },
        );
        in_layout
    }

    fn create_state(
        &mut self,
        id: &str,
        content: &SharedString,
        row: Option<super::row_details::RowRef>,
        chat: Option<gpui::WeakEntity<NativeChatView>>,
        cx: &mut App,
    ) -> (Entity<TextViewState>, Rc<Cell<bool>>) {
        let state = cx.new(|cx| TextViewState::markdown(content.as_str(), cx));
        let in_layout = self.insert(
            id.to_owned(),
            state.clone(),
            content.clone(),
            row,
            chat,
            false,
            cx,
        );
        (state, in_layout)
    }
}

struct CachedTextView {
    cache: Rc<RefCell<TextViewCache>>,
    id: String,
    content: SharedString,
    /// When true and `content.len() > MAX_SYNC_TEXT_VIEW_BYTES` on initial construction, seed via
    /// `TextView::markdown().parse_synchronously(true)` so scrolling up into a non-tail reply
    /// measures its real height on frame 1 (CDXC:SessionChat 2026-10-08). Cached updates, tool
    /// outputs, and actively streaming tail rows always parse asynchronously.
    sync_initial: bool,
    row: Option<super::row_details::RowRef>,
    chat: Option<gpui::WeakEntity<NativeChatView>>,
    configure: Option<Box<dyn FnOnce(TextView) -> TextView>>,
}

enum CachedTextViewLayout {
    Cached(AnyElement),
    Seeded {
        view: TextView,
        layout: TextViewLayoutState,
    },
}

enum CachedTextViewPrepaint {
    Cached,
    Seeded(TextViewPrepaintState),
}

impl IntoElement for CachedTextView {
    type Element = Self;
    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CachedTextView {
    type RequestLayoutState = CachedTextViewLayout;
    type PrepaintState = CachedTextViewPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let configure = self.configure.take().expect("CachedTextView laid out once");
        if let Some(handle) =
            self.cache
                .borrow_mut()
                .prepare_cached(&self.id, &self.content, self.row)
        {
            let _guard = LayoutGuard::enter(handle.in_layout);
            if super::glide::text_settles() {
                window.render_view_this_frame(handle.state.entity_id());
            }
            // If this state was just captured from a frame-1 synchronous `Seeded` parse,
            // `state.parse_synchronously` is still `true` until `TextView::new(&state)
            // .parse_synchronously(false)` runs `request_layout`. Defer a large non-prefix
            // `Replace` until right after `el.request_layout` so it parses asynchronously
            // without a blank flash.
            let defer_large_replace = handle.seeded_sync
                && matches!(handle.update, Some(TextUpdate::Replace))
                && self.content.len() > MAX_SYNC_TEXT_VIEW_BYTES;
            if !defer_large_replace && let Some(update) = handle.update {
                handle.state.update(cx, |state, cx| match update {
                    TextUpdate::Append(prev_len) => {
                        state.push_str(&self.content[prev_len..], cx);
                    }
                    TextUpdate::Replace => {
                        state.set_text(self.content.as_str(), cx);
                    }
                });
            }
            let mut el = configure(TextView::new(&handle.state).parse_synchronously(false))
                .into_any_element();
            let layout_id = el.request_layout(window, cx);
            if defer_large_replace {
                handle
                    .state
                    .update(cx, |state, cx| state.set_text(self.content.as_str(), cx));
            }
            return (layout_id, CachedTextViewLayout::Cached(el));
        }
        if self.content.len() <= MAX_SYNC_TEXT_VIEW_BYTES || !self.sync_initial {
            let (state, in_layout) = self.cache.borrow_mut().create_state(
                &self.id,
                &self.content,
                self.row,
                self.chat.clone(),
                cx,
            );
            let _guard = LayoutGuard::enter(in_layout);
            let mut el =
                configure(TextView::new(&state).parse_synchronously(false)).into_any_element();
            let layout_id = el.request_layout(window, cx);
            return (layout_id, CachedTextViewLayout::Cached(el));
        }
        // Chunks larger than 4 KB on non-tail prose rows need `parse_synchronously = true` on
        // initial construction so frame-1 layout measures the real height and scrolling up into a
        // long reply never jumps (`TextViewState::markdown` defaults to async above 4 KB). Lay out
        // via `TextView::markdown` once, then capture its keyed state into `TextViewCache` so
        // subsequent frames use `.parse_synchronously(false)` and keep the parsed AST warm.
        let mut view = configure(
            TextView::markdown(SharedString::from(self.id.clone()), self.content.clone())
                .parse_synchronously(true),
        );
        let (layout_id, layout) = Element::request_layout(&mut view, None, None, window, cx);
        let state = seeded_text_view_state(&self.id, &self.content, window, cx);
        self.cache.borrow_mut().insert(
            self.id.clone(),
            state,
            self.content.clone(),
            self.row,
            self.chat.clone(),
            true,
            cx,
        );
        (layout_id, CachedTextViewLayout::Seeded { view, layout })
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        super::glide::placing_text(&self.id, || match request_layout {
            CachedTextViewLayout::Cached(el) => {
                el.prepaint(window, cx);
                CachedTextViewPrepaint::Cached
            }
            CachedTextViewLayout::Seeded { view, layout } => CachedTextViewPrepaint::Seeded(
                Element::prepaint(view, None, None, bounds, layout, window, cx),
            ),
        })
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        match (request_layout, prepaint) {
            (CachedTextViewLayout::Cached(el), _) => el.paint(window, cx),
            (
                CachedTextViewLayout::Seeded { view, layout },
                CachedTextViewPrepaint::Seeded(prepaint),
            ) => Element::paint(view, None, None, bounds, layout, prepaint, window, cx),
            _ => {}
        }
    }
}

/// The state `TextView::markdown(id, …)` parsed `content` into this frame.
///
/// CDXC:SessionChat 2026-12-15 WHY: GitHub issue #1654: every reply over 4 KB that arrived whole drew zero pixels tall, showing only its time. gpui-component's `TextView` (`crates/component/src/text/compat.rs`) lays out the base view as an element of its own, so GPUI pushes the view's id before the base view keys its state `"{id}/state"`: the state lives under `[id, "{id}/state"]`. Looking it up under `"{id}/state"` alone found nothing and cached a new empty state, which every later frame drew. `a_long_reply_keeps_its_height_after_the_first_frame` fails if the key moves again.
fn seeded_text_view_state(
    id: &str,
    content: &SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextViewState> {
    window.with_id(
        ElementId::Name(SharedString::from(id.to_owned())),
        |window| {
            window.use_keyed_state(SharedString::from(format!("{id}/state")), cx, |_, cx| {
                #[cfg(all(test, feature = "modal-demo-snapshot"))]
                tests::SEEDED_STATE_MISSES.with(|misses| misses.set(misses.get() + 1));
                TextViewState::markdown(content.as_str(), cx)
            })
        },
    )
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TextStyleKey {
    roles_rev: u64,
    light: bool,
    window_glass: bool,
    scale: u32,
    code_text: [u32; 4],
    foreground: [u32; 4],
    muted: [u32; 4],
    border: [u32; 4],
    input: [u32; 4],
    lane_heading: Option<[u32; 4]>,
    quiet_links: bool,
    look_color: [u32; 4],
    arrow: bool,
}

fn hsla_bits(c: gpui::Hsla) -> [u32; 4] {
    [c.h.to_bits(), c.s.to_bits(), c.l.to_bits(), c.a.to_bits()]
}

/// Persistent cache of built `TextViewStyle` values on `NativeChatView`, keyed by
/// `theme_roles_revision()` so styles stay warm across scroll frames while picking up live theme
/// edits immediately.
#[derive(Default)]
pub(super) struct TextStyleCache {
    entries: HashMap<TextStyleKey, TextViewStyle>,
}

impl TextStyleCache {
    fn get_or_build(&mut self, p: &ChatAppearance, look: &TextLook) -> TextViewStyle {
        let key = TextStyleKey {
            roles_rev: crate::app::helpers::theme_roles_revision(),
            light: p.light,
            window_glass: p.window_glass,
            scale: p.scale.to_bits(),
            code_text: hsla_bits(p.code_text),
            foreground: hsla_bits(p.foreground),
            muted: hsla_bits(p.muted),
            border: hsla_bits(p.border),
            input: hsla_bits(p.input),
            lane_heading: p.lane_heading.map(hsla_bits),
            quiet_links: look.quiet_links,
            look_color: hsla_bits(look.color),
            arrow: look.arrow,
        };
        if let Some(style) = self.entries.get(&key) {
            return style.clone();
        }
        let mut style = super::markdown_style::text_style(p);
        if look.quiet_links {
            style.link = Some(look.color);
            style.link_underline = true;
        }
        style.is_dark = !p.light;
        style.highlight_theme = super::markdown_style::highlight_theme(p.light);
        let style = style.with_arrow_over_text(look.arrow);
        if self.entries.len() >= 16 {
            self.entries.clear();
        }
        self.entries.insert(key, style.clone());
        style
    }

    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
}

thread_local! {
    /// Bodies already run through `escape_raw_html`: each source with its escaped text.
    static ESCAPED: RefCell<BoundedCache<String, SharedString>> = RefCell::new(BoundedCache::default());
    /// Marked bodies already split into `Segment`s (`strips = false`), keyed by `&str` lookup so
    /// cache hits allocate nothing.
    static PARSED_SEGMENTS_PLAIN: RefCell<BoundedCache<String, Arc<Vec<Segment>>>> =
        RefCell::new(BoundedCache::default());
    /// Marked bodies already split into `Segment`s (`strips = true`), keyed by `&str` lookup so
    /// cache hits allocate nothing.
    static PARSED_SEGMENTS_STRIPS: RefCell<BoundedCache<String, Arc<Vec<Segment>>>> =
        RefCell::new(BoundedCache::default());
}

/// `content` with its raw HTML escaped (`escape_raw_html`), remembered across frames.
///
/// CDXC:SessionChat 2026-10-09 WHY: escaping parses the whole body as Markdown, and the transcript renders every visible row on every frame; a 41,000-character pasted prompt made each frame of a scroll re-parse it. A body the transcript keeps showing is the same string frame after frame, so its escaped text is looked up instead.
fn escaped_raw_html(content: String) -> SharedString {
    if !content.contains('<') {
        return SharedString::from(content);
    }
    ESCAPED.with_borrow_mut(|escaped| {
        if let Some(text) = escaped.get(content.as_str()) {
            return text;
        }
        let text = SharedString::from(ghostex_gx_chat_core::transcript::raw_html::escape_raw_html(
            &content,
        ));
        escaped.insert(content, text.clone(), ESCAPED_BODIES);
        text
    })
}

fn parsed_segments(content: &str, strips: bool) -> Arc<Vec<Segment>> {
    let slot = if strips {
        &PARSED_SEGMENTS_STRIPS
    } else {
        &PARSED_SEGMENTS_PLAIN
    };
    slot.with_borrow_mut(|cache| {
        if let Some(segments) = cache.get(content) {
            return segments;
        }
        let lines = content.lines().collect::<Vec<_>>();
        let segments = Arc::new(parse(&lines, strips));
        cache.insert(content.to_owned(), segments.clone(), ESCAPED_BODIES);
        segments
    })
}

/// `real`, the segments of a field's real twin, when they pair one to one with the drawn
/// `segments` (as many, each of the same kind): the n-th table, diagram or Markdown run of the
/// twin is then the n-th drawn. `None` otherwise, and every piece copies as drawn.
///
/// CDXC:ScreenshotMode 2026-12-17 WHY: a piece cut out of a masked reply (a code block, a table, a
/// diagram's source) is taken from the same place in that reply's own `realText`, by structure.
/// The first version looked the masked piece up in every string the core had masked, which could
/// hand one message's key to another.
fn paired_segments<'a>(segments: &[Segment], real: Option<&'a [Segment]>) -> Option<&'a [Segment]> {
    real.filter(|real| {
        real.len() == segments.len()
            && segments
                .iter()
                .zip(real.iter())
                .all(|(shown, real)| std::mem::discriminant(shown) == std::mem::discriminant(real))
    })
}

/// Hovering anywhere over a table is what brings its actions up.
const TABLE_GROUP: &str = "native-chat-table";

pub(super) enum Segment {
    Markdown(String),
    /// A marked section of an agent's reply (`marked_sections.rs`): what the core said about it,
    /// and its pre-parsed children (both whole and after its first line).
    Section {
        meta: super::marked_sections::SectionMeta,
        all_children: Vec<Segment>,
        rest_children: Vec<Segment>,
    },
    Alert {
        kind: String,
        children: Vec<Segment>,
    },
    Table(String),
    /// A finished ```mermaid fence, its lines as written.
    Mermaid(String),
    /// A finished ```visual fence, its lines as written.
    Visual(String),
    /// A finished ```questions fence: the form's id, and its lines as written.
    Questions {
        id: String,
        fence: String,
    },
    /// A line that has a picture in it, as the run of text and pictures it is made of.
    Flow(Vec<FlowPart>),
    /// One-click answers under an agent's question (`inline_answers.rs`): the marked line's JSON,
    /// and how many list items the question sits in.
    Answers {
        depth: usize,
        mark: Value,
    },
    /// Consecutive lines made of pictures and nothing else, drawn as one filmstrip (`images.rs`).
    Strip(PictureLines),
}

/// Pictures written on lines of their own, at the list depth they sit under.
pub(super) struct PictureLines {
    /// How many list items the lines are nested in: the strip starts on their text's column.
    pub(super) depth: usize,
    /// The bullet or number the first line opens with, when it is a list item of its own.
    pub(super) marker: Option<String>,
    pub(super) images: Vec<Value>,
}

pub(super) enum FlowPart {
    Text(String),
    Image(Value),
}

/// Splits one marked line into the text and pictures it was written as.
///
/// A `TextView` lays out one string, so a picture inside a sentence cannot be an inline element of
/// it; the line becomes a wrapping row of short text views and thumbnails instead, which reads the
/// same for the prompts and captions pictures are actually written into.
fn flow(line: &str) -> Vec<FlowPart> {
    fn push_text(parts: &mut Vec<FlowPart>, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            parts.push(FlowPart::Text(text.to_owned()));
        }
    }
    let mut parts = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find(IMAGE_OPEN) {
        let payload = &rest[start + IMAGE_OPEN.len()..];
        let Some(end) = payload.find(MARK) else {
            break;
        };
        let Ok(image) = serde_json::from_str::<Value>(&payload[..end]) else {
            break;
        };
        push_text(&mut parts, &rest[..start]);
        parts.push(FlowPart::Image(image));
        rest = &payload[end + MARK.len_utf8()..];
    }
    push_text(&mut parts, rest);
    parts
}

/// Bullets by depth, as GPUI Kit's list draws them.
const BULLETS: [&str; 5] = ["•", "◦", "▪", "‣", "⁃"];

/// The leading spaces of a line, a tab counting as four.
fn indent_of(line: &str) -> usize {
    line.chars()
        .take_while(|character| matches!(character, ' ' | '\t'))
        .map(|character| if character == '\t' { 4 } else { 1 })
        .sum()
}

/// The list marker a line's text opens with (`-`, `*`, `+`, `1.`, `1)`), and its length with the
/// space after it.
fn list_marker(text: &str) -> Option<(&str, usize)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let marker =
        if digits > 0 && digits <= 9 && matches!(text.as_bytes().get(digits), Some(b'.' | b')')) {
            digits + 1
        } else if matches!(text.as_bytes().first(), Some(b'-' | b'*' | b'+')) {
            1
        } else {
            return None;
        };
    let gap = text[marker..]
        .bytes()
        .take_while(|byte| *byte == b' ')
        .count();
    (gap > 0 || marker == text.len()).then(|| (&text[..marker], marker + gap.max(1)))
}

/// How many list items a line at `indent` sits inside, from the lines before it.
fn list_depth(before: &[&str], indent: usize) -> usize {
    // Each open item: the column its marker sits at and the column its text starts on.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for line in before {
        if line.trim().is_empty() {
            continue;
        }
        let at = indent_of(line);
        match list_marker(line.trim_start()) {
            Some((_, length)) => {
                open.retain(|(marker, _)| *marker < at);
                open.push((at, at + length));
            }
            None => open.retain(|(_, text)| *text <= at),
        }
    }
    open.retain(|(marker, _)| *marker < indent);
    open.iter().filter(|(_, text)| *text <= indent).count()
}

/// A line without the hard break it ends with (a backslash, or two spaces), which means nothing
/// once the line is drawn as a block of its own or ends the block before one.
fn without_hard_break(line: &str) -> &str {
    if line.ends_with("  ") {
        return line.trim_end();
    }
    let trimmed = line.trim_end();
    let run = trimmed.len() - trimmed.trim_end_matches('\\').len();
    if run % 2 == 1 {
        &trimmed[..trimmed.len() - 1]
    } else {
        line
    }
}

/// A line made of pictures and nothing else: its indent, the list marker it opens with, and its
/// pictures.
fn picture_line(line: &str) -> Option<(usize, Option<String>, Vec<Value>)> {
    if !line.contains(IMAGE_OPEN) {
        return None;
    }
    let text = without_hard_break(line).trim_start();
    let (marker, rest) = match list_marker(text) {
        Some((marker, length)) => (Some(marker.to_owned()), &text[length.min(text.len())..]),
        None => (None, text),
    };
    let images = flow(rest)
        .into_iter()
        .map(|part| match part {
            FlowPart::Image(image) => Some(image),
            FlowPart::Text(_) => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!images.is_empty()).then(|| (indent_of(line), marker, images))
}

/// GitHub's five alert kinds: label, glyph, and the accent each one is tinted with.
fn alert_style(kind: &str, light: bool) -> (&'static str, &'static str, gpui::Hsla) {
    let (label, icon, light_color, dark_color) = match kind {
        "tip" => ("Tip", "titlebar/bulb.svg", 0x009966, 0x00d492),
        "important" => (
            "Important",
            "titlebar/message-report.svg",
            0x9810fa,
            0xc27aff,
        ),
        "warning" => ("Warning", "titlebar/alert-triangle.svg", 0xe17100, 0xfe9a00),
        "caution" => ("Caution", "titlebar/alert-octagon.svg", 0xe7000b, 0xff6467),
        _ => ("Note", "titlebar/info-circle.svg", 0x1447e6, 0x51a2ff),
    };
    (
        label,
        icon,
        rgb(if light { light_color } else { dark_color }).into(),
    )
}

/// The segments of one marked body. `strips` is false for a prompt somebody sent, whose pictures
/// keep their small thumbnails rather than becoming a filmstrip.
pub(super) fn parse(lines: &[&str], strips: bool) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut index = 0;
    let flush = |prose: &mut Vec<&str>, segments: &mut Vec<Segment>| {
        if prose.iter().any(|line| !line.trim().is_empty()) {
            segments.push(Segment::Markdown(prose.join("\n")));
        }
        prose.clear();
    };
    while index < lines.len() {
        let line = lines[index];
        if let Some(kind) = line.strip_prefix(ALERT_OPEN) {
            let mut depth = 1usize;
            let mut end = index + 1;
            while end < lines.len() && depth > 0 {
                if lines[end].starts_with(ALERT_OPEN) {
                    depth += 1;
                } else if lines[end] == ALERT_CLOSE {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                end += 1;
            }
            flush(&mut prose, &mut segments);
            segments.push(Segment::Alert {
                kind: kind.trim().to_owned(),
                children: parse(&lines[index + 1..end.min(lines.len())], strips),
            });
            index = end + 1;
            continue;
        }
        if let Some(meta) = line.strip_prefix(super::marked_sections::SECTION_OPEN) {
            let end = lines[index + 1..]
                .iter()
                .position(|line| *line == super::marked_sections::SECTION_CLOSE)
                .map(|offset| index + 1 + offset)
                .unwrap_or(lines.len());
            flush(&mut prose, &mut segments);
            let section_lines = &lines[index + 1..end.min(lines.len())];
            let all_children = parse(section_lines, true);
            let rest_children = parse(section_lines.get(1..).unwrap_or_default(), true);
            segments.push(Segment::Section {
                meta: serde_json::from_str(meta).unwrap_or_default(),
                all_children,
                rest_children,
            });
            index = end + 1;
            continue;
        }
        if line == TABLE_OPEN {
            let end = lines[index + 1..]
                .iter()
                .position(|line| *line == TABLE_CLOSE)
                .map(|offset| index + 1 + offset)
                .unwrap_or(lines.len());
            flush(&mut prose, &mut segments);
            segments.push(Segment::Table(
                lines[index + 1..end.min(lines.len())].join("\n"),
            ));
            index = end + 1;
            continue;
        }
        if line == super::mermaid::OPEN {
            let end = lines[index + 1..]
                .iter()
                .position(|line| *line == super::mermaid::CLOSE)
                .map(|offset| index + 1 + offset)
                .unwrap_or(lines.len());
            flush(&mut prose, &mut segments);
            segments.push(Segment::Mermaid(
                lines[index + 1..end.min(lines.len())].join("\n"),
            ));
            index = end + 1;
            continue;
        }
        if let Some(form_id) = line.strip_prefix(super::question_form::OPEN) {
            let end = lines[index + 1..]
                .iter()
                .position(|line| *line == super::question_form::CLOSE)
                .map(|offset| index + 1 + offset)
                .unwrap_or(lines.len());
            flush(&mut prose, &mut segments);
            segments.push(Segment::Questions {
                id: form_id.to_string(),
                fence: lines[index + 1..end.min(lines.len())].join("\n"),
            });
            index = end + 1;
            continue;
        }
        if line == super::visual::OPEN {
            let end = lines[index + 1..]
                .iter()
                .position(|line| *line == super::visual::CLOSE)
                .map(|offset| index + 1 + offset)
                .unwrap_or(lines.len());
            flush(&mut prose, &mut segments);
            segments.push(Segment::Visual(
                lines[index + 1..end.min(lines.len())].join("\n"),
            ));
            index = end + 1;
            continue;
        }
        if let Some(mark) = ghostex_gx_chat_core::transcript::inline_answers::marked_answers(line) {
            flush(&mut prose, &mut segments);
            segments.push(Segment::Answers {
                depth: list_depth(&lines[..index], indent_of(line)),
                mark,
            });
            index += 1;
            continue;
        }
        /*
        CDXC:SessionChat 2026-10-16 DECISION:
        User picked option B, Filmstrip (Q134): pictures an agent writes on lines of their own sit
        side by side in one strip, about 136px tall, scrolling sideways, with the file name always
        under each, and each frame follows its picture's shape so a wide, short picture never gets
        black bars. Only in an agent's messages: of the strip in a sent prompt the user said "this
        is too big my fam … in the sent user messages no need for massive image like this. revert
        it there to how it was before", so a prompt's pictures keep the small inline thumbnails
        (`strips` is false). Supersedes the 2026-10-15 decision, which drew the strip in prompts
        too and letterboxed a wide picture. A picture inside a sentence keeps its thumbnail.
        SEE-ALSO: `PictureStrip` in apps/mobile/app/src/chat/native/transcript/Images.tsx draws the
        same strip for a paragraph made only of pictures.
        */
        if line.contains(IMAGE_OPEN) {
            // The break the line above ends with led into the pictures, which now start a block of
            // their own, so it would only be drawn as a stray backslash.
            if let Some(last) = prose.last_mut() {
                *last = without_hard_break(last);
            }
        }
        if let Some((indent, marker, mut images)) = picture_line(line).filter(|_| strips) {
            flush(&mut prose, &mut segments);
            let depth = list_depth(&lines[..index], indent);
            index += 1;
            // The following lines join the strip while they stay pictures at the same indent, the
            // way Markdown keeps them one paragraph.
            while let Some((next_indent, None, more)) =
                lines.get(index).and_then(|line| picture_line(line))
            {
                if next_indent != indent && marker.is_none() {
                    break;
                }
                images.extend(more);
                index += 1;
            }
            segments.push(Segment::Strip(PictureLines {
                depth,
                marker: marker.map(|marker| {
                    if marker.ends_with(['.', ')']) {
                        marker
                    } else {
                        BULLETS[depth.min(BULLETS.len() - 1)].to_owned()
                    }
                }),
                images,
            }));
            continue;
        }
        if line.contains(IMAGE_OPEN) {
            flush(&mut prose, &mut segments);
            segments.push(Segment::Flow(flow(without_hard_break(line))));
            index += 1;
            continue;
        }
        prose.push(line);
        index += 1;
    }
    flush(&mut prose, &mut segments);
    segments
}

use crate::app::helpers::markdown_table_csv::table_chat_text;
pub(super) use crate::app::helpers::markdown_table_csv::table_csv;

/// One button in the table's toolbar.
pub(super) fn table_action(
    id: &'static str,
    icon: &'static str,
    p: &ChatAppearance,
    click: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let s = p.scale;
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(22.0 * s))
        .rounded(px(6.0 * s))
        .chat_cursor_pointer()
        .hover(|style| style.bg(p.border.opacity(0.7)))
        .child(
            svg()
                .path(icon)
                .size(px(14.0 * s))
                .text_color(p.muted)
                .flex_shrink_0(),
        )
        // A table's own control consumes the press, so the heading row behind
        // it does not read it as a click on its own text.
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            click(cx)
        })
        .into_any_element()
}

/// A copy button in the table's toolbar, named for the format it copies.
///
/// CDXC:SessionChat 2026-09-24 DECISION:
/// The two copy buttons "both just copy but one as csv and one as md, which isn't clear from the icons, maybe write md and csv next to the icons": both show the copy icon with the format written beside it.
pub(super) fn table_copy_action(
    id: &'static str,
    format: &'static str,
    p: &ChatAppearance,
    click: impl Fn(&mut gpui::App) + 'static,
) -> AnyElement {
    let s = p.scale;
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(3.0 * s))
        .h(px(22.0 * s))
        .px(px(5.0 * s))
        .rounded(px(6.0 * s))
        .chat_cursor_pointer()
        .hover(|style| style.bg(p.border.opacity(0.7)))
        .child(
            svg()
                .path("titlebar/copy.svg")
                .size(px(14.0 * s))
                .text_color(p.muted)
                .flex_shrink_0(),
        )
        .child(
            div()
                .text_size(px(11.0 * s))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.muted)
                .child(format),
        )
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            click(cx)
        })
        .into_any_element()
}

/// The toggle key of a table's ⋯ copy menu (menu_toggle.rs).
const TABLE_MENU_TRIGGER: &str = "chat-table-more";

/// The rows of a table's ⋯ copy menu: For chat apps, then As picture where this host can draw one.
///
/// CDXC:SessionChat 2026-12-03 DECISION:
/// User picked "Build now" for "Copy a table as a picture or for chat apps" (Q5380; the 28 Nov proposal: "A small menu on tables with For chat apps and As picture, drawn from the existing table preview"). On the options page (3 Dec) the user picked "MD and CSV stay, a ... button holds the new two" (Q5870, "more menu"), the picture "As it looks in the chat" (Q5871, "as on screen") and For chat apps "Lined-up columns in a code block" (Q5872, "code block"). The phone has the same menu (Q5876, "both").
fn table_menu_rows(source: &str, real: Option<&str>) -> Vec<Value> {
    let mut rows = vec![json!({
        "label": "Copy for chat apps",
        "iconPath": "chat-actions/copy",
        "command": {
            "type": "copyText",
            "text": table_chat_text(&crate::app::screenshot_mode::real_piece(source, real)),
        },
    })];
    if super::table_picture::HAS_PICTURE {
        rows.push(json!({
            "label": "Copy as picture",
            "iconPath": "chat-actions/copy",
            "command": {"type": TABLE_PICTURE_COMMAND, "source": source},
        }));
    }
    rows
}

/// The menu command that copies a table as a picture (`NativeChatView::copy_table_picture`).
pub(super) const TABLE_PICTURE_COMMAND: &str = "copyTablePicture";

/// The right-aligned toolbar under a table: what a reader can do with it.
///
/// It keeps its row of space and fades in with the pointer, because a two-by-two
/// table of short cells is the common case and deserves no chrome at all. It
/// opens the table in the larger preview, copies it as Markdown or as CSV, and
/// its ⋯ holds the other ways to copy it (`table_menu_rows`); it stays shown
/// while that menu is up.
///
/// `real` is the same table in its message's real text (`paired_segments`): MD, CSV and For chat
/// apps copy it while Broadcast mode is on; the picture is drawn as the chat draws it.
fn table_actions(
    key: String,
    source: String,
    real: Option<String>,
    pinned: bool,
    p: &ChatAppearance,
    cx: &gpui::Context<NativeChatView>,
) -> AnyElement {
    let s = p.scale;
    let real_source = crate::app::screenshot_mode::real_piece(&source, real.as_deref());
    let markdown = real_source.clone();
    let csv = real_source;
    let menu_source = source.clone();
    let menu_real = real.clone();
    let open_chat = cx.weak_entity();
    div()
        .flex()
        .justify_end()
        .w_full()
        .gap(px(2.0 * s))
        .when(!pinned, |row| {
            row.opacity(0.0)
                .group_hover(TABLE_GROUP, |style| style.opacity(1.0))
        })
        .child(table_action(
            "open-table",
            "titlebar/external-link.svg",
            p,
            move |cx| {
                let source = source.clone();
                let real = real.clone();
                let _ = open_chat.update(cx, |chat, cx| chat.open_table_preview(source, real, cx));
            },
        ))
        .child(table_copy_action("copy-table", "MD", p, move |cx| {
            crate::app::helpers::gpui_copy_to_clipboard(
                ClipboardItem::new_string(markdown.clone()),
                cx,
            );
        }))
        .child(table_copy_action("copy-table-csv", "CSV", p, move |cx| {
            crate::app::helpers::gpui_copy_to_clipboard(
                ClipboardItem::new_string(table_csv(&csv)),
                cx,
            );
        }))
        .child(
            div()
                .id("copy-table-more")
                .role(gpui::Role::Button)
                .aria_label("More ways to copy")
                .flex()
                .items_center()
                .justify_center()
                .size(px(22.0 * s))
                .rounded(px(6.0 * s))
                .chat_cursor_pointer()
                .when(pinned, |button| button.bg(p.border.opacity(0.7)))
                .hover(|style| style.bg(p.border.opacity(0.7)))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip("More ways to copy").build(window, cx)
                })
                .child(
                    svg()
                        .path("titlebar/dots.svg")
                        .size(px(14.0 * s))
                        .text_color(p.muted)
                        .flex_shrink_0(),
                )
                .on_click(
                    cx.listener(move |chat, event: &gpui::ClickEvent, window, cx| {
                        cx.stop_propagation();
                        chat.menu_toggle.arm(TABLE_MENU_TRIGGER);
                        chat.table_menu = Some(key.clone());
                        let rows = table_menu_rows(&menu_source, menu_real.as_deref());
                        let at = event.position();
                        // A chat drawn in one of its own windows (the floating chat) keeps the menu there.
                        let in_main = chat
                            .open_main_window(cx)
                            .is_none_or(|main| main == window.window_handle());
                        if in_main {
                            chat.show_chat_menu_at(rows, at, 200.0, window, cx);
                        } else {
                            chat.show_chat_menu_in_window_at(rows, at, 200.0, window, cx);
                        }
                    }),
                ),
        )
        .into_any_element()
}

/// How a chat Markdown view's text looks (`text_view_look`): its colour, weight and sizes.
pub(super) struct TextLook {
    pub color: gpui::Hsla,
    pub semibold: bool,
    pub size: f32,
    pub line_height: f32,
    /// The arrow over the text instead of the I-beam; its links keep the hand
    /// (`TextViewStyle::with_arrow_over_text`). The text stays selectable.
    pub arrow: bool,
    /// Links in the text's own colour, underlined, instead of the chat's link colour: a
    /// question's words draw their links that way (link_words.rs), and the floating ask panel's
    /// title (dock_ask_modal.rs) is those words, drawn here so it can be selected.
    pub quiet_links: bool,
}

// CDXC:Inbox 2026-12-20 DECISION: Inbox cards and their copies above the chat box
// start wrapped. Only transcript toggles set the default for later transcript blocks.
// Both the Markdown id and its per-fence wrap_key start with ask_markdown's namespace.
fn inbox_markdown(id: &str) -> bool {
    id.starts_with("ask-markdown:") && !id.starts_with("ask-markdown:queued-prompt:")
}

fn code_wrap_default(id: &str, transcript_default: bool) -> bool {
    inbox_markdown(id) || transcript_default
}

#[test]
fn inbox_code_wrap_is_independent_of_the_transcript() {
    for id in ["ask-markdown:dock-ask:q1", "ask-markdown:status-details:s1"] {
        assert!(code_wrap_default(id, false));
        assert!(inbox_markdown(&format!("{id}:17")));
    }
    assert!(!code_wrap_default("message:1", false));
    assert!(code_wrap_default("message:1", true));
    assert!(!code_wrap_default("ask-markdown:queued-prompt:1", false));
}

impl NativeChatView {
    /// Whether this view (or its retained chat core) holds an unrecorded send that must not be
    /// dropped by warm-pool eviction (GitHub #1050).
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn holds_unrecorded_send(&self) -> bool {
        self.pending_send
            || self.pending_target_move_in_flight
            || self.send_watch.is_some()
            || self.held_send.is_some()
            || self
                .runtime
                .as_ref()
                .is_some_and(|runtime| runtime.holds_unrecorded_send())
    }

    /// A message is being sent or a picture uploads: this view does it, so it has to stay.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn has_work_on_its_way(&self) -> bool {
        self.holds_unrecorded_send() || self.has_unfinished_composer_uploads()
    }

    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn text_view_cache_empty(&self) -> bool {
        self.text_view_cache.borrow().is_empty()
    }

    /// Releases view-only caches when the warm pool pauses a hidden chat view (after 20s off
    /// screen): drops cached `TextViewState` entities (and their background parser tasks),
    /// resolved issue-link strings, style/presentation caches, and non-essential image, Mermaid
    /// and visual layout caches while keeping transcript rows, scroll position, and pinned
    /// preview/composer images intact. Visible rows re-hydrate lazily when shown again.
    #[cfg_attr(ghostex_web, allow(dead_code))]
    pub(crate) fn trim_caches_for_pause(&mut self, cx: &mut gpui::Context<Self>) {
        // Spare a view painted moments ago (for example in the floating sessions panel while its
        // main pane is hidden).
        if self
            .last_render
            .is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(10))
        {
            return;
        }
        self.text_view_cache.borrow_mut().clear();
        self.text_style_cache.borrow_mut().clear();
        self.link_presentations_cache.borrow_mut().clear();
        self.issue_link_memo.borrow_mut().1.clear();
        *self.final_ids.borrow_mut() = None;
        *self.work_cards_by_anchor.borrow_mut() = None;
        *self.quiet_lines_cache.borrow_mut() = None;
        self.visual.clear_pause_caches();
        let page_pictures = self.visual.page_thumbnails.take_pictures();
        self.release_page_pictures(page_pictures, cx);
        self.trim_images_for_pause(cx);
    }

    /// Remeasures only the transcript row whose cached `TextViewState` committed a new async parse
    /// revision, falling back to a list remeasure only if a concurrent splice changed row count.
    fn remeasure_text_view_row(
        &mut self,
        row: Option<super::row_details::RowRef>,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(row) = row {
            if row.main {
                let count = self.list.item_count();
                if row.count == count && row.index < count {
                    self.list.remeasure_items(row.index..row.index + 1);
                } else if count > 0 {
                    self.list.remeasure();
                }
            } else if self.snapshot["subagent"].is_object() {
                let count = self.subagent_list.item_count();
                if row.count == count && row.index < count {
                    self.subagent_list.remeasure_items(row.index..row.index + 1);
                } else if count > 0 {
                    self.subagent_list.remeasure();
                }
            }
        }
        cx.notify();
    }

    /// Whether the transcript row currently being drawn is an actively streaming tail row.
    ///
    /// Non-tail prose rows over 4 KB keep synchronous initial construction so scrolling up into a
    /// long reply never jumps to its top (CDXC:SessionChat 2026-10-08); an actively streaming tail
    /// row parses asynchronously and remeasures only its own row when the parse commits.
    fn is_streaming_tail_row(&self, id: &str, row: Option<super::row_details::RowRef>) -> bool {
        let Some(row) = row else {
            return false;
        };
        if row.index + 1 != row.count {
            return false;
        }
        let streaming_id = ghostex_gx_chat_core::session::constants::STREAMING_ID;
        if let Some(rest) = id.strip_prefix("body:")
            && (rest == streaming_id
                || rest
                    .strip_prefix(streaming_id)
                    .is_some_and(|tail| tail.starts_with(':')))
        {
            return true;
        }
        if row.main {
            self.snapshot["working"] == true || self.snapshot["workingCard"]["working"] == true
        } else {
            self.snapshot["subagent"]["working"] == true
        }
    }

    /// The reader turned wrapping on or off for one fenced block.
    ///
    /// Only that block reflows, so the blocks already on screen keep the reader's place; the choice
    /// in the transcript becomes the default for later transcript blocks, as React remembered in
    /// session-chat-code-wrap.ts (deleted 2026-10-01).
    pub(super) fn set_code_wrap(
        &mut self,
        key: String,
        wrapped: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if !inbox_markdown(&key) {
            self.code_wrap_default = wrapped;
        }
        Arc::make_mut(&mut self.code_wrap).insert(key, wrapped);
        self.list.remeasure();
        cx.notify();
    }

    /// Show a long fenced block whole, or cap it again (`markdown_style::code_block_cap`).
    pub(super) fn set_code_expanded(
        &mut self,
        key: String,
        expanded: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        if expanded {
            Arc::make_mut(&mut self.code_expanded).insert(key);
        } else {
            Arc::make_mut(&mut self.code_expanded).remove(&key);
        }
        self.list.remeasure();
        cx.notify();
    }

    /// Copy as picture from a table's ⋯ menu: the table drawn in the chat's own colours
    /// (`table_picture.rs`), off the UI thread, then put on the clipboard as a PNG.
    pub(super) fn copy_table_picture(&mut self, source: String, cx: &mut gpui::Context<Self>) {
        let p = ChatAppearance::current(&self.snapshot);
        let colors = super::table_picture::PictureColors {
            background: p.background,
            text: p.prose,
            head: p.foreground,
            rule: p.border,
        };
        let font = p.font.clone();
        let task = cx
            .background_executor()
            .spawn(async move { super::table_picture::table_png(&source, colors, &font) });
        cx.spawn(async move |_, cx| {
            if let Some(png) = task.await {
                let _ = cx.update(|cx| {
                    crate::app::helpers::gpui_copy_to_clipboard(
                        ClipboardItem::new_image(&gpui::Image::from_bytes(
                            gpui::ImageFormat::Png,
                            png,
                        )),
                        cx,
                    )
                });
            }
        })
        .detach();
    }

    /// CDXC:SessionChat 2026-10-08 WHY:
    /// User: scrolling up "just above the last message" jumped "to the top of the message above it". gpui's list measures a row once in the overdraw above the viewport and scrolls by that height, and a TextView over 4KB parsed in the background, so its first layout (and every one after its row left the list's drawn range, which drops the view's state) was empty and the long reply was cached a few pixels tall; the first wheel step into it landed near its top. Chat text therefore parses on the UI thread, so a row's first height is its real one.
    pub(super) fn text_view(
        &self,
        id: String,
        content: String,
        references: &Value,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.text_view_toned(id, content, references, p, None, cx)
    }

    /// [`Self::text_view`] for text that has a real twin while Broadcast mode masks it: its code
    /// blocks and links act on the real text (`text_view_look_real`).
    pub(super) fn text_view_real(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let look = TextLook {
            color: p.prose,
            semibold: false,
            size: PROSE_SIZE,
            line_height: PROSE_LINE_HEIGHT,
            arrow: false,
            quiet_links: false,
        };
        self.text_view_look_real(id, content, real, &Value::Null, p, look, cx)
    }

    /// `text_view` in another text colour and semibold (a marked section's label), which keeps
    /// its links, code spans and wrapping.
    pub(super) fn text_view_toned(
        &self,
        id: String,
        content: String,
        references: &Value,
        p: &ChatAppearance,
        label_color: Option<gpui::Hsla>,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let look = TextLook {
            color: label_color.unwrap_or(p.prose),
            semibold: label_color.is_some(),
            size: PROSE_SIZE,
            line_height: PROSE_LINE_HEIGHT,
            arrow: false,
            quiet_links: false,
        };
        self.text_view_look(id, content, references, p, look, cx)
    }

    /// Whether `TextViewCache` holds an entry for `id` whose parsed document has committed at
    /// least one non-empty revision (O(1) check, without materializing `RenderedIndex`).
    pub(super) fn text_view_has_parsed(&self, id: &str, cx: &gpui::App) -> bool {
        self.text_view_cache
            .borrow()
            .entries
            .get(id)
            .is_some_and(|entry| !entry.state.read(cx).rendered_text().source().is_empty())
    }

    /// Cached verbatim Markdown text view for tool call arguments and outputs (`tool_run.rs`),
    /// keeping the parsed `TextViewState` warm in `TextViewCache` across frames and scrolling.
    ///
    /// Scroll-capped tool boxes (`!uncapped`) and actively streaming tail rows parse >4 KB outputs
    /// asynchronously off the UI thread (with capped boxes reserving their fixed scroll-box height
    /// while pending); uncapped historical tool outputs (`uncapped && !streaming_tail`) keep a
    /// synchronous initial frame-1 parse so scrolling upward into them never jumps near their top
    /// (CDXC:SessionChat 2026-10-08), while subsequent frames and updates stay asynchronous.
    pub(super) fn cached_tool_text_view(
        &self,
        id: String,
        content: SharedString,
        style: TextViewStyle,
        color: gpui::Hsla,
        uncapped: bool,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let row = self.detail_rows.borrow().current_row();
        let sync_initial = uncapped && !self.is_streaming_tail_row(&id, row);
        let chat = Some(cx.weak_entity());
        CachedTextView {
            cache: self.text_view_cache.clone(),
            id,
            content,
            sync_initial,
            row,
            chat,
            configure: Some(Box::new(move |base: TextView| {
                base.selectable(true)
                    .style(style)
                    .min_w_0()
                    .text_color(color)
            })),
        }
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn text_view_with_projection(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        projected: bool,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.text_view_toned_with_projection(id, content, real, references, p, None, projected, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn text_view_toned_with_projection(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        label_color: Option<gpui::Hsla>,
        projected: bool,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let look = TextLook {
            color: label_color.unwrap_or(p.prose),
            semibold: label_color.is_some(),
            size: PROSE_SIZE,
            line_height: PROSE_LINE_HEIGHT,
            arrow: false,
            quiet_links: false,
        };
        let real = real.filter(|real| *real != content).map(|real| {
            self.issue_linked_with_projection(SharedString::from(real.to_owned()), projected)
        });
        let content = self.issue_linked_with_projection(SharedString::from(content), projected);
        self.text_view_look_shared(id, content, real, references, p, look, cx)
    }

    /// `text_view` in its own colour and size (both unscaled sizes): a work item ask's
    /// description in the dock and the Work panel, in the quieter colour at its card's size.
    pub(super) fn text_view_look(
        &self,
        id: String,
        content: String,
        references: &Value,
        p: &ChatAppearance,
        look: TextLook,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.text_view_look_real(id, content, None, references, p, look, cx)
    }

    /// [`Self::text_view_look`] for a field that has a real twin (`real<Field>`, gx-chat-core
    /// `transcript/screen_mask.rs`): its code blocks and tables copy their real text.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn text_view_look_real(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        look: TextLook,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let real = real
            .filter(|real| *real != content)
            .map(|real| self.issue_linked(real.to_owned()));
        let content = self.issue_linked(content);
        self.text_view_look_shared(id, content, real, references, p, look, cx)
    }

    /// `real` is the same text as it reads in its field's real twin (gx-chat-core
    /// `transcript/screen_mask.rs`), given only while Broadcast mode is on and the twin differs:
    /// a code block's Copy and a formula's Copy LaTeX take their real text from it.
    #[allow(clippy::too_many_arguments)]
    fn text_view_look_shared(
        &self,
        id: String,
        content: SharedString,
        real: Option<SharedString>,
        references: &Value,
        p: &ChatAppearance,
        look: TextLook,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let real = real
            .filter(|real| *real != content && crate::app::screenshot_mode::screenshot_mode_on())
            .map(|real| (content.clone(), real));
        let header_real = real.clone();
        let links_real = real.clone();
        let header_chat = cx.weak_entity();
        let header_appearance = p.clone();
        let style = self.text_style_cache.borrow_mut().get_or_build(p, &look);
        // CDXC:SessionChat 2026-10-01 DECISION: "For larger tables that flow out of the screen, please add the ability for text to wrap. No need to scroll on VS Code (better)." A table fits the transcript's width: short columns (ids, refs) stay on one line, long ones share the rest and wrap, and it scrolls sideways only when even those floors are wider than the pane (the component's adaptive layout, set in `markdown_style::text_style`). Supersedes the 2026-09-25 capped columns that kept a wide table wider than the pane; cells still always wrap, never collapse.
        let header_id = id.clone();
        let wrap_id = id.clone();
        let wrap_choices = self.code_wrap.clone();
        let wrap_default = code_wrap_default(&id, self.code_wrap_default);
        let wraps = move |block: &gpui_component::text::CodeBlock| {
            wrap_choices
                .get(&super::code_block::wrap_key(&wrap_id, block))
                .copied()
                .unwrap_or(wrap_default)
        };
        let header_wraps = wraps.clone();
        let expanded_blocks = self.code_expanded.clone();
        let cap_id = id.clone();
        let header_expanded = expanded_blocks.clone();
        let scale = p.scale;
        // A Pandoc math span requires at least two `$` delimiters (`$...$` or `$$...$$`); skip
        // math plugin setup for messages containing a single `$` such as `$HOME` or `$PATH`.
        let has_math = content
            .as_bytes()
            .iter()
            .filter(|&&b| b == b'$')
            .nth(1)
            .is_some();
        let math_extensions = has_math.then(|| {
            super::math::extensions(
                look.color,
                look.size,
                p,
                real.as_ref().map(|(_, real)| real.clone()),
            )
        });
        let row_find = self.row_find.clone();
        let link_presentations = self.link_presentations_cache.borrow_mut().get_or_build(
            &self.items,
            &self.snapshot,
            references,
            p,
        );
        let row = self.detail_rows.borrow().current_row();
        let sync_initial = !self.is_streaming_tail_row(&id, row);
        let chat = Some(cx.weak_entity());
        let link_chat = cx.weak_entity();
        let link_appearance = p.clone();
        let configure = move |base: TextView| {
            let view = Self::attach_chat_links(
                base.when_some(row_find, |view, find| view.find(find))
                    .min_w_0()
                    .max_w(gpui::relative(1.0)),
                link_presentations,
                link_appearance,
                link_chat,
                links_real,
            )
            .code_block_actions(move |block, _, _| {
                let long =
                    super::markdown_style::code_block_collapses(block.code().lines().count());
                let expanded = long.then(|| {
                    header_expanded.contains(&super::code_block::wrap_key(&header_id, block))
                });
                super::code_block::header(
                    block,
                    &header_id,
                    header_wraps(block),
                    expanded,
                    header_real.as_ref(),
                    &header_chat,
                    &header_appearance,
                )
            })
            // React's fences scroll sideways until the reader asks for wrapping
            // (session-chat-code-wrap.ts (deleted 2026-10-01)); the native ones follow the same choice.
            .code_block_wrap(wraps)
            .block_frame(super::glide::text_block)
            // A long block's code scrolls under its header until the reader shows it whole.
            .code_block_max_height(move |block| {
                let key = super::code_block::wrap_key(&cap_id, block);
                (super::markdown_style::code_block_collapses(block.code().lines().count())
                    && !expanded_blocks.contains(&key))
                .then(|| {
                    super::markdown_style::code_block_cap(PROSE_LINE_HEIGHT, CODE_PADDING, scale)
                })
            })
            .when_some(math_extensions, |view, ext| view.markdown_extensions(ext))
            .selectable(true)
            .style(style)
            .text_size(px(look.size * scale))
            .line_height(px(look.line_height * scale))
            .text_color(look.color)
            .when(look.semibold, |view| view.font_weight(FontWeight::SEMIBOLD));
            view
        };
        CachedTextView {
            cache: self.text_view_cache.clone(),
            id,
            content,
            sync_initial,
            row,
            chat,
            configure: Some(Box::new(configure)),
        }
        .into_any_element()
    }

    /// `content` with its `#123` references pointing at the project's GitHub issues, or as plain
    /// text when it has no GitHub `origin` (gx-chat-core `transcript/issue_links.rs`, the rule the
    /// phone draws by too). The core marks them in the Markdown it projects; text it never
    /// marked (a work item's ask) gets the same links here. Remembered by text, because a reply
    /// with a reference would otherwise be parsed again on every frame.
    ///
    /// The core's hex colour marks (`transcript/hex_colors.rs`, which the phone draws its swatches
    /// from) go back to the text they wrapped: this view's text code finds the colours itself and
    /// draws their swatches as it did before the rule moved into the core.
    fn issue_linked(&self, content: String) -> SharedString {
        self.issue_linked_with_projection(SharedString::from(content), false)
    }

    fn issue_linked_with_projection(&self, content: SharedString, projected: bool) -> SharedString {
        use ghostex_gx_chat_core::transcript::hex_colors::COLOR_LINK_SCHEME;
        use ghostex_gx_chat_core::transcript::issue_links::{
            ISSUE_LINK_SCHEME, resolve_desktop_links,
        };
        if !content.contains('#') {
            return content;
        }
        // Projected message bodies already have every linkable `#123` marked as `ghostex-issue:`
        // and every hex colour marked as `ghostex-color:`. Skip parsing altogether when neither
        // mark appears (e.g. headings or `#123` inside code blocks).
        if projected && !content.contains(ISSUE_LINK_SCHEME) && !content.contains(COLOR_LINK_SCHEME)
        {
            return content;
        }
        let base = self.issue_link_base.as_deref();
        let mut memo = self.issue_link_memo.borrow_mut();
        if memo.0.as_deref() != base {
            *memo = (base.map(str::to_string), Default::default());
        }
        if let Some(linked) = memo.1.get(content.as_str()) {
            return linked.clone();
        }
        let linked = match resolve_desktop_links(content.as_str(), base, !projected) {
            std::borrow::Cow::Borrowed(_) => content.clone(),
            std::borrow::Cow::Owned(resolved) => SharedString::from(resolved),
        };
        if memo.1.len() >= 512 {
            memo.1.clear();
        }
        memo.1.insert(content.as_str().to_owned(), linked.clone());
        linked
    }

    /// A chat Markdown view's links: `#123` to the project's GitHub issues (`issue_linked`), the reference pills of
    /// `references` (a message's `markdownReferences`), and a click that opens a link the way the
    /// transcript does (`openMarkdownLink`, or the link menu on a right press).
    pub(super) fn chat_links(
        &self,
        view: TextView,
        references: &Value,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> TextView {
        let presentations = self.link_presentations_cache.borrow_mut().get_or_build(
            &self.items,
            &self.snapshot,
            references,
            p,
        );
        Self::attach_chat_links(view, presentations, p.clone(), cx.weak_entity(), None)
    }

    /// `real` is the view's text and its real twin while Broadcast mode masked it: a link opens,
    /// copies and finds its pill by its real address (`real_link`).
    fn attach_chat_links(
        view: TextView,
        references: super::markdown_links::PresentationsMap,
        command_appearance: ChatAppearance,
        chat: gpui::WeakEntity<Self>,
        real: Option<(SharedString, SharedString)>,
    ) -> TextView {
        // Every link of the view resolves through one parse of both texts (`RealLinks`).
        let real_links = std::sync::OnceLock::new();
        let real_href = std::sync::Arc::new(move |href: &str| -> String {
            real.as_ref()
                .and_then(|(shown, real)| {
                    real_links
                        .get_or_init(|| {
                            ghostex_gx_chat_core::transcript::real_selection::RealLinks::new(
                                shown, real,
                            )
                        })
                        .get(href)
                })
                .unwrap_or_else(|| href.to_owned())
        });
        let presentation_href = real_href.clone();
        let click_href = real_href.clone();
        let menu_href = real_href;
        let menu_chat = chat.clone();
        view.link_presentation(move |href, label| {
            let href = &*presentation_href(href);
            let found = if references.is_empty() {
                None
            } else {
                references
                    .get(&(href.to_owned(), label.to_owned()))
                    .cloned()
            };
            found.or_else(|| {
                super::run_command::inline_presentation(href, label, &command_appearance)
            })
        })
            .on_link_click(move |href, event, window, cx| {
                // Only a primary click opens a link; a right press opens the link menu below.
                if !event.standard_click() {
                    return;
                }
                let href = &*click_href(href);
                // A Q-tag pill on its own one-click question answers it there instead of jumping.
                if let Some(tag) = super::open_questions::here_tag(href) {
                    let at = event.position();
                    let _ = chat.update(cx, |chat, cx| {
                        chat.open_question_reply(None, tag, at, window, cx)
                    });
                    return;
                }
                if super::run_command::handle_link_press(href, &chat, cx) {
                    return;
                }
                let _ = chat.update(cx, |chat, cx| {
                    // A Q-tag pill naming a page card drawn here opens it at once (`open_tag_page`).
                    if let Some(tag) =
                            ghostex_gx_chat_core::questions::open_questions::link_tag(href)
                        && chat.open_tag_page(tag, cx)
                    {
                        return;
                    }
                    chat.invoke(
                        json!({"type":"openMarkdownLink","href":href,"external":event.modifiers().shift}),
                        cx,
                    )
                });
            })
            .on_link_secondary_click({
                let menu = super::markdown_links::secondary_click(menu_chat);
                move |href, modifiers, window, cx| menu(&menu_href(href), modifiers, window, cx)
            })
    }

    /// `real` is the same segment of the field's real twin (`paired_segments`), while Broadcast
    /// mode is on.
    #[allow(clippy::too_many_arguments)]
    fn segment(
        &self,
        id: &str,
        index: usize,
        segment: &Segment,
        real: Option<&Segment>,
        references: &Value,
        p: &ChatAppearance,
        projected: bool,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        match segment {
            Segment::Markdown(content) => self.text_view_with_projection(
                format!("{id}:{index}"),
                content.clone(),
                match real {
                    Some(Segment::Markdown(real)) => Some(real.as_str()),
                    _ => None,
                },
                references,
                p,
                projected,
                cx,
            ),
            Segment::Table(source) => {
                let real = match real {
                    Some(Segment::Table(real)) => Some(real.as_str()),
                    _ => None,
                };
                let key = format!("{id}:{index}");
                div()
                    .group(TABLE_GROUP)
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(2.0 * s))
                    .child(self.text_view_with_projection(
                        key.clone(),
                        source.clone(),
                        real,
                        references,
                        p,
                        projected,
                        cx,
                    ))
                    .child(table_actions(
                        key.clone(),
                        source.clone(),
                        real.map(str::to_string),
                        self.chat_menu_is_open(TABLE_MENU_TRIGGER)
                            && self.table_menu.as_deref() == Some(key.as_str()),
                        p,
                        cx,
                    ))
                    .into_any_element()
            }
            Segment::Mermaid(fence) => {
                let real = match real {
                    Some(Segment::Mermaid(real)) => Some(real.as_str()),
                    _ => None,
                };
                self.mermaid_card(format!("{id}:{index}"), fence, real, p, cx)
            }
            Segment::Visual(fence) => {
                let real = match real {
                    Some(Segment::Visual(real)) => Some(real.as_str()),
                    _ => None,
                };
                self.visual_card(format!("{id}:{index}"), fence, real, p, cx)
            }
            Segment::Questions { id: form, fence } => {
                let real = match real {
                    Some(Segment::Questions { fence: real, .. }) => Some(real.as_str()),
                    _ => None,
                };
                let card = self.question_form(form, fence, real, p, cx);
                self.open_question_frame(Some(form), card, p)
            }
            // The air around an inline picture is the picture's own margin, exactly as React's
            // frame carries it, so the row itself adds nothing between a word and the picture
            // beside it. It wraps because a sentence with two pictures in it still has to fit the
            // transcript's width.
            Segment::Flow(parts) => {
                let rtl = parts.iter().find_map(|item| match item {
                    FlowPart::Text(content) => {
                        Some(gpui_component::text::is_rtl_paragraph(content))
                    }
                    FlowPart::Image(_) => None,
                }) == Some(true);
                div()
                    .flex()
                    .flex_wrap()
                    .when(rtl, |row| row.flex_row_reverse())
                    .items_center()
                    .w_full()
                    .min_w_0()
                    .children(parts.iter().enumerate().map(|(part, item)| {
                        match item {
                            // The words either side of the picture have to be allowed to shrink below
                            // their own longest line, or a sentence with a picture in it runs past the
                            // bubble's edge instead of wrapping inside it.
                            FlowPart::Text(content) => div()
                                .min_w_0()
                                .child(self.text_view(
                                    format!("{id}:{index}:{part}"),
                                    content.clone(),
                                    references,
                                    p,
                                    cx,
                                ))
                                .into_any_element(),
                            FlowPart::Image(image) => {
                                self.inline_image(&format!("{id}:{index}:{part}"), image, p, cx)
                            }
                        }
                    }))
                    .into_any_element()
            }
            Segment::Strip(strip) => self.picture_strip(&format!("{id}:{index}"), strip, p, cx),
            Segment::Answers { depth, mark } => {
                self.inline_answers(&format!("{id}:{index}"), mark, *depth, p, cx)
            }
            Segment::Section {
                meta,
                all_children,
                rest_children,
            } => {
                let key = format!("{id}:{index}");
                let (real_meta, real_all, real_rest) = match real {
                    Some(Segment::Section {
                        meta,
                        all_children,
                        rest_children,
                    }) => (
                        Some(meta),
                        Some(all_children.as_slice()),
                        Some(rest_children.as_slice()),
                    ),
                    _ => (None, None, None),
                };
                let draw = |children: &[Segment], real: Option<&[Segment]>| -> Vec<AnyElement> {
                    let real = paired_segments(children, real);
                    children
                        .iter()
                        .enumerate()
                        .map(|(child, segment)| {
                            self.segment(
                                &key,
                                child,
                                segment,
                                real.map(|real| &real[child]),
                                references,
                                p,
                                projected,
                                cx,
                            )
                        })
                        .collect()
                };
                let style = p.marked_sections;
                let look = super::marked_sections::look(p);
                if style.draws_first_line(look.emoji) {
                    let real_first = real_meta.and_then(|meta| style.first_line_text(meta));
                    let first = style.first_line_text(meta).map(|first| {
                        self.text_view_with_projection(
                            format!("{key}:first"),
                            first,
                            real_first.as_deref(),
                            references,
                            p,
                            projected,
                            cx,
                        )
                    });
                    // The label is Markdown too: a marked heading's label is the whole heading,
                    // with its links and code spans, and it wraps like any paragraph.
                    let label = style.label_color(meta, &look).map(|color| {
                        self.text_view_toned_with_projection(
                            format!("{key}:label"),
                            meta.label_markdown.clone(),
                            real_meta.map(|meta| meta.label_markdown.as_str()),
                            references,
                            p,
                            Some(color),
                            projected,
                            cx,
                        )
                    });
                    super::marked_sections::section(
                        style,
                        meta,
                        label,
                        first,
                        draw(rest_children, real_rest),
                        &look,
                    )
                } else {
                    super::marked_sections::section(
                        style,
                        meta,
                        None,
                        None,
                        draw(all_children, real_all),
                        &look,
                    )
                }
            }
            Segment::Alert { kind, children } => {
                let real = paired_segments(
                    children,
                    match real {
                        Some(Segment::Alert { children, .. }) => Some(children.as_slice()),
                        _ => None,
                    },
                );
                let (label, icon, accent) = alert_style(kind, p.light);
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap(px(4.8 * s))
                    .border_l(px(2.0 * s))
                    .border_color(accent.opacity(0.7))
                    .pl(px(12.8 * s))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0 * s))
                            .text_color(accent)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                svg()
                                    .path(icon)
                                    .size(px(15.0 * s))
                                    .text_color(accent)
                                    .flex_shrink_0(),
                            )
                            .child(label),
                    )
                    .children(children.iter().enumerate().map(|(child, segment)| {
                        self.segment(
                            &format!("{id}:{index}"),
                            child,
                            segment,
                            real.map(|real| &real[child]),
                            references,
                            p,
                            projected,
                            cx,
                        )
                    }))
                    .into_any_element()
            }
        }
    }

    /// One message body, as the transcript renders it (runs raw-HTML escaping for cards/notices
    /// that did not go through `gx-chat-core::transcript::native_markdown`). `real` is the field's
    /// real twin (`real<Field>`, gx-chat-core `transcript/screen_mask.rs`): its code blocks, tables
    /// and diagrams copy their real text.
    pub(super) fn rich_markdown_real(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.marked_markdown(id, content, real, references, p, true, false, cx)
    }

    /// One message body already projected by `gx-chat-core::transcript::native_markdown`, skipping
    /// redundant UI-thread raw-HTML escaping and bare-issue parsing. `real` is the body's real twin
    /// (`realText`) while Broadcast mode masked it.
    pub(super) fn rich_markdown_projected(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.marked_markdown(id, content, real, references, p, true, true, cx)
    }

    /// A prompt somebody sent: its pictures stay small thumbnails (see `parse`).
    pub(super) fn prompt_markdown(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.marked_markdown(id, content, real, references, p, false, false, cx)
    }

    /// A prompt already projected by `gx-chat-core::transcript::native_markdown_with_mentions`.
    pub(super) fn prompt_markdown_projected(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        self.marked_markdown(id, content, real, references, p, false, true, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn marked_markdown(
        &self,
        id: String,
        content: String,
        real: Option<&str>,
        references: &Value,
        p: &ChatAppearance,
        strips: bool,
        projected: bool,
        cx: &gpui::Context<Self>,
    ) -> AnyElement {
        // The field's real twin, only while Broadcast mode is on and it differs from what is drawn.
        let real = real
            .filter(|real| *real != content && crate::app::screenshot_mode::screenshot_mode_on())
            .map(str::to_owned);
        // Card and notice text reaches this without the core's message pass; core-projected
        // message bodies already passed through `escape_raw_html` in `gx-chat-core`.
        let escape = |text: String| {
            if projected {
                SharedString::from(text)
            } else {
                escaped_raw_html(text)
            }
        };
        let content = escape(content);
        let real = real.map(escape);
        if !content.contains('\u{E000}') {
            let linked = self.issue_linked_with_projection(content, projected);
            let look = TextLook {
                color: p.prose,
                semibold: false,
                size: PROSE_SIZE,
                line_height: PROSE_LINE_HEIGHT,
                arrow: false,
                quiet_links: false,
            };
            let real = real.map(|real| self.issue_linked_with_projection(real, projected));
            return self.text_view_look_shared(id, linked, real, references, p, look, cx);
        }
        let segments = parsed_segments(content.as_str(), strips);
        if segments.is_empty() {
            return self.text_view_with_projection(
                id,
                String::new(),
                None,
                references,
                p,
                projected,
                cx,
            );
        }
        let real_segments = real.map(|real| parsed_segments(real.as_str(), strips));
        let real = paired_segments(&segments, real_segments.as_deref().map(Vec::as_slice));
        div()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap(px(super::markdown_style::paragraph_gap(p)))
            .children(segments.iter().enumerate().map(|(index, segment)| {
                let real = real.map(|real| &real[index]);
                let drawn = self.segment(&id, index, segment, real, references, p, projected, cx);
                match segment {
                    // Its paragraphs glide by themselves.
                    Segment::Markdown(_) => drawn,
                    _ => super::glide::part(&format!("{id}:{index}"), drawn),
                }
            }))
            .into_any_element()
    }
}

#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests {
    use super::*;
    use gpui::{Render, TestAppContext, VisualTestContext};

    thread_local! {
        /// How often [`seeded_text_view_state`] did not find the state the view parsed.
        pub(super) static SEEDED_STATE_MISSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The reply from issue #1654 (about 4.6 KB of Markdown, past the 4 KB synchronous parse).
    const LONG_REPLY: &str = include_str!("fixtures/long_reply_issue_1654.md");

    struct Probe {
        cache: Rc<RefCell<TextViewCache>>,
        content: SharedString,
    }

    impl Probe {
        fn new(content: &str) -> Self {
            Self {
                cache: Rc::default(),
                content: SharedString::from(content.to_owned()),
            }
        }
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
                .w(px(900.))
                .child(
                    div()
                        .debug_selector(|| "reply-body".into())
                        .child(CachedTextView {
                            cache: self.cache.clone(),
                            id: "row-1/text".into(),
                            content: self.content.clone(),
                            sync_initial: true,
                            row: None,
                            chat: None,
                            configure: Some(Box::new(|view: TextView| view.selectable(true))),
                        }),
                )
        }
    }

    fn body_height(cx: &mut VisualTestContext) -> f32 {
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.run_until_parked();
        f32::from(
            cx.debug_bounds("reply-body")
                .expect("the reply body")
                .size
                .height,
        )
    }

    #[gpui::test]
    fn a_long_reply_keeps_its_height_after_the_first_frame(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        assert!(LONG_REPLY.len() > MAX_SYNC_TEXT_VIEW_BYTES);
        let (_, cx) = cx.add_window_view(|_, _| Probe::new(LONG_REPLY));
        let first = body_height(cx);
        assert_eq!(
            SEEDED_STATE_MISSES.with(std::cell::Cell::get),
            0,
            "the cache did not find the state the first frame parsed"
        );
        let heights: Vec<f32> = std::iter::once(first)
            .chain((0..3).map(|_| body_height(cx)))
            .collect();
        for height in &heights {
            assert!(*height > 400.0, "the reply body collapsed: {heights:?}");
        }
    }

    #[gpui::test]
    fn a_long_reply_that_streamed_in_keeps_its_height(cx: &mut TestAppContext) {
        cx.update(gpui_component::init);
        let (probe, cx) = cx.add_window_view(|_, _| Probe::new(""));
        let mut cut = 0;
        while cut < LONG_REPLY.len() {
            cut = (cut + 97).min(LONG_REPLY.len());
            while !LONG_REPLY.is_char_boundary(cut) {
                cut += 1;
            }
            let part = SharedString::from(LONG_REPLY[..cut].to_owned());
            probe.update(cx, |probe, cx| {
                probe.content = part;
                cx.notify();
            });
            body_height(cx);
        }
        let settled: Vec<f32> = (0..3).map(|_| body_height(cx)).collect();
        for height in &settled {
            assert!(
                *height > 400.0,
                "the streamed reply body collapsed: {settled:?}"
            );
        }
    }
}
