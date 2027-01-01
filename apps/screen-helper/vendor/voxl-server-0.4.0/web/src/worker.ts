// Owns the WebSocket, decodes H.264 and HEVC (H.265) with WebCodecs and paints straight onto
// an OffscreenCanvas the moment each frame is decoded (no rAF queueing), or hands the frames to
// the page when it presents them through <video>. Enforces a stale-frame input lock that pauses
// remote input whenever the presented picture is old or stalled, and publishes P50/P95 latency
// telemetry.
import { Direct } from './direct';
import { Bin, cmd, parseVideoHeader, VIDEO_HEADER_BYTES } from './protocol';
import type {
	AudioMode,
	FromWorker,
	HealthMessage,
	PcmChunk,
	ServerMessage,
	StaleReason,
	Stripe,
	StripeFrame,
	ToWorker,
} from './protocol';

declare const self: DedicatedWorkerGlobalScope;

const noDraw = /nodraw/.test(self.location.search);
let presentToMain = false;
let ws: WebSocket | null = null;
let wsOpen = false;
let url = '';
let canvas: OffscreenCanvas | null = null;
let ctx: OffscreenCanvasRenderingContext2D | null = null;
let audioDecoder: AudioDecoder | null = null;
let audioPort: MessagePort | null = null;
let audioTs = 0;
let wantVideo = true;
let wantAudio: AudioMode = 0;

/** Commands that never act on the remote desktop and stay allowed while input is paused. */
const SAFE_WHILE_STALE = new Set([
	'a', 'v', 'au', 'kf', 'po', 'r', 'co', 'px', 'do', 'dc', 'dx',
	// The microphone panel opened or closed: sends no sound by itself, and said only once.
	'ma',
]);

/** Freshness and latency thresholds for pausing input on stale pictures. */
const STALE_FRAME_MS = 2000;
const STALE_DECODE_MS = 2000;
const HIGH_RTT_MS = 1500;
/** Without a first picture this long, pointer moves go through: they may wake a sleeping display. */
const WAKE_AFTER_MS = 3000;
const HEALTH_TICK_MS = 250;
const WINDOW_SIZE = 60;
/** Time horizon for latency windows so old codec-switch or transient spikes expire on still screens. */
const WINDOW_MAX_AGE_MS = 5000;
/** Grace window after connect, codec switch or geometry change so one-off IDRs do not blame the link. */
const SWITCH_GRACE_MS = 2000;
/** Automatic capture pixel steps used when the local H.264 decoder itself cannot keep up. */
const SLOW_DECODER_PIXEL_STEPS = [921_600, 518_400] as const;
const HEVC_RETRY_INITIAL_MS = 60_000;
const HEVC_RETRY_MAX_MS = 300_000;
const PIXEL_STEP_HOLD_INITIAL_MS = 15_000;
const PIXEL_STEP_HOLD_MAX_MS = 120_000;
const MIN_DECODE_SAMPLES = 10;

interface ServerTelemetry {
	t: 'telemetry';
	idle: boolean;
	encoder?: string;
	hw?: boolean;
	zeroCopy?: boolean;
	weakLink?: boolean;
	/** The weak link is costing this viewer sharpness right now, and in Balanced frames. */
	simplified?: boolean;
	encodeMs?: number;
	rttMs?: number;
	netQueueMs?: number;
	targetKbps?: number;
	deliveredKbps?: number;
	/** What the link has shown it carries (kbit/s), 0 when unknown. */
	capacityKbps?: number;
	inflight?: number;
	oldestMs?: number;
}

// The screen arrives as independent video stripes (H.264 or HEVC), one decoder each. A frame is
// a set of stripe updates sharing an id; frames are presented whole and in order.
type DecoderAccel = 'prefer-hardware' | 'no-preference';
interface StripeState {
	dec: VideoDecoder | null;
	codec: string | null;
	codecId: number;
	accel: DecoderAccel;
	waitingKey: boolean;
	ts: number;
	/** Decoder timestamp -> frame id. */
	ids: Map<number, number>;
}
interface PendingFrame {
	need: number;
	got: StripeFrame[];
	t0: number;
	/** Arrival timestamp of the latest stripe for this frame (for accurate multi-stripe decodeMs). */
	lastPartAt: number;
	pipeMs: number;
}
let layout: Stripe[] = [];
let deskW = 0;
let deskH = 0;
let awaitingInitialHello = true;
/** OffscreenCanvas path: emit `{ t: 'presented' }` once on the next painted frame. */
let notifyPresented = true;
let preferredAccel: DecoderAccel = 'prefer-hardware';
let decodedWithNoPreference = false;
let decoderFailed = false;
let decoderGeneration = 0;
const stripes: StripeState[] = [];
const frames = new Map<number, PendingFrame>();
/** Frame ids awaiting presentation, oldest first. */
const order: number[] = [];
let kfRequested = -Infinity;
/** A keyframe was asked for and has not come yet. */
let kfMissing = false;

function stripesEqual(a: Stripe[], b: Stripe[]): boolean {
	if (a.length !== b.length) return false;
	for (let i = 0; i < a.length; i++) {
		if (a[i][0] !== b[i][0] || a[i][1] !== b[i][1]) return false;
	}
	return true;
}

/** Time-bounded rolling sample window for P50/P95 latency computation. */
class RollingWindow {
	private buf: { t: number; v: number }[] = [];
	constructor(
		private readonly cap: number,
		private readonly maxAgeMs: number = WINDOW_MAX_AGE_MS
	) {}
	private prune(now: number) {
		const cutoff = now - this.maxAgeMs;
		let drop = 0;
		while (drop < this.buf.length && this.buf[drop].t < cutoff) drop++;
		if (drop > 0) this.buf.splice(0, drop);
	}
	push(v: number, now = performance.now()) {
		if (!Number.isFinite(v) || v < 0) return;
		this.prune(now);
		this.buf.push({ t: now, v });
		if (this.buf.length > this.cap) {
			this.buf.splice(0, this.buf.length - this.cap);
		}
	}
	clear() {
		this.buf.length = 0;
	}
	count(now = performance.now()): number {
		this.prune(now);
		return this.buf.length;
	}
	countAbove(threshold: number, now = performance.now()): number {
		this.prune(now);
		let n = 0;
		for (let i = 0; i < this.buf.length; i++) {
			if (this.buf[i].v >= threshold) n++;
		}
		return n;
	}
	percentile(p: number, now = performance.now()): number {
		this.prune(now);
		if (!this.buf.length) return 0;
		const sorted = this.buf.map((s) => s.v).sort((a, b) => a - b);
		const pos = Math.min(
			sorted.length - 1,
			Math.max(0, Math.ceil(p * sorted.length) - 1)
		);
		return sorted[pos];
	}
}

