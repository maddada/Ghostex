// Keyboard, IME and paste input. Keys are sent as X keysyms; the server maps them to
// keycodes, so the browser's layout decides what each key types.
import { Bin, cmd } from '../protocol';
import type { App } from './app';
import type { Clipboard } from './clipboard';

const NAMED: Record<string, number> = {
	Backspace: 0xff08,
	Tab: 0xff09,
	Enter: 0xff0d,
	Escape: 0xff1b,
	Delete: 0xffff,
	Home: 0xff50,
	ArrowLeft: 0xff51,
	ArrowUp: 0xff52,
	ArrowRight: 0xff53,
	ArrowDown: 0xff54,
	PageUp: 0xff55,
	PageDown: 0xff56,
	End: 0xff57,
	Insert: 0xff63,
	CapsLock: 0xffe5,
	NumLock: 0xff7f,
	ScrollLock: 0xff14,
	Pause: 0xff13,
	PrintScreen: 0xff61,
	ContextMenu: 0xff67,
	AltGraph: 0xfe03,
	Fn: 0x100811d0,
	' ': 0x20,
};
for (let i = 1; i <= 24; i++) NAMED['F' + i] = 0xffbd + i;
const XK_BACKSPACE = 0xff08,
	XK_TAB = 0xff09,
	XK_RETURN = 0xff0d,
	XK_DELETE = 0xffff;

/** Invisible sentinel kept in #kbd on touch devices so Backspace on an empty field still fires input on Android Gboard. */
const SOFT_SENTINEL = '\u200b';

/** Keysym of a printable character (Latin-1 directly, Unicode via 0x01000000 + code point). */
export const charKeysym = (cp: number) =>
	(cp >= 0x20 && cp <= 0x7e) || (cp >= 0xa0 && cp <= 0xff)
		? cp
		: cp > 0xff
			? 0x01000000 + cp
			: 0;

export interface SoftKeyEvent {
	keysym: number;
	text?: string;
}

/** Ghostex: what a modifier key of the viewer's keyboard is on the desktop. */
export type SentModifier = 'control' | 'super' | 'alt';
/** Ghostex: the viewer's own keys (`meta` is Command, Super or the Windows key). */
export type KeyMap = Record<'meta' | 'control' | 'alt', SentModifier>;

export interface KeyboardHostHooks {
	onSoftKey?: (ev: SoftKeyEvent) => void;
	onSoftText?: (text: string) => void;
	onModifierUsed?: (by: 'pointer', keysyms: number[]) => void;
	onOneShotConsumed?: (by: 'pointer', keysyms: number[]) => void;
	onReleasedAll?: () => void;
}

async function toPng(file: File): Promise<ArrayBuffer> {
	if (file.type === 'image/png') return file.arrayBuffer();
	const bmp = await createImageBitmap(file);
	const c = new OffscreenCanvas(bmp.width, bmp.height);
	c.getContext('2d')!.drawImage(bmp, 0, 0);
	return (await c.convertToBlob({ type: 'image/png' })).arrayBuffer();
}

export type KeyboardController = ReturnType<typeof setupKeyboard>;

