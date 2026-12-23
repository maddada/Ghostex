// Main thread: layout, input capture, cursor, clipboard, files, microphone and audio.
// Video decode/paint and the socket live in the worker (worker.ts).
import { Bin } from '../protocol';
import type { FromWorker, Stripe, ToWorker } from '../protocol';
import type { App } from './app';
import { el } from './app';
import { createAudio } from './audio';
import { createClipboard } from './clipboard';
import { createCursor } from './cursor';
import { createDirect } from './direct';
import { createFiles } from './files';
import { createFrame } from './frame';
import { createHost } from './host';
import { setupKeyboard } from './keyboard';
import { createMic } from './mic';
import { setupPointer } from './pointer';
import { createResize } from './resize';
import { setupToolbar } from './toolbar';
import { createVideo } from './video';
import { createZoom } from './zoom';

/**
 * Commands a read-only viewer sends: acks, video and audio on/off, keyframe requests,
 * ping replies, what it can decode and what opens the direct route. Anything else would
 * act on the desktop (input, clipboard, microphone, resizing). The server accepts only
 * these from read-only viewers too (READ_ONLY_COMMANDS in server.rs), so a page that
 * ignores the hello flag cannot drive the desktop either; this keeps it from sending
 * what would be dropped.
 */
const READ_ONLY_COMMANDS = new Set([
	'a', 'v', 'au', 'kf', 'po', 'co', 'px', 'do', 'dc', 'dx',
]);

function blocksInput(app: App, command: string): boolean {
	// Always allow microphone stop commands to reach the server even when transitioning to view-only/read-only.
	if (command === 'mi,0' || command === 'mi,0,ptt' || command === 'ma,0') return false;
	const op = command.split(',')[0];
	if (!app.clipboardEnabled && op === 'c') return true;
	return (
		(app.readOnly || app.viewOnly || !app.desk.w) &&
		!READ_ONLY_COMMANDS.has(op)
	);
}

function stripesEqual(a: Stripe[], b: Stripe[]): boolean {
	if (a.length !== b.length) return false;
	for (let i = 0; i < a.length; i++) {
		if (a[i][0] !== b[i][0] || a[i][1] !== b[i][1]) return false;
	}
	return true;
}

