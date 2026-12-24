// Touch model for direct touch (default) and trackpad mode (#tp-btn):
//
// Direct touch:
//   - Tap = left click at finger (double-tap snaps to the same desktop spot -> double-click; never zooms).
//   - Long press (450 ms, still) = right click at finger with ring + haptic feedback.
//   - One-finger drag = left-button drag.
//   - Two-finger tap = right click at midpoint with ring + haptic feedback.
//   - Two-finger slide = pan a zoomed-in view, then smooth-scroll the desktop.
//   - Two-finger pinch = local zoom in/out (only pinch zooms).
//
// Trackpad mode:
//   - One-finger slide = move remote cursor with velocity acceleration.
//   - Tap = left click at cursor (double-tap -> double-click; never zooms).
//   - Double-tap and drag (quick second press + move) = left-button drag at cursor.
//   - Long press (450 ms, still) or two-finger tap = right click at cursor with ring + haptic feedback.
//   - Two-finger slide / pinch work identically to direct touch.
//
// TouchEvents pass the OS-authoritative `TouchList` on every transition, so a missed
// lift/cancel on iOS WKWebView can never leave a phantom finger that turns later
// one-finger touches into a pinch.
import { cmd } from '../protocol';
import type { App } from './app';
import type { Zoom } from './zoom';

const SLOP = 10;
const LONG_PRESS = 450;
const HOLD_FX_DELAY = 150;
/** A tap this soon and this close (CSS px) after the last one clicks the same spot,
 * so double-taps double-click cleanly even if the finger lands slightly off. */
const MULTI_TAP_MS = 400;
const MULTI_TAP_PX = 24;
/** Trackpad mode: a second touch within this window that moves starts a left-button drag. */
const TAP_DRAG_MS = 250;
const TAP_DRAG_PX = 24;
/** Two fingers lifted this soon after landing, without moving, send a right click. */
const TWO_TAP_MS = 280;
/** Minimum two-finger distance change (CSS px) before classifying a gesture as pinch. */
const PINCH_SLOP = 18;
/** Minimum two-finger centroid travel (CSS px) before classifying a gesture as scroll. */
const SCROLL_SLOP = 10;
/** Trackpad mode's pointer acceleration: slow moves are precise, fast ones cross the screen. */
const ACCEL = 0.8;
const MAX_GAIN = 3;
/** Allowed trackpad pointer speed multiplier range (applied before desktop-edge clamping). */
const MIN_POINTER_SPEED = 0.5;
const MAX_POINTER_SPEED = 2;

export interface TouchHooks {
	/** Move the remote pointer to a client (CSS pixel) position. */
	moveTo(x: number, y: number): void;
	/** Trackpad mode: move the remote pointer by (dx, dy) desktop pixels. */
	moveBy(dx: number, dy: number): void;
	/** Trackpad mode: send the cursor's position again, so a click lands on it. */
	point(): void;
	/** Screen (client CSS px) position of the trackpad cursor, for feedback rings. */
	cursorClientPos(): [number, number];
	/** Whether a client CSS coordinate lies inside the video surface rectangle. */
	isInsideSurface(x: number, y: number): boolean;
	/** Visual drag indicator on the trackpad cursor. */
	setDragging(on: boolean): void;
	/** Trackpad mode: if a locked Drag button is held, tapping releases it and returns true. */
	consumeDragHoldTap?: () => boolean;
	queueScroll(dx: number, dy: number): void;
	deskPerPx(): number;
	zoom: Zoom;
	showHold(x: number, y: number): void;
	clearHold(): void;
	pulseTap(x: number, y: number): void;
	pulseRightClick(x: number, y: number): void;
	haptic(style: 'light' | 'medium'): void;
}