const decodeWin = new RollingWindow(WINDOW_SIZE);
const e2eWin = new RollingWindow(WINDOW_SIZE);

/** Ghostex: how long each frame waited for lost packets, for its ack. */
const heldBy = new Map<number, number>();
const direct = new Direct({
	deliver: (message, held) => {
		if (held > 0) {
			const { frame } = parseVideoHeader(message);
			heldBy.set(frame, Math.max(held, heldBy.get(frame) ?? 0));
		}
		onVideo(message);
	},
	reply: (d) => post({ t: 'directSend', d }),
	started: () => resetDecoder(),
	lost: () => {
		resetDecoder();
		requestKeyframe();
	},
});
const st = {
	frames: 0,
	bytes: 0,
	decodeMs: 0,
	pipeMs: 0,
	lastReport: performance.now(),
	lastFps: 0,
	lastKbps: 0,
	dropped: 0,
};

const health = {
	hasPresentedFrame: false,
	requireFreshFrameToUnlock: true,
	lastFreshAt: 0,
	lastServerRxAt: 0,
	/** When this socket opened, so a first picture that never comes can be told. */
	openedAt: 0,
	encoder: null as string | null,
	hw: false,
	zeroCopy: false,
	serverWeakLink: false,
	weakLink: false,
	serverSimplified: false,
	pictureSimplified: false,
	switchGraceUntil: 0,
	encodeMs: 0,
	rttMs: 0,
	netQueueMs: 0,
	targetKbps: 0,
	deliveredKbps: 0,
	serverInflight: 0,
	serverOldestMs: 0,
	hevcSupported: false,
	hevcProbedSupported: false,
	hevcFailed: false,
	hevcErrorFailed: false,
	hevcRetryAt: 0,
	hevcRetryBackoffMs: HEVC_RETRY_INITIAL_MS,
	slowHevcScore: 0,
	slowDecodeScore: 0,
	requestedMaxPixels: Number.POSITIVE_INFINITY,
	nextSizeStepAt: 0,
	pixelHoldUntil: 0,
	pixelHoldBackoffMs: PIXEL_STEP_HOLD_INITIAL_MS,
	stale: true,
	staleReason: 'connecting' as StaleReason,
	inputPaused: true,
	staleTransitions: 0,
	staleRejectedInput: 0,
	lastRejectEmitAt: 0,
	rejectEmitTimer: null as ReturnType<typeof setTimeout> | null,
};

function noteRejectedInput() {
	health.staleRejectedInput++;
	const now = performance.now();
	if (now - health.lastRejectEmitAt >= 150) {
		health.lastRejectEmitAt = now;
		postHealth(now);
	} else if (health.rejectEmitTimer === null) {
		health.rejectEmitTimer = setTimeout(() => {
			health.rejectEmitTimer = null;
			health.lastRejectEmitAt = performance.now();
			postHealth(health.lastRejectEmitAt);
		}, 120);
	}
}

// Firefox throws if getContext('2d') is called twice on one canvas; reuse it.
// Fall back to default attrs if the ones below are rejected.
function get2dContext(
	c: OffscreenCanvas
): OffscreenCanvasRenderingContext2D | null {
	if (ctx) return ctx;
	try {
		return c.getContext('2d', { alpha: false, desynchronized: true });
	} catch {
		try {
			return c.getContext('2d');
		} catch {
			return null;
		}
	}
}

function send(s: string) {
	if (ws && ws.readyState === WebSocket.OPEN) ws.send(s);
}
function post(m: FromWorker, transfer: Transferable[] = []) {
	self.postMessage(m, transfer);
}

function currentFrameAgeMs(now: number): number {
	if (!health.hasPresentedFrame || health.lastFreshAt === 0) return 0;
	return Math.max(0, Math.round(now - health.lastFreshAt));
}

function currentDecodeStallMs(now: number): number {
	if (!order.length) return 0;
	const oldest = frames.get(order[0]);
	return oldest ? Math.max(0, now - oldest.t0) : 0;
}

function postHealth(now = performance.now()) {
	const msg: HealthMessage = {
		t: 'health',
		stale: health.stale,
		staleReason: health.staleReason,
		weakLink: health.weakLink,
		pictureSimplified: health.pictureSimplified,
		inputPaused: health.inputPaused,
		frameAgeMs: currentFrameAgeMs(now),
		rttMs: health.rttMs,
		netQueueMs: Number(health.netQueueMs.toFixed(1)),
		decodeP50Ms: Number(decodeWin.percentile(0.5, now).toFixed(1)),
		decodeP95Ms: Number(decodeWin.percentile(0.95, now).toFixed(1)),
		e2eP50Ms: Number(e2eWin.percentile(0.5, now).toFixed(1)),
		e2eP95Ms: Number(e2eWin.percentile(0.95, now).toFixed(1)),
		encodeMs: Number(health.encodeMs.toFixed(2)),
		fps: Number(st.lastFps.toFixed(1)),
		kbps: Math.round(st.lastKbps),
		targetKbps: health.targetKbps,
		deliveredKbps: health.deliveredKbps,
		codec: stripes[0]?.codec ?? null,
		encoder: health.encoder,
		hw: health.hw,
		zeroCopy: health.zeroCopy,
		hevcSupported: health.hevcSupported,
		staleTransitions: health.staleTransitions,
		staleRejectedInput: health.staleRejectedInput,
	};
	post(msg);
}

