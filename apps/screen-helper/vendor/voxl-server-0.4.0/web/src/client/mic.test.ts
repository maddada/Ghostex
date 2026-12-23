/**
 * Run with `bun test web/src/client/mic.test.ts` from the voxl folder. Drives the page's real
 * microphone code (`createMic`) with small stand-ins for the browser objects it uses: a capture
 * whose getUserMedia the test lets succeed, inputs that Safari only shows after that, and the
 * socket's text commands. Ambient `bun test` globals keep the page's own `tsc` free of test types.
 */
type Matchers = {
	toBe(expected: unknown): void;
	toEqual(expected: unknown): void;
	toContain(expected: unknown): void;
	not: Matchers;
};
declare const describe: (name: string, body: () => void) => void;
declare const test: (name: string, body: () => void | Promise<void>) => void;
declare const expect: (actual: unknown) => Matchers;

import type { App } from './app';

type Listener = (...args: unknown[]) => void;

class Events {
	private listeners = new Map<string, Listener[]>();
	addEventListener(type: string, fn: Listener) {
		const list = this.listeners.get(type) ?? [];
		list.push(fn);
		this.listeners.set(type, list);
	}
	removeEventListener() {}
	fire(type: string, ...args: unknown[]) {
		for (const fn of this.listeners.get(type) ?? []) fn(...args);
	}
}

function fakeElement(): HTMLElement {
	const events = new Events();
	const element = {
		classList: { toggle() {}, add() {}, remove() {}, contains: () => false },
		style: {},
		dataset: {},
		title: '',
		addEventListener: (type: string, fn: Listener) => events.addEventListener(type, fn),
		removeEventListener() {},
		setAttribute() {},
		removeAttribute() {},
	};
	return element as unknown as HTMLElement;
}

type FakeInput = { kind: string; deviceId: string; groupId: string; label: string };

/** The phone's microphones as WebKit shows them: hidden until a getUserMedia succeeded. */
class FakeMediaDevices extends Events {
	inputs: FakeInput[] = [{ kind: 'audioinput', deviceId: 'iphone', groupId: 'built-in', label: 'iPhone Microphone' }];
	exposed = false;
	private opening: Array<() => void> = [];

	async enumerateDevices() {
		return this.exposed
			? this.inputs.map((d) => ({ ...d }))
			: this.inputs.map((d) => ({ ...d, deviceId: '', groupId: '', label: '' }));
	}

	getUserMedia(): Promise<MediaStream> {
		return new Promise((resolve) => {
			this.opening.push(() => {
				this.exposed = true;
				resolve(fakeStream());
			});
		});
	}

	/** The capture opens: getUserMedia succeeds. */
	open() {
		const next = this.opening.shift();
		if (!next) throw new Error('no capture is opening');
		next();
	}
}

function fakeStream(): MediaStream {
	const track = Object.assign(new Events(), { kind: 'audio', stop() {} });
	return { getTracks: () => [track], getAudioTracks: () => [track] } as unknown as MediaStream;
}

class FakeAudioContext extends Events {
	state = 'running';
	audioWorklet = { addModule: async () => {} };
	createMediaStreamSource() {
		return { connect() {}, disconnect() {} };
	}
	async resume() {
		this.state = 'running';
	}
	async close() {
		this.state = 'closed';
	}
}

class FakeWorkletNode {
	private handlers: Listener[] = [];
	port = {
		addEventListener: (_type: string, fn: Listener) => this.handlers.push(fn),
		start() {},
		close() {},
		postMessage: (message: unknown) => {
			if (message === 'flush') {
				queueMicrotask(() => {
					for (const fn of this.handlers) fn({ data: { flushed: new Float32Array(0) } });
				});
			}
		},
	};
	disconnect() {}
}

const settle = () => new Promise<void>((resolve) => setTimeout(resolve, 0));

/** What the page last told the phone app about its microphone. */
type Posted = { active: boolean; interruptedReason: string | null };

