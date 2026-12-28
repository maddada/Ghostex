# Ghostex GPUI Architecture Overview

<!--
CDXC:RepoStructure 2026-06-24-21:16:
This document explains the technology used by each GPUI prototype surface so future work can preserve the intended split: GPUI owns native shell layout, chrome, and composited terminal rendering, CEF owns React/web surfaces, and AppKit shims bridge platform services.
-->

This folder contains the macOS-first GPUI prototype for Ghostex. The short version is:

- **GPUI/Rust** owns the native app shell: titlebar, panes, tabs, split layout, resize handles, drag/drop, focus bookkeeping, persistence, and OS menus.
- **CEF/Chromium** owns embedded web surfaces: the React sidebar, Browser pages, Kanban, Manage, and the shared React app-modal host.
- **GPUI + libghostty-vt** own terminal process state and composited terminal rendering on every OS.
- **AppKit Objective-C shims** provide the platform glue that GPUI/CEF need on macOS.
- **gxserver** is the live project/session/sidebar data source used by the CEF sidebar and many modal/settings actions.

## Main runtime shape

```text
GPUI window
├─ GPUI titlebar
├─ CEF React sidebar
├─ GPUI sidebar resize divider
└─ GPUI workspace column
   ├─ Agents / Source / Browser / Kanban / Manage workarea
   └─ optional command pane
```

The core rule is that **GPUI owns layout boundaries**. CEF child views are positioned only inside normal GPUI layout slots after GPUI measures those slots; terminal elements participate directly in the GPUI layout tree.

## Important folders and files

- `gpui/src/main.rs` — main GPUI shell, models, render tree, actions, menus, focus, CEF surface ownership, terminal surface orchestration, settings/modal glue.
- `gpui/src/cef/macos.rs` — cef-rs wrapper, CEF initialization, browser child view wrapper, process-message/V8 bridge installation, popup and metadata handlers.
- `gpui/src/terminal_ghostty_surface/` — reads the terminal config (fonts, colors, metrics) for the composited terminal on macOS.
- `gpui/src/terminal_gpui_engine.rs` / `gpui/src/terminal_element.rs` — the libghostty-vt terminal engine and the GPUI element that draws it.
- `gpui/src/shared_settings.rs` — focused GPUI shared settings service and supported settings parsing.
- `gpui/native/macos/*.m` — Objective-C AppKit shims for CEF, notifications, and keychain.
- `gpui/sidebar/*.tsx` / `gpui/sidebar/*.ts` — CEF React entrypoints and TypeScript runtime/bridge adapters.
- `gpui/vite.config.ts` — Vite build for self-contained CEF HTML entries.
- `gpui/scripts/build-macos-app.sh` — macOS `.app` packager for the GPUI prototype.

## Component technology

### Titlebar

**Technology:** GPUI/Rust + SVG assets + gpui-component PopupMenu/NativeMenu surfaces.

Main code:

- `gpui/src/main.rs`
- `gpui/assets/titlebar/*.svg`

The titlebar is GPUI-owned. It renders the project label, sidebar toggle, workarea switcher, Open In, Resources, Keep Awake, actions, and Settings controls. Git, Actions, Open In, Tips, and Resources use GPUI-rendered `gpui_component::menu::PopupMenu` surfaces in non-activating popup windows; OS utility menus continue to use `gpui_component::native_menu::NativeMenu`.

### Sidebar

**Technology:** native GPUI renderer fed by the Rust store (`packages/gx-core`).

Main code:

- `apps/desktop/src/app/native_sidebar/` (drawing and input)
- `apps/desktop/src/app/gx_store/` (the store, its gxserver calls through `gx_rpc`, and the actions)
- `packages/gx-core/` (the rules)

The React sidebar in CEF was deleted on 2026-09-21 and the QuickJS app runtime that fed it on 2026-09-25; the desktop runs no JavaScript outside its CEF pages.

### Agents terminal panes

**Technology:** GPUI pane/tab chrome + libghostty-vt terminal state + GPUI TerminalElement rendering.

Main code:

- `gpui/src/main.rs`
- `gpui/src/terminal_gpui_engine.rs`
- `gpui/src/terminal_element.rs`
- `gpui/src/terminal_model.rs`
- `gpui/src/ghostty_vt.rs`

GPUI renders the Agents workspace tree and the terminal itself: panes, tab bars, split handles, placeholders, drag/drop, close-confirm UI, focus chrome, text, cursor, selection, and terminal effects. libghostty-vt supplies terminal parsing/state while TerminalElement paints it as a normal GPUI child on every OS.

Non-running states such as sleeping, mounting, restored/unmounted, failed-startup, popped-out, and missing sessions stay as GPUI placeholder cards. Running selected terminal slots create or reattach composited engine records from the same explicit launch-payload boundaries.

### Command pane terminals

**Technology:** GPUI bottom panel + the same Ghostty/AppKit terminal pipeline as Agents, isolated by command-specific ids.

Main code:

- `gpui/src/main.rs`
- shared terminal modules listed above

The command pane is a separate GPUI model and render tree from Agents. It can be pinned, floating, or collapsed, and it has its own tab groups and horizontal splits. Running command terminals use the same composited terminals through command-specific mount slot keys, so command terminal state does not enter Agents workspace maps.

### Browser panes

**Technology:** GPUI Browser chrome + CEF/Chromium page surfaces.

Main code:

- `gpui/src/main.rs`
- `gpui/src/cef/macos.rs`
- `gpui/native/macos/GpuiCefAppKitHooks.m`

GPUI owns Browser tabs, split panes, toolbar, address field, history menus, profile UI, feedback-tool buttons, and drag/drop. Loaded Browser tabs own `CefSurface` entities. `CefSurface` wraps a `CefBrowser`, and `CefElement` positions the CEF child view inside the GPUI body slot during prepaint.

CEF callbacks update runtime tab metadata such as address, page title, favicon URL, and popup/window-open requests. Browser shell state persists only sanitized URL/title-derived data; live CEF page state is runtime-only.

### Source workarea

**Technology:** GPUI CEF/code-server runtime path with placeholder loading/error states.

Main code:

- `gpui/src/main.rs`

Source has strict readiness and mount-request contracts plus an app-owned shared code-server runtime owner. When the selected Source workarea is awake, GPUI launches the macOS-compatible `Web/code-server` runtime on `127.0.0.1:3775`, waits for `/healthz`, then creates the normal-layout Source `CefSurface` from the explicit sidebar project folder URL. It does not accept renderer-provided URLs or fallback mounts.

### Kanban workarea

**Technology:** native GPUI views (`src/app/native_kanban/`, `src/app/native_automate/`). The React Kanban/tasks page and its `kanban.html` entry were deleted on 2026-09-30.

### Manage workarea

**Technology:** existing React Manage page inside CEF + Rust-owned project/file bridge.

Main code:

- `gpui/manage.html`
- `gpui/sidebar/manage-main.tsx`
- `gpui/sidebar/project-workarea-cef-bridge.ts`
- `gpui/src/main.rs`

Vite emits `manage.html`. Rust creates a project-scoped CEF surface when Manage is available and active. Manage file requests leave the renderer only through fixed bridge functions and are handled by Rust-side project/file policy code instead of trusting arbitrary renderer paths.

### App modals: Settings, Quick Access, Agents Hub, Onboarding and the rest

**Technology:** native GPUI child windows.

Main code:

- `src/app/native_app_modal_lifecycle.rs` (`try_open_native_app_modal`, one arm per modal kind)
- `src/app/window/` (each modal's view)

Every built-in app modal is a native GPUI window; the React modal host (`modal-host.html`) was deleted on 2026-10-01. The only app modal that still loads a CEF page is an extension modal: `open_gpui_app_modal_window_inner` (`src/app/modals/modal_window.rs`) opens a child window (`src/app/window/modal_host.rs`) with the extension's own page and the extension bridge.

### Prompt editor

**Technology:** external `GhostexEditor.app`, launched by the `ghostex` CLI.

The Ctrl+G Monaco prompt editor is no longer hosted inside GPUI or the shared app-modal CEF window. GPUI only advertises the `--prompt-editor monaco` attach capability when shared settings select Monaco and the standalone `GhostexEditor.app` executable is resolvable on the local machine. The CLI owns launching that app and the status-file handshake.

## CEF bridge model

CEF bridge code is intentionally fixed-function rather than generic IPC.

Examples:

- Sidebar bridge functions post active project, readiness, and native action messages.
- Project workarea bridge functions post Kanban board/beads/image requests and Manage file requests.
- Extension bridge functions (`window.ghostex`) post extension calls from extension views, popups and modals.

The bridge is installed only for first-party CEF entries and only forwards bounded string payloads to Rust. Browser tabs and arbitrary web pages do not receive workarea or extension bridge functions.

## Terminal mount model

Terminal mounting is a staged pipeline:

1. GPUI renders a terminal body slot.
2. A canvas probe records exact body bounds, which drive the zmx refresh when a slot surfaces or resizes.
3. The startup coordinator turns visible Mounting tabs into launch plans.
4. `terminal_gpui_engine` spawns a libghostty-vt terminal for each plan and `terminal_element` draws it inside the slot.
5. Focus, key, mouse, clipboard, process-exit, and close-confirm state live on the engine terminal records.

This keeps terminal runtime identity separate from persisted shell layout identity.

## Build and packaging

Main files:

- `gpui/Cargo.toml`
- `gpui/build.rs`
- `gpui/vite.config.ts`
- `gpui/scripts/build-macos-app.sh`

Build pieces:

- Cargo builds the Rust app and CEF helper executable.
- `build.rs` compiles Objective-C shims and links Cocoa/Foundation/Metal/CoreText/UserNotifications/etc.
- Vite builds and inlines the CEF HTML entries:
  - `index.html`
  - `manage.html`
- The app packager creates a macOS `.app` bundle with CEF frameworks, helper apps, sidebar resources, sounds, CLI resources, Web resources, and optional remote gxserver packages.

## Current caveats

- The GPUI prototype is macOS-first. Non-macOS CEF paths are intentionally unsupported/stubbed for now.
- Source starts a shared code-server runtime lazily for awake Source mode and mounts a CEF surface after the local `/healthz` readiness gate passes.
- Kanban and Manage can use bundled CEF entries when the current project gates allow them.
- Browser content is real CEF/Chromium, while Browser chrome and tab/split state are GPUI-owned.
- Terminal content uses libghostty-vt state rendered by GPUI TerminalElement on every OS; non-running terminal states remain GPUI placeholders.
- Settings/modal/sidebar React is reused from the existing app rather than being rewritten in GPUI.