function evaluateHealth(now = performance.now(), forceEmit = false) {
	let reason: StaleReason = null;
	const ageMs = currentFrameAgeMs(now);
	const decodeStallMs = currentDecodeStallMs(now);
	const rxGapMs = health.lastServerRxAt ? now - health.lastServerRxAt : 0;

	if (!wsOpen) {
		reason = 'disconnected';
	} else if (decoderFailed) {
		reason = 'decode-stall';
	} else if (!wantVideo) {
		reason = 'hidden';
	} else if (!health.hasPresentedFrame || health.requireFreshFrameToUnlock) {
		reason = !health.hasPresentedFrame
			? 'connecting'
			: health.staleReason === 'decode-stall'
				? 'decode-stall'
				: 'frame-age';
	} else if (decodeStallMs >= STALE_DECODE_MS) {
		reason = 'decode-stall';
	} else if (ageMs >= STALE_FRAME_MS || rxGapMs >= STALE_FRAME_MS) {
		reason = 'frame-age';
	} else if (
		health.rttMs >= HIGH_RTT_MS ||
		health.serverOldestMs >= STALE_FRAME_MS
	) {
		reason = 'high-latency';
	}

	const stale = reason !== null;
	const inputPaused = stale;
	const weakLink = wsOpen && health.serverWeakLink;
	const pictureSimplified = weakLink && health.serverSimplified;
	const changed =
		stale !== health.stale ||
		reason !== health.staleReason ||
		inputPaused !== health.inputPaused ||
		weakLink !== health.weakLink ||
		pictureSimplified !== health.pictureSimplified;

	if (changed) {
		const wasPaused = health.inputPaused;
		health.stale = stale;
		health.staleReason = reason;
		health.inputPaused = inputPaused;
		health.weakLink = weakLink;
		health.pictureSimplified = pictureSimplified;

		if (!wasPaused && inputPaused) {
			health.staleTransitions++;
			if (reason === 'frame-age' || reason === 'decode-stall' || reason === 'disconnected') {
				health.requireFreshFrameToUnlock = true;
			}
			// Release any held keys/mouse buttons and stop phone mic immediately so nothing sticks on the computer.
			if (wsOpen) {
				send(cmd.releaseAll);
				send(cmd.mic(false));
				if (!decoderFailed) {
					if (reason === 'decode-stall') {
						// Clear the jammed decode queue so the recovery keyframe can present cleanly.
						resetDecoder();
						requestKeyframe();
					} else if (reason === 'frame-age') {
						requestKeyframe();
					}
				}
			}
		}
		postHealth(now);
	} else if (forceEmit) {
		postHealth(now);
	}
}

function fallbackFromHevc(
	reason: string,
	now = performance.now(),
	permanentError = true
) {
	if (permanentError) {
		health.hevcErrorFailed = true;
	}
	if (health.hevcFailed) return;
	health.hevcFailed = true;
	health.hevcSupported = false;
	health.slowHevcScore = 0;
	health.slowDecodeScore = 0;
	health.switchGraceUntil = now + SWITCH_GRACE_MS;
	if (!health.hevcErrorFailed) {
		health.hevcRetryAt = now + health.hevcRetryBackoffMs;
		health.hevcRetryBackoffMs = Math.min(
			HEVC_RETRY_MAX_MS,
			health.hevcRetryBackoffMs * 2
		);
	}
	decodeWin.clear();
	post({ t: 'log', s: `HEVC fallback to H.264: ${reason}` });
	if (wsOpen) {
		send(cmd.codecCaps(['h264']));
	}
}

/**
 * Handles slow local video decoding silently on the device from sustained evidence (never a single
 * spike), with a clean way back up for both HEVC and picture size once decoding is fast again:
 * 1. On HEVC: sustained slow decode falls back to H.264 (and retries HEVC after backoff if fast).
 * 2. On H.264: sustained slow decode steps down capture pixels via `px`, and steps back up (`px,0`)
 *    after a hold period of sustained fast decoding.
 */
