// The app around the page: with `?bar=1` a native viewer window draws the controls in its own
// top bar, so the page shows no toolbar over the screen and takes its commands from there
// instead. The window calls `window.voxlHost(command)`; the page answers through the web view's
// message channel (WKWebView's `webkit.messageHandlers.voxlHost`, WebView2's `ipc`).
import { Bin, cmd } from '../protocol';
import type {
	HealthMessage,
	Hello,
	InputReadyMessage,
	InputRefusedMessage,
	SourceStateMessage,
} from '../protocol';
import type { App } from './app';
import { el } from './app';
import type { Audio } from './audio';
import type { Clipboard } from './clipboard';
import type { HostFrame } from './frame';
import type { KeyboardController, KeyMap } from './keyboard';
import type { Mic } from './mic';
import type {
	PointerController,
	ScrollStripRect,
	WheelDevice,
} from './pointer';
import type { Zoom } from './zoom';

interface MenuItem {
	id: number;
	label: string;
	detail?: string;
	checked?: boolean;
}

type HostCommand =
	| { t: 'sound'; on: boolean; volume: number }
	/** Only desktop apps up to 14.1.0 send it: their bar had a button to stop their own input. */
	| { t: 'viewOnly'; on: boolean }
	| { t: 'actualSize'; on: boolean }
	| { t: 'display'; id: number }
	| { t: 'window'; id: number }
	/** Press these keysyms in order, then let them go in reverse. */
	| { t: 'keys'; keys: number[] }
	/** Open or close the on-screen soft keyboard (focuses #kbd only when open is true). */
	| { t: 'keyboard'; open: boolean }
	/** Press and hold a single X keysym until keyUp or releaseAll. */
	| { t: 'keyDown'; keysym: number }
	/** Release a single X keysym. */
	| { t: 'keyUp'; keysym: number }
	/** Release every held key and mouse button. */
	| { t: 'releaseAll' }
	/** Type a Unicode text string as NFC-normalized keysyms. */
	| { t: 'typeText'; text: string }
	/** Inform the page which on-screen modifiers are armed (for soft-key interception and pointer clicks). */
	| { t: 'armedModifiers'; keysyms: number[]; oneShot?: number[] }
	/** Write plain text to the remote computer's clipboard and acknowledge with `clipboardResult`. */
	| { t: 'clipboardSet'; id: string; text: string; html?: string }
	/** Ghostex: write a PNG (base64) to the remote computer's clipboard; answered like `clipboardSet`. */
	| { t: 'clipboardPicture'; id: string; png: string }
	/** Ghostex: the desktop app keeps this computer's clipboard itself, so the page only reports copies. `shared` false: the person turned sharing off there. */
	| { t: 'clipboardHost'; on: boolean; shared?: boolean }
	/** Read the remote computer's latest clipboard text/image state via a `clipboard` reply. */
	| { t: 'clipboardGet'; id: string }
	/** Configure trackpad pointer speed (0.5..2.0) and zoomed-view cursor follow. */
	| { t: 'pointer'; speed?: number; follow?: boolean }
	/** A shortcut of the viewer's own system that the app around the page took for this desktop. */
	| {
			t: 'systemKey';
			down: boolean;
			repeat: boolean;
			key: string;
			code: string;
			meta: boolean;
			ctrl: boolean;
			alt: boolean;
			shift: boolean;
	  }
	/** Ghostex: what the viewer's own modifier keys are on the desktop. */
	| ({ t: 'keyMap' } & KeyMap)
	/** Send a mouse wheel's or a trackpad's scrolling the other way around. */
	| { t: 'scrolling'; reverseMouse: boolean; reverseTrackpad: boolean }
	/** What the wheel events that follow come from, where the app knows (macOS). */
	| { t: 'wheelDevice'; device: WheelDevice }
	/** Position and size the hosted picture viewport (`#gx-frame`), optionally with typing focusZoom. */
	| {
			t: 'frame';
			x: number;
			y: number;
			w: number;
			h: number;
			animate?: boolean;
			focusZoom?: number;
	  }
	/** Switch trackpad mode on or off without clicking DOM toolbar buttons. */
	| { t: 'trackpad'; on: boolean }
	/** Press or release a mouse button (button 1 latches/releases locked drag state). */
	| { t: 'button'; button: number; down: boolean }
	/** Configure the one-thumb scroll strip hit rectangle in viewport CSS pixels. */
	| { t: 'scrollStrip'; rect: ScrollStripRect | null }
	/** Reset local pinch zoom to 1x fit. */
	| { t: 'fit' }
	/** Wait for the next real decoded frame (optionally after a fresh hello or matching target source). */
	| {
			t: 'expectFreshFrame';
			waitForHello?: boolean;
			targetScope?: 'display' | 'window';
			targetWindowId?: number;
			targetDisplayId?: number;
	  }
	/** A menu under the bar, its right edge `right` CSS px from the window's; no items closes it. */
	| { t: 'menu'; right: number; items: MenuItem[] }
	/** The bar covers this much of the top in full screen: the page was moved down by it, and
	 * draws itself that much higher so the screen stays where it was. */
	| { t: 'inset'; top: number };

