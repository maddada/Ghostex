---
trigger: model_decision
description: "Read before you change the chat on any client: its core, its desktop view or its phone view."
paths:
  - "packages/gx-chat-*/**"
  - "apps/desktop/src/app/native_chat/**"
  - "apps/desktop/src/app/gx_chat/**"
  - "apps/mobile/app/src/chat/**"
---

# Chat: one Rust brain, native renderers

Moved here from `AGENTS.md` on 2026-12-28, wording kept. `AGENTS.md` only points here: these rules stand nowhere else, and they bind. Which layer owns a chat fix: `ai/where-to-fix.md`; which crate: `ai/repository-map.md`; the phone's side: `ai/phone-apps.md`.

- Chat rules (messages, streaming, tool grouping, questions, approvals, drafts, queues, errors, settings, transcript presentation) go only into `packages/gx-chat-core/`; drawing goes in `apps/desktop/src/app/native_chat/` (keep the document's JSON contract in `gx-chat-core/src/lib.rs`) and, on the phone, `apps/mobile/app/src/chat/` (native views only, user decision 2026-09-25). Never bring back the TypeScript, QuickJS, React or phone WebView chats (user decisions 2026-09-25). The phone runs the same core as WebAssembly, so core changes reach it over the air (user decisions 2026-10-23, 2026-10-28).
- A chat bug about the session itself (what reaches the terminal, what the agent's screen shows, what the transcript records) is a gxserver fix.
- **The GPUI chat and the React Native chat must match** (user decision 2026-09-26): unless the user says otherwise, every chat fix, feature or visual change lands in both in the same change. If one platform can't do it, say so in your report.
- **On the phone, a message's actions open on a long press** (user decision 2026-10-12): never add always-visible buttons to transcript messages there; what the desktop shows on hover goes in that menu. An embedded block's own controls and the time under a message stay visible, and a queued message's play and Back to composer icons sit beside the bubble as well as in the menu (user decision 2026-10-22).
- Chat must work without a CEF page. Preserve its theme, font, zoom, transcript width, verbose and simple modes, file previews, keyboard controls, scrolling and composer actions. Verify in the GPUI chat (web build) and name anything you did not verify.
- Storage ownership, validation, budgets, revision checks and recovery rules live in `packages/client-storage/`; saved data must survive migrations.
- When a chat message did not send, read `ai/chat-send-debugging.md` first: gxserver logs every refused send. Which crate owns what: `ai/repository-map.md`.