function maybeAdaptSlowDecoder(now: number, decodeMs: number, codecId: number) {
	if (now < health.switchGraceUntil) return;
	const n = decodeWin.count(now);
	const p50 = decodeWin.percentile(0.5, now);

	if (codecId === 1) {
		if (decodeMs >= 50) {
			health.slowHevcScore += 1;
		} else if (decodeMs <= 25) {
			health.slowHevcScore = Math.max(0, health.slowHevcScore - 1);
		}
		const slowCount = decodeWin.countAbove(50, now);
		const sustainedSlow =
			n >= MIN_DECODE_SAMPLES && (p50 >= 42 || slowCount >= 6);
		if (health.slowHevcScore >= 8 || sustainedSlow) {
			fallbackFromHevc(
				`sustained slow HEVC decode (n=${n}, p50=${p50.toFixed(0)} ms, slow=${slowCount})`,
				now,
				false
			);
		}
		return;
	}

	health.slowHevcScore = 0;

	// Way back up for HEVC after a temporary slow-decode fallback (never after a hard decoder error).
	if (
		health.hevcFailed &&
		!health.hevcErrorFailed &&
		health.hevcProbedSupported &&
		health.hevcRetryAt > 0 &&
		now >= health.hevcRetryAt &&
		n >= 12 &&
		p50 <= 18 &&
		decodeWin.countAbove(35, now) <= 1
	) {
		health.hevcFailed = false;
		health.hevcSupported = true;
		health.hevcRetryAt = 0;
		health.switchGraceUntil = now + SWITCH_GRACE_MS;
		decodeWin.clear();
		post({ t: 'log', s: `re-enabling HEVC after sustained fast decode (p50=${p50.toFixed(0)} ms)` });
		if (wsOpen) {
			send(cmd.codecCaps(['hevc', 'h264']));
		}
		return;
	}

	if (decodeMs >= 65) {
		health.slowDecodeScore += 1;
	} else if (decodeMs <= 30) {
		health.slowDecodeScore = Math.max(0, health.slowDecodeScore - 1);
	}

	const slowCount = decodeWin.countAbove(65, now);
	const sustainedSlow =
		n >= MIN_DECODE_SAMPLES && (p50 >= 55 || slowCount >= 6);

	if (now >= health.nextSizeStepAt && (health.slowDecodeScore >= 8 || sustainedSlow)) {
		const currentPx = deskW * deskH;
		if (currentPx > 0) {
			const nextPx = SLOW_DECODER_PIXEL_STEPS.find(
				(step) => step < currentPx * 0.9 && step < health.requestedMaxPixels
			);
			if (nextPx !== undefined) {
				health.requestedMaxPixels = nextPx;
				health.slowDecodeScore = 0;
				health.switchGraceUntil = now + SWITCH_GRACE_MS;
				health.nextSizeStepAt = now + 5000;
				health.pixelHoldUntil = now + health.pixelHoldBackoffMs;
				health.pixelHoldBackoffMs = Math.min(
					PIXEL_STEP_HOLD_MAX_MS,
					health.pixelHoldBackoffMs * 2
				);
				decodeWin.clear();
				post({
					t: 'log',
					s: `sustained slow H.264 decoder (n=${n}, p50=${p50.toFixed(0)} ms); lowering picture size to ${nextPx} px`,
				});
				if (wsOpen) {
					send(cmd.maxPixels(nextPx));
				}
				return;
			}
		}
	}

	// Way back up for capture size once decoding has been comfortably fast past the hold window.
	if (
		Number.isFinite(health.requestedMaxPixels) &&
		now >= health.pixelHoldUntil &&
		n >= 12 &&
		p50 <= 22 &&
		decodeWin.countAbove(40, now) <= 1
	) {
		const idx = SLOW_DECODER_PIXEL_STEPS.indexOf(
			health.requestedMaxPixels as (typeof SLOW_DECODER_PIXEL_STEPS)[number]
		);
		const nextUp = idx > 0 ? SLOW_DECODER_PIXEL_STEPS[idx - 1] : 0;
		health.requestedMaxPixels = nextUp > 0 ? nextUp : Number.POSITIVE_INFINITY;
		health.slowDecodeScore = 0;
		health.switchGraceUntil = now + SWITCH_GRACE_MS;
		health.nextSizeStepAt = now + 5000;
		health.pixelHoldUntil = nextUp > 0 ? now + PIXEL_STEP_HOLD_INITIAL_MS : 0;
		decodeWin.clear();
		post({
			t: 'log',
			s: `H.264 decoder fast again (p50=${p50.toFixed(0)} ms); restoring picture cap to ${nextUp === 0 ? 'full' : `${nextUp} px`}`,
		});
		if (wsOpen) {
			send(cmd.maxPixels(nextUp));
		}
	}
}

async function probeCodecSupport() {
	if (typeof VideoDecoder === 'undefined' || !VideoDecoder.isConfigSupported) return;
	let hevc = false;
	if (!health.hevcErrorFailed) {
		for (const candidate of ['hev1.1.6.L120.90', 'hvc1.1.6.L120.90']) {
			try {
				const res = await VideoDecoder.isConfigSupported({
					codec: candidate,
					optimizeForLatency: true,
					hardwareAcceleration: 'prefer-hardware',
				});
				if (res.supported) {
					hevc = true;
					break;
				}
			} catch {}
		}
	}
	health.hevcProbedSupported = hevc;
	health.hevcSupported = hevc && !health.hevcFailed;
	// Inform server of decoder capabilities; older servers ignore unknown commands cleanly.
	if (wsOpen) {
		send(cmd.codecCaps(health.hevcSupported ? ['hevc', 'h264'] : ['h264']));
	}
}

function connect() {
	const sock = new WebSocket(url);
	ws = sock;
	sock.binaryType = 'arraybuffer';
	sock.addEventListener('open', () => {
		wsOpen = true;
		awaitingInitialHello = true;
		decoderFailed = false;
		decodedWithNoPreference = false;
		deskW = 0;
		deskH = 0;
		layout = [];
		const openNow = performance.now();
		health.lastServerRxAt = openNow;
		health.openedAt = openNow;
		health.switchGraceUntil = openNow + SWITCH_GRACE_MS;
		health.weakLink = false;
		health.serverWeakLink = false;
		health.pictureSimplified = false;
		health.serverSimplified = false;
		health.slowHevcScore = 0;
		health.slowDecodeScore = 0;
		health.requestedMaxPixels = Number.POSITIVE_INFINITY;
		health.nextSizeStepAt = 0;
		health.pixelHoldUntil = 0;
		health.pixelHoldBackoffMs = PIXEL_STEP_HOLD_INITIAL_MS;
		health.hevcRetryAt = 0;
		health.hevcRetryBackoffMs = HEVC_RETRY_INITIAL_MS;
		if (!health.hevcErrorFailed) {
			health.hevcFailed = false;
		}
		decodeWin.clear();
		e2eWin.clear();
		health.hasPresentedFrame = false;
		health.requireFreshFrameToUnlock = true;
		notifyPresented = true;
		post({ t: 'status', s: 'open' });
		send(cmd.video(wantVideo));
		send(cmd.audio(wantAudio));
		void probeCodecSupport();
		evaluateHealth(performance.now(), true);
	});
	sock.addEventListener('close', (event: CloseEvent) => {
		wsOpen = false;
		awaitingInitialHello = true;
		deskW = 0;
		deskH = 0;
		layout = [];
		health.hasPresentedFrame = false;
		health.requireFreshFrameToUnlock = true;
		notifyPresented = true;
		health.serverInflight = 0;
		health.serverOldestMs = 0;
		// Ghostex change: 4000-4999 (RFC 6455's application codes) means the server ended this
		// viewer's session (gxserver's proxy sends 4001); retrying would only knock on a closed door.
		const ended = event.code >= 4000 && event.code <= 4999;
		post({ t: 'status', s: ended ? 'ended' : 'closed' });
		direct.stop(0);
		resetDecoder();
		evaluateHealth(performance.now(), true);
		if (!ended) setTimeout(connect, 1000);
	});
	sock.addEventListener('message', (e: MessageEvent<string | ArrayBuffer>) => {
		health.lastServerRxAt = performance.now();
		if (typeof e.data === 'string') return onText(e.data);
		const b = new Uint8Array(e.data);
		switch (b[0]) {
			case Bin.Video:
				// Still on its way when the picture moved to the direct route.
				if (!direct.on) onVideo(b);
				break;
			case Bin.Audio:
				onAudio(b);
				break;
			case Bin.AudioPcm:
				onAudioPcm(e.data);
				break;
			case Bin.Cursor:
				post({ t: 'cursor', buf: e.data }, [e.data]);
				break;
			case Bin.ClipImage:
				post({ t: 'clipImage', buf: e.data }, [e.data]);
				break;
		}
	});
}

