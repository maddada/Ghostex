// Clipboard from the desktop to the browser. Browsers only allow clipboard writes
// while the page has focus, so a pending write waits for the next interaction.
// Under `?bar=1` on a phone host (`suppressBrowserWrite`), the page never writes
// the phone clipboard silently: it caches the computer's latest clipboard in memory
// and forwards it to the native Clipboard sheet so the user decides when to copy.
import type { App } from './app';

export interface RemoteClipboardSnapshot {
	text: string | null;
	hasImage: boolean;
	/** The formatting of the text, when it was just copied there. */
	html?: string;
	/** The PNG, when an image was just copied there. */
	image?: Uint8Array;
}

export interface ClipboardHostBridge {
	/** When true, never call `navigator.clipboard.write*` automatically. */
	suppressBrowserWrite: boolean;
	onRemoteChange: (snapshot: RemoteClipboardSnapshot) => void;
}

export function createClipboard(app: App) {
	let last: string | null = null;
	let remoteText: string | null = null;
	let remoteHasImage = false;
	let pending: string | Blob | null = null;
	let suppressBrowserWrite = false;
	/** Ghostex: the app around the page keeps the clipboards the same (`leaveToHost`). */
	let withHost = false;
	/** Ghostex: the text both computers have, for `isThere`. */
	let shared: string | null = null;
	let onRemoteChange: ((snapshot: RemoteClipboardSnapshot) => void) | null =
		null;

	function snapshot(): RemoteClipboardSnapshot {
		return { text: remoteText, hasImage: remoteHasImage };
	}

	function flush() {
		if (
			suppressBrowserWrite ||
			pending === null ||
			!navigator.clipboard ||
			(app.inIframe && !document.hasFocus())
		)
			return;
		void write(pending);
	}
	async function write(c: string | Blob) {
		if (suppressBrowserWrite) return;
		try {
			if (typeof c === 'string') await navigator.clipboard.writeText(c);
			else if (typeof ClipboardItem !== 'undefined')
				await navigator.clipboard.write([
					new ClipboardItem({ 'image/png': c }),
				]);
			else return;
			if (pending === c) pending = null;
		} catch {
			// Not allowed right now (no focus); retried on the next interaction.
		}
	}
	window.addEventListener('focus', flush);

	return {
		flush,
		snapshot,
		setHostBridge(bridge: ClipboardHostBridge) {
			suppressBrowserWrite = bridge.suppressBrowserWrite;
			if (suppressBrowserWrite) pending = null;
			onRemoteChange = bridge.onRemoteChange;
		},
		/** Ghostex: the app around the page writes and reads this computer's clipboard itself. */
		leaveToHost(on: boolean, shares: boolean) {
			suppressBrowserWrite = on;
			withHost = shares;
			if (on) pending = null;
		},
		/**
		 * Ghostex: whether a paste needs nothing sent, because the app sent that text already (with
		 * its formatting, which the paste would take away) or the remote computer has a newer copy.
		 */
		isThere(text: string) {
			return withHost && shared === text.replace(/\r\n/g, '\n');
		},
		onRemoteText(text: string, html?: string) {
			if (!app.clipboardEnabled) return;
			if (text === last && !remoteHasImage && !withHost) return;
			last = text;
			shared = text.replace(/\r\n/g, '\n');
			remoteText = text.length > 0 ? text : null;
			remoteHasImage = false;
			onRemoteChange?.({ ...snapshot(), html });
			if (!suppressBrowserWrite) {
				pending = text;
				flush();
			}
		},
		/** Clipboard image message: type byte, then PNG. */
		onRemoteImage(buf: ArrayBuffer) {
			if (!app.clipboardEnabled) return;
			last = null;
			shared = null;
			remoteText = null;
			remoteHasImage = true;
			onRemoteChange?.({ ...snapshot(), image: new Uint8Array(buf, 1) });
			if (!suppressBrowserWrite) {
				pending = new Blob([new Uint8Array(buf, 1)], { type: 'image/png' });
				flush();
			}
		},
		/** Text sent locally, so it isn't echoed back when the desktop reports it. */
		noteLocal(text: string) {
			last = text;
			shared = text.replace(/\r\n/g, '\n');
			remoteText = text.length > 0 ? text : null;
			remoteHasImage = false;
		},
		/** The same for an image. */
		noteLocalImage() {
			last = null;
			shared = null;
			remoteText = null;
			remoteHasImage = true;
		},
		/** Clear cached remote state on disconnect so stale clipboard text never lingers. */
		reset() {
			const hadAny =
				last !== null || remoteText !== null || remoteHasImage || pending !== null;
			last = null;
			remoteText = null;
			remoteHasImage = false;
			pending = null;
			if (hadAny) onRemoteChange?.(snapshot());
		},
	};
}

export type Clipboard = ReturnType<typeof createClipboard>;
