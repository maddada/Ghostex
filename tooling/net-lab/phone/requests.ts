/**
 * The native half of the app's `fetch`: Expo's ExpoFetchModule (expo/android/src/main/java/expo/modules/fetch) on bun's
 * own fetch. The states and their order are those of NativeResponse.kt, its quirks included: after a connection broke in
 * the middle of an answer, `text()` gives what had come until then.
 */
import { own, task } from './environment';

type State = 'initialized' | 'started' | 'received' | 'streaming' | 'streaming cancelled' | 'completed' | 'error';
type Listener = (...args: unknown[]) => void;

/** For whoever reads phone.log: every request to a gxserver, when it left and how it ended. */
export const trace = (words: string) =>
  console.error(`${Math.round(performance.timeOrigin + performance.now())} ${words}`);
/** Hears the name of each request in the moment it leaves the phone; of a read chat also how many messages it asks for. */
export const leaving = new Set<(method: string, limit: number) => void>();

/**
 * OkHttp's dispatcher (4.12, unchanged by React Native and Expo): of the requests to one host at most five wait for an
 * answer at the same time, and all computers are the host 127.0.0.1 to it. WebSockets don't count.
 */
const PER_HOST = 5;
const running = new Map<string, number>();
const queue: { host: string; go: () => void }[] = [];
function nextRequests(): void {
  for (let at = 0; at < queue.length;) {
    const { host, go } = queue[at]!;
    const now = running.get(host) ?? 0;
    if (now >= PER_HOST) at++;
    else {
      queue.splice(at, 1);
      running.set(host, now + 1);
      go();
    }
  }
}

class NativeResponse {
  private readonly listeners = new Map<string, Set<Listener>>();
  private waiting: { states: State[]; go: (state: State) => void }[] = [];
  private parts: Uint8Array[] = [];
  private now: State = 'initialized';
  private answer: {
    status: number;
    statusText: string;
    url: string;
    redirected: boolean;
    headers: [string, string][];
  } | null = null;
  error: Error | null = null;
  /** Hears how many bytes the answer had once it is there as a whole, unpacked. */
  came?: (size: number, head: string) => void;

  addListener(name: string, listener: Listener) {
    this.listeners.set(name, (this.listeners.get(name) ?? new Set()).add(listener));
    return { remove: () => this.removeListener(name, listener) };
  }
  removeListener(name: string, listener: Listener): void {
    this.listeners.get(name)?.delete(listener);
  }
  removeAllListeners(name: string): void {
    this.listeners.delete(name);
  }
  private tell(name: string, ...args: unknown[]): void {
    task(() => [...(this.listeners.get(name) ?? [])].forEach((listener) => listener(...args)));
  }

  get state(): State {
    return this.now;
  }
  set state(state: State) {
    this.now = state;
    task(() => {
      const ready = this.waiting.filter(({ states }) => states.includes(state));
      this.waiting = this.waiting.filter(({ states }) => !states.includes(state));
      for (const { go } of ready) go(state);
    });
  }
  whenever(states: State[], go: (state: State) => void): void {
    const now = this.now;
    if (states.includes(now)) task(() => go(now));
    else this.waiting.push({ states, go });
  }

  get _rawHeaders(): [string, string][] {
    return this.answer?.headers ?? [];
  }
  get status(): number {
    return this.answer?.status ?? -1;
  }
  get statusText(): string {
    return this.answer?.statusText ?? '';
  }
  get url(): string {
    return this.answer?.url ?? '';
  }
  get redirected(): boolean {
    return this.answer?.redirected ?? false;
  }

  /** The body until now, handed out once. */
  private taken(): Uint8Array {
    const all = Buffer.concat(this.parts);
    this.parts = [];
    return new Uint8Array(all.buffer, all.byteOffset, all.byteLength);
  }
  text(): Promise<string> {
    return new Promise((resolve) =>
      this.whenever(['completed'], () => resolve(new TextDecoder().decode(this.taken())))
    );
  }
  arrayBuffer(): Promise<ArrayBuffer> {
    return new Promise((resolve) => this.whenever(['completed'], () => resolve(new Uint8Array(this.taken()).buffer)));
  }
  startStreaming(): Promise<Uint8Array | null> {
    let all: Uint8Array | null = null;
    if (this.now === 'received') {
      this.state = 'streaming';
      this.tell('didReceiveResponseData', this.taken());
    } else if (this.now === 'completed') all = this.taken();
    return new Promise((resolve) => task(() => resolve(all)));
  }
  cancelStreaming(): Promise<void> {
    if (this.now === 'streaming') this.state = 'streaming cancelled';
    return new Promise((resolve) => task(() => resolve()));
  }

