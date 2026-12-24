// Mouse, wheel/trackpad and touch input on the desktop surface.
import { cmd } from '../protocol';
import type { App } from './app';
import { el } from './app';
import type { FrameBounds } from './frame';
import { createTouch } from './touch';
import type { Zoom } from './zoom';

export interface ScrollStripRect {
	x: number;
	y: number;
	w: number;
	h: number;
}

export type WheelDevice = 'mouse' | 'trackpad';

/** Wheel events closer together than this (ms) are one scroll, from one device. */
const SAME_SCROLL = 200;

/** DOM button -> X button (left, middle, right, back, forward). */
const BUTTONS = [1, 2, 3, 8, 9];
/** Trackpad mode keeps the cursor this far (CSS px) inside the window in a zoomed-in view. */
const EDGE = 32;

/** Actual size: how near the window's edge the mouse moves the view, and the most it moves in a
 * 60th of a second. */
const ACTUAL_EDGE = 56;
const ACTUAL_STEP = 24;

/** How far (dx) to move the view so that `at` is `edge` inside [0, size]. */
const inside = (at: number, size: number, edge = EDGE) =>
	at < edge ? edge - at : at > size - edge ? size - edge - at : 0;

/** A desktop coordinate as a CSS percentage of the surface; the middle if unknown. */
const percent = (v: number | undefined, size: number) =>
	v !== undefined && size ? `${(v * 100) / size}%` : '50%';

function haptic(style: 'light' | 'medium') {
	if (window.ReactNativeWebView) {
		try {
			window.ReactNativeWebView.postMessage(
				JSON.stringify({ type: 'voxl-haptic', style })
			);
			return;
		} catch {}
	}
	navigator.vibrate?.(style === 'medium' ? 14 : 8);
}

export type PointerController = ReturnType<typeof setupPointer>;

