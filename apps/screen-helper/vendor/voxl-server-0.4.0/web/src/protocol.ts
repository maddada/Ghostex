// Wire protocol between the browser and the server (src/server.rs), and the messages
// the page and its worker exchange. One WebSocket carries everything: binary messages
// start with a type byte, text messages are JSON from the server and short
// comma-separated commands from the client.

/** Type byte of binary messages. */
export const Bin = {
	/** Server: H.264 stripe update (16-byte header, then Annex-B). */
	Video: 0x01,
	/** Server: Opus desktop audio. */
	Audio: 0x02,
	/** Server: cursor image (RGBA). */
	Cursor: 0x03,
	/** Server: clipboard image (PNG). */
	ClipImage: 0x04,
	/** Server: desktop audio as PCM (s16le stereo 48 kHz), for `au,2`. */
	AudioPcm: 0x05,
	/** Client: clipboard image (PNG). */
	ClipImageUp: 0x11,
	/** Client: microphone Opus packet. */
	MicOpus: 0x12,
	/** Client: microphone PCM (s16le mono 48 kHz). */
	MicPcm: 0x13,
} as const;

/** What sound the viewer asks for: 0 none, 1 Opus, 2 PCM (no Opus decoder in this browser). */
export type AudioMode = 0 | 1 | 2;

/** Phone-to-computer microphone mode: push-to-talk or continuous live stream. */
export type MicMode = 'ptt' | 'live';

/** A horizontal band of the screen encoded as its own H.264 stream: [y, height]. */
export type Stripe = [y: number, h: number];

export interface FilesConfig {
	upload: boolean;
	download: boolean;
	/** Folder (relative to the shared root) the panel opens and uploads into. */
	dir: string;
}

export interface HelloSource {
	kind: 'window' | 'display';
	windowId?: number;
	displayId?: number;
	appName?: string;
	bundleId?: string | null;
	title?: string;
	pid?: number;
	bounds?: { x: number; y: number; width: number; height: number };
	onScreen?: boolean;
	state?: 'live' | 'minimized' | 'closed' | 'protected';
	inputAllowed?: boolean;
	inputConfined?: boolean;
	scopeLocked?: boolean;
	inputRefusal?: { reason: string; detail: string; coveredBy?: string };
}

export interface SourceStateMessage {
	t: 'sourceState';
	scope: 'window' | 'display';
	windowId?: number;
	state: 'live' | 'minimized' | 'closed' | 'protected';
}

export interface InputRefusedMessage {
	t: 'inputRefused';
	scope: 'window' | 'display';
	windowId?: number;
	reason: string;
	detail?: string;
	message?: string;
	coveredBy?: string;
}

export interface InputReadyMessage {
	t: 'inputReady';
	scope: 'window' | 'display';
	windowId?: number;
}

export interface Hello {
	t: 'hello';
	w: number;
	h: number;
	/** The server's platform: 'linux' (X11) or 'macos'. */
	os?: string;
	audio: boolean;
	mic?: boolean;
	stripes?: Stripe[];
	files?: FilesConfig;
	/** The server only shows the desktop, as on a Mac that has not allowed Accessibility. */
	readOnly?: boolean;
	/** Whether clipboard transfer is permitted for this lease (true when omitted by older servers). */
	clipboard?: boolean;
	/** Dynamic resolution: desktop pixels per CSS pixel of the viewer's window. */
	resize?: { scale: number };
	/** macOS: one shared display, selected by its CoreGraphics ID. */
	displays?: { selected: number; available: { id: number; name: string }[] };
	/** Active capture source (single window or display) and confinement metadata. */
	source?: HelloSource;
}

export interface MicLevelMessage {
	t: 'micLevel';
	/** RMS of the samples handed to the virtual microphone, 0..1. */
	rms: number;
	peak: number;
	talking: boolean;
	bufferMs: number;
	targetMs: number;
	holes: number;
}

export interface MicListenersMessage {
	t: 'micListeners';
	apps: string[];
	/** Some app records from the virtual microphone (`null` when the system does not say). */
	any: boolean | null;
	defaultInput: string | null;
	defaultIsVirtualMic: boolean | null;
	/** Apps recording from another input: they need the virtual microphone picked in them. */
	elsewhere?: { app: string; device: string }[];
}