function onText(s: string) {
	let raw: Record<string, unknown>;
	try {
		raw = JSON.parse(s) as Record<string, unknown>;
	} catch {
		return;
	}
	const now = performance.now();
	if (raw.t === 'telemetry') {
		const tm = raw as unknown as ServerTelemetry;
		if (typeof tm.encoder === 'string') health.encoder = tm.encoder;
		if (typeof tm.hw === 'boolean') health.hw = tm.hw;
		if (typeof tm.zeroCopy === 'boolean') health.zeroCopy = tm.zeroCopy;
		if (typeof tm.weakLink === 'boolean') health.serverWeakLink = tm.weakLink;
		if (typeof tm.simplified === 'boolean') health.serverSimplified = tm.simplified;
		if (typeof tm.encodeMs === 'number') health.encodeMs = tm.encodeMs;
		if (typeof tm.rttMs === 'number') health.rttMs = tm.rttMs;
		if (typeof tm.netQueueMs === 'number') health.netQueueMs = tm.netQueueMs;
		if (typeof tm.targetKbps === 'number') health.targetKbps = tm.targetKbps;
		if (typeof tm.deliveredKbps === 'number') health.deliveredKbps = tm.deliveredKbps;
		if (typeof tm.inflight === 'number') health.serverInflight = tm.inflight;
		if (typeof tm.oldestMs === 'number') health.serverOldestMs = tm.oldestMs;
		// An idle heartbeat with zero unacked backlog proves the screen is simply still, not stale.
		if (
			tm.idle &&
			health.hasPresentedFrame &&
			order.length === 0 &&
			health.serverInflight === 0 &&
			health.serverOldestMs < STALE_FRAME_MS &&
			health.rttMs < HIGH_RTT_MS
		) {
			health.lastFreshAt = now;
		}
		evaluateHealth(now);
		return;
	}
	const m = raw as unknown as ServerMessage;
	if (m.t === 'ping') {
		send(cmd.pong(m.s));
		evaluateHealth(now);
		return;
	}
	if (m.t === 'close') {
		try {
			ws?.close();
		} catch {}
		return;
	}
	if (m.t === 'direct') {
		if (m.on) direct.use(m.n);
		else direct.stop(m.n);
		if (!m.on) resetDecoder();
		return;
	}
	if (m.t === 'hello') {
		if (typeof raw.encoder === 'string') health.encoder = raw.encoder;
		if (typeof raw.hardwareEncoder === 'boolean') health.hw = raw.hardwareEncoder;
		const nextLayout: Stripe[] =
			m.stripes && m.stripes.length ? m.stripes : [[0, m.h]];
		const isInitial = awaitingInitialHello;
		const geometryChanged =
			isInitial ||
			deskW !== m.w ||
			deskH !== m.h ||
			!stripesEqual(layout, nextLayout);
		awaitingInitialHello = false;
		notifyPresented = true;
		deskW = m.w;
		deskH = m.h;
		// Only reset the decoder and require a fresh frame on initial connect or when the stream
		// geometry / stripe layout actually changed. Permission-only re-sent `hello` frames
		// (e.g. Take control, mic mute) must leave a still screen unlocked and decoded.
		if (geometryChanged) {
			const wasDecoderFailed = decoderFailed;
			decoderFailed = false;
			decodedWithNoPreference = false;
			health.hasPresentedFrame = false;
			health.requireFreshFrameToUnlock = true;
			health.switchGraceUntil = now + SWITCH_GRACE_MS;
			health.slowHevcScore = 0;
			health.slowDecodeScore = 0;
			decodeWin.clear();
			layout = nextLayout;
			if (canvas) {
				if (canvas.width !== m.w || canvas.height !== m.h) {
					canvas.width = m.w;
					canvas.height = m.h;
				}
				ctx = get2dContext(canvas);
			}
			resetDecoder();
			if (wasDecoderFailed && wsOpen && wantVideo) {
				send(cmd.video(true));
			}
			if (!isInitial && wsOpen && wantVideo) {
				requestKeyframe(wasDecoderFailed);
			}
		}
		evaluateHealth(now, true);
	}
	post(m);
}

function resetDecoder() {
	decoderGeneration++;
	for (const sd of stripes)
		if (sd.dec && sd.dec.state !== 'closed') {
			try {
				sd.dec.close();
			} catch {}
		}
	stripes.length = 0;
	for (const f of frames.values()) for (const g of f.got) g.frame.close();
	frames.clear();
	heldBy.clear();
	order.length = 0;
}

/**
 * Removes any pending frames still in flight inside `sd.dec` before replacing it (e.g. during a
 * live H.264 <-> HEVC switch), so `order[0]` never stalls waiting on a closed decoder and no
 * decoded `VideoFrame` leaks.
 */
function purgeStripePendingFrames(sd: StripeState, keepFrameId: number) {
	if (sd.ids.size === 0) return;
	const abandoned = new Set<number>();
	for (const fid of sd.ids.values()) {
		if (fid !== keepFrameId) abandoned.add(fid);
	}
	sd.ids.clear();
	if (abandoned.size === 0) return;
	for (const fid of abandoned) {
		const pf = frames.get(fid);
		if (!pf) continue;
		pf.need = Math.max(0, pf.need - 1);
		if (pf.need === 0) {
			for (const g of pf.got) g.frame.close();
			frames.delete(fid);
			st.dropped++;
		}
	}
	for (let k = order.length - 1; k >= 0; k--) {
		if (!frames.has(order[k])) {
			order.splice(k, 1);
		}
	}
}