export function setupPointer(
	app: App,
	zoom: Zoom,
	onInteract: () => void,
	opts?: {
		getFrameBounds?: () => FrameBounds | null;
		onCursorMove?: (x: number, y: number) => void;
	}
) {
	const { surface, send } = app;
	/** Trackpad mode's cursor: touch screens show no pointer, so the page draws one. */
	const pointer = el('pointer');
	/** Behind the desktop and as big as the window: trackpad mode's touches around it. */
	const pad = el('pad');
	const fxLayer = el('touch-fx');
	/** The pointer's desktop position (fractional in trackpad mode); null until it moves. */
	let pos: { x: number; y: number } | null = null;
	let trackpad = false;
	let followPointer = true;
	let touchDragging = false;
	let dragButtonHeld = false;
	let dragStateCb: ((dragging: boolean) => void) | undefined;
	let stripRect: ScrollStripRect | null = null;
	let stripTouchId: number | null = null;
	let stripLastY = 0;
	let holdEl: HTMLDivElement | null = null;

	const syncDraggingClass = () => {
		pointer.classList.toggle('dragging', touchDragging || dragButtonHeld);
	};

	function clearDragHold(sendRelease: boolean) {
		if (!dragButtonHeld) return;
		dragButtonHeld = false;
		if (sendRelease) send(cmd.button(1, false));
		syncDraggingClass();
		dragStateCb?.(false);
	}

	function toDesk(p: { clientX: number; clientY: number }): [number, number] {
		const r = surface.getBoundingClientRect();
		const x = Math.round(((p.clientX - r.left) * app.desk.w) / r.width);
		const y = Math.round(((p.clientY - r.top) * app.desk.h) / r.height);
		return [
			Math.max(0, Math.min(app.desk.w - 1, x)),
			Math.max(0, Math.min(app.desk.h - 1, y)),
		];
	}
	let lastMove = '';
	/** Move the remote pointer to a desktop position; returns it within the desktop. */
	function moveDesk(x: number, y: number, force = false) {
		const at = (pos = {
			x: Math.max(0, Math.min(app.desk.w - 1, x)),
			y: Math.max(0, Math.min(app.desk.h - 1, y)),
		});
		place();
		opts?.onCursorMove?.(at.x, at.y);
		const s = cmd.move(Math.round(at.x), Math.round(at.y));
		if (s !== lastMove || force) {
			lastMove = s;
			send(s);
		}
		return at;
	}
	function move(p: { clientX: number; clientY: number }, force = false) {
		if (!app.desk.w) return;
		moveDesk(...toDesk(p), force);
	}
	/** Draw trackpad mode's cursor where the pointer is (the middle until it moves). */
	function place() {
		if (!trackpad) return;
		pointer.style.left = percent(pos?.x, app.desk.w);
		pointer.style.top = percent(pos?.y, app.desk.h);
	}
	function cursorClientPos(): [number, number] {
		const r = surface.getBoundingClientRect();
		if (!app.desk.w || !app.desk.h)
			return [r.left + r.width / 2, r.top + r.height / 2];
		const at = pos ?? { x: app.desk.w / 2, y: app.desk.h / 2 };
		return [
			r.left + (at.x * r.width) / app.desk.w,
			r.top + (at.y * r.height) / app.desk.h,
		];
	}
	function viewBounds() {
		const explicit = opts?.getFrameBounds?.();
		if (explicit && explicit.width > 0 && explicit.height > 0) return explicit;
		const parent = surface.parentElement;
		if (
			parent &&
			parent !== document.body &&
			parent !== document.documentElement
		) {
			const r = parent.getBoundingClientRect();
			if (r.width > 0 && r.height > 0) {
				return { left: r.left, top: r.top, width: r.width, height: r.height };
			}
		}
		return {
			left: 0,
			top: 0,
			width: window.innerWidth,
			height: window.innerHeight,
		};
	}

	function focusPoint(): { x: number; y: number } {
		if (pos && app.desk.w > 0 && app.desk.h > 0) {
			return {
				x: Math.max(0, Math.min(app.desk.w - 1, pos.x)),
				y: Math.max(0, Math.min(app.desk.h - 1, pos.y)),
			};
		}
		return { x: app.desk.w * 0.5, y: app.desk.h * 0.42 };
	}

	/** Trackpad mode: move the pointer by (dx, dy) desktop pixels, and a zoomed-in view
	 * along with it when the cursor nears the window's edge. */
	function moveBy(dx: number, dy: number, force = false) {
		if (!app.desk.w) return;
		const from = pos ?? { x: app.desk.w / 2, y: app.desk.h / 2 };
		const at = moveDesk(from.x + dx, from.y + dy, force);
		if (!followPointer) return;
		const r = surface.getBoundingClientRect();
		const cx = r.left + (at.x * r.width) / app.desk.w,
			cy = r.top + (at.y * r.height) / app.desk.h;
		const bounds = viewBounds();
		const edgeX = Math.min(EDGE, bounds.width / 3);
		const edgeY = Math.min(EDGE, bounds.height / 3);
		const px = inside(cx - bounds.left, bounds.width, edgeX),
			py = inside(cy - bounds.top, bounds.height, edgeY);
		if (px || py) zoom.pan(px, py);
	}

	function clearHold() {
		holdEl?.remove();
		holdEl = null;
	}
	function showHold(x: number, y: number) {
		clearHold();
		const ring = document.createElement('div');
		ring.className = 'fx-ring fx-hold';
		ring.style.left = `${x}px`;
		ring.style.top = `${y}px`;
		fxLayer.append(ring);
		holdEl = ring;
	}
	function spawnPulse(cls: string, x: number, y: number, ms: number) {
		const ring = document.createElement('div');
		ring.className = `fx-ring ${cls}`;
		ring.style.left = `${x}px`;
		ring.style.top = `${y}px`;
		fxLayer.append(ring);
		setTimeout(() => ring.remove(), ms);
	}

	// Scroll is sent in desktop pixels, batched per frame; the server turns it into
	// smooth (pixel-precise) scrolling, or wheel clicks on X servers that can't.
	let sx = 0,
		sy = 0,
		queued = false;
	function queueScroll(dx: number, dy: number) {
		sx += dx;
		sy += dy;
		if (queued) return;
		queued = true;
		requestAnimationFrame(() => {
			queued = false;
			if (Math.abs(sx) < 0.5 && Math.abs(sy) < 0.5) return;
			send(cmd.scroll(sx, sy));
			sx = 0;
			sy = 0;
		});
	}
	/** Desktop pixels per on-screen pixel. */
	const deskPerPx = () => app.desk.w / surface.getBoundingClientRect().width;

	const touch = createTouch(app, {
		moveTo: (x, y) => move({ clientX: x, clientY: y }, true),
		moveBy,
		point: () => moveBy(0, 0, true),
		cursorClientPos,
		isInsideSurface: (x, y) => {
			const r = surface.getBoundingClientRect();
			return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
		},
		setDragging: (on) => {
			touchDragging = on;
			syncDraggingClass();
		},
		consumeDragHoldTap: () => {
			if (!dragButtonHeld) return false;
			clearDragHold(true);
			return true;
		},
		queueScroll,
		deskPerPx,
		zoom,
		showHold,
		clearHold,
		pulseTap: (x, y) => spawnPulse('fx-tap', x, y, 220),
		pulseRightClick: (x, y) => spawnPulse('fx-rclick', x, y, 340),
		haptic,
	});

	// Actual size: while the mouse is near the window's edge, the view moves that way.
	let mouse: { clientX: number; clientY: number } | null = null;
	let sliding = false;
	const edge = (at: number, size: number) =>
		Math.max(-1, Math.min(1, inside(at, size, ACTUAL_EDGE) / ACTUAL_EDGE));
	function slide(last = performance.now() - 1000 / 60) {
		sliding = false;
		if (!mouse || !zoom.actual) return;
		const now = performance.now(),
			step = ACTUAL_STEP * Math.min(6, ((now - last) * 60) / 1000);
		const dx = edge(mouse.clientX, window.innerWidth) * step,
			dy = edge(mouse.clientY, window.innerHeight) * step;
		if (!dx && !dy) return;
		const [leftX, leftY] = zoom.pan(dx, dy);
		if (leftX === dx && leftY === dy) return;
		move(mouse);
		sliding = true;
		requestAnimationFrame(() => slide(now));
	}
	surface.addEventListener('pointerleave', () => (mouse = null));

	// On touch-capable engines (iOS WKWebView, Android WebView, mobile browsers),
	// drive touch gestures from TouchEvents with non-passive preventDefault():
	//   1) `touchstart.preventDefault()` suppresses iOS tap-to-focus, long-press
	//      text/image selection callouts, and native double-tap/pinch zoom.
	//   2) `TouchEvent.touches` is the OS-authoritative live finger list, so missed
	//      `pointerup`/`pointercancel` events can never strand a ghost finger.
	const useTouchEvents = 'ontouchstart' in window;

	if (useTouchEvents) {
		const inStrip = (t: Touch) =>
			Boolean(
				stripRect &&
					trackpad &&
					!app.readOnly &&
					t.clientX >= stripRect.x &&
					t.clientX <= stripRect.x + stripRect.w &&
					t.clientY >= stripRect.y &&
					t.clientY <= stripRect.y + stripRect.h
			);
		const handleStripStart = (e: TouchEvent): boolean => {
			if (stripTouchId === null && e.touches.length === 1 && inStrip(e.touches[0])) {
				stripTouchId = e.touches[0].identifier;
				stripLastY = e.touches[0].clientY;
				return true;
			}
			return stripTouchId !== null;
		};
		const handleStripMove = (e: TouchEvent): boolean => {
			if (stripTouchId === null) return false;
			for (let i = 0; i < e.touches.length; i++) {
				const t = e.touches[i];
				if (t.identifier === stripTouchId) {
					const dy = t.clientY - stripLastY;
					stripLastY = t.clientY;
					if (app.desk.w > 0) queueScroll(0, -dy * deskPerPx());
					break;
				}
			}
			return true;
		};
		const handleStripEnd = (e: TouchEvent): boolean => {
			if (stripTouchId === null) return false;
			let stillDown = false;
			for (let i = 0; i < e.touches.length; i++) {
				if (e.touches[i].identifier === stripTouchId) stillDown = true;
			}
			if (!stillDown) stripTouchId = null;
			return true;
		};

		const bindTouchTarget = (target: HTMLElement) => {
			target.addEventListener(
				'touchstart',
				(e) => {
					e.preventDefault();
					onInteract();
					if (handleStripStart(e)) return;
					touch.touchStart(e);
				},
				{ passive: false }
			);
			target.addEventListener(
				'touchmove',
				(e) => {
					e.preventDefault();
					if (handleStripMove(e)) return;
					touch.touchMove(e);
				},
				{ passive: false }
			);
			target.addEventListener(
				'touchend',
				(e) => {
					e.preventDefault();
					if (handleStripEnd(e)) return;
					touch.touchEnd(e);
				},
				{ passive: false }
			);
			target.addEventListener(
				'touchcancel',
				(e) => {
					stripTouchId = null;
					touch.touchCancel(e);
				},
				{ passive: false }
			);
		};
		bindTouchTarget(surface);
		bindTouchTarget(pad);

		// Black letterbox area outside #surface (including host frame wrappers such as
		// #gx-frame): suppress native double-tap zoom / selection, and allow two-finger
		// pinch/scroll whose fingers land beside the video rectangle without misfiring
		// single-finger taps or right-clicks onto the computer.
		const isBackdrop = (t: EventTarget | null) =>
			t === document.body ||
			t === document.documentElement ||
			(t instanceof HTMLElement &&
				(t === surface.parentElement || t.id === 'gx-frame'));
		document.addEventListener(
			'touchstart',
			(e) => {
				if (!isBackdrop(e.target)) return;
				e.preventDefault();
				onInteract();
				if (handleStripStart(e)) return;
				if (e.touches.length >= 2) touch.touchStart(e);
			},
			{ passive: false }
		);
		document.addEventListener(
			'touchmove',
			(e) => {
				if (!isBackdrop(e.target)) return;
				e.preventDefault();
				if (handleStripMove(e)) return;
				if (e.touches.length >= 2) touch.touchMove(e);
			},
			{ passive: false }
		);
		document.addEventListener(
			'touchend',
			(e) => {
				if (!isBackdrop(e.target)) return;
				e.preventDefault();
				if (handleStripEnd(e)) return;
				touch.touchEnd(e);
			},
			{ passive: false }
		);
		document.addEventListener('touchcancel', (e) => {
			if (isBackdrop(e.target)) {
				stripTouchId = null;
				touch.touchCancel(e);
			}
		});
	}

	// Suppress native WebKit/Chromium gesture zoom, context menus, and selection callouts over
	// non-editable viewer surfaces while keeping text inputs editable.
	for (const ev of ['gesturestart', 'gesturechange', 'gestureend'] as const) {
		document.addEventListener(ev, (e) => e.preventDefault(), { passive: false });
	}
	const isEditableTarget = (t: EventTarget | null) =>
		t === app.kbd ||
		(t instanceof Element &&
			Boolean(t.closest('input, textarea, [contenteditable="true"]')));
	document.addEventListener(
		'contextmenu',
		(e) => {
			if (!isEditableTarget(e.target)) e.preventDefault();
		},
		{ capture: true }
	);
	document.addEventListener(
		'selectstart',
		(e) => {
			if (!isEditableTarget(e.target)) e.preventDefault();
		},
		{ capture: true }
	);

	surface.addEventListener('pointermove', (e) => {
		if (e.pointerType === 'touch') {
			if (!useTouchEvents) touch.move(e);
			return;
		}
		move(e);
		mouse = { clientX: e.clientX, clientY: e.clientY };
		if (zoom.actual && !sliding) slide();
	});
	surface.addEventListener('pointerdown', (e) => {
		e.preventDefault();
		onInteract();
		if (e.pointerType === 'touch') {
			if (!useTouchEvents) touch.down(e);
			return;
		}
		if (!app.isTouch) app.kbd.focus({ preventScroll: true });
		move(e);
		try {
			surface.setPointerCapture(e.pointerId);
		} catch {}
		send(cmd.button(BUTTONS[e.button] || 1, true));
	});
	surface.addEventListener('pointerup', (e) => {
		e.preventDefault();
		if (e.pointerType === 'touch') {
			if (!useTouchEvents) touch.up(e);
			return;
		}
		move(e);
		send(cmd.button(BUTTONS[e.button] || 1, false));
	});
	surface.addEventListener('pointercancel', (e) => {
		if (e.pointerType === 'touch') {
			if (!useTouchEvents) touch.cancel(e);
			return;
		}
		send(cmd.releaseAll);
	});

	if (!useTouchEvents) {
		// Fallback for pointer-only touchscreens: handle moves/lifts on pad & window too,
		// and clear abandoned captures via lostpointercapture.
		pad.addEventListener('pointerdown', (e) => {
			if (e.pointerType !== 'touch') return;
			e.preventDefault();
			onInteract();
			touch.down(e);
		});
		pad.addEventListener('pointermove', (e) => {
			if (e.pointerType === 'touch') touch.move(e);
		});
		pad.addEventListener('pointerup', (e) => {
			if (e.pointerType === 'touch') touch.up(e);
		});
		pad.addEventListener('pointercancel', (e) => {
			if (e.pointerType === 'touch') touch.cancel(e);
		});
		surface.addEventListener('lostpointercapture', (e) => {
			if (e.pointerType === 'touch') touch.cancel(e);
		});
		window.addEventListener('pointerup', (e) => {
			if (e.pointerType === 'touch') touch.up(e);
		});
		window.addEventListener('pointercancel', (e) => {
			if (e.pointerType === 'touch') touch.cancel(e);
		});
	}

	window.addEventListener('blur', () => {
		stripTouchId = null;
		touch.reset();
	});
	document.addEventListener('visibilitychange', () => {
		if (document.hidden) {
			stripTouchId = null;
			touch.reset();
		}
	});

	pad.addEventListener('contextmenu', (e) => e.preventDefault());
	surface.addEventListener('contextmenu', (e) => e.preventDefault());
	const reverse: Record<WheelDevice, boolean> = { mouse: false, trackpad: false };
	/** What the app said the wheel events come from; null where it cannot tell. */
	let toldDevice: WheelDevice | null = null;
	let guessedDevice: WheelDevice = 'mouse';
	let wheelAt = -Infinity;
	/** Browsers do not name the device. A wheel scrolls by lines, or its `wheelDelta` is whole
	 * steps of 120; a trackpad starts with a few pixels. The first event decides for the whole
	 * scroll, because a fast swipe can pass through 120. Not on WebKit for the Mac, where both
	 * look alike: its app tells (`wheelDevice`). */
	function wheelDevice(e: WheelEvent, lines: boolean): WheelDevice {
		if (toldDevice) return toldDevice;
		const sameScroll = e.timeStamp - wheelAt < SAME_SCROLL;
		wheelAt = e.timeStamp;
		if (sameScroll) return guessedDevice;
		const { wheelDeltaX = 0, wheelDeltaY = 0 } = e as WheelEvent & {
			wheelDeltaX?: number;
			wheelDeltaY?: number;
		};
		const step = wheelDeltaY || wheelDeltaX;
		guessedDevice =
			lines || (step !== 0 && step % 120 === 0) ? 'mouse' : 'trackpad';
		return guessedDevice;
	}
	surface.addEventListener(
		'wheel',
		(e) => {
			e.preventDefault();
			move(e);
			const px = e.deltaMode === 1 ? 40 : e.deltaMode === 2 ? 800 : 1;
			const device = wheelDevice(e, px !== 1);
			// Only watching: the wheel moves the view, since it reaches nothing over there.
			if (app.readOnly && zoom.actual) {
				zoom.pan(-e.deltaX * px, -e.deltaY * px);
				return;
			}
			const k = px * deskPerPx() * (reverse[device] ? -1 : 1);
			queueScroll(e.deltaX * k, e.deltaY * k);
		},
		{ passive: false }
	);

	return {
		/** Touch moves a cursor like a laptop's trackpad (touch.ts) instead of pointing. */
		setTrackpad(on: boolean) {
			trackpad = on;
			if (!on) stripTouchId = null;
			surface.classList.toggle('trackpad', on);
			pad.hidden = !on;
			touch.setTrackpad(on);
			place();
		},
		/** Configure trackpad pointer speed (0.5..2.0) and whether a zoomed view follows the cursor. */
		setPointer(speed?: number, follow?: boolean) {
			if (typeof speed === 'number') touch.setPointerSpeed(speed);
			if (typeof follow === 'boolean') followPointer = follow;
		},
		/** Send this device's scrolling the other way around (the viewer's own settings). */
		setReverseScrolling(mouse: boolean, trackpad: boolean) {
			reverse.mouse = mouse;
			reverse.trackpad = trackpad;
		},
		setWheelDevice(device: WheelDevice) {
			toldDevice = device;
		},
		/** Press or release a mouse button from host controls (button 1 manages locked drag state). */
		pressButton(button: number, down: boolean) {
			const btn = Math.max(1, Math.round(button || 1));
			if (btn === 1) {
				if (down) {
					if (app.readOnly || !app.desk.w) return;
					if (trackpad) moveBy(0, 0, true);
					dragButtonHeld = true;
					send(cmd.button(1, true));
					syncDraggingClass();
					dragStateCb?.(true);
				} else if (dragButtonHeld) {
					clearDragHold(true);
				} else {
					send(cmd.button(1, false));
				}
				return;
			}
			if (down && trackpad) moveBy(0, 0, true);
			send(cmd.button(btn, down));
		},
		/** Release any host-locked Drag button (optionally emitting button-up on the wire). */
		clearDragHold,
		/** Subscribe to locked Drag button transitions (`dragState` host events). */
		onDragState(cb: (dragging: boolean) => void) {
			dragStateCb = cb;
		},
		/** Configure the one-thumb scroll strip rectangle in viewport CSS pixels. */
		setScrollStrip(rect: ScrollStripRect | null) {
			stripRect = rect;
			if (!rect) stripTouchId = null;
		},
		/** Current focus coordinate in desktop pixels (for landscape typing focusZoom). */
		focusPoint,
	};
}
