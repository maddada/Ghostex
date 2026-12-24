# Repository map: folders, pages, extensions, where to look first

Moved here from `AGENTS.md` on 2026-12-24, wording kept. `AGENTS.md` holds the short binding rules; this file is the full text behind them, and it binds too.

Read this when you don't know which folder owns something, when a path from an old plan is missing, before you search a large external tree, and before you work on extensions, the desktop's web pages or prompt-history search.

## Repository layout (restructured 2026-08-22)

The old top-level folders (`gpui/`, `native/`, `ghostex-web/`, `gxserver-rs/`, `sidebar/`, `shared/`, `components/`, `lib/`, `src/`, `zehn-rs/`, `ghostex-paths/`, `ghostex-history/`, `mobile-chat/`, `mobile-find/`, `ghostty/`, `tui2/`, `zmx/`, `code-server/`, `zehn/`) no longer exist. If you are working from an old plan, transcript, or memory file, re-derive the path before you search or edit.

Vocabulary: **`apps/`** = deliverables (things that ship and have an entry point). **`views/`** = embedded pages an app ships (never "webviews" or "surfaces"). **`packages/`** = libraries imported by apps and by the server. **`.dependencies/`** = ALL external-origin code, _including code we edit_.

```
Ghostex/
├── .dependencies/     # ALL external-origin code (edited or not)
│   ├── ghostty/  ghostty-patches/  code-server/  zmx/  wmx/
│   └── zed/  cef-rs/  gpui-component/
├── apps/
│   ├── desktop/       # Rust/GPUI desktop app (crate ghostex-gpui)
│   │   ├── src/       # Rust
│   │   ├── sidebar/   # CEF page entries (manage, work)
│   │   └── views/     # embedded pages: manage (the Files view's embed page), work (the Work view)
│   ├── gpui-web/      # the desktop's GPUI UI compiled to wasm and served by `ghostex web`
│   ├── mobile/
│   │   ├── app/       # React Native / Expo submodule (iPhone and Android)
│   │   └── tailcat-bridge/
│   ├── editor/        # GhostexEditor daemon (Lexical prompt editor)
│   ├── history-cli/   # `ghostex-history` CLI crate
│   └── screen-helper/  tray-helper/
├── server/            # gxserver crate (binaries: gxserver, ghostex)
├── packages/
│   ├── shared/        # cross-app contracts + logic
│   ├── core-ui/       # the remaining React UI (editor input, tooltips, assets)
│   ├── components/    # shadcn primitives (ui/) + utils.ts
│   ├── settings-catalog/  # Rust Settings rows, defaults and hotkeys (crate ghostex-settings-catalog)
│   ├── find/          # Rust prompt-history search (crate ghostex-find)
│   ├── paths/         # Rust path resolution (crate ghostex-paths)
│   └── …              # gx-core, gx-chat-core, gx-protocol and more: `ls packages`
├── ai/  tooling/  media/  skills/  docs/
└── package.json  tsconfig.json  AGENTS.md  CHANGELOG.md  appcast*.xml  bun.lock …
```

Imports: the `@/` alias maps to the **repo root only**, and every import uses the real path (`@/packages/shared/…`, `@/packages/core-ui/…`, `@/packages/components/…`, `@/packages/components/utils`). There are no per-package alias remaps, so every import is grep-able as a literal path.

The full move map, per-file referencer inventory, and split log live in `docs/2026-08-22/repo-restructure/` (`PLAN.md`, `PROGRESS.md`, `REFERENCERS.md`, `SPLITS.md`). Read those before assuming a file is missing. (`docs/` is not in git: these files, and the other `docs/2026-…` folders named below, exist only on the computer they were written on.)

**Submodules stranded at their old path.** A checkout that had the `code-server` or `zmx` submodule initialized before 2026-08-22 keeps the real tree at the old top-level path (now untracked) and an empty directory under `.dependencies/`; `prepare-macos-runtime.sh` hard-fails on this. Fast unblock: `GHOSTEX_CODE_SERVER_ROOT=$PWD/code-server cargo xtask start` (`ZMX_ROOT=` for zmx). The proper repair (move the tree and fix its gitdir pointers, four steps for code-server because of the nested `lib/vscode` submodule) is in `ai/submodule-repair.md`.

## Repository search routing

Start in the smallest app-owned area that matches the task and expand one layer at a time, saying why the next folder is relevant before searching a large external tree.