function requestKeyframe(force = false) {
	if (decoderFailed) return;
	const now = performance.now();
	if (force || now - kfRequested > 500) {
		kfRequested = now;
		kfMissing = true;
		if (direct.on) post({ t: 'directSend', d: cmd.keyframe });
		else send(cmd.keyframe);
	}
}

const hex2 = (x: number) => x.toString(16).padStart(2, '0');

/** avc1.PPCCLL from the first SPS (NAL type 7) in an Annex-B H.264 keyframe. */
function h264CodecFromSps(d: Uint8Array): string | null {
	for (let i = 0; i + 6 < d.length; i++) {
		if (
			d[i] === 0 &&
			d[i + 1] === 0 &&
			d[i + 2] === 1 &&
			(d[i + 3] & 0x1f) === 7
		) {
			return 'avc1.' + hex2(d[i + 4]) + hex2(d[i + 5]) + hex2(d[i + 6]);
		}
	}
	return null;
}

/** Reverse the 32 bits of HEVC general_profile_compatibility_flags per ISO/IEC 14496-15 §E.3. */
function reverseBits32(v: number): number {
	let x = v >>> 0;
	x = ((x >>> 1) & 0x55555555) | ((x & 0x55555555) << 1);
	x = ((x >>> 2) & 0x33333333) | ((x & 0x33333333) << 2);
	x = ((x >>> 4) & 0x0f0f0f0f) | ((x & 0x0f0f0f0f) << 4);
	x = ((x >>> 8) & 0x00ff00ff) | ((x & 0x00ff00ff) << 8);
	return ((x >>> 16) | (x << 16)) >>> 0;
}

/** hev1.<profile>.<compat>.<tier><level>.<constraints> from the first SPS (NAL type 33) in Annex-B HEVC. */
function hevcCodecFromSps(d: Uint8Array): string | null {
	for (let i = 0; i + 18 < d.length; i++) {
		if (
			d[i] === 0 &&
			d[i + 1] === 0 &&
			d[i + 2] === 1 &&
			((d[i + 3] >> 1) & 0x3f) === 33
		) {
			// Strip emulation-prevention bytes (00 00 03 -> 00 00) from SPS payload after 2-byte NAL header.
			const rbsp: number[] = [];
			let j = i + 5;
			while (j < d.length && rbsp.length < 16) {
				if (
					j + 2 < d.length &&
					d[j] === 0 &&
					d[j + 1] === 0 &&
					d[j + 2] === 1
				) {
					break;
				}
				if (
					j >= i + 7 &&
					d[j - 2] === 0 &&
					d[j - 1] === 0 &&
					d[j] === 3
				) {
					j++;
					continue;
				}
				rbsp.push(d[j++]);
			}
			// rbsp[0]: vps_id(4) | max_sub_layers(3) | temporal_id_nesting(1)
			// rbsp[1]: profile_space(2) | tier_flag(1) | profile_idc(5)
			// rbsp[2..6]: profile_compatibility_flags (32 bits)
			// rbsp[6..12]: constraint_indicator_flags (6 bytes)
			// rbsp[12]: general_level_idc (8 bits)
			if (rbsp.length < 13) return null;
			const ptl0 = rbsp[1];
			const spaceIdx = (ptl0 >> 6) & 0x03;
			const space = ['', 'A', 'B', 'C'][spaceIdx] ?? '';
			const tier = (ptl0 & 0x20) !== 0 ? 'H' : 'L';
			const profileIdc = ptl0 & 0x1f;
			const compatRaw =
				((rbsp[2] << 24) | (rbsp[3] << 16) | (rbsp[4] << 8) | rbsp[5]) >>> 0;
			const compatHex = reverseBits32(compatRaw).toString(16).toUpperCase();
			const levelIdc = rbsp[12];
			let lastConstraint = 5;
			while (lastConstraint > 0 && rbsp[6 + lastConstraint] === 0) {
				lastConstraint--;
			}
			const constraints: string[] = [];
			for (let k = 0; k <= lastConstraint; k++) {
				constraints.push(rbsp[6 + k].toString(16).toUpperCase());
			}
			return `hev1.${space}${profileIdc}.${compatHex}.${tier}${levelIdc}.${constraints.join('.')}`;
		}
	}
	return null;
}

function stripeState(i: number): StripeState {
	return (
		stripes[i] ||
		(stripes[i] = {
			dec: null,
			codec: null,
			codecId: 0,
			accel: preferredAccel,
			waitingKey: true,
			ts: 0,
			ids: new Map(),
		})
	);
}

function enterDecoderFailedState(codec: string, reason: string) {
	if (decoderFailed) return;
	decoderFailed = true;
	resetDecoder();
	health.hasPresentedFrame = false;
	health.requireFreshFrameToUnlock = true;
	if (wsOpen) {
		send(cmd.releaseAll);
		send(cmd.mic(false));
		send(cmd.video(false));
	}
	post({
		t: 'decoderError',
		codec: codec || null,
		message: reason,
	});
	evaluateHealth(performance.now(), true);
}

function handleDecoderFailure(
	i: number,
	codec: string,
	codecId: number,
	failedAccel: DecoderAccel,
	reason: string
) {
	if (decoderFailed) return;
	post({
		t: 'log',
		s: `stripe ${i} decoder error (${codec}, ${failedAccel}): ${reason}`,
	});
	const isHevc =
		codecId === 1 || codec.startsWith('hev1') || codec.startsWith('hvc1');
	if (isHevc && !health.hevcFailed) {
		fallbackFromHevc(`decoder error (${reason})`);
		resetDecoder();
		requestKeyframe(true);
		return;
	}
	if (failedAccel === 'prefer-hardware') {
		preferredAccel = 'no-preference';
		decodedWithNoPreference = false;
		post({
			t: 'log',
			s: `retrying ${codec || 'video'} decoder with hardwareAcceleration: no-preference`,
		});
		resetDecoder();
		requestKeyframe(true);
		return;
	}
	if (decodedWithNoPreference) {
		decodedWithNoPreference = false;
		resetDecoder();
		requestKeyframe(true);
		return;
	}
	enterDecoderFailedState(codec, reason);
}

