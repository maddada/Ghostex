// What the page's modules share: the worker, the main elements and the desktop geometry.
import type { ToWorker } from '../protocol';

export interface App {
	worker: Worker;
	/** Send a text command (see `cmd` in protocol.ts). */
	send(command: string): void;
	/** Send a binary message: `type` byte, then `bytes`. */
	sendBin(type: number, bytes: Uint8Array): void;
	post(m: ToWorker, transfer?: Transferable[]): void;
	surface: HTMLElement;
	/** Hidden textarea that receives keyboard, IME and paste input. */
	kbd: HTMLTextAreaElement;
	tools: HTMLElement;
	isMac: boolean;
	/** Primary input is touch (phone/tablet): keep soft keyboard closed until requested. */
	isTouch: boolean;
	/** The desktop is a Mac (from the server's hello). */
	remoteMac: boolean;
	/** The server only shows the desktop (--read-only, or a Mac without Accessibility). */
	readOnly: boolean;
	/** True while connection health has paused input (connecting, stale picture, or disconnected). */
	inputPaused: boolean;
	/** Whether clipboard sync is permitted for this lease (defaults true for older servers). */
	clipboardEnabled: boolean;
	/** Ghostex: the person shares no clipboard from this computer (`clipboardHost`). */
	clipboardUnshared: boolean;
	/** A paste went out as the shortcut alone, because clipboard sync is off. */
	onClipboardRefused?: () => void;
	/** CSS px the window around the page covers at its top (host.ts). */
	inset: number;
	inIframe: boolean;
	/** Desktop size in pixels; 0 until the server says hello. */
	desk: { w: number; h: number };
	/** On-screen CSS pixels per desktop pixel, before any pinch zoom (zoom.ts). */
	view: { scale: number };
}

export function el<T extends HTMLElement = HTMLElement>(id: string): T {
	const e = document.getElementById(id);
	if (!e) throw new Error(`voxl: #${id} is missing from index.html`);
	return e as T;
}