function main() {
	const canvas = el<HTMLCanvasElement>('screen');
	const statusEl = el('status');
	const statsEl = el('stats');
	const params = new URLSearchParams(location.search);
	window.fps = 0;
	window.voxlStats = {};
	window.__voxlTouchV2 = true;

	// Browsers only offer WebCodecs on HTTPS pages and localhost, so a page opened over
	// plain HTTP from another machine can't decode the stream whatever the browser.
	if (!window.isSecureContext) {
		statusEl.textContent =
			'voxl needs HTTPS or localhost: browsers only decode video on secure pages. Serve it over HTTPS, or forward the port and open localhost.';
		return;
	}
	if (!('VideoDecoder' in window) || !canvas.transferControlToOffscreen) {
		statusEl.textContent =
			'This browser lacks WebCodecs/OffscreenCanvas support.';
		return;
	}

	const wsUrl = new URL('ws', location.href);
	wsUrl.protocol = location.protocol === 'https:' ? 'wss:' : 'ws:';
	wsUrl.search = location.search;
	const worker = new Worker('worker.js' + location.search);
	const post = (m: ToWorker, transfer: Transferable[] = []) =>
		worker.postMessage(m, transfer);
	let beforePointerDown: (() => void) | null = null;
	let afterPointerUp: (() => void) | null = null;
	const app: App = {
		worker,
		post,
		send: (d) => {
			if (blocksInput(app, d)) return;
			const isPointerDown = d.startsWith('b,') && d.endsWith(',1');
			const isPointerUp = d.startsWith('b,') && d.endsWith(',0');
			if (isPointerDown) beforePointerDown?.();
			post({ t: 'send', d });
			if (isPointerUp) afterPointerUp?.();
		},
		sendBin: (type, bytes) => {
			// The server drops every binary message from read-only viewers.
			if (app.readOnly || app.viewOnly || !app.desk.w) return;
			if (!app.clipboardEnabled && type === Bin.ClipImageUp) return;
			const msg = new Uint8Array(bytes.byteLength + 1);
			msg[0] = type;
			msg.set(bytes, 1);
			post({ t: 'sendBin', d: msg.buffer }, [msg.buffer]);
		},
		surface: el('surface'),
		kbd: el<HTMLTextAreaElement>('kbd'),
		tools: el('tools'),
		isMac: /Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent),
		isTouch:
			matchMedia('(pointer: coarse)').matches ||
			matchMedia('(hover: none) and (any-pointer: coarse)').matches,
		remoteMac: false,
		readOnly: false,
		viewOnly: false,
		inputPaused: true,
		clipboardEnabled: true,
		inset: 0,
		inIframe: window !== window.top,
		desk: { w: 0, h: 0 },
		view: { scale: 1 },
	};

	const cursor = createCursor(app);
	const frame = createFrame(app);
	let onZoomChange: ((scale: number) => void) | undefined;
	const zoom = createZoom(
		app,
		(scale) => onZoomChange?.(scale),
		frame.bounds
	);
	const clipboard = createClipboard(app);
	const audio = createAudio(app, params.has('stats'));
	// Browsers only allow audio and clipboard writes after a user gesture.
	const onInteract = () => {
		audio.interact();
		clipboard.flush();
	};
	const pointer = setupPointer(app, zoom, onInteract, {
		getFrameBounds: frame.bounds,
		onCursorMove: frame.ensureCursorVisible,
	});
	const useVideo =
		params.get('present') !== 'canvas' &&
		typeof MediaStreamTrackGenerator !== 'undefined';
	const video = createVideo(
		app,
		canvas,
		useVideo,
		(focusZoomed) => {
			cursor.apply();
			if (focusZoomed) zoom.reset();
			else zoom.fit();
		},
		() => zoom.actual,
		frame,
		pointer.focusPoint
	);
	const keyboard = setupKeyboard(app, clipboard, onInteract);
	beforePointerDown = keyboard.onBeforePointerDown;
	afterPointerUp = keyboard.onAfterPointerUp;
	const toolbar = setupToolbar(
		app,
		video.layout,
		pointer.setTrackpad,
		keyboard,
		() => zoom.reset()
	);
	const updateDisplays = toolbar.updateDisplays;
	const files = createFiles(app);
	const mic = createMic(app);
	const resize = createResize(app);
	const direct = createDirect(app);
	const host = createHost(app, {
		audio,
		zoom,
		layout: video.layout,
		keyboard,
		mic,
		clipboard,
		pointer,
		frame,
		setTrackpad: toolbar.setTrackpad,
	});
	onZoomChange = (scale) => {
		toolbar.setZoom(scale);
		host.zoomChanged(scale);
	};
	app.onClipboardRefused = () => host.clipRefused();

	const offscreen = canvas.transferControlToOffscreen();
	post(
		{ t: 'init', canvas: offscreen, url: wsUrl.href, presentToMain: useVideo },
		[offscreen]
	);

	// Stop video when nobody can see it.
	let videoOn: boolean | null = null;
	function updateVisibility(force = false) {
		const on =
			!document.hidden && window.innerWidth > 0 && window.innerHeight > 0;
		if (on !== videoOn || force) {
			videoOn = on;
			post({ t: 'video', on });
		}
	}
	document.addEventListener('visibilitychange', () => {
		updateVisibility();
		if (document.hidden) keyboard.releaseAll(true);
	});
	window.addEventListener('resize', () => {
		video.layout();
		updateVisibility();
	});
	updateVisibility();

	let activeStripes: Stripe[] = [];
	let wasInputPaused = false;
	let decoderErrorMessage: string | null = null;

	worker.addEventListener('message', (e: MessageEvent<FromWorker>) => {
		const m = e.data;
		switch (m.t) {
			case 'frames':
				if (decoderErrorMessage !== null) {
					decoderErrorMessage = null;
					statusEl.classList.remove('error');
					statusEl.removeAttribute('role');
					statusEl.style.display = 'none';
				}
				video.present(m.parts);
				host.framePresented();
				break;
			case 'presented':
				if (decoderErrorMessage !== null) {
					decoderErrorMessage = null;
					statusEl.classList.remove('error');
					statusEl.removeAttribute('role');
					statusEl.style.display = 'none';
				}
				host.framePresented();
				break;
			case 'hello': {
				const nextStripes: Stripe[] =
					m.stripes && m.stripes.length ? m.stripes : [[0, m.h]];
				const geometryChanged =
					app.desk.w !== m.w ||
					app.desk.h !== m.h ||
					!stripesEqual(activeStripes, nextStripes);
				const becameReadOnly = !app.readOnly && !!m.readOnly;
				app.desk.w = m.w;
				app.desk.h = m.h;
				app.remoteMac = m.os === 'macos';
				app.readOnly = !!m.readOnly;
				app.clipboardEnabled = m.clipboard !== false;
				if (!app.clipboardEnabled) clipboard.reset();
				app.tools.classList.toggle('read-only', app.readOnly);
				if (becameReadOnly) {
					keyboard.releaseAll(true);
					mic.stop('host-revoked');
				}
				if (geometryChanged) {
					decoderErrorMessage = null;
					statusEl.classList.remove('error');
					statusEl.removeAttribute('role');
					activeStripes = nextStripes;
					video.build(nextStripes);
					video.layout();
				}
				files.setup(m.files);
				mic.setup(!!m.mic && !app.readOnly);
				mic.onConnected();
				audio.setup(m.audio);
				updateDisplays(m.displays);
				resize.setup(m.resize);
				host.hello(m);
				if (decoderErrorMessage === null) {
					statusEl.style.display = 'none';
				}
				break;
			}
			case 'status':
				if (m.s === 'closed' || m.s === 'ended') {
					direct.close();
					decoderErrorMessage = null;
					statusEl.classList.remove('error');
					statusEl.removeAttribute('role');
					app.desk.w = 0;
					app.inputPaused = true;
					activeStripes = [];
					keyboard.releaseAll(true);
					clipboard.reset();
					// The phone learns why, and nothing stays open while the link is down.
					mic.stop('disconnected');
					mic.onDisconnected();
					host.closed(m.s === 'ended');
					statusEl.style.display = '';
					statusEl.textContent = m.s === 'ended' ? 'Screen sharing ended' : 'Reconnecting…';
				}
				if (m.s === 'open') {
					decoderErrorMessage = null;
					statusEl.classList.remove('error');
					statusEl.removeAttribute('role');
					updateVisibility(true);
				}
				break;
			case 'decoderError': {
				const displayText =
					"This device couldn't play the screen video. Try a smaller picture in Session settings, or reopen on another device.";
				decoderErrorMessage = displayText;
				app.inputPaused = true;
				keyboard.releaseAll(true);
				mic.stop();
				console.warn(
					'[voxl] video decoder failed after software fallback:',
					m.codec ?? 'unknown',
					m.message
				);
				statusEl.classList.add('error');
				statusEl.setAttribute('role', 'alert');
				statusEl.setAttribute('aria-live', 'assertive');
				statusEl.style.display = '';
				statusEl.textContent = displayText;
				host.decoderError(m.codec, m.message, displayText);
				break;
			}
			case 'directAsk':
				direct.ask(m.stun);
				break;
			case 'directAnswer':
				direct.answer(m.sdp);
				break;
			case 'directSend':
				direct.send(m.d);
				break;
			case 'cursor':
				cursor.set(m.buf);
				break;
			case 'clip':
				clipboard.onRemoteText(m.d);
				break;
			case 'clipImage':
				clipboard.onRemoteImage(m.buf);
				break;
			case 'clipRefused':
				host.clipRefused();
				break;
			case 'audio':
				audio.setup(m.on);
				host.changed(m.on);
				break;
			case 'mic':
				mic.onServerMic(m.on, m.mode);
				break;
			case 'micLevel':
				mic.onComputerLevel(m);
				break;
			case 'micListeners':
				mic.onComputerListeners(m);
				break;
			case 'micRoute':
				mic.onComputerRoute(m);
				break;
			case 'micOffer':
				mic.setup(m.on && !app.readOnly);
				break;
			case 'stats':
				window.fps = Math.round(m.fps);
				window.voxlStats = m;
				if (params.has('stats')) {
					statsEl.style.display = 'block';
					statsEl.textContent =
						`${m.fps.toFixed(1)} fps  ${(m.kbps / 1000).toFixed(2)} Mbps\n` +
						`decode ${m.decodeMs.toFixed(1)} ms  server ${m.pipeMs.toFixed(1)} ms\n${m.codec || ''} q=${m.queue}` +
						(window.voxlSound
							? `\nsound ${window.voxlSound.bufferMs.toFixed(0)} ms  gaps ${window.voxlSound.gaps}  drops ${window.voxlSound.drops}`
							: '');
				}
				break;
			case 'health':
				app.inputPaused = m.inputPaused;
				if (m.inputPaused && !wasInputPaused) {
					keyboard.releaseAll(true);
					mic.stop(
						m.staleReason === 'disconnected' ? 'disconnected' : undefined
					);
				}
				wasInputPaused = m.inputPaused;
				host.health(m);
				break;
			case 'sourceState':
				if (m.state === 'closed' || m.state === 'protected' || m.state === 'minimized') {
					keyboard.releaseAll(true);
					if (new URLSearchParams(location.search).get('bar') !== '1') {
						statusEl.style.display = '';
						statusEl.textContent =
							m.state === 'protected'
								? 'This window can’t be shown.'
								: m.state === 'minimized'
									? 'That window is minimized.'
									: 'That window is closed.';
					}
				} else if (m.state === 'live') {
					statusEl.style.display = 'none';
				}
				host.sourceState(m);
				break;
			case 'inputRefused':
				keyboard.releaseAll(true);
				host.inputRefused(m);
				break;
			case 'inputReady':
				host.inputReady(m);
				break;
			case 'log':
				console.warn('[voxl]', m.s);
				break;
		}
	});
}

main();