export function createTouch(app: App, hooks: TouchHooks) {
	const { send } = app;
	const pts = new Map<number, { x: number; y: number }>();
	let trackpad = false;
	let pointerSpeed = 1;
	let mode:
		| 'pending'
		| 'drag'
		| 'move'
		| 'two'
		| 'scroll'
		| 'pinch'
		| 'done'
		| null = null;
	let start = { x: 0, y: 0 };
	let longTimer: ReturnType<typeof setTimeout> | undefined;
	let holdFxTimer: ReturnType<typeof setTimeout> | undefined;
	let lastMid: [number, number] = [0, 0];
	let startMid: [number, number] = [0, 0];
	let startSpread = 0;
	let lastTap = { x: 0, y: 0, t: -Infinity };
	/** Trackpad mode: second quick tap armed to enter drag if the finger slides. */
	let tapDragArmed = false;
	/** Trackpad mode: where the finger was, and when, at the last cursor move. */
	let last = { x: 0, y: 0, t: 0 };
	/** When two fingers landed, and their initial midpoint. */
	let twoAt = 0;
	let twoStartMid: [number, number] = [0, 0];
	let twoMaxMove = 0;
	let twoMaxGap = 0;
	/** Whether the two-finger gesture began on the picture (or in trackpad mode). */
	let twoStartedOnSurface = false;

	const clearTimers = () => {
		clearTimeout(longTimer);
		clearTimeout(holdFxTimer);
		longTimer = undefined;
		holdFxTimer = undefined;
		hooks.clearHold();
	};

	const releaseDrag = () => {
		if (mode === 'drag') {
			send(cmd.button(1, false));
			hooks.setDragging(false);
		}
	};

	const mid = (): [number, number] => {
		let x = 0,
			y = 0;
		for (const p of pts.values()) {
			x += p.x;
			y += p.y;
		}
		const n = Math.max(1, pts.size);
		return [x / n, y / n];
	};

	/** Mean distance of the fingers from their centroid (half the gap for two). */
	const spread = () => {
		const [mx, my] = mid();
		let d = 0;
		for (const p of pts.values()) d += Math.hypot(p.x - mx, p.y - my);
		return d / Math.max(1, pts.size);
	};

	const rebase = () => {
		startMid = lastMid = mid();
		startSpread = spread();
		if (mode === 'pinch') hooks.zoom.begin(...startMid, startSpread);
	};

	const click = (button: number) => {
		send(cmd.button(button, true));
		send(cmd.button(button, false));
	};

	const feedbackPos = (fallbackX: number, fallbackY: number): [number, number] =>
		trackpad ? hooks.cursorClientPos() : [fallbackX, fallbackY];

	function triggerRightClick(x: number, y: number) {
		if (app.readOnly) return;
		if (trackpad) {
			hooks.point();
			click(3);
			const [cx, cy] = hooks.cursorClientPos();
			hooks.pulseRightClick(cx, cy);
		} else {
			hooks.moveTo(x, y);
			click(3);
			hooks.pulseRightClick(x, y);
		}
		hooks.haptic('medium');
		// Clear lastTap so a subsequent tap does not snap to a long-press coordinate.
		lastTap = { x: 0, y: 0, t: -Infinity };
	}

	/** Trackpad mode: move the cursor as far as the finger moved, more when it's fast. */
	function glide(p: { x: number; y: number }, t: number) {
		const dx = p.x - last.x,
			dy = p.y - last.y;
		const speed = Math.hypot(dx, dy) / Math.max(1, t - last.t);
		const k =
			hooks.deskPerPx() *
			Math.min(MAX_GAIN, 1 + ACCEL * speed) *
			pointerSpeed;
		last = { x: p.x, y: p.y, t };
		hooks.moveBy(dx * k, dy * k);
	}

	function beginOne(p: { x: number; y: number }, t: number) {
		clearTimers();
		mode = 'pending';
		start = { x: p.x, y: p.y };
		last = { x: p.x, y: p.y, t };
		if (app.readOnly) {
			tapDragArmed = false;
			return;
		}
		const now = performance.now();
		tapDragArmed =
			trackpad &&
			now - lastTap.t < TAP_DRAG_MS &&
			Math.hypot(p.x - lastTap.x, p.y - lastTap.y) < TAP_DRAG_PX;
		holdFxTimer = setTimeout(() => {
			if (mode !== 'pending') return;
			const [fx, fy] = feedbackPos(start.x, start.y);
			hooks.showHold(fx, fy);
		}, HOLD_FX_DELAY);
		longTimer = setTimeout(() => {
			if (mode !== 'pending') return;
			clearTimers();
			triggerRightClick(start.x, start.y);
			mode = 'done';
		}, LONG_PRESS);
	}

	function beginTwo(t: number) {
		clearTimers();
		releaseDrag();
		if (mode !== 'two' && mode !== 'scroll' && mode !== 'pinch') {
			mode = 'two';
			twoAt = t;
			twoStartMid = mid();
			twoMaxMove = 0;
			twoMaxGap = 0;
			// In direct touch mode, a two-finger gesture that starts beside the picture
			// is only for local pinch/scroll — never clamp it onto the edge as a right click.
			twoStartedOnSurface =
				trackpad ||
				([...pts.values()].every((p) => hooks.isInsideSurface(p.x, p.y)) &&
					hooks.isInsideSurface(twoStartMid[0], twoStartMid[1]));
		}
		rebase();
	}

	function handleMove(t: number) {
		if (pts.size === 1) {
			const p = pts.values().next().value!;
			if (mode === 'pending' && Math.hypot(p.x - start.x, p.y - start.y) > SLOP) {
				clearTimers();
				if (trackpad) {
					if (tapDragArmed) {
						mode = 'drag';
						hooks.point();
						send(cmd.button(1, true));
						hooks.setDragging(true);
						hooks.haptic('light');
					} else {
						mode = 'move';
					}
				} else {
					mode = 'drag';
					hooks.moveTo(start.x, start.y);
					send(cmd.button(1, true));
				}
			}
			if (mode === 'move' || (mode === 'drag' && trackpad)) glide(p, t);
			else if (mode === 'drag') hooks.moveTo(p.x, p.y);
			return;
		}
		if (pts.size < 2) return;
		if (mode === 'two') {
			const [mx, my] = mid();
			const moved = Math.hypot(mx - startMid[0], my - startMid[1]);
			const gap = 2 * Math.abs(spread() - startSpread);
			if (moved > twoMaxMove) twoMaxMove = moved;
			if (gap > twoMaxGap) twoMaxGap = gap;
			const pinchSlop = twoStartedOnSurface ? PINCH_SLOP : 14;
			const pinchBias = twoStartedOnSurface ? 1.15 : 0.9;
			if (gap > pinchSlop && gap >= moved * pinchBias) {
				mode = 'pinch';
				rebase();
			} else if (moved > SCROLL_SLOP) {
				mode = 'scroll';
				lastMid = [mx, my];
			}
		}
		if (mode === 'pinch') hooks.zoom.pinch(...mid(), spread());
		else if (mode === 'scroll') {
			const m = mid(),
				k = hooks.deskPerPx();
			const [rx, ry] = hooks.zoom.pan(m[0] - lastMid[0], m[1] - lastMid[1]);
			hooks.queueScroll(-rx * k, -ry * k);
			lastMid = m;
		}
	}

	function finishPendingTap() {
		clearTimers();
		if (app.readOnly) {
			mode = 'done';
			return;
		}
		if (trackpad && hooks.consumeDragHoldTap?.()) {
			mode = 'done';
			return;
		}
		const now = performance.now();
		if (trackpad) {
			lastTap = { x: start.x, y: start.y, t: now };
			hooks.point();
			click(1);
			const [cx, cy] = hooks.cursorClientPos();
			hooks.pulseTap(cx, cy);
		} else {
			const at =
				now - lastTap.t < MULTI_TAP_MS &&
				Math.hypot(start.x - lastTap.x, start.y - lastTap.y) < MULTI_TAP_PX
					? lastTap
					: start;
			lastTap = { x: at.x, y: at.y, t: now };
			hooks.moveTo(at.x, at.y);
			click(1);
			hooks.pulseTap(at.x, at.y);
		}
		mode = 'done';
	}

	function finishLift(t: number) {
		if (mode === 'pending' && pts.size === 0) {
			finishPendingTap();
		} else if (mode === 'drag' && pts.size === 0) {
			releaseDrag();
			mode = 'done';
		} else if (mode === 'move' && pts.size === 0) {
			mode = 'done';
		} else if (mode === 'two' && pts.size < 2) {
			const [mx, my] = twoStartMid;
			if (
				twoStartedOnSurface &&
				t - twoAt < TWO_TAP_MS &&
				twoMaxMove <= SLOP &&
				twoMaxGap <= SLOP
			) {
				triggerRightClick(mx, my);
			}
			mode = 'done';
		} else if (mode === 'scroll' || mode === 'pinch') {
			if (pts.size < 2) mode = 'done';
			else rebase();
		}
		if (pts.size === 0) {
			clearTimers();
			mode = null;
			tapDragArmed = false;
		}
	}

	/** Replace `pts` from the OS-authoritative live TouchList. */
	function syncTouches(list: TouchList) {
		pts.clear();
		for (let i = 0; i < list.length; i++) {
			const t = list[i];
			pts.set(t.identifier, { x: t.clientX, y: t.clientY });
		}
	}

	// ---- TouchEvent entry points (primary path on iOS WKWebView & Android WebView) ----

	function touchStart(e: TouchEvent) {
		syncTouches(e.touches);
		if (pts.size === 1) {
			// One finger down on a touchstart is always a new gesture, also after a lost lift.
			releaseDrag();
			beginOne(pts.values().next().value!, e.timeStamp);
		} else if (pts.size >= 2) {
			beginTwo(e.timeStamp);
		}
	}

	function touchMove(e: TouchEvent) {
		syncTouches(e.touches);
		if (pts.size === 0) {
			reset();
			return;
		}
		if (pts.size >= 2 && (mode === null || mode === 'pending' || mode === 'move' || mode === 'drag')) {
			beginTwo(e.timeStamp);
		}
		handleMove(e.timeStamp);
	}

	function touchEnd(e: TouchEvent) {
		syncTouches(e.touches);
		finishLift(e.timeStamp);
	}

	function touchCancel(_e: TouchEvent) {
		reset();
	}

	// ---- PointerEvent fallback (non-TouchEvent touchscreens only) ----

	function down(e: PointerEvent) {
		try {
			app.surface.setPointerCapture(e.pointerId);
		} catch {}
		pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
		if (pts.size === 1) {
			beginOne({ x: e.clientX, y: e.clientY }, e.timeStamp);
		} else {
			beginTwo(e.timeStamp);
		}
	}

	function move(e: PointerEvent) {
		const p = pts.get(e.pointerId);
		if (!p) return;
		p.x = e.clientX;
		p.y = e.clientY;
		handleMove(e.timeStamp);
	}

	function up(e: PointerEvent) {
		if (!pts.delete(e.pointerId)) return;
		finishLift(e.timeStamp);
	}

	function cancel(e: PointerEvent) {
		if (!pts.delete(e.pointerId)) return;
		clearTimers();
		releaseDrag();
		mode = pts.size ? 'done' : null;
		if (pts.size === 0) tapDragArmed = false;
	}

	/** End any gesture in progress and clear all tracked touches cleanly. */
	function reset() {
		clearTimers();
		releaseDrag();
		pts.clear();
		mode = null;
		tapDragArmed = false;
	}

	/** Switch trackpad mode on or off, ending any gesture in progress. */
	function setTrackpad(on: boolean) {
		trackpad = on;
		reset();
	}

	/** Set trackpad pointer speed multiplier (clamped to 0.5..2.0). */
	function setPointerSpeed(speed: number) {
		if (!Number.isFinite(speed)) return;
		pointerSpeed = Math.max(
			MIN_POINTER_SPEED,
			Math.min(MAX_POINTER_SPEED, speed)
		);
	}

	return {
		touchStart,
		touchMove,
		touchEnd,
		touchCancel,
		down,
		move,
		up,
		cancel,
		reset,
		setTrackpad,
		setPointerSpeed,
	};
}
