// Browser APIs voxl uses that TypeScript's DOM library doesn't include yet.

// Insertable streams for video (Chromium): write VideoFrames into a MediaStreamTrack.
interface MediaStreamTrackGenerator extends MediaStreamTrack {
	readonly writable: WritableStream<VideoFrame>;
}
declare var MediaStreamTrackGenerator: {
	prototype: MediaStreamTrackGenerator;
	new (init: { kind: 'video' | 'audio' }): MediaStreamTrackGenerator;
};

// Keyboard Lock (Chromium): capture reserved shortcuts in fullscreen.
interface Keyboard {
	lock(keyCodes?: string[]): Promise<void>;
	unlock(): void;
}
interface Navigator {
	readonly keyboard?: Keyboard;
}

// Read by the bench tools (measure.mjs) and handy in the console.
interface Window {
	fps: number;
	voxlStats: unknown;
	voxlSound?: { bufferMs: number; gaps: number; drops: number };
	/** Signals to embedding mobile WebViews that the page owns the v2 touch model. */
	__voxlTouchV2?: boolean;
	/** Signals that the page owns the full v2 mobile host bridge natively (`?bar=1`). */
	__voxlHostV2?: boolean;
	/** Signals that the page handles native trackpad pointer speed (0.5..2.0) before edge clamping. */
	__voxlPointerSpeedV1?: boolean;
	/** Called by the embedding mobile WebView when the native OS keyboard hides (e.g. Android Back). */
	__voxlKeyboardHidden?: () => void;
	ReactNativeWebView?: { postMessage(message: string): void };
}
