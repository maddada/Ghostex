// Microphone: capture -> Opus VoIP (WebCodecs, 10/20 ms) or Int16 PCM fallback -> server,
// which feeds the computer's virtual microphone (Ghostex Microphone / PipeWire / virtual cable).
//
// Supports both Push-to-Talk (`ptt`) and continuous (`live`) modes, iOS play-and-record
// audioSession coordination, live RMS input metering, automatic interruption handling (calls,
// headset/route changes, track end/mute, backgrounding), and a React Native WebView bridge
// (`window.voxlMic` + `ReactNativeWebView.postMessage({ type: 'voxl-mic', ... })`).
//
// A host that shows a microphone panel calls `voxlMic.arm(true)` while the panel is open: the page
// opens the capture once for the whole visit (on iOS a second getUserMedia mutes the first track,
// WebKit bug 179363), keeps the last 400 ms in memory only, and tells the server (`ma,1`) so the
// computer's virtual microphone is warm. A press then sends at once, starting 150 ms before the
// press so the first syllable is kept; nothing leaves the phone before a press. A release keeps
// sending for 120 ms and flushes the worklet and the encoder before `mi,0`, so the last word is
// whole. Hosts that never arm keep today's behaviour.
import { Bin, cmd } from '../protocol';
import type {
	MicLevelMessage,
	MicListenersMessage,
	MicMode,
	MicRouteMessage,
} from '../protocol';
import type { App } from './app';
import { el } from './app';
import { type AudioInputKey, audioInputsChanged, listAudioInputs } from './micDevices';

const RATE = 48000;
const LEVEL_INTERVAL_MS = 50;
const PTT_WARM_TIMEOUT_MS = 10000;
/** Audio the page keeps (in memory, never sent) while the panel is open. */
const PREROLL_KEEP_MS = 400;
/** Sent ahead of a press, so the first syllable is not clipped. */
const PREROLL_SEND_MS = 150;
/** Sent after a release: people let go a moment before the last word ends. */
const TAIL_MS = 120;

export type MicInterruptionReason =
	| 'background'
	| 'call'
	| 'route-change'
	| 'track-ended'
	| 'host-revoked'
	| 'disconnected';

export type MicErrorCode =
	| 'not-allowed'
	| 'no-device'
	| 'insecure-context'
	| 'failed';

/** What the computer's virtual microphone received, measured on the computer. */
export interface ComputerLevel {
	level: number;
	peak: number;
	talking: boolean;
	holes: number;
	bufferMs: number;
	/** `performance.now()` when it arrived. */
	at: number;
}

export interface ComputerListeners {
	apps: string[];
	any: boolean | null;
	defaultInput: string | null;
	defaultIsVirtualMic: boolean | null;
	elsewhere: { app: string; device: string }[];
}

export interface ComputerRoute {
	routed: boolean;
	switched: boolean;
	previous: string | null;
	current: string | null;
	reason: string | null;
}

export interface MicState {
	offered: boolean;
	active: boolean;
	armed: boolean;
	mode: MicMode;
	level: number;
	error: string | null;
	errorCode: MicErrorCode | null;
	interruptedReason: MicInterruptionReason | null;
	codec: 'opus' | 'pcm' | null;
	/** This page understands `voxlMic.arm`. */
	armSupported: true;
	/** The host keeps its microphone panel open (`voxlMic.arm(true)`). */
	held: boolean;
	computer: ComputerLevel | null;
	listeners: ComputerListeners | null;
	route: ComputerRoute | null;
}

type AudioSessionLike = { type: string };

function audioSession(): AudioSessionLike | undefined {
	return (navigator as { audioSession?: AudioSessionLike }).audioSession;
}

function postToReactNative(state: MicState, seq?: number) {
	const rn = (
		window as {
			ReactNativeWebView?: { postMessage(message: string): void };
		}
	).ReactNativeWebView;
	if (!rn || typeof rn.postMessage !== 'function') return;
	try {
		rn.postMessage(
			JSON.stringify(
				seq === undefined
					? { type: 'voxl-mic', ...state }
					: { type: 'voxl-mic', ...state, seq }
			)
		);
	} catch {}
}

export type Mic = ReturnType<typeof createMic>;

