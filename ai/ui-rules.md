---
trigger: model_decision
description: "Read before you add or change anything a user sees in Ghostex: layout, menus, controls, cards, any wording."
paths:
  - "apps/desktop/src/app/native_*/**"
  - "apps/desktop/src/app/window/**"
  - "apps/desktop/src/app/islands/**"
  - "apps/desktop/src/app/render/**"
  - "apps/desktop/src/app/drag_resize/**"
  - "apps/desktop/src/app/focus/**"
  - "apps/desktop/src/app/workarea/**"
  - "apps/desktop/src/app/titlebar/**"
  - "apps/desktop/native/macos/**"
  - "apps/mobile/app/src/**"
---

# UI rules: layout, floating pieces, shared controls, wording

Read this before you add or change anything a user sees. The phone follows the desktop: `ai/phone-apps.md`. Mockups: `ai/ux-mockups.md`.

## Wording

- **Card and notice wording** (user decision 2026-11-03): a card's title says what happened in 2 to 6 words; then at most two plain sentences: what happened, what to do. Buttons say what they do. No internal words (session, conversation, turn, transcript, composer, delivery, provider). Raw output only behind Details or Terminal view.
- **Text people read** (user decision 2026-12-24, from about 30 texts they reviewed one by one, Q2497 "add"): every card, line, tooltip, setting and error on every surface follows these.
  1. Cards and lines in the chat are short: what happened or what to do, and the reason. Say each thing once.
  2. A card that pops up to suggest something says why it shows now and why the suggestion helps, even if that takes a third sentence. "It saves a lot of usage." alone was "waay too simple". The user's pick (Q2520): "This chat is long and has been sitting for a while, so Claude has to read all of it again. Compact first, and from then on it reads only a short summary. That saves a lot of usage."
  3. Text behind an i can explain how it works. Start with what it does and why someone would want it, then what it needs and which other setting changes it.
  4. Leave out what nobody can use: how a number was worked out, commands the person never types, internal names (say Ghostex server, not gxserver).
  5. Longer than about three sentences: two parts with an empty line between.
  6. Don't shorten a text that already works.

### UI copy names menu paths that exist