  failed(error: Error): void {
    this.error = error;
    this.state = 'error';
    this.tell('readyForJSFinalization');
  }
  cancelled(): void {
    this.error = new Error('Fetch request has been canceled');
    if (this.now === 'streaming') this.tell('didFailWithError', this.error.message);
    this.state = 'error';
  }
  received(answer: Response): void {
    this.answer = {
      status: answer.status,
      statusText: answer.statusText,
      url: answer.url,
      redirected: false,
      headers: [...answer.headers],
    };
    this.state = 'received';
    let size = 0;
    /** The beginning of it, for the log. */
    let head = '';
    const done = () => {
      this.came?.(size, head);
      if (this.now === 'streaming') this.tell('didComplete');
      this.state = 'completed';
      this.tell('readyForJSFinalization');
    };
    const body = answer.body?.getReader();
    const pump = (): void => {
      body!.read().then(
        ({ done: over, value }) => {
          size += value?.length ?? 0;
          if (value !== undefined && size < 10_000) head += Buffer.from(value).toString();
          if (over || !['received', 'streaming', 'streaming cancelled'].includes(this.now)) return done();
          if (this.now === 'received') this.parts.push(value);
          else if (this.now === 'streaming') this.tell('didReceiveResponseData', value);
          else return done();
          pump();
        },
        (error: Error) => {
          this.error = error;
          if (this.now === 'streaming') this.tell('didFailWithError', error.message);
          this.state = 'error';
          done();
        }
      );
    };
    if (body === undefined) done();
    else pump();
  }
}

/** Which chat is read, and up to how many messages of it. */
function whichChat(body: Uint8Array | null): { sessionId: string; limit: string } {
  const text = body === null ? '' : new TextDecoder().decode(body);
  const of = (name: string) => new RegExp(`"${name}":"?([^",}]+)`).exec(text)?.[1] ?? '?';
  return { sessionId: of('sessionId'), limit: of('limit') };
}

class NativeRequest {
  private readonly stop = new own.AbortController();
  private isCancelled = false;

  constructor(private readonly response: NativeResponse) {}

  start(
    url: string,
    init: { headers: [string, string][]; method: string; redirect: string },
    body: Uint8Array | null
  ): Promise<void> {
    const { response } = this;
    const method = /\/api\/(\w+)/.exec(url)?.[1];
    const { hostname: host, port } = new own.URL(url);
    const asked = performance.now();
    const said = (words: string) => method !== undefined && trace(`${method} ${words}`);
    const go = () => {
      const from = performance.now();
      const free = () => {
        running.set(host, running.get(host)! - 1);
        nextRequests();
      };
      if (this.isCancelled) return free();
      if (from - asked > 1) said(`waited ${Math.round(from - asked)} ms for one of the ${PER_HOST} places`);
      const read = method === 'readSessionChat' ? whichChat(body) : null;
      said(read === null ? 'leaves' : `leaves for ${read.sessionId}, limit ${read.limit}`);
      if (method !== undefined) for (const heard of leaving) heard(method, Number(read?.limit ?? 0));
      // bun takes the packing off again, as TransparentCompressionInterceptor.kt does.
      const headers: [string, string][] = init.headers.some(([name]) => name.toLowerCase() === 'accept-encoding')
        ? init.headers
        : [...init.headers, ['Accept-Encoding', 'zstd, br, gzip']];
      own
        .fetch(url, {
          method: init.method,
          headers,
          body: body as BodyInit | null,
          redirect: init.redirect === 'follow' ? 'follow' : 'manual',
          signal: this.stop.signal,
        })
        .then(
          (answer) => {
            free();
            if (this.isCancelled) return;
            said(`answered ${answer.status} after ${Math.round(performance.now() - from)} ms`);
            const packed = `${answer.headers.get('content-length') ?? '?'} ${answer.headers.get('content-encoding') ?? 'plain'}`;
            // Epoch 0: the computer follows this chat for nobody.
            const place = (head: string) =>
              read?.limit === '1' ? `, epoch ${/"epoch":(\d+)/.exec(head)?.[1] ?? '?'}` : '';
            response.came = (size, head) =>
              said(
                `is there after ${Math.round(performance.now() - from)} ms: ${size} bytes, on the line ${packed}${place(head)}`
              );
            response.received(answer);
          },
          (error: Error & { code?: string }) => {
            free();
            said(
              `failed after ${Math.round(performance.now() - from)} ms: ${this.isCancelled ? 'called off' : error.message.slice(0, 80)}`
            );
            if (this.isCancelled) return;
            // In OkHttp's words, should anything read them.
            response.failed(
              new Error(
                /refused/iu.test(`${error.code} ${error.message}`)
                  ? `java.net.ConnectException: Failed to connect to /${host}:${port}`
                  : `java.io.IOException: unexpected end of stream on ${url} (${error.message})`
              )
            );
          }
        );
    };
    response.state = 'started';
    queue.push({ host, go });
    nextRequests();
    return new Promise((resolve, reject) =>
      response.whenever(['received', 'error'], (state) => (state === 'received' ? resolve() : reject(response.error)))
    );
  }

  cancel(): Promise<void> {
    this.isCancelled = true;
    this.stop.abort();
    this.response.cancelled();
    return new Promise((resolve) => task(() => resolve()));
  }
}

export const ExpoFetchModule = { NativeRequest, NativeResponse };