type HostMessage =
	| {
			t: 'state';
			connected: boolean;
			os: string;
			readOnly: boolean;
			clipboard?: boolean;
			displays?: Hello['displays'];
			files?: Hello['files'];
			source?: Hello['source'];
			sound: { offered: boolean; on: boolean; volume: number };
			keyboardOpen?: boolean;
			capabilities?: string[];
			/** The server ended this viewer's session; the page does not reconnect. */
			ended?: boolean;
	  }
	| {
			t: 'bridgeReady';
			version: 2;
			deskW: number;
			deskH: number;
			os: string;
			pointerSpeedSupported: boolean;
			capabilities: string[];
	  }
	| {
			t: 'firstFrame';
			deskW: number;
			deskH: number;
			source?: Hello['source'];
	  }
	| { t: 'zoom'; scale: number }
	| { t: 'dragState'; dragging: boolean }
	| { t: 'pick'; id: number }
	| { t: 'menuClosed' }
	/** The mouse reached the top edge (or left it). */
	| { t: 'edge'; top: boolean }
	/** Soft keyboard visibility changed. */
	| { t: 'keyboardState'; open: boolean }
	/** Soft-keyboard key intercepted while native modifiers are armed. */
	| { t: 'softKey'; keysym: number; text?: string }
	/** Multi-character soft-keyboard text intercepted while native modifiers are armed. */
	| { t: 'softText'; text: string }
	/** Pending armed modifiers were sent down for a pointer click or drag. */
	| { t: 'modifierUsed'; by: 'pointer'; keysyms: number[] }
	/** One-shot modifiers were released after a pointer click or drag completed. */
	| { t: 'oneShotConsumed'; by: 'pointer'; keysyms: number[] }
	/** The page released all held keys (blur, hidden, display change, disconnect). */
	| { t: 'releasedAll' }
	/** Both hardware and fallback video decoders failed without producing a frame. */
	| { t: 'decoderError'; codec: string | null; message: string; displayText: string }
	/** Host refused a clipboard paste because Clipboard is off there. */
	| { t: 'clipRefused' }
	/** Ghostex: what was copied on the remote computer is too large to share. */
	| { t: 'clipTooLarge' }
	/** Latest remote computer clipboard text/image state (pushed reactively or answering `clipboardGet`). */
	| { t: 'clipboard'; text: string | null; html?: string; hasImage?: boolean; id?: string }
	/** Ghostex: an image (PNG, base64) was copied on the remote computer; only after `clipboardHost`. */
	| { t: 'clipboardCopied'; png: string }
	/** Acknowledgement for a `clipboardSet` or `clipboardPicture` request. */
	| {
			t: 'clipboardResult';
			id: string;
			ok: boolean;
			reason?:
				| 'disconnected'
				| 'readOnly'
				| 'clipboardOff'
				| 'inputPaused'
				| 'timeout'
				| 'failed';
	  }
	| HealthMessage
	| {
			t: 'sourceState';
			scope: 'window' | 'display';
			windowId: number | null;
			state: SourceStateMessage['state'];
	  }
	| {
			t: 'inputRefused';
			scope: 'window' | 'display';
			windowId: number | null;
			reason: string;
			detail: string;
			message?: string;
			coveredBy?: string;
	  }
	| {
			t: 'inputReady';
			scope: 'window' | 'display';
			windowId: number | null;
	  };