export interface MicRouteMessage {
	t: 'micRoute';
	routed: boolean;
	switched: boolean;
	previous: string | null;
	current: string | null;
	reason: 'noDevice' | 'failed' | 'unsupported' | null;
}

/** JSON text messages from the server. */
export type ServerMessage =
	| Hello
	| SourceStateMessage
	| InputRefusedMessage
	| InputReadyMessage
	| { t: 'ping'; s: number }
	| { t: 'clip'; d: string; html?: string }
	| { t: 'mic'; on: boolean; mode?: MicMode }
	/** The host turned its microphone gate on or off (the hello's `mic`, later). */
	| { t: 'micOffer'; on: boolean }
	/** What the computer's virtual microphone received in the last 50 ms (while armed or talking). */
	| MicLevelMessage
	/** Which apps record from the virtual microphone, and the computer's default input. */
	| MicListenersMessage
	/** Whether the virtual microphone became the computer's default input (after `ma,1`). */
	| MicRouteMessage
	/** The host turned its sound for viewers on or off (the hello's `audio`, later). */
	| { t: 'audio'; on: boolean }
	/** A clipboard paste was refused because clipboard sync is disabled on the host. */
	| { t: 'clipRefused' }
	/** Ghostex: what was copied there is too large for the shared clipboard, and stays there. */
	| { t: 'clipTooLarge' }
	/** Ghostex, the direct route: open one; its answer; and whether the picture now comes over it. */
	| { t: 'directAsk'; stun: string[] }
	| { t: 'directAnswer'; sdp: string }
	| { t: 'direct'; on: boolean; n: number }
	| { t: 'close' };

/** Text commands to the server. */
export const cmd = {
	/** `decodeMs`: ms from the frame's last byte to the screen; `heldMs`: ms it waited for lost
	 * packets (direct route only). */
	ack: (frame: number, decodeMs?: number, heldMs = 0) => {
		if (decodeMs === undefined || !Number.isFinite(decodeMs)) return `a,${frame}`;
		const ack = `a,${frame},${Math.max(0, Math.round(decodeMs))}`;
		return heldMs ? `${ack},${heldMs}` : ack;
	},
	move: (x: number, y: number) => `m,${x},${y}`,
	button: (button: number, down: boolean) => `b,${button},${down ? 1 : 0}`,
	/** Scroll in desktop pixels; the server turns it into smooth scrolling or wheel clicks. */
	scroll: (dx: number, dy: number) => `sp,${dx.toFixed(1)},${dy.toFixed(1)}`,
	key: (keysym: number, down: boolean) => `k,${keysym},${down ? 1 : 0}`,
	releaseAll: 'r',
	clipboard: (text: string) => `c,${text}`,
	/** Ghostex: text with its formatting. */
	formattedClipboard: (text: string, html: string) =>
		`cf,${JSON.stringify({ text, html })}`,
	video: (on: boolean) => `v,${on ? 1 : 0}`,
	audio: (mode: AudioMode) => `au,${mode}`,
	mic: (on: boolean, mode?: MicMode, prerollMs?: number) =>
		mode
			? prerollMs
				? `mi,${on ? 1 : 0},${mode},${Math.round(prerollMs)}`
				: `mi,${on ? 1 : 0},${mode}`
			: `mi,${on ? 1 : 0}`,
	/** The microphone panel opened (warm the computer's virtual microphone) or closed. */
	micArm: (on: boolean) => `ma,${on ? 1 : 0}`,
	/** Ask for a desktop of this size (dynamic resolution). */
	resize: (w: number, h: number) => `sz,${w},${h}`,
	display: (id: number) => `ds,${id}`,
	window: (id: number) => `win,${id}`,
	keyframe: 'kf',
	pong: (sent: number) => `po,${sent}`,
	/** Nothing but "still here"; servers ignore it. */
	alive: 'hb',
	codecCaps: (codecs: string[]) => `co,${codecs.join(',')}`,
	maxPixels: (pixels: number) => `px,${Math.max(0, Math.round(pixels))}`,
} as const;

/** Header of a video message (after the type byte). */
export interface VideoHeader {
	key: boolean;
	frame: number;
	/** Server-side pipeline time (capture to send), in 0.1 ms. */
	pipe: number;
	stripe: number;
	/** Stripe updates that make up this frame. */
	parts: number;
	/** Codec id in byte 13: 0 = H.264, 1 = HEVC. */
	codec: number;
}