async function page() {
	const media = new FakeMediaDevices();
	const sent: string[] = [];
	const posts: Posted[] = [];
	const g = globalThis as Record<string, unknown>;
	g.document = { hidden: false, addEventListener() {}, getElementById: () => fakeElement() };
	g.window = {
		isSecureContext: true,
		addEventListener() {},
		ReactNativeWebView: { postMessage: (message: string) => posts.push(JSON.parse(message) as Posted) },
	};
	Object.defineProperty(globalThis, 'navigator', {
		value: { mediaDevices: media },
		configurable: true,
		writable: true,
	});
	g.AudioContext = FakeAudioContext;
	g.AudioWorkletNode = FakeWorkletNode;
	const app = {
		send: (command: string) => sent.push(command),
		sendBin() {},
		readOnly: false,
		viewOnly: false,
		tools: fakeElement(),
	} as unknown as App;
	const { createMic } = await import('./mic');
	const mic = createMic(app);
	mic.setup(true);
	return { mic, media, sent, posts, count: (command: string) => sent.filter((c) => c === command).length };
}

describe('the panel after an interruption', () => {
	test('a stop that ends the capture tells the computer again that the panel is open', async () => {
		const p = await page();
		const warming = p.mic.arm(true);
		p.media.open();
		await warming;
		expect(p.count('ma,1')).toBe(1);
		// A call: the page stops at once. The computer's stop also drops the panel's arm.
		p.mic.stop('call');
		expect(p.count('mi,0')).toBe(1);
		expect(p.count('ma,1')).toBe(2);
		// Leaving the panel afterwards still says so once.
		await p.mic.arm(false);
		expect(p.count('ma,0')).toBe(1);
	});

	test('Keep on switched off with the panel open: after the last words the panel is open again', async () => {
		const p = await page();
		const warming = p.mic.arm(true);
		p.media.open();
		await warming;
		await p.mic.start('live');
		expect(p.sent.some((c) => c.startsWith('mi,1,live'))).toBe(true);
		p.mic.stop();
		// The last words still go out (a 120 ms tail and a flush), then the stop.
		await new Promise((resolve) => setTimeout(resolve, 300));
		expect(p.count('mi,0')).toBe(1);
		expect(p.count('ma,1')).toBe(2);
	});
});

describe('a device change while the first press goes out', () => {
	test("Safari's event after the capture opened does not stop the press; a headset put on does", async () => {
		const p = await page();
		const warming = p.mic.arm(true);
		const press = p.mic.pttDown();
		p.media.open();
		await Promise.all([warming, press]);
		await settle();
		expect(p.sent.some((c) => c.startsWith('mi,1,ptt'))).toBe(true);
		// What Safari does right after getUserMedia succeeded: nothing came or went.
		p.media.fire('devicechange');
		await settle();
		expect(p.count('mi,0')).toBe(0);
		// AirPods put on while talking: that press stops, as before.
		p.media.inputs.push({ kind: 'audioinput', deviceId: 'airpods', groupId: 'bt-1', label: 'AirPods' });
		p.media.fire('devicechange');
		await settle();
		expect(p.count('mi,0')).toBe(1);
	});
});

describe('the press after an interruption', () => {
	test('a press after a call tells the phone at once that the call is over, before the capture is on', async () => {
		const p = await page();
		const warming = p.mic.arm(true);
		p.media.open();
		await warming;
		await p.mic.pttDown();
		await settle();
		// A call stops the press; the page keeps the reason until the next press.
		p.mic.stop('call');
		await settle();
		expect(p.posts.at(-1)?.interruptedReason).toBe('call');
		// The next press: before anything is awaited, the phone hears that the call is over.
		const press = p.mic.pttDown();
		expect(p.posts.at(-1)?.interruptedReason).toBe(null);
		expect(p.posts.at(-1)?.active).toBe(false);
		p.media.open();
		expect(await press).toBe(true);
		expect(p.posts.at(-1)?.active).toBe(true);
	});
});
