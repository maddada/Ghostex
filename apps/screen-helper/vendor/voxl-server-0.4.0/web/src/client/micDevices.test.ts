/**
 * Run with `bun test web/src/client/micDevices.test.ts` from the voxl folder. Uses ambient `bun test`
 * globals so the page's own `tsc` needs no test types.
 */
type Matchers = { toBe(expected: unknown): void };
declare const describe: (name: string, body: () => void) => void;
declare const test: (name: string, body: () => void) => void;
declare const expect: (actual: unknown) => Matchers;

import { audioInputsChanged } from './micDevices';

const iphone = 'Built-In Microphone|built-in';
const airpods = 'AirPods|bt-1';

describe('a device change while the phone talks', () => {
	test("Safari's event after the capture opened is no route change", () => {
		// The inputs were not shown yet when the capture opened; the event shows them.
		expect(audioInputsChanged([], [iphone])).toBe(false);
		// Shown already: the same inputs again.
		expect(audioInputsChanged([iphone], [iphone])).toBe(false);
	});

	test('a headset put on or the input in use taken away is one', () => {
		expect(audioInputsChanged([iphone], [airpods, iphone])).toBe(true);
		expect(audioInputsChanged([airpods, iphone], [iphone])).toBe(true);
		expect(audioInputsChanged([iphone], [])).toBe(true);
	});

	test('a browser that cannot list its inputs keeps the old behaviour', () => {
		expect(audioInputsChanged(null, [iphone])).toBe(true);
		expect(audioInputsChanged([iphone], null)).toBe(true);
	});
});
