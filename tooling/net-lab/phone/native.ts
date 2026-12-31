/** The app's native module: every call goes to the real Kotlin on the JVM (../android) as a line of JSON. */
import { appendFileSync } from 'node:fs';

import { task } from './environment';

type Line = { id?: number; ok?: unknown; error?: string; code?: string; event?: string; body?: unknown; functions?: { name: string; async: boolean }[] };
type Listener = (body: any) => void;

const settings = JSON.parse(process.env.NETLAB_NATIVE!) as { bridge: string; java: string; classPath: string; warmUp?: { config: object; rounds: number } };
const DATA = process.env.NETLAB_DATA!;
const LOG = process.env.NETLAB_LOG!;

const waiting = new Map<number, { resolve(value: unknown): void; reject(error: Error): void }>();
const listeners = new Map<string, Set<Listener>>();
const oneOff = new Map<string, (line: Line) => void>();
let nextId = 1;
/** Undefined in a phone without its native side (the check that the app loads). */
let jvm: Bun.Subprocess<'pipe', 'pipe', Bun.BunFile> | undefined;
let bridge: Bun.Subprocess<'ignore', 'pipe', Bun.BunFile>;

async function readLines(stream: ReadableStream<Uint8Array>, take: (line: string) => void): Promise<void> {
  const decoder = new TextDecoder();
  let rest = '';
  for await (const chunk of stream) {
    const lines = (rest + decoder.decode(chunk, { stream: true })).split('\n');
    rest = lines.pop()!;
    for (const line of lines) take(line);
  }
}

function write(line: object): void {
  jvm?.stdin.write(`${JSON.stringify(line)}\n`);
  jvm?.stdin.flush();
}

function received(text: string): void {
  const line = JSON.parse(text) as Line;
  if (line.id !== undefined) {
    const one = waiting.get(line.id);
    waiting.delete(line.id);
    if (line.error === undefined) one?.resolve(line.ok);
    else one?.reject(Object.assign(new Error(line.error), { code: line.code }));
    return;
  }
  const once = oneOff.get(line.event!);
  if (once !== undefined) {
    oneOff.delete(line.event!);
    once(line);
    return;
  }
  for (const listener of [...(listeners.get(line.event!) ?? [])]) listener(line.body);
}

const event = (name: string) => new Promise<Line>((resolve) => oneOff.set(name, resolve));

const available = new Map<string, boolean>();

/** Starts the bridge and the JVM and loads the SSH code; none of it is timed, as an installed app has it compiled. */
export async function prepareNative(): Promise<number[]> {
  const socket = `${DATA}/bridge.sock`;
  bridge = Bun.spawn([settings.bridge, socket], { stdin: 'ignore', stdout: 'pipe', stderr: Bun.file(`${LOG}.bridge`) });
  await new Promise<void>((resolve) => void readLines(bridge.stdout, () => resolve()));
  const ready = event('ready');
  jvm = Bun.spawn(
    [`${settings.java}/bin/java`, '-Xmx384m', '-XX:+UseSerialGC', '-XX:TieredStopAtLevel=1', '-Xshare:auto', '-cp', settings.classPath, 'netlab.HostKt', `${DATA}/android`],
    { stdin: 'pipe', stdout: 'pipe', stderr: Bun.file(`${LOG}.native`) },
  );
  // Android hands each answer and each event to the script on its own.
  void readLines(jvm.stdout, (line) => task(() => received(line)));
  await ready;
  write({ lab: 'bridge', socket });
  if (settings.warmUp !== undefined) {
    const warm = event('warm');
    write({ lab: 'warmUp', ...settings.warmUp });
    const { error } = (await warm) as { error?: string };
    if (error !== undefined) throw new Error(`The phone's SSH code did not warm up: ${error}`);
  }
  return [jvm.pid, bridge.pid];
}

/** Makes the module, as Android does when the app's first script asks for it. */
export async function startNative(): Promise<void> {
  const started = event('started');
  write({ lab: 'start' });
  for (const { name, async: isAsync } of (await started).functions!) available.set(name, isAsync);
  // From 15.2 on the module names what it can do, and JS goes by that; asked now, as JS cannot wait for the answer.
  if (available.has('netFeatures')) SYNCHRONOUS.netFeatures = await call('netFeatures', []);
}

export const lab = {
  network: (change: { name: string; address: string; transport: string; up: boolean }) => write({ lab: 'network', ...change }),
  slept: (ms: number) => write({ lab: 'slept', ms }),
};

/** What the app calls to begin a new connection, the tunnel under it included; the same names in every version. */
const DIALS = new Set(['connect', 'startTailcatForward']);

function call(name: string, args: unknown[]): Promise<unknown> {
  if (DIALS.has(name)) process.stdout.write(`${JSON.stringify({ event: 'dial', at: performance.timeOrigin + performance.now(), call: name })}\n`);
  const id = nextId++;
  const answer = new Promise((resolve, reject) => waiting.set(id, { resolve, reject }));
  write({ id, call: name, args: args.map((arg) => arg ?? null) });
  return answer;
}

/** Synchronous functions JS asks before it goes on; the rest only do something on the screen. */
const SYNCHRONOUS: Record<string, unknown> = { supportsDialTimeout: true, probeLane: true, emitsScreenCapture: true, preferredLanguage: 'en' };

const own: Record<string, unknown> = {
  addListener(name: string, listener: Listener) {
    const set = listeners.get(name) ?? new Set();
    listeners.set(name, set.add(listener));
    if (set.size === 1) write({ lab: 'observe', event: name, on: true });
    return {
      remove() {
        if (set.delete(listener) && set.size === 0) write({ lab: 'observe', event: name, on: false });
      },
    };
  },
  removeAllListeners: (name: string) => listeners.get(name)?.clear(),
  removeListener: (name: string, listener: Listener) => listeners.get(name)?.delete(listener),
  listenerCount: (name: string) => listeners.get(name)?.size ?? 0,
  emit: (name: string, body: unknown) => listeners.get(name)?.forEach((listener) => listener(body)),
};

export function setNativeFunction(name: string, run: unknown): void {
  own[name] = run;
}

/** Only functions this checkout's module really has: the app asks for newer ones with `typeof`. */
export const GhostexNative: any = new Proxy(own, {
  get(target, key) {
    if (typeof key === 'symbol') return undefined;
    if (key in target) return target[key];
    if (jvm === undefined) return () => Promise.reject(new Error('This phone has no native side.'));
    const isAsync = available.get(key);
    if (isAsync === undefined) return undefined;
    if (!isAsync) {
      if (!(key in SYNCHRONOUS)) appendFileSync(`${LOG}.native`, `lab: ${key} is synchronous; it is sent and answers nothing\n`);
      return (target[key] = (...args: unknown[]) => {
        if (key in SYNCHRONOUS) return SYNCHRONOUS[key];
        void call(key, args).catch(() => undefined);
        return undefined;
      });
    }
    return (target[key] = (...args: unknown[]) => call(key, args));
  },
  has: (target, key) => key in target || available.has(String(key)),
});
