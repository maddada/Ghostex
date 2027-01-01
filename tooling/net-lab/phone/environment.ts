/**
 * What the app finds in `globalThis` on Android before its first line, in place of bun's own: Hermes' Promise and async
 * functions, Android's timers, React Native's AbortController and Headers, Expo's fetch and URL. README.md lists each
 * with its source. main.ts imports this file first, so that nothing has taken bun's own by then.
 *
 * It matters: Hermes' `finally(undefined)` fails where bun's passes, and Android fires no timer in the background.
 */
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';

const g = globalThis as any;
const LAB = process.env.NETLAB_RENDERER!;

/** bun's own, for the lab itself: its clocks go on while the app's stand still. */
export const own = {
  setTimeout: g.setTimeout as typeof setTimeout,
  setInterval: g.setInterval as typeof setInterval,
  clearInterval: g.clearInterval as typeof clearInterval,
  setImmediate: g.setImmediate as typeof setImmediate,
  fetch: g.fetch as typeof fetch,
  URL: g.URL as typeof URL,
  WebSocket: g.WebSocket as typeof WebSocket,
  AbortController: g.AbortController as typeof AbortController,
};

/** Hands something from Android to the app's script: a turn of its own, after which its promises go on. */
export const task = (run: () => void): void => void own.setImmediate(run);

/** The answer of a native function, as the app gets it: never in the turn that asked. */
export const answered = <T>(run: () => T): Promise<T> =>
  new Promise<T>((resolve, reject) =>
    task(() => {
      try {
        resolve(run());
      } catch (error) {
        reject(error);
      }
    })
  );

// ---------------------------------------------------------------- Hermes

/** React's scheduler takes its clock when it loads. On the phone it is a native one that no frame holds up. */
createRequire(join(LAB, 'node_modules/react-reconciler/index.js'))('scheduler');

/** Hermes' own source of its Promise and of `spawnAsync`, which runs every async function (phone/bundle.ts makes them so). */
function installHermes(): void {
  let track: ((options: object) => void) | undefined;
  g.HermesInternal = {
    useEngineQueue: () => true,
    enqueueJob: queueMicrotask,
    hasPromise: () => true,
    setPromiseRejectionTrackingHook: (enable: typeof track) => {
      track = enable;
    },
  };
  g.internalBytecodeResult = {};
  for (const file of ['Promise.js', 'AsyncFn.js']) (0, eval)(readFileSync(join(LAB, 'phone/hermes', file), 'utf8'));
  const spawn = g.internalBytecodeResult.spawnAsync as (run: unknown, self: unknown, args: unknown) => unknown;
  delete g.internalBytecodeResult;
  g.__hermesAsync = (run: unknown) =>
    function (this: unknown, ...args: unknown[]) {
      return spawn(run, this, args);
    };
  // A released app says nothing about these; phone.log does.
  track?.({
    allRejections: true,
    onUnhandled: (_id: number, error: unknown) => console.error('Unhandled:', error),
    onHandled: () => undefined,
  });
}

// ---------------------------------------------------------------- timers (JavaTimerManager.kt, TimerManager.cpp)

const FRAME_MS = 1000 / 60;
type Timer = { due: number; every?: number };
/** What Android still has to fire, and what the script does then; `clearTimeout` takes both away. */
const timers = new Map<number, Timer>();
const calls = new Map<number, () => void>();
let nextTimer = 1;
let inFront = true;
let nextFrame: { at: number; stop: ReturnType<typeof setTimeout> } | undefined;

/** The first frame that finds a timer due: Android compares whole milliseconds, and "due now" is not yet due. */
function frameAfter(due: number): number {
  let frame = Math.max(Math.ceil(performance.now() / FRAME_MS), Math.floor(due / FRAME_MS));
  while (Math.floor(frame * FRAME_MS) <= due) frame++;
  return frame * FRAME_MS;
}

function planFrame(): void {
  if (!inFront || timers.size === 0) return;
  const at = frameAfter(Math.min(...[...timers.values()].map(({ due }) => due)));
  if (nextFrame !== undefined) {
    if (nextFrame.at <= at) return;
    clearOwn(nextFrame.stop);
  }
  nextFrame = { at, stop: own.setTimeout(() => drawFrame(at), at - performance.now()) };
}

function drawFrame(at: number): void {
  nextFrame = undefined;
  if (!inFront) return;
  const now = Math.floor(at);
  const due = [...timers]
    .filter(([, timer]) => timer.due < now)
    .sort(([a, one], [b, other]) => one.due - other.due || a - b);
  for (const [id, timer] of due) {
    if (timer.every === undefined) timers.delete(id);
    else timer.due = now + timer.every;
    // Each in a turn of its own, and not at all when one before it cleared it.
    task(() => {
      const call = calls.get(id);
      if (timer.every === undefined) calls.delete(id);
      call?.();
    });
  }
  planFrame();
}

const clearOwn = g.clearTimeout as typeof clearTimeout;
function addTimer(call: () => void, delay: unknown, repeats: boolean): number {
  const ms = Math.trunc(Math.max(0, Number(delay ?? 0) || 0));
  const id = nextTimer++;
  calls.set(id, call);
  timers.set(id, { due: Math.floor(performance.now()) + ms, ...(repeats && { every: ms }) });
  planFrame();
  return id;
}
const clearTimer = (id: unknown): void => {
  timers.delete(id as number);
  calls.delete(id as number);
};

/** Android fires no timer while the app is in the background; on return all that are due by then come at once. */
export function timersRun(run: boolean): void {
  inFront = run;
  if (run) planFrame();
  else if (nextFrame !== undefined) {
    clearOwn(nextFrame.stop);
    nextFrame = undefined;
  }
}

function installTimers(): void {
  g.setTimeout = (run: (...args: unknown[]) => void, ms?: number, ...args: unknown[]) =>
    addTimer(() => run(...args), ms, false);
  g.setInterval = (run: (...args: unknown[]) => void, ms?: number, ...args: unknown[]) =>
    addTimer(() => run(...args), ms, true);
  g.requestAnimationFrame = (run: (now: number) => void) => addTimer(() => run(performance.now()), 0, false);
  g.requestIdleCallback = (run: (left: object) => void) =>
    addTimer(() => run({ didTimeout: false, timeRemaining: () => 10 }), 0, false);
  g.clearTimeout = g.clearInterval = g.cancelAnimationFrame = g.cancelIdleCallback = clearTimer;
}

// phone/bundle.ts loads the stand-ins too, to ask which packages they answer; it stays on bun's own.
if (process.env.NETLAB_SYSTEM !== undefined) {
  installHermes();
  installTimers();
}
