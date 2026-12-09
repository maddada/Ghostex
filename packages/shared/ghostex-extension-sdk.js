// @ts-check
/// <reference path="./ghostex-extension-sdk.d.ts" />

/*
Vendored extension SDK runtime. Extension builds copy this file into their own
self-contained bundle. Every page Ghostex opens for an extension (a view, a
popup, a modal) already has window.ghostex when its context is created, so this
file adds nothing at run time; it stays so existing builds that include it keep
working. The chat-bar subframe transport it carried was removed with the
chat-bar placement on 2026-12-09: chat actions and HTML slots come from script
extensions (server/src/extensions/script/), whose slot pages get their own
window.ghostex from gxserver.
*/
