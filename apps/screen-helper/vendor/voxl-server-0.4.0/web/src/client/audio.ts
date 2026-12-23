// The desktop's sound: the toolbar's speaker button and volume, off until the viewer turns
// it on (the server captures no sound before that). The worker decodes it and posts PCM
// straight to the player worklet over a MessageChannel, so sound never waits on the main
// thread.
import type { AudioMode } from '../protocol';
import type { App } from './app';
import { el } from './app';

/**
 * The viewer's choice, as `on:volume` ("1:80"). A cookie and not localStorage: Ghostex serves
 * this page from a loopback port that changes between connections, and cookies ignore the port.
 */
const COOKIE = 'ghostex_screen_sound';
const DEFAULT_VOLUME = 80;

function readChoice(): { on: boolean; volume: number } {
	const value = document.cookie
		.split('; ')
		.find((c) => c.startsWith(`${COOKIE}=`))
		?.slice(COOKIE.length + 1);
	const [on, volume] = (value ?? '').split(':');
	const v = Number(volume);
	return {
		on: on === '1',
		volume: volume && v > 0 && v <= 100 ? v : DEFAULT_VOLUME,
	};
}

/** Opus where the browser decodes it, else PCM (WebKit has no AudioDecoder before Safari 26). */
async function audioMode(): Promise<AudioMode> {
	if (typeof AudioDecoder === 'undefined') return 2;
	try {
		const { supported } = await AudioDecoder.isConfigSupported({
			codec: 'opus',
			sampleRate: 48000,
			numberOfChannels: 2,
		});
		return supported ? 1 : 2;
	} catch {
		return 2;
	}
}

export type Audio = ReturnType<typeof createAudio>;

export function createAudio(app: App, withStats: boolean) {
	const { tools, kbd } = app;
	const btn = el<HTMLButtonElement>('snd-btn');
	const slider = el<HTMLInputElement>('snd-vol');
	/** `?sound=off`: the viewer watches its own computer, where playing the sound would loop. */
	const blocked =
		new URLSearchParams(location.search).get('sound') === 'off' ||
		typeof AudioContext === 'undefined';
	let available = false;
	let { on, volume } = readChoice();
	let mode: AudioMode = 0;
	let asked: AudioMode = 0;
	let ac: AudioContext | null = null;
	let gain: GainNode | null = null;
	let player: AudioWorkletNode | null = null;
	let starting = false;

	function show() {
		const level = on ? volume : 0;
		btn.classList.toggle('on', on);
		btn.setAttribute('aria-pressed', String(on));
		btn.title = on ? 'Turn sound off' : 'Turn sound on';
		slider.value = String(level);
		slider.style.setProperty('--level', `${level}%`);
	}

	/** Asks the server for sound only while it can be heard, and for none otherwise. */
	function sync() {
		const hear =
			available &&
			on &&
			player &&
			ac?.state === 'running' &&
			// A phone put away stops the sound too, as it stops the video.
			!(document.hidden && tools.classList.contains('touch'));
		const want = hear ? mode : 0;
		if (want === asked) return;
		asked = want;
		player?.port.postMessage({ play: want !== 0 });
		app.post({ t: 'audio', mode: want });
	}

	/** Starts (or resumes) playback; a browser may allow it only after a click or key. */
	async function start() {
		if (blocked || !available || !on || starting) return;
		if (ac) {
			if (ac.state !== 'running') await ac.resume().catch(() => {});
			sync();
			return;
		}
		starting = true;
		try {
			// iOS plays a page's sound under the silent switch only as 'playback'.
			// Never overwrite 'play-and-record' while the phone microphone is active or armed.
			const session = (navigator as { audioSession?: { type: string } })
				.audioSession;
			if (session && session.type !== 'play-and-record') {
				session.type = 'playback';
			}
			mode = await audioMode();
			ac = new AudioContext({ latencyHint: 'interactive', sampleRate: 48000 });
			ac.addEventListener('statechange', sync);
			await ac.audioWorklet.addModule('audio.js');
			player = new AudioWorkletNode(ac, 'pcm-player', {
				outputChannelCount: [2],
			});
			gain = new GainNode(ac, { gain: volume / 100 });
			player.connect(gain).connect(ac.destination);
			const ch = new MessageChannel();
			player.port.postMessage({ port: ch.port2, stats: withStats }, [ch.port2]);
			player.port.onmessage = (e) => {
				window.voxlSound = e.data;
			};
			app.post({ t: 'audioPort', port: ch.port1 }, [ch.port1]);
			if (ac.state !== 'running') ac.resume().catch(() => {});
		} catch (err) {
			console.warn('[voxl] sound unavailable', err);
			// The next click starts over.
			void ac?.close();
			ac = gain = player = null;
		}
		starting = false;
		sync();
	}

	function choose(nextOn: boolean, nextVolume = volume) {
		on = nextOn;
		volume = nextVolume;
		document.cookie = `${COOKIE}=${on ? 1 : 0}:${volume}; path=/; max-age=31536000; samesite=strict`;
		if (gain && ac) gain.gain.setTargetAtTime(volume / 100, ac.currentTime, 0.01);
		show();
		if (on) void start();
		else {
			sync();
			// Gives the sound device back to the computer while muted.
			void ac?.suspend();
		}
	}

	/** Keys go to the desktop again (touch devices skip it to keep the soft keyboard closed). */
	function toDesktop() {
		if (!tools.classList.contains('touch')) kbd.focus({ preventScroll: true });
	}

	btn.addEventListener('click', () => {
		choose(!on);
		toDesktop();
	});
	slider.addEventListener('input', () => {
		const v = Number(slider.value);
		choose(v > 0, v > 0 ? v : volume);
	});
	// Not on 'change': arrow keys fire it too, and the next one belongs to the slider.
	slider.addEventListener('pointerup', toDesktop);
	document.addEventListener('visibilitychange', sync);
	show();

	return {
		/** The server's hello, or the host changing its mind while we watch. */
		setup(offered: boolean) {
			available = offered && !blocked;
			tools.classList.toggle('sound', available);
			if (available) void start();
			sync();
		},
		/** Any click or key in the page: sound that was remembered as on may start now. */
		interact: () => void start(),
		/** The window's own speaker button and volume (host.ts). */
		choose,
		choice: () => ({ on, volume }),
		blocked,
	};
}
