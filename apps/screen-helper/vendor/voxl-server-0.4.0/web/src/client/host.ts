// The app around the page: with `?bar=1` a native viewer window draws the controls in its own
// top bar, so the page shows no toolbar over the screen and takes its commands from there
// instead. The window calls `window.voxlHost(command)`; the page answers through the web view's
// message channel (WKWebView's `webkit.messageHandlers.voxlHost`, WebView2's `ipc`).
import { cmd } from '../protocol';
import type { Hello } from '../protocol';
import type { App } from './app';
import { el } from './app';
import type { Audio } from './audio';
import type { Zoom } from './zoom';

interface MenuItem {
	id: number;
	label: string;
	detail?: string;
	checked?: boolean;
}

type HostCommand =
	| { t: 'sound'; on: boolean; volume: number }
	| { t: 'viewOnly'; on: boolean }
	| { t: 'actualSize'; on: boolean }
	| { t: 'display'; id: number }
	/** Press these keysyms in order, then let them go in reverse. */
	| { t: 'keys'; keys: number[] }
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
			displays?: Hello['displays'];
			files?: Hello['files'];
			sound: { offered: boolean; on: boolean; volume: number };
	  }
	| { t: 'pick'; id: number }
	| { t: 'menuClosed' }
	/** The mouse reached the top edge (or left it). */
	| { t: 'edge'; top: boolean };

declare global {
	interface Window {
		voxlHost?: (command: HostCommand) => void;
		webkit?: {
			messageHandlers?: Record<
				string,
				{ postMessage(m: string): void } | undefined
			>;
		};
		ipc?: { postMessage(m: string): void };
	}
}

/** How far from the top edge the mouse has to go before the bar may leave again. */
const EDGE_LEAVE = 8;

function channel(): ((m: HostMessage) => void) | null {
	if (new URLSearchParams(location.search).get('bar') !== '1') return null;
	const to = window.webkit?.messageHandlers?.voxlHost ?? window.ipc;
	return to ? (m) => to.postMessage(JSON.stringify(m)) : null;
}

export type Host = ReturnType<typeof createHost>;

export function createHost(
	app: App,
	audio: Audio,
	zoom: Zoom,
	layout: () => void
) {
	const post = channel();
	if (!post) return { hello() {}, changed() {}, closed() {} };
	const menu = el('host-menu');
	let hello: Hello | null = null;
	let soundOffered = false;
	document.documentElement.classList.add('host-bar');

	function state() {
		if (!hello) return;
		post!({
			t: 'state',
			connected: app.desk.w > 0,
			os: hello.os ?? '',
			readOnly: app.readOnly,
			displays: hello.displays,
			files: hello.files,
			sound: { offered: soundOffered, ...audio.choice() },
		});
	}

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
					app.kbd.focus({ preventScroll: true });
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

	window.voxlHost = (c) => {
		switch (c.t) {
			case 'sound':
				audio.choose(c.on, c.volume);
				break;
			case 'viewOnly':
				// Whatever is held down is let go before nothing more gets through.
				app.send(cmd.releaseAll);
				app.viewOnly = c.on;
				break;
			case 'actualSize':
				zoom.setActual(c.on);
				layout();
				break;
			case 'display':
				app.send(cmd.releaseAll);
				app.post({ t: 'send', d: cmd.display(c.id) });
				break;
			case 'keys':
				for (const k of c.keys) app.send(cmd.key(k, true));
				for (const k of [...c.keys].reverse()) app.send(cmd.key(k, false));
				break;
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

	return {
		/** The server's hello: the desktop's size, displays, files and whether it has sound. */
		hello(m: Hello) {
			hello = m;
			soundOffered = m.audio && !audio.blocked;
			state();
		},
		/** The host turned its sound for viewers on or off. */
		changed(audioOn: boolean) {
			soundOffered = audioOn && !audio.blocked;
			state();
		},
		closed() {
			state();
		},
	};
}