export function parseVideoHeader(b: Uint8Array): VideoHeader {
	const u32 = (i: number) =>
		((b[i] << 24) | (b[i + 1] << 16) | (b[i + 2] << 8) | b[i + 3]) >>> 0;
	return {
		key: (b[1] & 1) === 1,
		frame: u32(2),
		pipe: u32(6),
		stripe: b[10],
		parts: b[12],
		codec: b[13] ?? 0,
	};
}
export const VIDEO_HEADER_BYTES = 16;

// ---- page <-> worker ----

export interface StripeFrame {
	i: number;
	y: number;
	frame: VideoFrame;
}

export interface Stats {
	t: 'stats';
	fps: number;
	kbps: number;
	decodeMs: number;
	pipeMs: number;
	codec: string | null;
	stripes: number;
	dropped: number;
	queue: number;
	/** Ghostex: the picture comes over the direct route. */
	direct: boolean;
}

export type StaleReason =
	| 'disconnected'
	| 'connecting'
	| 'hidden'
	| 'frame-age'
	| 'decode-stall'
	| 'high-latency'
	| null;

export interface HealthMessage {
	t: 'health';
	stale: boolean;
	staleReason: StaleReason;
	weakLink: boolean;
	/**
	 * The weak link costs this viewer sharpness right now, and in Balanced frames (the server's
	 * `simplified`). Absent from older servers.
	 */
	pictureSimplified?: boolean;
	inputPaused: boolean;
	frameAgeMs: number;
	rttMs: number;
	netQueueMs?: number;
	decodeP50Ms?: number;
	decodeP95Ms?: number;
	e2eP50Ms: number;
	e2eP95Ms: number;
	encodeMs: number;
	fps: number;
	kbps: number;
	targetKbps: number;
	deliveredKbps: number;
	codec: string | null;
	encoder: string | null;
	hw: boolean;
	zeroCopy: boolean;
	hevcSupported: boolean;
	staleTransitions: number;
	staleRejectedInput: number;
}

/** Worker -> page. Server messages other than ping and close are forwarded as is. */
export type FromWorker =
	| { t: 'frames'; parts: StripeFrame[] }
	/** OffscreenCanvas path: a real decoded frame was painted to the canvas. */
	| { t: 'presented' }
	/** `ended`: the server closed the socket with a code from 4000 to 4999 (the session ended
	 * there); the worker does not reconnect. `closed`: any other close; it reconnects. */
	| { t: 'status'; s: 'open' | 'closed' | 'ended' }
	| { t: 'cursor'; buf: ArrayBuffer }
	| { t: 'clipImage'; buf: ArrayBuffer }
	| { t: 'decoderError'; codec: string | null; message: string }
	| { t: 'log'; s: string }
	/** Ghostex: a line for the direct route. */
	| { t: 'directSend'; d: string }
	| Stats
	| HealthMessage
	| Exclude<ServerMessage, { t: 'ping' } | { t: 'close' }>;

/** Page -> worker. */
export type ToWorker =
	| { t: 'init'; canvas: OffscreenCanvas; url: string; presentToMain: boolean }
	| { t: 'send'; d: string }
	| { t: 'sendBin'; d: ArrayBuffer }
	/** Ghostex: a copy for the desktop's clipboard, also while input is paused. */
	| { t: 'sendCopy'; d: string | ArrayBuffer }
	| { t: 'directPacket'; d: ArrayBuffer }
	| { t: 'video'; on: boolean }
	| { t: 'audio'; mode: AudioMode }
	| { t: 'audioPort'; port: MessagePort }
	/** Ask the worker to emit `{ t: 'presented' }` once the next decoded frame paints. */
	| { t: 'expectFrame' };

/** Worker -> desktop audio worklet: one decoded chunk, planar. */
export interface PcmChunk {
	l: Float32Array;
	r: Float32Array;
}

/** Desktop audio worklet -> page, once a second with `?stats`. */
export interface SoundStats {
	/** Sound waiting to be played, in ms. */
	bufferMs: number;
	/** Times the player ran dry while sound was coming. */
	gaps: number;
	/** Times it dropped old sound to stay close to the video. */
	drops: number;
}
