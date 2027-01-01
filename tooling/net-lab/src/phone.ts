/** One phone in the lab, from the outside: its processes, its data folder, and what it reported. */
import { spawnSync } from 'node:child_process';
import { appendFileSync, cpSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { LAB, type Built } from './build';
import type { Network } from './network';

export type Report = { event: string; at: number; [more: string]: any };
/** `scripts`: what phone/bundle.ts made, the app and all that runs with it. */
export type AppBuild = { app: string; scripts: string; chatCore: string; renderer: string };

/**
 * How often Linux has stopped the whole lab until the next tenth of a second, because it had used up its share of the
 * processor (cgroup `cpu.max`). Such a stop is up to 0.1 s that no phone would have.
 */
export function stops(): number {
  try {
    const group = readFileSync('/proc/self/cgroup', 'utf8').trim().split('::')[1]!;
    return Number(/^nr_throttled (\d+)$/m.exec(readFileSync(`/sys/fs/cgroup${group}/cpu.stat`, 'utf8'))?.[1] ?? 0);
  } catch {
    return 0;
  }
}

function nameOf(pid: number): string {
  try {
    return readFileSync(`/proc/${pid}/comm`, 'utf8').trim();
  } catch {
    return '';
  }
}

export class Phone {
  readonly reports: Report[] = [];
  private readonly waiting = new Set<() => void>();
  private process!: Bun.Subprocess<'pipe', 'pipe', Bun.BunFile>;
  private pids: number[] = [];
  private ended = false;
  /** When the present case broke something. */
  brokenAt?: number;
  /** The same phone after its app was closed and opened again; from then on it stands for this one. */
  next?: Phone;
  /** What went wrong for the person in this case, in words. */
  readonly faults: string[] = [];

  constructor(
    private readonly network: Network,
    private readonly built: Built,
    private readonly app: AppBuild,
    readonly folder: string
  ) {}

  /** Up to the moment before the app's first line; `data` is what the phone kept from earlier. */
  async prepare(warmUp: object | undefined, data?: string): Promise<void> {
    const own = join(this.folder, 'data');
    mkdirSync(this.folder, { recursive: true });
    if (data === undefined) mkdirSync(own, { recursive: true });
    else cpSync(data, own, { recursive: true, filter: (path) => !path.endsWith('.sock') });
    const { java, bridge, classPath } = this.built;
    this.process = Bun.spawn(['ip', 'netns', 'exec', 'phone', process.execPath, join(this.app.scripts, 'phone.js')], {
      cwd: this.folder,
      env: {
        PATH: process.env.PATH!,
        HOME: this.folder,
        LANG: 'C.UTF-8',
        TZ: 'UTC',
        ...this.network.trust,
        NETLAB_NATIVE: JSON.stringify({ java, bridge, classPath, warmUp }),
        NETLAB_DATA: own,
        NETLAB_LOG: join(this.folder, 'phone'),
        NETLAB_APP: this.app.app,
        NETLAB_BUNDLE: join(this.app.scripts, 'app.js'),
        NETLAB_SYSTEM: join(this.app.scripts, 'system.js'),
        NETLAB_CHAT_CORE: this.app.chatCore,
        NETLAB_RENDERER: this.app.renderer,
        ...(process.env.NETLAB_START === undefined ? {} : { NETLAB_START: process.env.NETLAB_START }),
      },
      stdin: 'pipe',
      stdout: 'pipe',
      stderr: Bun.file(join(this.folder, 'phone.log')),
    });
    void this.read();
    this.pids = (await this.event('ready', 60)).pids;
  }

  private async read(): Promise<void> {
    const decoder = new TextDecoder();
    let rest = '';
    for await (const chunk of this.process.stdout) {
      const lines = (rest + decoder.decode(chunk, { stream: true })).split('\n');
      rest = lines.pop()!;
      for (const line of lines) {
        if (!line.startsWith('{"event"')) continue;
        const report = { ...(JSON.parse(line) as Report), stops: stops() };
        this.reports.push(report);
        appendFileSync(join(this.folder, 'reports.jsonl'), `${JSON.stringify(report)}\n`);
        for (const wake of [...this.waiting]) wake();
      }
    }
    this.ended = true;
    for (const wake of [...this.waiting]) wake();
  }

  /** Something the lab itself saw, among the phone's own reports. */
  note(event: string, more: object): void {
    const report = { event, at: Date.now(), ...more };
    this.reports.push(report);
    appendFileSync(join(this.folder, 'reports.jsonl'), `${JSON.stringify(report)}\n`);
  }

  tell(command: string, args: object = {}): void {
    this.process.stdin.write(`${JSON.stringify({ do: command, ...args })}\n`);
    this.process.stdin.flush();
  }

  /** The first report of `name` at or after `since`; null when it did not come within `seconds`. */
  async maybe(name: string, seconds: number, since = 0): Promise<Report | null> {
    const end = Date.now() + seconds * 1000;
    for (;;) {
      const found = this.reports.find((report) => report.event === name && report.at >= since);
      if (found !== undefined) return found;
      const problem = this.reports.find((report) => report.event === 'error');
      if (problem !== undefined) throw new Error(`The phone's ${problem.name} failed: ${problem.error}`);
      const left = end - Date.now();
      if (left <= 0) return null;
      if (this.ended) throw new Error(`The phone stopped; see ${this.folder}/phone.log`);
      await new Promise<void>((resolve) => {
        const wake = () => {
          clearTimeout(timer);
          this.waiting.delete(wake);
          resolve();
        };
        const timer = setTimeout(wake, left);
        this.waiting.add(wake);
      });
    }
  }

  async event(name: string, seconds: number, since = 0): Promise<Report> {
    const report = await this.maybe(name, seconds, since);
    if (report !== null) return report;
    const asked = Date.now();
    this.tell('state');
    await this.maybe('state', 3, asked);
    throw new Error(`No ${name} within ${seconds} s; see ${this.folder}/reports.jsonl`);
  }

  /** How often in this run the app gave up a connection of its own accord, with another one ready ("replaced") or not ("ended"), by its own log. */
  replaced(): number | undefined {
    const from = this.reports.find(({ event }) => event === 'app.start')?.at;
    const saved = JSON.parse(readFileSync(join(this.folder, 'data/async-storage.json'), 'utf8'))['app.log.v1'];
    if (from === undefined || saved === undefined) return undefined;
    return (JSON.parse(saved) as { at: number; message: string }[]).filter(
      ({ at, message }) => at >= from && /(?:replaced|ended) by the phone \(/.test(message)
    ).length;
  }

  /** Every change of the first computer's connection since `from`, as the app hears it. */
  links(from: number): { at: number; state: string }[] {
    return this.reports
      .filter(({ event, at }) => event === 'link' && at >= from)
      .map(({ at, state }) => ({ at, state: String(state) }));
  }

  /** Whether the computer has accepted a second Easy Connect key of this phone (src/machines/easyConnectLinkKeyState.ts in the app). */
  hasSecondKey(): boolean {
    try {
      const saved = JSON.parse(readFileSync(join(this.folder, 'data/async-storage.json'), 'utf8'))[
        'easyConnect.linkKeys.v1'
      ];
      return Object.keys(JSON.parse(saved ?? '{}')).some((id) => id.endsWith('#2'));
    } catch {
      return false; // The app writes it just now.
    }
  }

  /** When the app's own log first said this, after `from`. */
  logged(words: string, from: number): number | null {
    const saved = JSON.parse(readFileSync(join(this.folder, 'data/async-storage.json'), 'utf8'))['app.log.v1'];
    const entries: { at: number; message: string }[] = JSON.parse(saved ?? '[]');
    return entries.find(({ at, message }) => at >= from && message.includes(words))?.at ?? null;
  }

  /** The bridge's own word (Tailscale's magicsock) that the tunnel left the relay. */
  tunnelIsDirect(): boolean {
    return readFileSync(join(this.folder, 'phone.bridge'), 'utf8').includes('now using');
  }

  /** Android stops an app in the background; a phone that is asleep runs nothing at all. */
  freeze(): void {
    for (const pid of this.pids) process.kill(pid, 'SIGSTOP');
  }
  thaw(): void {
    for (const pid of this.pids) process.kill(pid, 'SIGCONT');
  }

  /** When the native side's own log first says `text` after `since`; null when it doesn't within `seconds`. */
  async nativeSays(text: string, since: number, seconds: number): Promise<number | null> {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await Bun.sleep(3)) {
      const line = readFileSync(join(this.folder, 'phone.native'), 'utf8')
        .split('\n')
        .find((one) => Number(one.slice(0, 13)) >= since && one.includes(text));
      if (line !== undefined) return Number(line.slice(0, 13));
    }
    return null;
  }

  /** Whether threads of the phone's native side wait for each other for good; what every thread did stands in threads.txt. Asked when a run is over. */
  locked(): boolean {
    const found = /Found (one|\d+) (Java-level )?deadlocks?/.test(this.threads('threads.txt'));
    if (found) this.faults.push('two threads of the native side wait for each other for good (threads.txt)');
    return found;
  }

  /** What every thread of the native side does right now, kept in `file`. */
  threads(file: string): string {
    // Beside Java there are the phone's script and what the native side started.
    const jvm = this.pids.find((pid) => nameOf(pid) === 'java');
    if (jvm === undefined) return '';
    const { stdout, stderr } = spawnSync(join(this.built.java, 'bin/jstack'), ['-l', String(jvm)], {
      encoding: 'utf8',
      timeout: 10_000,
    });
    writeFileSync(join(this.folder, file), `${stdout ?? ''}${stderr ?? ''}`);
    return stdout ?? '';
  }

  async stop(): Promise<void> {
    for (const pid of this.pids) {
      try {
        process.kill(pid, 'SIGKILL');
      } catch {
        // It ended by itself.
      }
    }
    this.process.kill('SIGKILL');
    await this.process.exited;
  }
}
