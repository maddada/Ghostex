// Optional host-managed picture viewport (`#gx-frame`) and landscape typing focus zoom.
// Desktop and standalone viewers never call `set()`, so the page lays out against the full window.
import type { App } from './app';

export interface HostFrameRect {
	x: number;
	y: number;
	w: number;
	h: number;
	animate?: boolean;
	focusZoom?: number;
}

export interface FrameBounds {
	left: number;
	top: number;
	width: number;
	height: number;
}

const FRAME_TRANSITION =
	'left 220ms cubic-bezier(0.2,0.8,0.2,1), top 220ms cubic-bezier(0.2,0.8,0.2,1), width 220ms cubic-bezier(0.2,0.8,0.2,1), height 220ms cubic-bezier(0.2,0.8,0.2,1)';

const clampAxis = (pos: number, size: number, view: number) =>
	size <= view ? (view - size) / 2 : Math.min(0, Math.max(view - size, pos));

export type HostFrame = ReturnType<typeof createFrame>;

export function createFrame(app: App) {
	const { surface } = app;
	let rect: HostFrameRect | null = null;
	let box: HTMLDivElement | null = null;
	let focusPan: { left: number; top: number; w: number; h: number } | null = null;

	function ensureBox(): HTMLDivElement {
		if (box?.isConnected) return box;
		const existing = document.getElementById('gx-frame');
		if (existing instanceof HTMLDivElement) return (box = existing);
		box = document.createElement('div');
		box.id = 'gx-frame';
		surface.parentNode?.insertBefore(box, surface);
		box.appendChild(surface);
		return box;
	}

	function clearFocusPan() {
		if (!focusPan) return;
		focusPan = null;
		surface.style.position = '';
		surface.style.flexShrink = '';
		surface.style.left = '';
		surface.style.top = '';
	}

	function set(next: HostFrameRect) {
		if (next.w <= 0 || next.h <= 0) return;
		const focusZoom =
			typeof next.focusZoom === 'number' &&
			Number.isFinite(next.focusZoom) &&
			next.focusZoom > 1
				? next.focusZoom
				: undefined;
		rect = { x: next.x, y: next.y, w: next.w, h: next.h, animate: Boolean(next.animate), focusZoom };
		const el = ensureBox();
		el.style.transition = rect.animate ? FRAME_TRANSITION : 'none';
		el.style.left = `${rect.x}px`;
		el.style.top = `${rect.y}px`;
		el.style.width = `${rect.w}px`;
		el.style.height = `${rect.h}px`;
		if (!focusZoom) clearFocusPan();
	}

	function applyFocusZoom(dw: number, dh: number, focus: { x: number; y: number }): boolean {
		if (!rect?.focusZoom || rect.focusZoom <= 1 || dw <= 0 || dh <= 0) {
			clearFocusPan();
			return false;
		}
		const scale = Math.min(2.5, Math.max((rect.w / dw) * rect.focusZoom, rect.h / dh));
		const sw = Math.max(1, Math.round(dw * scale * 100) / 100);
		const sh = Math.max(1, Math.round(dh * scale * 100) / 100);
		const left = clampAxis(rect.w / 2 - (focus.x / dw) * sw, sw, rect.w);
		const top = clampAxis(rect.h / 2 - (focus.y / dh) * sh, sh, rect.h);
		surface.style.position = 'absolute';
		surface.style.flexShrink = '0';
		surface.style.left = `${left.toFixed(2)}px`;
		surface.style.top = `${top.toFixed(2)}px`;
		surface.style.width = `${sw}px`;
		surface.style.height = `${sh}px`;
		app.view.scale = sw / dw;
		focusPan = { left, top, w: sw, h: sh };
		return true;
	}

	function ensureCursorVisible(cx: number, cy: number) {
		if (!focusPan || !rect?.focusZoom || rect.focusZoom <= 1) return;
		const { w: dw, h: dh } = app.desk;
		if (dw <= 0 || dh <= 0) return;
		const vx = focusPan.left + (cx / dw) * focusPan.w;
		const vy = focusPan.top + (cy / dh) * focusPan.h;
		const ex = Math.min(28, rect.w * 0.15);
		const ey = Math.min(24, rect.h * 0.25);
		let left = focusPan.left + (vx < ex ? ex - vx : vx > rect.w - ex ? rect.w - ex - vx : 0);
		let top = focusPan.top + (vy < ey ? ey - vy : vy > rect.h - ey ? rect.h - ey - vy : 0);
		left = clampAxis(left, focusPan.w, rect.w);
		top = clampAxis(top, focusPan.h, rect.h);
		if (Math.abs(left - focusPan.left) > 0.5 || Math.abs(top - focusPan.top) > 0.5) {
			focusPan.left = left;
			focusPan.top = top;
			surface.style.left = `${left.toFixed(2)}px`;
			surface.style.top = `${top.toFixed(2)}px`;
		}
	}

	return {
		set,
		bounds: (): FrameBounds | null =>
			rect ? { left: rect.x, top: rect.y, width: rect.w, height: rect.h } : null,
		applyFocusZoom,
		ensureCursorVisible,
		get isFocusZoomed() {
			return focusPan !== null;
		},
	};
}