export function setupKeyboard(
	app: App,
	clipboard: Clipboard,
	onInteract: () => void
) {
	const { kbd, surface, send, isMac } = app;
	const XK_CONTROL_L = 0xffe3,
		XK_CONTROL_R = 0xffe4,
		XK_SUPER_L = 0xffeb,
		XK_SUPER_R = 0xffec;
	const SENT: Record<SentModifier, [left: number, right: number]> = {
		control: [XK_CONTROL_L, XK_CONTROL_R],
		super: [XK_SUPER_L, XK_SUPER_R],
		alt: [0xffe9, 0xffea],
	};
	const BY_CODE: Record<string, number> = {
		ShiftLeft: 0xffe1,
		ShiftRight: 0xffe2,
		NumpadEnter: 0xff0d,
	};
	/** Ghostex: the person's choices, from the app around the page (`keyMap` in host.ts). */
	let keyMap: KeyMap | null = null;
	// Without them the shortcut key is Command on a Mac and Control elsewhere. Linux desktops get
	// Control for a Mac viewer's Command; a Mac desktop gets Command for another
	// viewer's Control (and Control for its Windows/Super key).
	function modifierKeysym(code: string): number | undefined {
		const isCtrl = code.startsWith('Control');
		const isMeta = code.startsWith('Meta') || code.startsWith('OS');
		const isAlt = code.startsWith('Alt');
		if (!isCtrl && !isMeta && !isAlt) return undefined;
		const side = code.endsWith('Right') ? 1 : 0;
		if (keyMap)
			return SENT[keyMap[isMeta ? 'meta' : isCtrl ? 'control' : 'alt']][side];
		if (isAlt) return SENT.alt[side];
		const right = code.endsWith('Right');
		const ctrl = right ? XK_CONTROL_R : XK_CONTROL_L;
		const sup = right ? XK_SUPER_R : XK_SUPER_L;
		if (app.remoteMac) return isMac === isCtrl ? ctrl : sup;
		if (isMac && code.startsWith('Meta')) return ctrl;
		return isCtrl ? ctrl : sup;
	}

	/**
	 * Ghostex: the right Option of a Mac types the characters it types there, on a desktop that is
	 * not a Mac. Only a key that types none (an arrow, Tab) takes it along as a modifier.
	 */
	const optionTypes = (code: string) =>
		code === 'AltRight' && isMac && keyMap !== null && !app.remoteMac;
	let optionHeld = false;

	function keysymOf(e: KeyboardEvent): number {
		// AltGr has done its work here: the character it types is what goes over. Sent along, it is
		// Alt on a desktop without one, and the character a shortcut.
		if (e.code === 'AltRight' && e.key === 'AltGraph') return 0;
		const mod = modifierKeysym(e.code);
		if (mod !== undefined) return mod;
		if (BY_CODE[e.code] !== undefined) return BY_CODE[e.code];
		const k = e.key;
		if (NAMED[k] !== undefined) return NAMED[k];
		if (!k || k === 'Dead' || k === 'Unidentified' || k === 'Process') return 0;
		const normalized = k.normalize('NFC');
		if ([...normalized].length !== 1) return 0;
		// Ghostex: a Mac reports Command+Shift+Z as "z", which would let go of Shift there (undo
		// instead of redo).
		const shortcut = e.metaKey || e.ctrlKey || e.altKey;
		const ch =
			e.shiftKey && shortcut && /^[a-z]$/.test(normalized)
				? normalized.toUpperCase()
				: normalized;
		return charKeysym(ch.codePointAt(0)!);
	}

	const down = new Map<string, number>(); // keyId -> keysym
	const bridgeDown = new Set<number>();
	let armedKeysyms: number[] = [];
	let armedOneShot = new Set<number>();
	let hostHooks: KeyboardHostHooks = {};
	let pendingPaste: {
		code: string;
		ks: number;
		timer: ReturnType<typeof setTimeout>;
	} | null = null;
	let lastHandledSoftKey = { ks: 0, at: -Infinity };

	const press = (keyId: string, ks: number) => {
		down.set(keyId, ks);
		send(cmd.key(ks, true));
	};
	const tap = (ks: number) => {
		if (!ks) return;
		send(cmd.key(ks, true));
		send(cmd.key(ks, false));
	};
	function release(keyId: string) {
		const ks = down.get(keyId);
		if (ks === undefined) return;
		down.delete(keyId);
		// Two of the viewer's keys can be the same one there.
		if (![...down.values()].includes(ks)) send(cmd.key(ks, false));
	}
	/**
	 * Modifiers let go by `releaseAll` while the person may still hold them. Browsers don't repeat
	 * a held modifier, so the next key that reports one presses it again (Cmd+C must not type "c").
	 */
	const letGo = new Set<string>();
	const MODIFIERS = [
		['Meta', 'metaKey'],
		['Control', 'ctrlKey'],
		['Alt', 'altKey'],
		['Shift', 'shiftKey'],
	] as const;
	const modifierName = (code: string) =>
		code.startsWith('OS')
			? 'Meta'
			: MODIFIERS.find(([name]) => code.startsWith(name))?.[0];
	function restoreModifiers(e: KeyboardEvent) {
		if (letGo.size === 0 || modifierName(e.code)) return;
		// AltGr reports Control and Alt too, and neither is held.
		if (e.getModifierState('AltGraph')) return;
		for (const [name, flag] of MODIFIERS) {
			if (!letGo.delete(name) || !e[flag]) continue;
			if (name === 'Alt' && optionHeld) continue;
			const code = `${name}Left`;
			press(`again:${name}`, modifierKeysym(code) ?? BY_CODE[code]);
		}
	}
	/** Ends a modifier `restoreModifiers` pressed, whichever side's key was held. */
	function endRestoredModifiers(e: KeyboardEvent) {
		for (const [name, flag] of MODIFIERS) if (!e[flag]) release(`again:${name}`);
	}
	function releaseAll(notifyHost = true) {
		letGo.clear();
		for (const id of down.keys()) {
			const name = modifierName(id.replace(/^again:/, ''));
			if (name) letGo.add(name);
		}
		const hadAny =
			down.size > 0 || bridgeDown.size > 0 || armedKeysyms.length > 0;
		down.clear();
		bridgeDown.clear();
		armedKeysyms = [];
		armedOneShot.clear();
		send(cmd.releaseAll);
		if (notifyHost && hadAny) hostHooks.onReleasedAll?.();
	}
	function flushPaste() {
		if (!pendingPaste) return;
		const p = pendingPaste;
		pendingPaste = null;
		clearTimeout(p.timer);
		press(p.code, p.ks);
	}

	function keyDown(ks: number) {
		if (!ks) return;
		onInteract();
		bridgeDown.add(ks);
		send(cmd.key(ks, true));
	}
	function keyUp(ks: number) {
		if (!ks) return;
		bridgeDown.delete(ks);
		send(cmd.key(ks, false));
	}
	function tapKeys(keys: number[]) {
		onInteract();
		for (const k of keys) if (k) send(cmd.key(k, true));
		for (const k of [...keys].reverse()) if (k) send(cmd.key(k, false));
	}
	function setArmedModifiers(keysyms: number[], oneShot: number[] = []) {
		const deduped: number[] = [];
		for (const k of keysyms) {
			if (k && !deduped.includes(k)) deduped.push(k);
		}
		armedKeysyms = deduped;
		armedOneShot = new Set(oneShot.filter((k) => deduped.includes(k)));
	}
	function onBeforePointerDown() {
		if (armedKeysyms.length === 0) return;
		const activated: number[] = [];
		for (const ks of armedKeysyms) {
			if (!bridgeDown.has(ks)) {
				bridgeDown.add(ks);
				send(cmd.key(ks, true));
				activated.push(ks);
			}
		}
		if (activated.length > 0) {
			hostHooks.onModifierUsed?.('pointer', [...armedKeysyms]);
		}
	}
	function onAfterPointerUp() {
		if (armedOneShot.size === 0) return;
		const released: number[] = [];
		for (const ks of [...armedOneShot].reverse()) {
			if (bridgeDown.delete(ks)) send(cmd.key(ks, false));
			released.push(ks);
		}
		armedKeysyms = armedKeysyms.filter((k) => !armedOneShot.has(k));
		armedOneShot.clear();
		if (released.length > 0) {
			hostHooks.onOneShotConsumed?.('pointer', released);
		}
	}

	const stripSentinel = (value: string) => value.split(SOFT_SENTINEL).join('');

	function resetSoftBuffer() {
		if (!app.isTouch || !softOpen) {
			kbd.value = '';
			return;
		}
		kbd.value = SOFT_SENTINEL;
		try {
			kbd.setSelectionRange(SOFT_SENTINEL.length, SOFT_SENTINEL.length);
		} catch {}
	}

	function typeText(text: string) {
		onInteract();
		const normalized = stripSentinel(text)
			.replace(/\r\n?/g, '\n')
			.normalize('NFC');
		for (const ch of normalized) {
			if (ch === '\n') {
				tap(XK_RETURN);
				continue;
			}
			if (ch === '\t') {
				tap(XK_TAB);
				continue;
			}
			const cp = ch.codePointAt(0);
			if (cp === undefined) continue;
			const ks = charKeysym(cp);
			if (ks) tap(ks);
		}
	}

	function deliverSoftKey(ks: number, text?: string) {
		if (!ks) return;
		onInteract();
		if (armedKeysyms.length > 0 && hostHooks.onSoftKey) {
			hostHooks.onSoftKey(
				text !== undefined ? { keysym: ks, text } : { keysym: ks }
			);
			return;
		}
		tap(ks);
	}

	function deliverSoftText(raw: string) {
		const normalized = stripSentinel(raw)
			.replace(/\r\n?/g, '\n')
			.normalize('NFC');
		if (!normalized) return;
		onInteract();
		if (armedKeysyms.length > 0) {
			const chars = [...normalized];
			if (chars.length === 1 && hostHooks.onSoftKey) {
				const ch = chars[0];
				const ks =
					ch === '\n'
						? XK_RETURN
						: ch === '\t'
							? XK_TAB
							: charKeysym(ch.codePointAt(0)!);
				if (ks) {
					hostHooks.onSoftKey({ keysym: ks, text: ch });
					return;
				}
			}
			if (hostHooks.onSoftText) {
				hostHooks.onSoftText(normalized);
				return;
			}
		}
		typeText(normalized);
	}

	function onKeyDown(e: KeyboardEvent) {
		if (e.isComposing) return;
		onInteract();
		if (optionTypes(e.code)) {
			e.preventDefault();
			optionHeld = true;
			return;
		}
		// Windows presses a Control of its own before each AltGr.
		if (e.key === 'AltGraph') release('ControlLeft');
		const ks = keysymOf(e);
		if (!ks) return;
		const hasPhysicalMod = e.metaKey || e.ctrlKey || e.altKey;
		// When on-screen modifiers are armed and no physical hardware modifier is held,
		// route soft-keyboard keys to the native chord controller (confirmations + 1x/LOCK/HELD).
		if (
			armedKeysyms.length > 0 &&
			!hasPhysicalMod &&
			hostHooks.onSoftKey &&
			!modifierKeysym(e.code)
		) {
			e.preventDefault();
			lastHandledSoftKey = { ks, at: performance.now() };
			const normKey = e.key ? e.key.normalize('NFC') : '';
			const text = [...normKey].length === 1 ? normKey : undefined;
			hostHooks.onSoftKey(
				text !== undefined ? { keysym: ks, text } : { keysym: ks }
			);
			return;
		}
		// Virtual on-screen keyboards report an empty e.code and may drop keyups on fast input.
		if (app.isTouch && !e.code && !hasPhysicalMod) {
			e.preventDefault();
			lastHandledSoftKey = { ks, at: performance.now() };
			tap(ks);
			return;
		}
		restoreModifiers(e);
		const accel = isMac ? e.metaKey : e.ctrlKey;
		if (accel && !e.altKey && (e.key === 'v' || e.key === 'V') && !e.repeat) {
			if (app.readOnly) {
				e.preventDefault();
				return;
			}
			if (app.clipboardEnabled) {
				// Let the browser deliver a paste event to the hidden textarea first, so the
				// remote clipboard holds the local contents before the shortcut lands.
				pendingPaste = { code: e.code, ks, timer: setTimeout(flushPaste, 150) };
				return;
			}
			// Clipboard sync is off: only the shortcut goes, so copy and paste within the
			// computer (and Ctrl+V in its terminal) still work.
			app.onClipboardRefused?.();
		}
		e.preventDefault();
		// Its keyup can go to another window.
		if (!e.altKey) optionHeld = false;
		if (optionHeld && !modifierName(e.code)) {
			if (Object.values(NAMED).includes(ks) && ks !== 0x20)
				press('AltRight', modifierKeysym('AltRight')!);
			else release('AltRight');
		}
		const keyId = e.code || `k:${ks}`;
		const held = down.get(keyId);
		if (e.repeat && held !== undefined) {
			send(cmd.key(held, true));
			return;
		}
		press(keyId, ks);
	}
	function onKeyUp(e: KeyboardEvent) {
		e.preventDefault();
		if (e.code === 'AltRight') optionHeld = false;
		if (pendingPaste && pendingPaste.code === e.code) flushPaste();
		const ks = keysymOf(e);
		const keyId = e.code || (ks ? `k:${ks}` : '');
		if (keyId) release(keyId);
		endRestoredModifiers(e);
		// macOS swallows keyups of keys released while Cmd is held.
		if (isMac && (e.code === 'MetaLeft' || e.code === 'MetaRight')) {
			for (const code of down.keys())
				if (!/^(again:|Shift|Control|Alt|Meta)/.test(code)) release(code);
		}
	}
	for (const target of [kbd, surface]) {
		target.addEventListener('keydown', onKeyDown);
		target.addEventListener('keyup', onKeyUp);
	}

	kbd.addEventListener('paste', (e) => {
		e.preventDefault();
		if (!app.clipboardEnabled) {
			if (pendingPaste) {
				clearTimeout(pendingPaste.timer);
				pendingPaste = null;
			}
			app.onClipboardRefused?.();
			return;
		}
		if (app.readOnly || !app.desk.w || app.inputPaused) {
			if (pendingPaste) {
				clearTimeout(pendingPaste.timer);
				pendingPaste = null;
			}
			return;
		}
		const dt = e.clipboardData;
		const text = dt?.getData('text/plain');
		if (text) {
			if (!clipboard.isThere(text)) {
				clipboard.noteLocal(text);
				send(cmd.clipboard(text));
			}
			flushPaste();
			return;
		}
		const file = dt
			? [...dt.items]
					.find((i) => i.kind === 'file' && i.type.startsWith('image/'))
					?.getAsFile()
			: null;
		if (!file) {
			flushPaste();
			return;
		}
		// Hold the paste shortcut until the image is on the remote clipboard.
		if (pendingPaste) {
			clearTimeout(pendingPaste.timer);
			pendingPaste.timer = setTimeout(flushPaste, 3000);
		}
		toPng(file)
			.then((png) => app.sendBin(Bin.ClipImageUp, new Uint8Array(png)))
			.catch((err) => console.warn('[voxl] image paste failed', err))
			.finally(flushPaste);
	});

	// Text that arrives without usable keydowns (IME, dead-key composition, mobile
	// keyboards, Turkish/accented popups, Gboard swipe/autocorrect) is typed via
	// NFC-normalized keysyms, with incremental composition diffing so live typing works.
	let composing = false;
	let composedSent = '';
	let ignoreNextCompositionInput = false;

	function diffComposition(nextRaw: string) {
		const next = stripSentinel(nextRaw)
			.replace(/\r\n?/g, '\n')
			.normalize('NFC');
		if (next === composedSent) return;
		const prevChars = [...composedSent];
		const nextChars = [...next];
		let common = 0;
		const limit = Math.min(prevChars.length, nextChars.length);
		while (common < limit && prevChars[common] === nextChars[common]) common++;
		for (let i = common; i < prevChars.length; i++) tap(XK_BACKSPACE);
		if (common < nextChars.length) {
			typeText(nextChars.slice(common).join(''));
		}
		composedSent = next;
	}

	kbd.addEventListener('compositionstart', () => {
		composing = true;
		composedSent = '';
		ignoreNextCompositionInput = false;
	});
	kbd.addEventListener('compositionupdate', (e) => {
		// Only phone keyboards type live: from a computer's input method each unfinished letter
		// and its Backspace would reach the app over there. `compositionend` types the text.
		if (!app.isTouch || armedKeysyms.length > 0) return;
		diffComposition(e.data ?? kbd.value);
	});
	kbd.addEventListener('compositionend', (e) => {
		composing = false;
		const finalRaw = e.data ?? kbd.value;
		if (armedKeysyms.length > 0) {
			deliverSoftText(finalRaw);
		} else {
			diffComposition(finalRaw);
		}
		composedSent = '';
		ignoreNextCompositionInput = true;
		resetSoftBuffer();
	});
	kbd.addEventListener('input', (e) => {
		const ie = e as InputEvent;
		if (composing || ie.isComposing) return;
		if (ignoreNextCompositionInput) {
			ignoreNextCompositionInput = false;
			if (
				ie.inputType === 'insertFromComposition' ||
				ie.inputType === 'insertCompositionText'
			) {
				resetSoftBuffer();
				return;
			}
		}
		const duplicateOfKeyDown = (ks: number) =>
			lastHandledSoftKey.ks === ks &&
			performance.now() - lastHandledSoftKey.at < 25;
		// On-screen keyboards often deliver text and edits only as input events.
		if (
			(ie.inputType === 'insertText' ||
				ie.inputType === 'insertReplacementText') &&
			ie.data
		) {
			deliverSoftText(ie.data);
		} else if (ie.inputType === 'deleteContentBackward') {
			if (!duplicateOfKeyDown(XK_BACKSPACE)) deliverSoftKey(XK_BACKSPACE);
		} else if (ie.inputType === 'deleteContentForward') {
			if (!duplicateOfKeyDown(XK_DELETE)) deliverSoftKey(XK_DELETE);
		} else if (
			ie.inputType === 'insertLineBreak' ||
			ie.inputType === 'insertParagraph'
		) {
			if (!duplicateOfKeyDown(XK_RETURN)) deliverSoftKey(XK_RETURN);
		} else if (app.isTouch && kbd.value === '') {
			// Sentinel deleted on Android Gboard without a specific inputType.
			if (!duplicateOfKeyDown(XK_BACKSPACE)) deliverSoftKey(XK_BACKSPACE);
		} else {
			const added = stripSentinel(kbd.value);
			if (added) deliverSoftText(added);
		}
		resetSoftBuffer();
	});

	let softOpen = false;
	let lastBlurAt = -Infinity;
	const softListeners = new Set<(open: boolean) => void>();
	const notifySoft = () => {
		for (const cb of softListeners) cb(softOpen);
	};

	if (app.isTouch) {
		// Prevent tapping the desktop surface from focusing it or raising the phone keyboard.
		surface.removeAttribute('tabindex');
		kbd.readOnly = true;
		kbd.addEventListener('focus', () => {
			if (!softOpen) {
				kbd.readOnly = true;
				kbd.blur();
				return;
			}
			resetSoftBuffer();
			notifySoft();
		});
		kbd.addEventListener('blur', () => {
			softOpen = false;
			composing = false;
			composedSent = '';
			lastBlurAt = performance.now();
			kbd.readOnly = true;
			kbd.value = '';
			delete kbd.dataset.soft;
			notifySoft();
		});
	}

	window.addEventListener('blur', () => releaseAll(true));
	surface.addEventListener('focus', () => {
		if (!app.isTouch) kbd.focus({ preventScroll: true });
	});
	if (!app.inIframe && !app.isTouch) kbd.focus({ preventScroll: true });

	function openSoft() {
		softOpen = true;
		kbd.readOnly = false;
		kbd.dataset.soft = '1';
		resetSoftBuffer();
		kbd.focus({ preventScroll: true });
		notifySoft();
	}
	function closeSoft() {
		softOpen = false;
		composing = false;
		composedSent = '';
		kbd.readOnly = true;
		kbd.value = '';
		delete kbd.dataset.soft;
		kbd.blur();
		notifySoft();
	}
	function isSoftOpen() {
		return softOpen || performance.now() - lastBlurAt < 120;
	}
	function onSoftChange(cb: (open: boolean) => void) {
		softListeners.add(cb);
		cb(softOpen);
	}
	function setHostHooks(hooks: KeyboardHostHooks) {
		hostHooks = hooks;
	}

	/** What is held now was pressed under the old choices, so it is let go. */
	function setKeyMap(next: KeyMap) {
		if (JSON.stringify(next) === JSON.stringify(keyMap)) return;
		if (down.size > 0) releaseAll(false);
		keyMap = next;
	}

	return {
		releaseAll,
		/** Ghostex: a key the page never heard of, because the viewer's system would have acted on it. */
		systemKey(isDown: boolean, key: KeyboardEventInit) {
			surface.dispatchEvent(
				new KeyboardEvent(isDown ? 'keydown' : 'keyup', { ...key, cancelable: true })
			);
		},
		setKeyMap,
		openSoft,
		closeSoft,
		isSoftOpen,
		onSoftChange,
		keyDown,
		keyUp,
		tapKeys,
		typeText,
		setArmedModifiers,
		onBeforePointerDown,
		onAfterPointerUp,
		setHostHooks,
	};
}