function createConfiguredDecoder(
	i: number,
	codec: string,
	codecId: number,
	accel: DecoderAccel
): VideoDecoder {
	const sd = stripeState(i);
	const gen = decoderGeneration;
	const dec = new VideoDecoder({
		output: (frame) => {
			if (gen !== decoderGeneration) {
				frame.close();
				return;
			}
			if (accel === 'no-preference') {
				decodedWithNoPreference = true;
			}
			const id = sd.ids.get(frame.timestamp);
			sd.ids.delete(frame.timestamp);
			const f = id === undefined ? undefined : frames.get(id);
			if (!f) {
				frame.close();
				return;
			}
			f.got.push({ i, y: layout[i] ? layout[i][0] : 0, frame });
			flush();
		},
		error: (e) => {
			if (gen !== decoderGeneration || decoderFailed) return;
			handleDecoderFailure(i, codec, codecId, accel, e.message || String(e));
		},
	});
	try {
		dec.configure({
			codec,
			optimizeForLatency: true,
			hardwareAcceleration: accel,
		});
		return dec;
	} catch (err) {
		try {
			if (dec.state !== 'closed') dec.close();
		} catch {}
		throw err;
	}
}

function makeDecoder(
	i: number,
	codec: string,
	codecId: number
): { dec: VideoDecoder; accel: DecoderAccel } {
	const accel = preferredAccel;
	try {
		return {
			dec: createConfiguredDecoder(i, codec, codecId, accel),
			accel,
		};
	} catch (firstErr) {
		const isHevc =
			codecId === 1 || codec.startsWith('hev1') || codec.startsWith('hvc1');
		if (accel === 'prefer-hardware' && !(isHevc && !health.hevcFailed)) {
			post({
				t: 'log',
				s: `stripe ${i} hardware configure failed (${codec}): ${firstErr}; retrying with no-preference`,
			});
			preferredAccel = 'no-preference';
			decodedWithNoPreference = false;
			return {
				dec: createConfiguredDecoder(i, codec, codecId, 'no-preference'),
				accel: 'no-preference',
			};
		}
		throw firstErr;
	}
}

/** Present every complete frame at the head of the queue. */
function flush() {
	while (order.length) {
		const id = order[0];
		const f = frames.get(id);
		if (f && f.got.length < f.need) return;
		order.shift();
		frames.delete(id);
		const heldMs = heldBy.get(id) ?? 0;
		heldBy.delete(id);
		if (!f || f.got.length === 0) continue;
		if (presentToMain)
			post(
				{ t: 'frames', parts: f.got },
				f.got.map((g) => g.frame)
			);
		else {
			for (const g of f.got) {
				if (ctx && !noDraw) ctx.drawImage(g.frame, 0, g.y);
				g.frame.close();
			}
			if (notifyPresented) {
				notifyPresented = false;
				post({ t: 'presented' });
			}
		}
		const now = performance.now();
		const decodeMs = Math.max(0, now - f.lastPartAt);
		// On the direct route the ack goes back over it too: the WebSocket would hold it up behind
		// a lost packet, and the server would take that for a full connection.
		if (direct.on) direct.ack(cmd.ack(id, decodeMs, heldMs));
		else send(cmd.ack(id, decodeMs));
		const activeCodecId = stripes[0]?.codecId ?? 0;
		st.frames++;
		st.decodeMs += decodeMs;
		if (now >= health.switchGraceUntil) {
			decodeWin.push(decodeMs, now);
		}
		e2eWin.push(
			f.pipeMs + health.rttMs / 2 + health.netQueueMs + heldMs + decodeMs,
			now
		);
		maybeAdaptSlowDecoder(now, decodeMs, activeCodecId);
		health.hasPresentedFrame = true;
		health.requireFreshFrameToUnlock = false;
		health.lastFreshAt = now;
		evaluateHealth(now);
	}
}

function onVideo(b: Uint8Array) {
	if (decoderFailed) return;
	const h = parseVideoHeader(b);
	const codecId = h.codec; // 0 = H.264, 1 = HEVC
	const data = b.subarray(VIDEO_HEADER_BYTES);
	st.bytes += b.length;
	let f = frames.get(h.frame);
	const rxNow = performance.now();
	if (!f) {
		const pipeMs = h.pipe / 10;
		f = { need: h.parts, got: [], t0: rxNow, lastPartAt: rxNow, pipeMs };
		frames.set(h.frame, f);
		order.push(h.frame);
		st.pipeMs += pipeMs;
	} else {
		f.lastPartAt = rxNow;
	}
	const sd = stripeState(h.stripe);
	if ((sd.waitingKey || sd.codecId !== codecId) && !h.key) {
		f.need--;
		st.dropped++;
		requestKeyframe();
		flush();
		return;
	}
	if (h.key) {
		kfMissing = false;
		const codec =
			codecId === 1
				? hevcCodecFromSps(data) || 'hev1.1.6.L120.90'
				: h264CodecFromSps(data) || 'avc1.640034';
		if (
			!sd.dec ||
			sd.dec.state === 'closed' ||
			codec !== sd.codec ||
			codecId !== sd.codecId
		) {
			const switchedCodec = sd.codec !== null && codecId !== sd.codecId;
			if (sd.dec && sd.dec.state !== 'closed') {
				try {
					sd.dec.close();
				} catch {}
			}
			purgeStripePendingFrames(sd, h.frame);
			flush();
			if (switchedCodec) {
				health.switchGraceUntil = performance.now() + SWITCH_GRACE_MS;
				health.slowHevcScore = 0;
				health.slowDecodeScore = 0;
				decodeWin.clear();
			}
			sd.codec = codec;
			sd.codecId = codecId;
			try {
				const created = makeDecoder(h.stripe, codec, codecId);
				sd.dec = created.dec;
				sd.accel = created.accel;
			} catch (e) {
				f.need--;
				flush();
				handleDecoderFailure(
					h.stripe,
					codec,
					codecId,
					preferredAccel,
					e instanceof Error ? e.message : String(e)
				);
				return;
			}
		}
		sd.waitingKey = false;
	}
	const ts = ++sd.ts;
	sd.ids.set(ts, h.frame);
	try {
		sd.dec!.decode(
			new EncodedVideoChunk({
				type: h.key ? 'key' : 'delta',
				timestamp: ts,
				data,
			})
		);
	} catch (e) {
		handleDecoderFailure(
			h.stripe,
			sd.codec ?? '',
			sd.codecId,
			sd.accel,
			e instanceof Error ? e.message : String(e)
		);
	}
}