declare global {
	interface Window {
		voxlHost?: (command: HostCommand) => void;
		__voxlHostV2?: boolean;
		__voxlHostCapabilities?: {
			keyboardBridgeV1: boolean;
			clipboardBridgeV1: boolean;
			pointerSpeedV1: boolean;
			mobileHostV2: boolean;
		};
		__voxlPointerSpeedV1?: boolean;
		ReactNativeWebView?: { postMessage(m: string): void };
		webkit?: {
			messageHandlers?: Record<
				string,
				{ postMessage(m: string): void } | undefined
			>;
		};
		ipc?: { postMessage(m: string): void };
	}
}

function toBase64(bytes: Uint8Array): string {
	let binary = '';
	// In parts: one call takes only so many arguments.
	for (let at = 0; at < bytes.length; at += 0x8000)
		binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
	return btoa(binary);
}
function fromBase64(text: string): Uint8Array<ArrayBuffer> | null {
	try {
		const binary = atob(text);
		const bytes = new Uint8Array(binary.length);
		for (let at = 0; at < binary.length; at++) bytes[at] = binary.charCodeAt(at);
		return bytes;
	} catch {
		return null;
	}
}

/** How far from the top edge the mouse has to go before the bar may leave again. */
const EDGE_LEAVE = 8;

function channel(): ((m: HostMessage) => void) | null {
	if (new URLSearchParams(location.search).get('bar') !== '1') return null;
	const to =
		window.webkit?.messageHandlers?.voxlHost ??
		window.ipc ??
		window.ReactNativeWebView;
	return to ? (m) => to.postMessage(JSON.stringify(m)) : null;
}

export type Host = ReturnType<typeof createHost>;

export interface HostDeps {
	audio: Audio;
	zoom: Zoom;
	layout: () => void;
	keyboard: KeyboardController;
	mic: Mic;
	clipboard: Clipboard;
	pointer: PointerController;
	frame: HostFrame;
	setTrackpad: (on: boolean) => void;
}

const HOST_CAPABILITIES = [
	'mobileHostV2',
	'keyboardBridgeV1',
	'clipboardBridgeV1',
	'clipboardHostV1',
	'clipboardFormattedV1',
	'keyMapV1',
	'systemKeysV1',
	'pointerSpeedV1',
] as const;