declare global {
	interface Window {
		voxlMic?: {
			start(mode?: MicMode): Promise<boolean>;
			stop(reason?: MicInterruptionReason): void;
			setMode(mode: MicMode): void;
			pttDown(): Promise<boolean>;
			pttUp(): void;
			arm(on: boolean): Promise<boolean>;
			state(): MicState;
			sync(): void;
		};
	}
}

export function createMic(app: App, soundOn: () => boolean = () => false) {
	const btn = el<HTMLButtonElement>('mic-btn');
	let offered = false;
	let active = false;
	/** Audio is still going out: from the press until the release's tail and flush are done. */
	let sending = false;
	let armed = false;
	let held = false;
	let mode: MicMode = 'ptt';
	let level = 0;
	let error: string | null = null;
	let errorCode: MicErrorCode | null = null;
	let interruptedReason: MicInterruptionReason | null = null;
	let codec: 'opus' | 'pcm' | null = null;
	let stream: MediaStream | null = null;
	let ctx: AudioContext | null = null;
	let enc: AudioEncoder | null = null;
	let node: AudioWorkletNode | null = null;
	let ts = 0;
	let lastLevelAt = 0;
	let prevSessionType: string | null = null;
	let pttWarmTimer: ReturnType<typeof setTimeout> | null = null;
	let releaseTimer: ReturnType<typeof setTimeout> | null = null;
	let flushWaiter: ((part: Float32Array<ArrayBuffer>) => void) | null = null;
	let captureStarting: Promise<boolean> | null = null;
	/** The audio inputs when the open capture's getUserMedia succeeded (`null`: no capture). */
	let inputsAtOpen: Promise<AudioInputKey[] | null> | null = null;
	let startGen = 0;
	let wantActive = false;
	let emitSeq = 0;
	/** `ma,1` went out on this socket (a reconnect or a revoked offer needs it again). */
	let armSent = false;
	let preroll: { end: number; f: Float32Array<ArrayBuffer> }[] = [];
	let computer: ComputerLevel | null = null;
	let listeners: ComputerListeners | null = null;
	let route: ComputerRoute | null = null;

	function isEngaged(): boolean {
		return active || sending || armed || wantActive || captureStarting !== null;
	}

	function pipelineStillWanted(): boolean {
		return (
			(wantActive || held) &&
			offered &&
			!app.readOnly &&
			!document.hidden
		);
	}

	function startCancelled(gen: number): boolean {
		return gen !== startGen || !pipelineStillWanted();
	}

	function snapshot(): MicState {
		return {
			offered,
			active,
			armed,
			mode,
			level,
			error,
			errorCode,
			interruptedReason,
			codec,
			armSupported: true,
			held,
			computer,
			listeners,
			route,
		};
	}

	function emit() {
		const snap = snapshot();
		emitSeq += 1;
		postToReactNative(snap, emitSeq);
	}

	function show() {
		btn.classList.toggle('on', active);
		btn.classList.toggle('err', error !== null);
		btn.setAttribute('aria-pressed', String(active));
		if (error) btn.title = error;
		else if (active)
			btn.title =
				mode === 'ptt'
					? 'Push-to-talk active (release to mute)'
					: 'Turn microphone off';
		else btn.title = 'Turn microphone on';
		// While the mic is transmitting the toolbar stays up as a recording indicator.
		app.tools.classList.toggle('mic-on', active);
		emit();
	}

	function clearWarmTimer() {
		if (pttWarmTimer !== null) {
			clearTimeout(pttWarmTimer);
			pttWarmTimer = null;
		}
	}

	function cancelRelease() {
		if (releaseTimer !== null) {
			clearTimeout(releaseTimer);
			releaseTimer = null;
		}
	}

	function enterPlayAndRecord() {
		const session = audioSession();
		if (!session) return;
		if (prevSessionType === null) prevSessionType = session.type;
		if (session.type !== 'play-and-record') {
			try {
				session.type = 'play-and-record';
			} catch {}
		}
	}

	function restoreAudioSession() {
		const session = audioSession();
		if (!session || prevSessionType === null) return;
		// Sound turned on meanwhile left the session alone (audio.ts); without 'playback' iOS mutes
		// it under the silent switch.
		const restore = soundOn() ? 'playback' : prevSessionType;
		prevSessionType = null;
		try {
			session.type = restore;
		} catch {}
	}

	async function opusEncoder(): Promise<AudioEncoder | null> {
		if (typeof AudioEncoder === 'undefined') return null;
		const base: AudioEncoderConfig = {
			codec: 'opus',
			sampleRate: RATE,
			numberOfChannels: 1,
			bitrate: 32000,
		};
		const voip10 = {
			...base,
			opus: { frameDuration: 10000, application: 'voip' },
		} as AudioEncoderConfig;
		const voip20 = {
			...base,
			opus: { frameDuration: 20000, application: 'voip' },
		} as AudioEncoderConfig;
		// Try 10 ms low-latency VoIP first, then 20 ms VoIP, then plain Opus.
		for (const config of [voip10, voip20, base]) {
			try {
				// oxlint-disable-next-line no-await-in-loop
				if (!(await AudioEncoder.isConfigSupported(config)).supported) continue;
				const e = new AudioEncoder({
					output: (chunk) => {
						// `sending`, not `active`: what the encoder still holds at a release is sent.
						if (!sending) return;
						const b = new Uint8Array(chunk.byteLength);
						chunk.copyTo(b);
						app.sendBin(Bin.MicOpus, b);
					},
					error: (err) => console.warn('[voxl] microphone encoder', err),
				});
				e.configure(config);
				return e;
			} catch {}
		}
		return null;
	}

	function encodeAndSendChunk(f: Float32Array<ArrayBuffer>) {
		if (f.length === 0) return;
		if (enc && enc.state === 'configured') {
			const data = new AudioData({
				format: 'f32-planar',
				sampleRate: RATE,
				numberOfFrames: f.length,
				numberOfChannels: 1,
				timestamp: ts,
				data: f,
			});
			ts += Math.round((f.length * 1_000_000) / RATE);
			enc.encode(data);
			data.close();
		} else {
			// No WebCodecs audio encoder (e.g. WebKit without AudioEncoder): send 16-bit mono PCM.
			const pcm = new Int16Array(f.length);
			for (let i = 0; i < f.length; i++)
				pcm[i] = Math.max(-1, Math.min(1, f[i])) * 32767;
			app.sendBin(Bin.MicPcm, new Uint8Array(pcm.buffer));
		}
	}

	function onChunk(f: Float32Array<ArrayBuffer>) {
		if (sending) {
			if (active) meter(f);
			encodeAndSendChunk(f);
			return;
		}
		if (!held && !armed) return;
		// Kept in memory only, for the next press; never sent unless the user presses.
		const end = performance.now();
		preroll.push({ end, f });
		while (preroll.length > 0 && end - preroll[0].end > PREROLL_KEEP_MS) preroll.shift();
	}

	function meter(f: Float32Array<ArrayBuffer>) {
		// Compute RMS input level for UI meters (throttled to ~20 Hz).
		const now = performance.now();
		if (now - lastLevelAt < LEVEL_INTERVAL_MS) return;
		lastLevelAt = now;
		let sumSq = 0;
		for (let i = 0; i < f.length; i++) sumSq += f[i] * f[i];
		const rms = Math.sqrt(sumSq / Math.max(1, f.length));
		const nextLevel = Math.min(1, rms * 3.5);
		if (
			Math.abs(nextLevel - level) > 0.02 ||
			(nextLevel === 0 && level !== 0)
		) {
			level = nextLevel;
			emit();
		}
	}

	/** Sends the part of a chunk still in the worklet and what the encoder holds. */
	async function flushCapture() {
		if (node) {
			const part = await new Promise<Float32Array<ArrayBuffer> | null>((resolve) => {
				const timer = setTimeout(() => {
					flushWaiter = null;
					resolve(null);
				}, 100);
				flushWaiter = (p) => {
					clearTimeout(timer);
					flushWaiter = null;
					resolve(p);
				};
				node?.port.postMessage('flush');
			});
			if (part && part.length > 0) encodeAndSendChunk(part);
		}
		if (enc && enc.state === 'configured') {
			try {
				await enc.flush();
			} catch {}
		}
	}

	async function handleDeviceChange() {
		// A capture still opening may be what fired this event (see `audioInputsChanged`).
		if (captureStarting) await captureStarting;
		const baseline = inputsAtOpen;
		if (baseline === null) return;
		const [was, now] = await Promise.all([baseline, listAudioInputs()]);
		// Another capture opened, or this one closed, while the lists were read.
		if (baseline !== inputsAtOpen) return;
		if (!audioInputsChanged(was, now)) {
			if (now !== null) inputsAtOpen = Promise.resolve(now);
			return;
		}
		if (active || sending || wantActive) {
			stop('route-change');
			return;
		}
		if (held && armed) {
			// Headphones in or out while the panel waits: open the capture again on the new
			// route, quietly.
			teardownCapture();
			void warm();
		}
	}

	/** Tells the server the panel is open, once per socket. */
	function syncArm() {
		if (held && offered && !app.readOnly && !armSent) {
			app.send(cmd.micArm(true));
			armSent = true;
		}
	}

	/**
	 * A press or an opened panel ends the last interruption, and the phone hears so at once.
	 *
	 * CDXC:RemoteScreen 2026-12-22 WHY: the page repeats its state with the last reason until a
	 * press, so a message posted just before the press took effect reached the phone after that
	 * press began, and a phone that took it for a new interruption cut the press (151 ms in the
	 * simulator run). Saying "over" before the capture opens lets the phone count only a reason
	 * that comes after it, the same reason included.
	 */
	function endInterruption() {
		if (interruptedReason === null) return;
		interruptedReason = null;
		show();
	}

	/** Opens the capture for the panel without sending anything. */
	async function warm(): Promise<boolean> {
		// Not a new start generation: a press that follows reuses this opening.
		const ok = await ensureCapturePipeline(startGen);
		show();
		return ok;
	}

	async function ensureCapturePipeline(gen: number): Promise<boolean> {
		while (!startCancelled(gen)) {
			if (stream && ctx && node) {
				if (ctx.state !== 'running') await ctx.resume();
				return !startCancelled(gen) && !!stream && !!ctx && !!node;
			}
			if (captureStarting) {
				const ok = await captureStarting;
				if (startCancelled(gen)) {
					if (ok && !pipelineStillWanted()) teardownCapture();
					return false;
				}
				if (ok && stream && ctx && node) {
					return true;
				}
				// If the shared startup failed with a real error (e.g. permission denied),
				// do not spin; if it was only cancelled by an earlier tap, retry cleanly for
				// this active hold.
				if (error !== null) return false;
				continue;
			}
			captureStarting = (async () => {
				error = null;
				errorCode = null;
				if (!navigator.mediaDevices?.getUserMedia) {
					error = window.isSecureContext
						? 'No microphone available'
						: 'Microphone requires a secure context';
					errorCode = window.isSecureContext ? 'no-device' : 'insecure-context';
					show();
					return false;
				}
				let localMedia: MediaStream | null = null;
				let localCtx: AudioContext | null = null;
				let localEnc: AudioEncoder | null = null;
				let localNode: AudioWorkletNode | null = null;
				const cleanupLocal = () => {
					// A capture that never opened leaves no input list to compare with.
					inputsAtOpen = null;
					localMedia?.getTracks().forEach((t) => t.stop());
					localNode?.port.close();
					localNode?.disconnect();
					localCtx?.close().catch(() => {});
					if (localEnc && localEnc.state !== 'closed') {
						try {
							localEnc.close();
						} catch {}
					}
					restoreAudioSession();
				};
				try {
					enterPlayAndRecord();
					const media = await navigator.mediaDevices.getUserMedia({
						audio: {
							channelCount: 1,
							sampleRate: RATE,
							echoCancellation: true,
							noiseSuppression: true,
							autoGainControl: true,
						},
					});
					localMedia = media;
					inputsAtOpen = listAudioInputs();
					// Check current wanted state (not only the originating gen) so a quick
					// tap followed immediately by a hold reuses the opening stream cleanly.
					if (!pipelineStillWanted()) {
						cleanupLocal();
						return false;
					}
					for (const track of media.getAudioTracks()) {
						track.addEventListener('ended', () => {
							if (stream === media && isEngaged()) stop('track-ended');
						});
						track.addEventListener('mute', () => {
							if (stream === media && isEngaged()) stop('call');
						});
					}
					const audioCtx = new AudioContext({
						sampleRate: RATE,
						latencyHint: 'interactive',
					});
					localCtx = audioCtx;
					audioCtx.addEventListener('statechange', () => {
						const st = audioCtx.state as string;
						if (ctx === audioCtx && st === 'interrupted' && isEngaged()) {
							stop('call');
						}
					});
					await audioCtx.audioWorklet.addModule('mic.js');
					if (!pipelineStillWanted()) {
						cleanupLocal();
						return false;
					}
					localEnc = await opusEncoder();
					if (!pipelineStillWanted()) {
						cleanupLocal();
						return false;
					}
					localNode = new AudioWorkletNode(audioCtx, 'mic-capture', {
						numberOfInputs: 1,
						numberOfOutputs: 0,
						channelCount: 1,
						channelCountMode: 'explicit',
					});
					localNode.port.addEventListener(
						'message',
						(e: MessageEvent<Float32Array<ArrayBuffer> | { flushed: Float32Array<ArrayBuffer> }>) => {
							const data = e.data;
							if (data instanceof Float32Array) onChunk(data);
							else if (data && 'flushed' in data) flushWaiter?.(data.flushed);
						}
					);
					localNode.port.start();
					audioCtx.createMediaStreamSource(media).connect(localNode);
					if (audioCtx.state !== 'running') await audioCtx.resume();
					if (!pipelineStillWanted()) {
						cleanupLocal();
						return false;
					}
					stream = localMedia;
					ctx = localCtx;
					enc = localEnc;
					codec = localEnc ? 'opus' : 'pcm';
					node = localNode;
					armed = true;
					return true;
				} catch (err) {
					console.warn('[voxl] microphone unavailable', err);
					cleanupLocal();
					teardownCapture();
					if (err instanceof DOMException && err.name === 'NotAllowedError') {
						error = 'Microphone access was blocked';
						errorCode = 'not-allowed';
					} else if (err instanceof DOMException && err.name === 'NotFoundError') {
						error = 'No microphone available';
						errorCode = 'no-device';
					} else {
						error = 'No microphone available';
						errorCode = 'failed';
					}
					show();
					return false;
				} finally {
					captureStarting = null;
				}
			})();
			const ok = await captureStarting;
			if (startCancelled(gen)) {
				if (ok && !pipelineStillWanted()) teardownCapture();
				return false;
			}
			if (ok && stream && ctx && node) {
				return true;
			}
			if (error !== null) return false;
		}
		return false;
	}

	function teardownCapture() {
		clearWarmTimer();
		cancelRelease();
		flushWaiter = null;
		stream?.getTracks().forEach((t) => t.stop());
		node?.port.close();
		node?.disconnect();
		ctx?.close().catch(() => {});
		if (enc && enc.state !== 'closed') {
			try {
				enc.close();
			} catch {}
		}
		stream = null;
		ctx = null;
		enc = null;
		node = null;
		inputsAtOpen = null;
		armed = false;
		sending = false;
		codec = null;
		level = 0;
		preroll = [];
		restoreAudioSession();
	}

	async function start(nextMode: MicMode = mode): Promise<boolean> {
		if (!offered || app.readOnly || document.hidden) return false;
		if (app.inputPaused) {
			// Nothing reaches the computer now; `resumed` says when a start can work again.
			interruptedReason = 'disconnected';
			show();
			return false;
		}
		if (active && releaseTimer === null) {
			if (mode !== nextMode) setMode(nextMode);
			return true;
		}
		const pressedAt = performance.now();
		if (sending) {
			// Pressed again within the release's tail: the same burst simply goes on.
			cancelRelease();
			wantActive = true;
			active = true;
			mode = nextMode;
			show();
			return true;
		}
		const gen = ++startGen;
		wantActive = true;
		mode = nextMode;
		endInterruption();
		clearWarmTimer();
		const ok = await ensureCapturePipeline(gen);
		if (!ok) return false;
		// Re-check in case PTT was released, stop() ran, page backgrounded, or the host's gate changed while getUserMedia was pending.
		if (startCancelled(gen)) {
			if (!pipelineStillWanted()) {
				teardownCapture();
				show();
			}
			return false;
		}
		// What the page kept from shortly before the press goes first, so the first syllable is
		// whole; the server leaves this burst out of its network-delay estimate.
		const from = pressedAt - PREROLL_SEND_MS;
		const lead = preroll.filter((c) => c.end > from);
		preroll = [];
		const leadMs = lead.reduce((ms, c) => ms + (c.f.length * 1000) / RATE, 0);
		active = true;
		sending = true;
		error = null;
		errorCode = null;
		app.send(cmd.mic(true, mode, leadMs));
		for (const c of lead) encodeAndSendChunk(c.f);
		show();
		return true;
	}

	/** Ends a burst: keeps sending for the tail, flushes, then tells the server. */
	function release(stopCommand: string, afterwards: () => void) {
		cancelRelease();
		releaseTimer = setTimeout(() => {
			releaseTimer = null;
			void (async () => {
				await flushCapture();
				// Pressed again while flushing: that press keeps the burst going.
				if (active || releaseTimer !== null) return;
				sending = false;
				app.send(stopCommand);
				afterwards();
				show();
			})();
		}, TAIL_MS);
	}

	async function pttDown(): Promise<boolean> {
		return start('ptt');
	}

	function pttUp() {
		const hadPending = wantActive || captureStarting !== null;
		wantActive = false;
		startGen += 1;
		if (!active && !armed) {
			if (hadPending) show();
			return;
		}
		if (active) {
			active = false;
			level = 0;
			// The panel may close during the tail: then nothing keeps the capture open.
			release(cmd.mic(false, 'ptt'), () => {
				if (!held && pttWarmTimer === null) teardownCapture();
			});
		}
		clearWarmTimer();
		if (!held) {
			// Keep capture armed briefly for near-zero attack latency on the next press,
			// then release the OS microphone hardware automatically.
			pttWarmTimer = setTimeout(() => {
				if (!active && !wantActive && !held) stop();
			}, PTT_WARM_TIMEOUT_MS);
		}
		show();
	}

	/** With a `reason` (call, background, revoked, link lost) the capture closes now, no tail. */
	function stop(reason?: MicInterruptionReason) {
		const wasSending = sending;
		const hadMic = active || sending || armed || wantActive || captureStarting !== null;
		wantActive = false;
		startGen += 1;
		active = false;
		if (reason && hadMic) interruptedReason = reason;
		else if (!reason) interruptedReason = null;
		if (!reason && wasSending) {
			// The user stopped (Keep on off, mute): the last words still go out, and with the
			// panel open the capture stays warm for the next press.
			level = 0;
			release(cmd.mic(false), () => {
				armAgain();
				if (!held) teardownCapture();
			});
			show();
			return;
		}
		// An interruption (call, background, revoked, route change) stops at once, and the
		// capture opens again when the page can.
		if (wasSending || armed) {
			app.send(cmd.mic(false));
			armAgain();
		}
		teardownCapture();
		show();
	}

	/**
	 * The computer's stop (`mi,0`) also ends the panel's arm there: a panel still open says so
	 * again, so the computer goes on telling who hears it.
	 *
	 * CDXC:RemoteScreen 2026-12-22 WHY: after a call or Keep on switched off, the panel stayed open but the computer had dropped it and the page never said `ma,1` again, so "who hears you" stopped until the panel was reopened.
	 */
	function armAgain() {
		armSent = false;
		syncArm();
	}

	function setMode(nextMode: MicMode) {
		if (mode === nextMode) return;
		const wasActive = active;
		mode = nextMode;
		if (wasActive) {
			app.send(cmd.mic(true, mode));
		}
		show();
	}

	/** The host's microphone panel opened (`true`) or closed. */
	async function arm(on: boolean): Promise<boolean> {
		if (!on) {
			const was = held;
			held = false;
			preroll = [];
			if (was && armSent) app.send(cmd.micArm(false));
			armSent = false;
			if (!active && !sending && !wantActive) teardownCapture();
			show();
			return false;
		}
		if (app.readOnly) return false;
		held = true;
		if (!app.inputPaused) endInterruption();
		syncArm();
		if (!offered || document.hidden) {
			show();
			return false;
		}
		return warm();
	}

	/**
	 * The picture is live again after a pause that stopped the microphone with 'disconnected': the
	 * reason is over, which is what lets the phone start Keep on again, and the panel warms up.
	 */
	function resumed() {
		if (interruptedReason !== 'disconnected') return;
		endInterruption();
		syncArm();
		if (held && offered && !armed) void warm();
	}

	/** The socket closed: a new one knows nothing of the panel. */
	function onDisconnected() {
		armSent = false;
	}

	/**
	 * A `hello` arrived (a new socket, or the same one after a display or window change): the
	 * panel is told once per socket.
	 */
	function onConnected() {
		syncArm();
		if (held && offered && !armed) void warm();
	}

	function setup(enabled: boolean) {
		const nextOffered =
			enabled && !app.readOnly && !!navigator.mediaDevices?.getUserMedia;
		const wasEngaged = isEngaged();
		const wasOffered = offered;
		offered = nextOffered;
		app.tools.classList.toggle('mic', offered);
		if (!offered) {
			// The computer turned it off or the computer became read-only: it dropped the
			// arm too, so it is sent again when the microphone is offered again.
			armSent = false;
			if (wasEngaged) stop('host-revoked');
			else show();
			return;
		}
		if (!wasOffered) {
			syncArm();
			if (held && !armed) void warm();
		}
		show();
	}

	function onServerMic(on: boolean, serverMode?: MicMode) {
		if (serverMode) mode = serverMode;
		if (!on && (active || sending || wantActive)) {
			// Server revoked or another viewer took the microphone.
			wantActive = false;
			startGen += 1;
			active = false;
			interruptedReason = 'host-revoked';
			if (held) {
				// Keep the panel's capture warm; only this burst ended.
				cancelRelease();
				sending = false;
				level = 0;
			} else {
				teardownCapture();
			}
			show();
		}
	}

	function onComputerLevel(m: MicLevelMessage) {
		computer = {
			level: Math.min(1, m.rms * 3.5),
			peak: m.peak,
			talking: m.talking,
			holes: m.holes,
			bufferMs: m.bufferMs,
			at: performance.now(),
		};
		emit();
	}

	function onComputerListeners(m: MicListenersMessage) {
		listeners = {
			apps: Array.isArray(m.apps) ? m.apps : [],
			any: m.any ?? null,
			defaultInput: m.defaultInput ?? null,
			defaultIsVirtualMic: m.defaultIsVirtualMic ?? null,
			elsewhere: Array.isArray(m.elsewhere) ? m.elsewhere : [],
		};
		emit();
	}

	function onComputerRoute(m: MicRouteMessage) {
		route = {
			routed: !!m.routed,
			switched: !!m.switched,
			previous: m.previous ?? null,
			current: m.current ?? null,
			reason: m.reason ?? null,
		};
		emit();
	}

	// Stop the microphone whenever the page/app goes to background or closes (even if capture is
	// still starting); with the panel still open it warms up again when the page is back.
	document.addEventListener('visibilitychange', () => {
		if (document.hidden) {
			if (isEngaged()) stop('background');
		} else if (held && offered && !armed) {
			void warm();
		}
	});
	window.addEventListener('pagehide', () => {
		if (isEngaged()) stop('background');
	});
	navigator.mediaDevices?.addEventListener?.('devicechange', handleDeviceChange);

	// Default toolbar button toggles Live mode when clicked directly.
	btn.addEventListener('click', () => (active ? stop() : void start('live')));

	const api = {
		setup,
		start,
		stop,
		setMode,
		pttDown,
		pttUp,
		arm,
		onConnected,
		resumed,
		onDisconnected,
		onServerMic,
		onComputerLevel,
		onComputerListeners,
		onComputerRoute,
		state: snapshot,
	};

	window.voxlMic = {
		start: api.start,
		stop: api.stop,
		setMode: api.setMode,
		pttDown: api.pttDown,
		pttUp: api.pttUp,
		arm: api.arm,
		state: api.state,
		sync: () => emit(),
	};

	return api;
}