Any text a user reads (popups, tooltips, notices, toasts, tips, the Ghostex guide, CLI help, the phone) that points at a menu, row or button ("Open X > Y", "under Z in the menu") must name a path that exists today. Check the menu builders first (the sidebar's menu is `more_menu` in `packages/gx-core/src/sidebar_menu/navigation.rs`), and `rg` the old label across desktop, phone, guides and catalogs when a menu is renamed, moved or removed.

## Show each thing once

Never show the same action or the same piece of information twice in one view. If a chip already opens an issue, the expanded card doesn't add an "Open issue #433" button as well: make the chip the button, or hide the chip while the button shows. The same goes for cards, menus, headers, pills, toasts and notices, on every surface (user, 2026-11-06: "we shouldn't show same button/info twice like this").

## Anything that floats

- **Anything that floats over content is drawn inside its window, over the theme's blurred artwork** (user decision 2026-11-29, floating-windows survey Q228 "blurred art", Q229 "picture", Q230 "inside"): tooltips, hover action bars, popovers, menus, dialogs and every other app modal, and the chat's floating buttons draw inside the window they belong to, never in a window of their own just to look see-through. Over an art theme they paint the shared backdrop (`floating_glass_backdrop` in `apps/desktop/src/app/helpers/floating_glass.rs`: the artwork's blurred copy lined up with the artwork, then the piece's own colour), which must read as clearly as the sidebar's tooltip; without an artwork they take their solid colour, never a faint or barely tinted fill that lets the text underneath show through. A web page a piece covers is hidden behind a recent picture of it, and a menu that does not fit stays inside the window, flipped or shrunk. Some old pieces still open windows of their own until their move lands.

## Native layout and hit-testing discipline

Lay out interactive regions (GPUI views, web pages, native views, terminals, the sidebar, panes and dividers) as non-overlapping sibling or child frames. Do not solve click, drag, hover, or focus bugs by stacking transparent views, extending webviews under native chrome, adding broad parent/window hit-test routing, or hiding overlap between interactive regions. Use real, exact native views for interactive boundaries such as splitters and sidebar dividers: make the visible divider itself the grab target rather than adding invisible overlap, and keep visual-only chrome non-interactive.

Before adding any `hitTest` override, NSWindow pre-dispatch mouse routing, synthetic coordinate rerouting, invisible interactive overlay, or intentional overlap between interactive regions, stop, explain to the user why strict normal layout cannot solve it, and get explicit confirmation. Native windows stay only for what must leave the main window: the capture tool, pop-out windows, New Window, the setup window, the macOS permission guide and menu bar panel, and Settings (user decision 2026-12-05: a window of its own the user moves anywhere, which closes only on its X; CDXC:Settings 2026-12-05 in `apps/desktop/src/app/window/settings_modal/shell.rs`). Never use main-window transparent webview overlays or root-level hit-test shields for any of this.

## Shared UI controls: one component per control kind

Some controls are deliberately owned by a single shared component so every surface renders the same thing. Use them instead of hand-rolling a lookalike out of buttons, and change the shared component when the look must change:

- **Segmented single-select** ("pick exactly one of N": Sidebar version, Preset, Add Worktree mode, Automate schedule/execution): `modal_segmented_control` / `modal_bordered_segmented_control` in `apps/desktop/src/app/window/native_modal_kit/segmented_and_rail.rs`, the stock shadcn ButtonGroup shape with a highlighted fill on the selected segment.
- **Toggle switch**: `modal_switch` in `apps/desktop/src/app/window/native_modal_kit/controls.rs`, one shape app-wide. Don't reintroduce per-surface pill overrides.
- **A computer is always picked from one dropdown** (user, 2026-12-27, "must be dropdown cuz some ppl will have lots of machines"): `computer_dropdown` (`settings_modal/fields/computer_dropdown.rs`) on the desktop and in the browser, on the phone a button that opens `ActionSheet` with `machineId` on its rows (icon, name, search from 9 computers). Never a row of buttons, tabs or chips, one per computer. A list stays only where every computer is shown at once on purpose (Settings › Devices) or several are ticked (the sidebar's Sort & Filter › Computers).
- **A project is always picked from one picker** (user, 2027-01-01, "make it shorter please and with a filter bar for project names / always use this new one"): a filter field that takes what is typed, a limited height that scrolls inside, Escape back, and the end of the folder for two projects of one name. In a menu `project_picker_rows` (`packages/gx-core/src/sidebar_menu/project_picker.rs`), in a dialog `ModalProjectPicker` (`native_modal_kit/project_picker.rs`), above the chat box `native_chat/draft_project_picker.rs`.
- **Pairing and approval codes are always boxes:** `pairing_code_boxes` (`native_modal_kit/pairing_code.rs`) on the desktop and in the browser, `PairingCode` (`src/components/security/`) on the phone, `code_boxes.rs` in the terminal. Never words; a PIN is text only in a one-line message with no room for boxes, such as an error line (user, 2026-12-26, "we should never use these words we should show a code instead"). Words show only while one side has a Ghostex older than 13.7.0, with a line saying to update it.
- **Switch rows toggle from anywhere on the row** (user, 2026-11-06: "allow clicking in the center of any toggle bar or on it's title to toggle it (not just the toggle button itself)"): a row that pairs a title with a switch makes the whole row the click target, with a pointer cursor and a hover wash. Desktop: `SwitchRowExt::switch_row_press` (native_modal_kit/controls.rs) for `modal_panel_row` and hand-built rows; Settings' `switch_control`/`small_switch_control` return a `SwitchControl` that `setting_row` and `toggle_field_with` turn into a row-wide toggle (`toggle_from_row` wraps a row built elsewhere). The switch and other controls in the row (`stopping_press`, `click_shield`) stop the click, so pressing the switch toggles once. Phone: `SwitchRow` in `apps/mobile/app/src/components/common/SwitchRow.tsx`. A new switch row must use these, not a switch-only click target.
- **Settings rows that depend on another setting are hidden while it is off** (user, 2026-11-14, Q3107 "Also fix existing ones now"; extends CDXC:Settings 2026-09-11 in `apps/desktop/src/app/window/settings_modal/tabs/general/sidebar.rs`): a setting that only matters when another switch or choice is on is not shown while that parent is off, on the desktop, the web build and the phone. Never greyed out, never shown as normal. Desktop dependent rows take the `↳` prefix (`RowSpec::dependent()`). Exceptions need their own decision comment (Ask for a tag when parking, 2026-09-12).
- **Context menu**: the sessions sidebar's right-click menu (`apps/desktop/src/app/native_sidebar/menus.rs`) is the reference for every context menu and ⋯ menu in the app: its surface, rows, icons, hover, spacing and submenus. Reuse its builder instead of styling a new one, and never give a menu a black or near-black fill (user, 2026-11-06: "the context menu in the sidebar is the one we should imitate in the rest of the app").
- **Menu buttons toggle, everywhere** (user decision 2026-12-27, "always !! eveyrwhere in ghsotex!!"): the second click on any button that opens a menu, dropdown, picker or floating card closes it and never opens it again with that same click; a click on another menu's button swaps them in one click. The shared openers do it; for a menu of your own follow `apps/desktop/src/app/window/menu_press.rs`, never a time limit.
- **Focus ring**: text fields, text areas and field-shaped controls (selects, number boxes, filter boxes) in every modal, dialog, Settings page and the Board look like the search boxes: focused, they show only their 1px border in the muted text colour, with no ring, glow, tint or theme Focus ring colour (user decision 2026-12-11, "I don't want this blueish glow at all"; CDXC:DesignSystem 2026-12-11 on `ui_focus_ring` in `native_modal_kit/scale.rs`). The ring (3px at `ring-ring/20` plus `border-ring`, the chat composer's) stays only on focusable buttons and rows after keyboard use; never raise it to `ring-ring/50` or `/30`. Surfaces that deliberately have no ring (the modal tab rails) stay ringless.
- **Times of day** follow Settings > General > Time format, `1:30 PM` (the default) or `13:30` (user decision 2026-12-31, "please everywhere set it to show pm not 24h"; CDXC:TimeFormat 2026-12-31 in `packages/i18n/src/clock.rs`): `helpers::clock::moment` on the desktop and in the browser, `clock_text::moment` in gxserver and the CLI (`"%b %-d {time}"`), `ClockFormat::clock` in the chat core, `src/time/clock.ts` on the phone, `__gxClock` in a Live page's own parts. Never your own `%H:%M`, `%p` or `toLocaleTimeString`; `cargo xtask typecheck` refuses the Rust ones (a machine form says `machine-time: <why>` on the line above). A time field reads both ways of typing. ISO times, JSON, logs, file names, the database and command input keep their form.
- **Smallest text**: nothing in the desktop app, the web build or the phone is smaller than 11px (`UI_TEXT_MIN` in `native_modal_kit/scale.rs`; 11 on the phone, `GhostexUiScale.textMin`), times the area's zoom; small text otherwise keeps the size it was designed at (user decision 2026-12-12, "back as before, nothing under 11px"). Grow a badge to fit instead of shrinking its number under it, and `cargo xtask typecheck` fails on a literal text size under it.