function onAudio(b: Uint8Array) {
	const port = audioPort;
	if (!port || typeof AudioDecoder === 'undefined') return;
	if (!audioDecoder) {
		audioDecoder = new AudioDecoder({
			output: (ad) => {
				const n = ad.numberOfFrames;
				const chunk: PcmChunk = {
					l: new Float32Array(n),
					r: new Float32Array(n),
				};
				ad.copyTo(chunk.l, { planeIndex: 0, format: 'f32-planar' });
				if (ad.numberOfChannels > 1)
					ad.copyTo(chunk.r, { planeIndex: 1, format: 'f32-planar' });
				else chunk.r.set(chunk.l);
				ad.close();
				port.postMessage(chunk, [chunk.l.buffer, chunk.r.buffer]);
			},
			error: () => {
				audioDecoder = null;
			},
		});
		audioDecoder.configure({
			codec: 'opus',
			sampleRate: 48000,
			numberOfChannels: 2,
		});
	}
	audioTs += 10000;
	try {
		audioDecoder.decode(
			new EncodedAudioChunk({
				type: 'key',
				timestamp: audioTs,
				data: b.subarray(1),
			})
		);
	} catch {}
}

function onAudioPcm(buf: ArrayBuffer) {
	if (!audioPort) return;
	// After the type byte, so the samples are not aligned for an Int16Array.
	const v = new DataView(buf, 1);
	const n = v.byteLength >> 2;
	const l = new Float32Array(n);
	const r = new Float32Array(n);
	for (let i = 0; i < n; i++) {
		l[i] = v.getInt16(i * 4, true) / 32768;
		r[i] = v.getInt16(i * 4 + 2, true) / 32768;
	}
	const chunk: PcmChunk = { l, r };
	audioPort.postMessage(chunk, [l.buffer, r.buffer]);
}

// Fast stale-frame watchdog: pauses input within 250 ms of crossing the 2 s freshness limit.
setInterval(() => {
	const now = performance.now();
	// On the direct route a request can get lost, and on a still screen nothing else would ask again:
	// input would stay paused. So once more, over the WebSocket, where it cannot.
	if (direct.on && kfMissing && now - kfRequested > STALE_FRAME_MS) {
		kfMissing = false;
		send(cmd.keyframe);
	}
	evaluateHealth(now);
}, HEALTH_TICK_MS);

setInterval(() => {
	const now = performance.now();
	evaluateHealth(now);
	// A sign of life of this viewer's own. gxserver lets go of held input after a few seconds
	// without a message, and on a very slow link its pings, and so the replies, come later than that.
	send(cmd.alive);
	const dt = (now - st.lastReport) / 1000;
	const n = st.frames;
	const fps = dt > 0 ? n / dt : 0;
	const kbps = dt > 0 ? (st.bytes * 8) / 1000 / dt : 0;
	st.lastFps = fps;
	st.lastKbps = kbps;
	post({
		t: 'stats',
		fps,
		kbps,
		decodeMs: n ? st.decodeMs / n : 0,
		pipeMs: n ? st.pipeMs / n : 0,
		codec: stripes[0]?.codec ?? null,
		stripes: layout.length,
		dropped: st.dropped,
		queue: order.length,
		direct: direct.on,
	});
	postHealth(now);
	st.frames = 0;
	st.bytes = 0;
	st.decodeMs = 0;
	st.pipeMs = 0;
	st.lastReport = now;
}, 1000);

self.addEventListener('message', (e: MessageEvent<ToWorker>) => {
	const m = e.data;
	switch (m.t) {
		case 'init':
			canvas = m.canvas;
			url = m.url;
			presentToMain = m.presentToMain;
			ctx = get2dContext(canvas);
			connect();
			break;
		case 'send': {
			const op = m.d.split(',', 1)[0];
			const isMicStop = m.d === 'mi,0' || m.d === 'mi,0,ptt';
			const wakes =
				op === 'm' &&
				health.staleReason === 'connecting' &&
				performance.now() - health.openedAt > WAKE_AFTER_MS;
			if (
				health.inputPaused &&
				!SAFE_WHILE_STALE.has(op) &&
				!isMicStop &&
				!wakes
			) {
				noteRejectedInput();
				break;
			}
			send(m.d);
			break;
		}
		case 'sendBin':
			if (health.inputPaused) {
				noteRejectedInput();
				break;
			}
			if (ws && ws.readyState === WebSocket.OPEN) ws.send(m.d);
			break;
		// Input waits for a fresh picture so nobody clicks blind. A copy made while another window
		// covers this one (which counts as hidden) has to reach the desktop all the same.
		case 'sendCopy':
			if (ws && ws.readyState === WebSocket.OPEN) ws.send(m.d);
			break;
		case 'directPacket':
			direct.packet(m.d);
			break;
		case 'video':
			if (wantVideo !== m.on) {
				wantVideo = m.on;
				if (m.on && decoderFailed) {
					// Back on screen: a phone may have taken the decoder away only for a while.
					decoderFailed = false;
					decodedWithNoPreference = false;
					preferredAccel = 'prefer-hardware';
					notifyPresented = true;
				}
				if (!decoderFailed) {
					if (m.on) {
						resetDecoder();
						health.hasPresentedFrame = false;
						health.requireFreshFrameToUnlock = true;
					}
					send(cmd.video(m.on));
				}
				evaluateHealth(performance.now(), true);
			}
			break;
		case 'audioPort':
			audioPort = m.port;
			break;
		case 'audio':
			wantAudio = m.mode;
			send(cmd.audio(m.mode));
			break;
		case 'expectFrame':
			notifyPresented = true;
			break;
	}
});