export function createHost(app: App, deps: HostDeps) {
	const {
		audio,
		zoom,
		layout,
		keyboard,
		mic,
		clipboard,
		pointer,
		frame,
		setTrackpad,
	} = deps;
	const post = channel();
	const postBridge = (m: HostMessage) => {
		if (post) {
			post(m);
			return;
		}
		const rn = window.ReactNativeWebView;
		if (rn) {
			try {
				rn.postMessage(JSON.stringify(m));
			} catch {}
		}
	};
	const formatSourceState = (m: SourceStateMessage): HostMessage => ({
		t: 'sourceState',
		scope: m.scope === 'display' ? 'display' : 'window',
		windowId:
			typeof m.windowId === 'number' && Number.isFinite(m.windowId)
				? m.windowId
				: null,
		state: m.state,
	});
	const formatInputRefused = (m: InputRefusedMessage): HostMessage => {
		const detail =
			typeof m.detail === 'string' && m.detail.length > 0
				? m.detail
				: typeof m.message === 'string'
					? m.message
					: '';
		return {
			t: 'inputRefused',
			scope: m.scope === 'display' ? 'display' : 'window',
			windowId:
				typeof m.windowId === 'number' && Number.isFinite(m.windowId)
					? m.windowId
					: null,
			reason: m.reason,
			detail,
			...(typeof m.message === 'string' ? { message: m.message } : {}),
			...(typeof m.coveredBy === 'string' && m.coveredBy.length > 0
				? { coveredBy: m.coveredBy }
				: {}),
		};
	};
	const formatInputReady = (m: InputReadyMessage): HostMessage => ({
		t: 'inputReady',
		scope: m.scope === 'display' ? 'display' : 'window',
		windowId:
			typeof m.windowId === 'number' && Number.isFinite(m.windowId)
				? m.windowId
				: null,
	});
	const postDecoderError = (
		codec: string | null,
		message: string,
		displayText: string
	) => postBridge({ t: 'decoderError', codec, message, displayText });
	if (!post) {
		return {
			hello(m: Hello) {
				if (m.source) {
					postBridge({
						t: 'state',
						connected: app.desk.w > 0,
						os: m.os ?? '',
						readOnly: !!m.readOnly,
						clipboard: m.clipboard,
						displays: m.displays,
						files: m.files,
						source: m.source,
						sound: { offered: m.audio && !audio.blocked, ...audio.choice() },
					});
				}
			},
			changed() {},
			closed(_ended?: boolean) {},
			framePresented() {},
			zoomChanged(_scale: number) {},
			clipRefused() {
				postBridge({ t: 'clipRefused' });
			},
			clipTooLarge() {},
			health: (m: HealthMessage) => postBridge(m),
			decoderError: postDecoderError,
			sourceState: (m: SourceStateMessage) => postBridge(formatSourceState(m)),
			inputRefused: (m: InputRefusedMessage) =>
				postBridge(formatInputRefused(m)),
			inputReady: (m: InputReadyMessage) => postBridge(formatInputReady(m)),
		};
	}
	const menu = el('host-menu');
	let hello: Hello | null = null;
	let soundOffered = false;
	let firstFrameSent = false;
	let waitingForFreshHello = false;
	let sourceEndedState: '' | 'closed' | 'protected' = '';
	let currentSource: Hello['source'] | undefined;
	let currentDisplayId: number | null = null;
	let sentHelloBridgeReady = false;
	let lastZoomSent = 1;
	/** The server ended this viewer's session (`closed(true)`); a new hello clears it. */
	let sessionEnded = false;
	/** The desktop app keeps this computer's clipboard (`clipboardHost`). */
	let clipboardWithHost = false;
	/** An older desktop app's "View only" button is on (`viewOnly`). */
	let ownInputOff = false;
	document.documentElement.classList.add('host-bar');

	function emitBridgeReady() {
		post!({
			t: 'bridgeReady',
			version: 2,
			deskW: app.desk.w,
			deskH: app.desk.h,
			os: hello?.os ?? '',
			pointerSpeedSupported: true,
			capabilities: [...HOST_CAPABILITIES],
		});
	}

	function emitFirstFrame() {
		post!({
			t: 'firstFrame',
			deskW: app.desk.w,
			deskH: app.desk.h,
			...(currentSource ? { source: currentSource } : {}),
		});
	}

	function state() {
		if (!hello) return;
		post!({
			t: 'state',
			connected: app.desk.w > 0,
			os: hello.os ?? '',
			readOnly: !!hello.readOnly,
			...(hello.clipboard !== undefined ? { clipboard: hello.clipboard } : {}),
			displays: hello.displays,
			files: hello.files,
			...(hello.source ? { source: hello.source } : {}),
			sound: { offered: soundOffered, ...audio.choice() },
			keyboardOpen: keyboard.isSoftOpen(),
			capabilities: [...HOST_CAPABILITIES],
			...(sessionEnded ? { ended: true } : {}),
		});
	}

	pointer.onDragState((dragging) => post!({ t: 'dragState', dragging }));

	// Under `?bar=1` on a phone, never silently overwrite the phone clipboard;
	// forward updates to the native ClipboardSheet so the user explicitly taps Copy.
	clipboard.setHostBridge({
		suppressBrowserWrite: Boolean(window.ReactNativeWebView),
		onRemoteChange: (snap) => {
			post!({
				t: 'clipboard',
				text: snap.text,
				hasImage: snap.hasImage,
				...(clipboardWithHost && snap.html ? { html: snap.html } : {}),
			});
			if (snap.image && clipboardWithHost)
				post!({ t: 'clipboardCopied', png: toBase64(snap.image) });
		},
	});

	keyboard.onSoftChange((open) => post!({ t: 'keyboardState', open }));
	keyboard.setHostHooks({
		onSoftKey: (ev) =>
			post!(
				ev.text !== undefined
					? { t: 'softKey', keysym: ev.keysym, text: ev.text }
					: { t: 'softKey', keysym: ev.keysym }
			),
		onSoftText: (text) => post!({ t: 'softText', text }),
		onModifierUsed: (by, keysyms) => post!({ t: 'modifierUsed', by, keysyms }),
		onOneShotConsumed: (by, keysyms) =>
			post!({ t: 'oneShotConsumed', by, keysyms }),
		onReleasedAll: () => post!({ t: 'releasedAll' }),
	});

	function closeMenu(tell: boolean) {
		if (menu.hidden) return;
		menu.hidden = true;
		menu.replaceChildren();
		if (tell) post!({ t: 'menuClosed' });
	}
	function openMenu(right: number, items: MenuItem[]) {
		menu.style.right = `${Math.max(8, right)}px`;
		menu.style.top = `${app.inset + 4}px`;
		menu.replaceChildren(
			...items.map((item) => {
				const row = document.createElement('div');
				row.className = 'option';
				row.setAttribute('role', 'menuitem');
				if (item.checked) row.setAttribute('aria-selected', 'true');
				const label = document.createElement('span');
				label.textContent = item.label;
				row.append(label);
				if (item.detail) {
					const detail = document.createElement('small');
					detail.textContent = item.detail;
					row.append(detail);
				}
				row.addEventListener('click', () => {
					closeMenu(false);
					post!({ t: 'pick', id: item.id });
					if (!app.isTouch) app.kbd.focus({ preventScroll: true });
				});
				return row;
			})
		);
		menu.hidden = false;
	}
	// Before the surface sees it, so the press that closes the menu does not click the desktop.
	document.addEventListener(
		'pointerdown',
		(e) => {
			if (menu.hidden || menu.contains(e.target as Node)) return;
			e.stopPropagation();
			e.preventDefault();
			closeMenu(true);
		},
		true
	);
	document.addEventListener(
		'keydown',
		(e) => {
			if (menu.hidden || e.key !== 'Escape') return;
			e.stopPropagation();
			e.preventDefault();
			closeMenu(true);
		},
		true
	);

	let atEdge = false;
	document.addEventListener(
		'pointermove',
		(e) => {
			if (e.pointerType !== 'mouse') return;
			const top = atEdge ? e.clientY < EDGE_LEAVE : e.clientY <= 1;
			if (top === atEdge) return;
			atEdge = top;
			post!({ t: 'edge', top });
		},
		true
	);

	const replyClip = (
		id: string,
		ok: boolean,
		reason?:
			| 'disconnected'
			| 'readOnly'
			| 'clipboardOff'
			| 'inputPaused'
			| 'failed'
	) => {
		if (id) post!({ t: 'clipboardResult', id, ok, ...(reason ? { reason } : {}) });
	};

	window.__voxlHostV2 = true;
	window.__voxlHostCapabilities = {
		keyboardBridgeV1: true,
		clipboardBridgeV1: true,
		pointerSpeedV1: true,
		mobileHostV2: true,
	};
	window.__voxlPointerSpeedV1 = true;

	window.voxlHost = (c) => {
		switch (c.t) {
			case 'sound':
				audio.choose(c.on, c.volume);
				break;
			case 'viewOnly':
				if (c.on) pointer.clearDragHold(false);
				keyboard.releaseAll(true);
				ownInputOff = c.on;
				app.readOnly = c.on || !!hello?.readOnly;
				if (c.on) mic.stop();
				break;
			case 'actualSize':
				zoom.setActual(c.on);
				layout();
				break;
			case 'display':
				pointer.clearDragHold(false);
				keyboard.releaseAll(true);
				app.post({ t: 'send', d: cmd.display(c.id) });
				break;
			case 'window':
				pointer.clearDragHold(false);
				keyboard.releaseAll(true);
				app.post({ t: 'send', d: cmd.window(c.id) });
				break;
			case 'keys':
				keyboard.tapKeys(c.keys);
				break;
			case 'keyboard':
				if (c.open) keyboard.openSoft();
				else keyboard.closeSoft();
				break;
			case 'keyDown':
				keyboard.keyDown(c.keysym);
				break;
			case 'keyUp':
				keyboard.keyUp(c.keysym);
				break;
			case 'releaseAll':
				pointer.clearDragHold(false);
				keyboard.releaseAll(false);
				break;
			case 'typeText':
				keyboard.typeText(c.text);
				break;
			case 'armedModifiers':
				keyboard.setArmedModifiers(c.keysyms, c.oneShot);
				break;
			case 'clipboardHost':
				clipboardWithHost = c.on;
				clipboard.leaveToHost(
					c.on || Boolean(window.ReactNativeWebView),
					c.on && c.shared !== false
				);
				app.clipboardUnshared = c.shared === false;
				app.clipboardEnabled =
					hello?.clipboard !== false && !app.clipboardUnshared;
				if (!app.clipboardEnabled) clipboard.reset();
				break;
			case 'clipboardPicture':
			case 'clipboardSet': {
				const id = typeof c.id === 'string' ? c.id : '';
				if (!app.desk.w) return replyClip(id, false, 'disconnected');
				if (app.readOnly) return replyClip(id, false, 'readOnly');
				if (!app.clipboardEnabled) {
					post!({ t: 'clipRefused' });
					return replyClip(id, false, 'clipboardOff');
				}
				if (app.inputPaused && !clipboardWithHost)
					return replyClip(id, false, 'inputPaused');
				if (c.t === 'clipboardPicture') {
					const png = fromBase64(c.png);
					if (!png) return replyClip(id, false, 'failed');
					clipboard.noteLocalImage();
					const picture = new Uint8Array(png.length + 1);
					picture[0] = Bin.ClipImageUp;
					picture.set(png, 1);
					app.post({ t: 'sendCopy', d: picture.buffer }, [picture.buffer]);
					replyClip(id, true);
					break;
				}
				if (typeof c.text !== 'string') return replyClip(id, false, 'failed');
				clipboard.noteLocal(c.text);
				if (clipboardWithHost)
					app.post({
						t: 'sendCopy',
						d:
							typeof c.html === 'string'
								? cmd.formattedClipboard(c.text, c.html)
								: cmd.clipboard(c.text),
					});
				else app.send(cmd.clipboard(c.text));
				replyClip(id, true);
				break;
			}
			case 'clipboardGet': {
				const snap = app.clipboardEnabled
					? clipboard.snapshot()
					: { text: null, hasImage: false };
				post!({
					t: 'clipboard',
					text: snap.text,
					hasImage: snap.hasImage,
					...(typeof c.id === 'string' ? { id: c.id } : {}),
				});
				break;
			}
			case 'pointer':
				pointer.setPointer(c.speed, c.follow);
				break;
			case 'systemKey':
				keyboard.systemKey(c.down, {
					key: c.key,
					code: c.code,
					repeat: c.repeat,
					metaKey: c.meta,
					ctrlKey: c.ctrl,
					altKey: c.alt,
					shiftKey: c.shift,
				});
				break;
			case 'keyMap':
				keyboard.setKeyMap({ meta: c.meta, control: c.control, alt: c.alt });
				break;
			case 'scrolling':
				pointer.setReverseScrolling(
					c.reverseMouse === true,
					c.reverseTrackpad === true
				);
				break;
			case 'wheelDevice':
				pointer.setWheelDevice(c.device);
				break;
			case 'frame':
				if (
					typeof c.x === 'number' &&
					Number.isFinite(c.x) &&
					typeof c.y === 'number' &&
					Number.isFinite(c.y) &&
					typeof c.w === 'number' &&
					Number.isFinite(c.w) &&
					typeof c.h === 'number' &&
					Number.isFinite(c.h) &&
					c.w > 0 &&
					c.h > 0
				) {
					frame.set({
						x: c.x,
						y: c.y,
						w: c.w,
						h: c.h,
						animate: Boolean(c.animate),
						focusZoom:
							typeof c.focusZoom === 'number' &&
							Number.isFinite(c.focusZoom) &&
							c.focusZoom > 1
								? c.focusZoom
								: undefined,
					});
					layout();
				}
				break;
			case 'trackpad':
				pointer.clearDragHold(true);
				setTrackpad(Boolean(c.on));
				break;
			case 'button':
				pointer.pressButton(c.button, Boolean(c.down));
				break;
			case 'scrollStrip':
				pointer.setScrollStrip(c.rect ?? null);
				break;
			case 'fit':
				zoom.reset();
				if (lastZoomSent !== 1) {
					lastZoomSent = 1;
					post!({ t: 'zoom', scale: 1 });
				}
				break;
			case 'expectFreshFrame': {
				const alreadyOnTarget =
					c.targetScope === 'window' && typeof c.targetWindowId === 'number'
						? currentSource?.kind === 'window' &&
							currentSource.windowId === c.targetWindowId
						: c.targetScope === 'display' && typeof c.targetDisplayId === 'number'
							? (!currentSource || currentSource.kind === 'display') &&
								currentDisplayId === c.targetDisplayId
							: false;
				if (
					alreadyOnTarget &&
					sourceEndedState === '' &&
					firstFrameSent &&
					app.desk.w > 0
				) {
					emitFirstFrame();
					break;
				}
				sourceEndedState = '';
				firstFrameSent = false;
				waitingForFreshHello = Boolean(c.waitForHello);
				if (!waitingForFreshHello) app.post({ t: 'expectFrame' });
				break;
			}
			case 'menu':
				if (c.items.length) openMenu(c.right, c.items);
				else closeMenu(false);
				break;
			case 'inset':
				app.inset = Math.max(0, c.top);
				document.body.style.marginTop = `-${app.inset}px`;
				document.body.style.height = `calc(100% + ${app.inset}px)`;
				layout();
				break;
		}
	};

	emitBridgeReady();

	return {
		/** The server's hello: the desktop's size, displays, files and whether it has sound. */
		hello(m: Hello) {
			hello = m;
			sessionEnded = false;
			if (ownInputOff) app.readOnly = true;
			currentSource = m.source;
			currentDisplayId =
				typeof m.displays?.selected === 'number'
					? m.displays.selected
					: m.source?.kind === 'display' &&
							typeof m.source.displayId === 'number'
						? m.source.displayId
						: null;
			sourceEndedState =
				m.source &&
				(m.source.state === 'closed' || m.source.state === 'protected')
					? m.source.state
					: '';
			if (waitingForFreshHello) {
				waitingForFreshHello = false;
				firstFrameSent = false;
				app.post({ t: 'expectFrame' });
			}
			soundOffered = m.audio && !audio.blocked;
			state();
			if (!sentHelloBridgeReady) {
				sentHelloBridgeReady = true;
				emitBridgeReady();
			}
		},
		/** The host turned its sound for viewers on or off. */
		changed(audioOn: boolean) {
			soundOffered = audioOn && !audio.blocked;
			state();
		},
		/** The socket closed; `ended` when the server ended the session (no reconnect follows). */
		closed(ended = false) {
			firstFrameSent = false;
			waitingForFreshHello = false;
			sourceEndedState = '';
			sessionEnded = ended;
			pointer.clearDragHold(false);
			state();
		},
		/** A real decoded video frame was presented (video stripe or OffscreenCanvas). */
		framePresented() {
			if (
				firstFrameSent ||
				sourceEndedState !== '' ||
				waitingForFreshHello ||
				app.desk.w <= 0
			) {
				return;
			}
			firstFrameSent = true;
			emitFirstFrame();
		},
		/** Pinch zoom scale changed inside `zoom.ts`. */
		zoomChanged(scale: number) {
			const normalized = scale <= 1.01 ? 1 : Number(scale.toFixed(3));
			if (
				Math.abs(normalized - lastZoomSent) > 0.015 ||
				(normalized === 1 && lastZoomSent > 1)
			) {
				lastZoomSent = normalized;
				post!({ t: 'zoom', scale: normalized });
			}
		},
		/** Host refused a clipboard transfer because Clipboard is off there. */
		clipRefused() {
			post!({ t: 'clipRefused' });
		},
		/** Ghostex: only the app that shares its clipboard has somewhere to say so. */
		clipTooLarge() {
			if (clipboardWithHost && app.clipboardEnabled) post!({ t: 'clipTooLarge' });
		},
		/** Live connection health & stale-frame state for desktop and phone wrappers. */
		health: (m: HealthMessage) => postBridge(m),
		/** Terminal video decoder failure after prefer-hardware and no-preference both failed. */
		decoderError: postDecoderError,
		/** Single-window capture lifecycle events (closed / protected / minimized / live). */
		sourceState(m: SourceStateMessage) {
			if (
				hello?.source &&
				hello.source.kind === m.scope &&
				(m.windowId === undefined || hello.source.windowId === m.windowId)
			) {
				hello = { ...hello, source: { ...hello.source, state: m.state } };
				currentSource = hello.source;
			}
			if (m.state === 'closed' || m.state === 'protected') {
				sourceEndedState = m.state;
				pointer.clearDragHold(false);
			} else if (m.state === 'live') {
				sourceEndedState = '';
				firstFrameSent = false;
				app.post({ t: 'expectFrame' });
			}
			postBridge(formatSourceState(m));
		},
		/** Single-window input refusal state (covered / moved / closed / protected / systemShortcutBlocked). */
		inputRefused(m: InputRefusedMessage) {
			pointer.clearDragHold(false);
			postBridge(formatInputRefused(m));
		},
		/** Single-window input accepted again after a previous refusal. */
		inputReady: (m: InputReadyMessage) => postBridge(formatInputReady(m)),
	};
}
