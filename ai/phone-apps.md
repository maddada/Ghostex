---
trigger: model_decision
description: "Read before you change the phone app, a gxserver or desktop API a phone calls, or anything visible on the desktop."
paths:
  - "apps/mobile/**"
---

# The phone apps: matching the desktop, older phones, over-the-air updates

Moved here from `AGENTS.md` on 2026-12-24, wording kept. `AGENTS.md` only points here: these rules stand nowhere else, and they bind.

Read this before you change the phone app, before you change a gxserver or desktop API a phone calls, and before you land or publish anything for phones.

## Runtimes on main now

| Since | iPhone | Android (direct download) | Android (Google Play) | Reached by an update from main |
|---|---|---|---|---|
| 14.3.0 (2026-12-27) | `e724cc468a192db8` | `5c5db1e41f3b5d45` | `32ccd156d15a92d2` | apps 14.3.0 and newer |

Before landing phone work, run `bunx tsc --noEmit` and `bun test` (the whole suite, about 25 seconds) in the phone checkout with its `main` merged in: no check runs on a phone pull request, so nobody else notices a broken test. Both must pass.

Before landing phone work, `node apps/mobile/app/scripts/ota-runtime-version.js ios` and `… android` must still print these (checked on 2026-12-27 against the 14.3.0 sources); the Google Play one prints with `GHOSTEX_ANDROID_SELF_UPDATE=0` in front and also stands in `tooling/release-mobile/play-store/production.json`. It counts the files git tracks, so run it in a real checkout of the submodule. The release that ships a new runtime replaces this row. Apps older than the row keep the last update published for them until their owners install the new app.

## The rules in full

- **The phone matches the desktop by default** (user decision 2026-12-07, "please almost ALWAYS match the phone's behavior to the pc one when makes sense"; replaces the 2026-10-09 rule that asked first): when the user asks for a change to the desktop app, change the phone app (`apps/mobile/app`) to match in the same piece of work wherever it makes sense there, without asking. Build the phone part JavaScript only on its own ghostex-mobile branch so it ships over the air; if it can only be done natively, say so in the report before building it. Chat keeps its stricter rule (the GPUI and React Native chats always change together, below).
- **Never break the phone apps people already have** (user decision 2026-11-10, "let's please not break the app for users"): phone users can't update the app easily (the iPhone app goes through App Store review), so changes to gxserver or the desktop must keep the iPhone and Android apps at 11.2.1 and later connecting and working. Add new behaviour alongside the old paths (new fields optional, old endpoints, messages and handshakes still answered); never break or refuse an older phone, and when a fix needs a newer phone, older phones keep today's behaviour. Check against the phone code that release shipped: the phone submodule has no release tags, so take the commit the main repo's tag records (`git -C apps/mobile/app show $(git ls-tree v11.2.1 apps/mobile/app | awk '{print $3}'):<path>`; v11.2.1 is phone 2f39e304d) and say in your report how you proved it. Phone fixes ship over the air (`release:ota`) when they are JavaScript only; keep them runnable on the native code of the phones already installed. Native phone changes (Swift, Kotlin, native modules, the Tailcat bridge, dependencies, plugins, the native parts of app.json) change the over-the-air runtime and block every later update to the phones already installed, so they wait on a pushed branch, not main, until the next app build is planned; before landing phone work, check `node apps/mobile/app/scripts/ota-runtime-version.js ios` and `… android` still print the runtimes on main (above).
- **Ask about the phone only when it is unclear** (user decisions 2026-11-11, "i dont wanna miss features on mobile again and just implement them on desktop", and 2026-12-07): every visible desktop change also lands on the phone where it makes sense (above). Ask the user only when it is genuinely unclear whether the phone wants it (a desktop-only workflow, a change that would clash with the phone's long-press or touch rules, or a native-only change); say what the phone has today and whether it could ship over the air. A thread working for a coordinator puts that question in its report, and the coordinator asks the user. Skip the phone for what cannot exist there (window chrome, hover, keyboard shortcuts, split panes) and for desktop-only looks (see "Desktop-only changes never show on the phone").
- **Desktop-only changes never show on the phone** (user, 2026-11-14, Q3198, after a Theme changed card reached the phone: "phone shouldn't care about theme being changed on the pc please don't do dumb ux stuf like this"): things that only change one computer's own look or desktop behaviour (theme, window, glass, desktop-only settings) get no cards, rows or notices on the phone. Before giving a feature a phone part, ask whether someone on the phone needs it.

## The phone's chat and sessions list

- Mobile uses the Rust chat core: native React Native views (`apps/mobile/app/src/chat/`; user decision 2026-09-25, native only) fed by `gx-chat-core` compiled to WebAssembly (`packages/gx-chat-wasm`, `cargo xtask build-mobile-chat-wasm`) and run in one hidden WebView that draws nothing (`apps/mobile/app/src/chat/rust/wasm-core/`). The core rides in the phone's over-the-air update, so chat-core changes reach phones without a new app (user decisions 2026-10-23 and 2026-10-28, which replaced a native UniFFI core). That WebView only runs the core; it is not a WebView chat. What is left in `packages/core-ui/chat/` is not a chat: it is the Lexical prompt input of the GhostexEditor helper and its helpers.
- Phone changes to the chat and the sessions list are built over-the-air compatible whenever possible: React Native JavaScript, assets and the WebAssembly chat core only, with no Kotlin, Swift, config plugin, native dependency or tailcat bridge change, so they ship with `bun run release:ota` and no new app build (`apps/mobile/app/scripts/ota-runtime-version.js` lists what counts as native). When a change can only be done natively, say so in your report before building it (user decision 2026-10-29).
- **The GPUI chat and the React Native chat must match** (user decision 2026-09-26): unless the user says otherwise, every chat fix, feature or visual change lands in both in the same change. Put the rule in `gx-chat-core` so both get it at once; when the fix is in drawing or input, change `apps/desktop/src/app/native_chat/` and `apps/mobile/app/src/chat/` together. If one platform cannot do it (an RN `TextInput` cannot replace the text it shows, for example), say so in your report instead of leaving the two apart silently.
- **On the phone, a message's actions open on a long press** (user decision 2026-10-12): never add always-visible buttons to transcript messages on the phone. What the desktop shows on hover (copy, edit, Back to composer, Rewind, Save, Send now and the like) goes into the long-press menu the phone opens when a message is held. The controls of an embedded block (a code block's copy/wrap/expand, a tool call's copy, a chart card's copy) and the time under a message stay visible. The one exception (user decision 2026-10-22): a queued message's play icon (Interrupt and send) and its Back to composer icon are tappable beside the bubble, as on the desktop, and stay in the long-press menu too.

## Where the phone code is

The submodule `apps/mobile/app` (iPhone and Android); see "Mobile" in `ai/repository-map.md`. Its Tailcat bridge is `apps/mobile/tailcat-bridge/`.

## The oldest apps we support

- 14.1.0 apps (iPhone `6ae6b90d6a8b9071`, Android `21ab6f6c0371f743`, Google Play `cedb9fb7f119f4a1`) keep working against newer computers and keep the last update published for them with 14.3.0. They get no more until their owners install the 14.3.0 app.
- 11.2.1 iPhones (runtime 9e7ef8a8ec4f6ab6) and the 11.2.2 Android app (e396e7ad3ff8834f) keep working against newer computers, under the rules above, but get no more updates until their owners install the new app.