- **`.dependencies/**` is THE exclusion for external code**: one `-g '!.dependencies/**'` replaces the old per-tree ghostty/tui2-vendor/code-server excludes. Also exclude `node_modules/**`, `.git/**`, `dist/**`, `build/**`, `out/**`, `target/**`, `storybook-static/**`, `tmp/**`, `artifacts/**`, `.cache/**`, `.turbo/**`, `.vite/**`, `.zig-cache/**`, `zig-out/**`, and `DerivedData/**`.
- Do not search `.dependencies/ghostty/` first just because a symbol, setting, file, or bug report mentions "ghostty", "terminal", "session", "restore", "fork", "launch", or "pane"; many Ghostex-owned files use those words. Search it only when the task is explicitly about upstream Ghostty behaviour, the embedded Ghostty source, Zig terminal internals, Ghostty macOS internals, or a build/test failure already under `.dependencies/ghostty/**`, and then target its `src/`, `macos/`, `pkg/`, or `test/`. Ghostex's own patch series on top of upstream is `.dependencies/ghostty-patches/`, re-applied by `tooling/sync-ghostty.sh`.

Where to look first, by task:

- **Desktop app shell** (window lifecycle, startup, terminals/panes, titlebar, session restore/fork launch plans, terminal host integration): `apps/desktop/src/`, `apps/desktop/sidebar/`, `apps/desktop/native/macos/`, `apps/desktop/scripts/`, `packages/core-ui/`, `packages/shared/`, `tooling/`.
- **Frontend UI** (the remaining React components): `packages/core-ui/`, `packages/components/` (+ `ui/`), `packages/shared/`, `apps/desktop/sidebar/`, `apps/desktop/views/` (the Files embed page). App modals and Settings are native: `apps/desktop/src/app/window/`.
- **Web app**: `apps/gpui-web/` (the desktop's GPUI source compiled to wasm; see its README), then the desktop files it symlinks.
- **Session grid, prompts, agent metadata, workspace/project state, contracts, shared tests**: `packages/shared/`, then the consuming surface in `packages/core-ui/`, `apps/desktop/sidebar/`, `apps/desktop/views/`, `apps/mobile/app/`, or `server/src/`.
- **Server, remote protocol, hooks, authentication, remote setup**: `server/src/`, `packages/shared/`, `tooling/`. The mesh (computers that reach each other after one approval) spans `packages/pair-route`, `server/src/connected_computers/mesh/` and the Devices page: read `ai/computer-mesh.md` first. The crate (`gxserver`; binaries `gxserver` and `ghostex`) is heavily modularized: `server/src/server/` (HTTP/WS core plus per-concern submodules), `agents/`, the flat `session_chat_*.rs` family, `domain/`, `zmx/`, `typed_operations/`, `agent_hooks/`.
- **Extensions**: the folders in the Extensions section below. Search the sibling checkout `Ghostex-extensions` only for manifests, authoring/publishing tooling, or example-extension code.
- **zmx behaviour**: `.dependencies/zmx/src/` + `.dependencies/zmx/test/`, the deliberate exception to the `.dependencies/**` exclusion because Ghostex edits it. The canonical contract for the Ghostex private OSCs (`ZMX_REFRESH`, `ZMX_VISIBLE=<rows>,<cols>`, `ZMX_CHAT=<rows>,<cols>`, `ZMX_HIDDEN=<rows>,<cols>`) is `appendClientInputMessages` in `.dependencies/zmx/src/loop.zig`; the emitters (`apps/desktop/src/terminal_model.rs`, `server/src/terminal_ws.rs`, which also writes them for the GPUI web build's own `apps/gpui-web/src/terminal_model.rs`, and `apps/mobile/app/src/terminal/zmxDisplay.ts`; `rg 'ZMX_(VISIBLE|CHAT|HIDDEN)' apps server` finds them all) must keep byte-identical sequences and a 200-column constant equal to `RESTING_GRID_COLS` in `.dependencies/zmx/src/ipc.zig`.
- **Prompt-history search** (`ghostex f`, the Find surface): `packages/find/` engine, `server/src/agent_prompt_search.rs` API, `apps/desktop/src/app/window/find_prompts/` the desktop window, `apps/mobile/app/src/find/` (in the phone submodule) the phone's native Find screens.
- **Mobile**: `apps/mobile/` is the only active mobile app (iPhone and Android, via the React Native/Expo submodule `apps/mobile/app`). Its chat is native React Native views on the Rust chat core (`apps/mobile/app/src/chat/`, `packages/gx-chat-wasm`), its Find is native React Native screens over the `ghostex` CLI's prompt-search verbs (`apps/mobile/app/src/find/`; user decision 2026-10-01, the WebView page and its `build:mobile-find` bundle are gone), and `cargo xtask generate-mobile-chat-agents` writes the phone's list of chat-capable agents from `packages/shared/session-chat-agents.ts` with a script that lives in `apps/mobile/app/scripts/`. The retired iOS and Termux-fork Android repos under `/Users/madda/dev/_active/ghostex-deprecated/` must not be restored as release inputs.
- **Assets, sounds, icons, release tooling**: `media/`, `apps/desktop/assets/`, `packages/core-ui/assets/`, `tooling/`, `tooling/release-gpui/`.

Preferred first-pass `rg` shape (add `apps/desktop/views`, `packages/components`, or `apps/mobile/app/src` only when the task is about those):

```bash
rg -n "pattern" apps/desktop/src apps/desktop/sidebar packages/core-ui packages/shared \
  server/src tooling \
  -g '!.dependencies/**' -g '!node_modules/**' -g '!storybook-static/**' -g '!tmp/**' \
  -g '!dist/**' -g '!build/**' -g '!out/**' -g '!target/**' -g '!artifacts/**' -g '!.git/**'
```

## `apps/desktop/views/`: the desktop app's embedded pages

`apps/desktop/views/` holds the React pages the desktop app ships inside CEF; `apps/desktop/vite.config.ts` builds them, together with their CEF entry modules in `apps/desktop/sidebar/`, into the app's HTML bundle:

- **There is no React modal host.** Every app modal (Settings and its pages, Accounts, Agents Hub, Quick Access, Add Project, onboarding, the Git, worktree, rename, note, delayed-send, remote and update dialogs) is native GPUI (moving from windows of their own into the main window, see `ai/ui-rules.md`), opened through `try_open_native_app_modal` (`apps/desktop/src/app/native_app_modal_lifecycle.rs`); only extension modals still load a CEF page, their own. The React `modal-host.tsx`/`modal-host.html`, every modal component in `packages/core-ui/`, the `packages/components/ui/` primitives only they used, their stories and tests, and the onboarding sandbox were deleted on 2026-10-01. Native ports cite those files with "(deleted 2026-10-01)"; find them in git history. The Rust path that loaded `modal-host.html` is gone too: `open_gpui_app_modal_window_inner` opens extension modals only.
- **The window chrome is native Rust; there is no titlebar page** (the React `titlebar-host.html` that last drew the Tips and Resources panels was deleted on 2026-09-26). There is no titlebar row, and the work area header (project breadcrumb, Start/Open/Commit, the `⋯` menu, the panel toggles) is drawn by `apps/desktop/src/app/render/workarea_header/`; which views are open is the view panel's own tab strip, `apps/desktop/src/app/render/view_tab_strip.rs`, with its menus in `app/view_tab_menus.rs` and its model in `app/view_panel.rs`. Menus, popups, tips and resources behaviour live in `apps/desktop/src/app/titlebar/`, and the Tips and Resources panels are drawn by `apps/desktop/src/app/window/titlebar_panels/`; the view list comes from `titlebar_mode_switcher_items` in `apps/desktop/src/app/helpers/titlebar/mode_switcher.rs` (thin wrappers in `app/workarea/view_visibility.rs` and `app/model/runtime_state.rs`). This work belongs in those Rust files.
- `manage.tsx` (+ `manage/`) is only the Files view's embed page (`manage.html?embed=1`, loaded through `apps/desktop/sidebar/manage-main.tsx`): the native Docs view (`apps/desktop/src/app/native_docs/`) shows HTML files, Excalidraw drawings, video and audio in it. The React Docs app and its `meo/` editor were deleted on 2026-09-30.
- `work.tsx` (+ `work/`) is the Work view (`work.html`, loaded through `apps/desktop/sidebar/work-main.tsx`), hosted by `apps/desktop/src/app/work_view/`.
- There is no Kanban/Automate page: the React one (`tasks-placeholder.tsx`, `project-board/`, `kanban.html`) was deleted on 2026-09-30, and the desktop draws both views natively (`apps/desktop/src/app/native_kanban/`, `native_automate/`); find it in git history when a native port cites it.

Shared gxserver contracts live in `packages/shared/` (for example `gxserver-protocol.ts`); the desktop and the GPUI web build talk to gxserver from Rust (`apps/desktop/src/app/gx_store/`, `apps/gpui-web/src/app/gx_store/`, both through `gx_rpc` in `gx_store/rpc.rs`). The React web app was deleted on 2026-09-24; `packages/core-ui/` is what is left of the React UI (the GhostexEditor's Lexical input, tooltips and helpers the Files embed page imports; the Settings search catalog, setting defaults and hotkey catalog moved to the Rust crate `packages/settings-catalog` on 2026-10-01), and the React sidebar that lived there (`sidebar-app.tsx` and its cards, sections and stories) was deleted with it, as were its last model files and the `debug:sessions` TUI that used them (2026-10-01); find it in git history when a native port cites it. The desktop sidebar is native Rust (`apps/desktop/src/app/native_sidebar/` for the renderer, `apps/desktop/src/app/gx_store/` for the store that feeds it), the TypeScript sidebar page and its `index.html` entry were deleted on 2026-09-21, and the desktop's QuickJS app runtime (`apps/desktop/sidebar/service/`, `gxserver-runtime/`, `native-quick-access/`, the `rquickjs` engine and its bundle) was deleted on 2026-09-25 after its last behaviour moved to gxserver, `gx-core` and `gx_store/` (`docs/2026-09-25/app-runtime-port/`); the chat's socket to gxserver is Rust too (`packages/gx-chat-client`). Client storage (`client-storage.sqlite3`) starts and is read in Rust (`packages/client-storage-native`, crate `ghostex-client-storage`, the Rust side of `packages/client-storage/`).

## Chat and sidebar: which crate and folder owns what

The sidebar's behaviour is Rust (`packages/gx-core/` for the rules, `apps/desktop/src/app/gx_store/` for the store and its gxserver calls, `apps/desktop/src/app/native_sidebar/` for the renderer). Chat follows the same shape, and `packages/gx-chat-core/` is its only brain on every client. Port history: `docs/2026-09-21/rust-chat/PLAN.md`.

- Chat rules (messages, streaming, tool grouping, questions, approvals, drafts, queues, errors, settings, transcript presentation) go only into `packages/gx-chat-core/`. The desktop app and the GPUI web build both run it through the same chat host, `apps/desktop/src/app/gx_chat/` (the web build links those files and swaps in its own `worker.rs`, `storage_backend.rs` and `platform.rs`), and both reach gxserver through `packages/gx-chat-client` (one chat socket per machine, native or browser). The QuickJS chat runtime, the `chatBrain` setting, the chat broker, the TypeScript chat brain, the React chat, the phone's WebView chat and the replay gates were deleted on 2026-09-25 (user decisions); do not bring any of them back. The chat's shared visual constants (JSON read by the renderers and the core) live in `packages/gx-chat-core/visual/`.
- Drawing changes go in `apps/desktop/src/app/native_chat/`, which renders the core's document; `apps/gpui-web` compiles the same files. Keep the document's JSON contract described in `packages/gx-chat-core/src/lib.rs`. Chat must work without a CEF page: rendering, background work, subscriptions, timers and persistence.
- Keep shared storage ownership, validation, budgets, revision checks, and recovery rules in `packages/client-storage/`. On the desktop the file is read and written by the Rust storage doors (`packages/client-storage-native`, `gx_store/sidebar_ui_storage.rs`, `gx_store/records_storage.rs`), which enforce the catalog's bounds; they must preserve existing saved data when migrating from browser storage.

## Extensions system

Ghostex extensions are separately shipped, hash-verified packages that can add full views, terminal panes, titlebar popups, app modals, sidebar panels and, from script extensions (JavaScript gxserver runs in QuickJS, `server/src/extensions/script/`), chat actions in the chat box and HTML slots above it. The old `chat-bar` placement was retired on 2026-12-09 (read as `popup`). Registry, store, catalog, static serving, command lifecycle, and CLI: `server/src/extensions/`. Desktop hosting, bridge context, launch routing, runtime snapshots: `apps/desktop/src/app/extensions/`. Store and Installed UI: the native Settings Extensions page, `apps/desktop/src/app/window/settings_modal/tabs/extensions/` (the React `packages/core-ui/extensions-modal/` was deleted on 2026-10-01). Shared wire contract: `packages/shared/ghostex-extensions.ts`.

Extension source, manifests, schemas, publishing tools, and example extensions live in the separate sibling checkout `Ghostex-extensions` (`/Users/madda/dev/_active/Ghostex-extensions` on the Mac, `/home/madda/dev/Ghostex-extensions` on the Linux PC); do not add them to this repo or `.dependencies/`. Installed payloads are runtime data owned by gxserver, not source trees to edit in either checkout.

## Prompt-history search is Rust; the old Zig Zehn source is gone

`ghostex f` runs the picker **in-process** from the `packages/find/` Rust crate (`ghostex-find`), compiled into gxserver and the `ghostex` CLI. There is no `bin/zehn` to stage, no `GHOSTEX_ZEHN_BIN`, and no `ZEHN_ZIG` (releases still need Zig 0.17 for ghostty and zmx, and 0.17 is the repo's only Zig toolchain). The Zig `zehn` submodule was removed: never restore, build, or bundle it, or treat it as the spec for new work; change `packages/find/` instead. The terminal picker and the native Search by Prompt window share one key map (agents `^g`, projects `^j`, moved from `^t`/`^r` because browsers reserved Ctrl+T and Ctrl+R), and they and the phone's native Find screens (`apps/mobile/app/src/find/`, touch only) share the same scanner, matcher, ranking, Codex cache, and favorites file through gxserver, so a prompt starred in one is starred in the others. Anything that makes them rank or star differently is a bug.
