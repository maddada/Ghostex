/** The lab's network and what can be done to it while a phone uses it. */
import { spawnSync } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';

import { LAB, type Built } from './build';

export function run(command: string[], input?: string): string {
  const { status, stdout, stderr, error } = spawnSync(command[0]!, command.slice(1), {
    input,
    encoding: 'utf8',
    maxBuffer: 1 << 28,
  });
  if (status !== 0)
    throw new Error(`${command.join(' ').slice(0, 300)} … ended with ${status ?? error}\n${stderr}${stdout}`);
  return stdout;
}

/** One direction of a cable: delay in ms, loss in percent, speed in Mbit/s (no limit when absent). */
export type Quality = { delay: number; jitter?: number; loss?: number; mbit?: number };

/** `up` leaves the phone (or the computer), `down` arrives there. */
type Cable = { up: [space: string, device: string]; down: [space: string, device: string] };
const CABLES = {
  wifi: { up: ['phone', 'wlan0'], down: ['home', 'lan'] },
  cellular: { up: ['phone', 'cell0'], down: ['carrier', 'lan'] },
  home: { up: ['home', 'wan'], down: ['core', 'home'] },
  office: { up: ['office', 'wan'], down: ['core', 'office'] },
  relay1: { up: ['relay1', 'eth0'], down: ['core', 'relay1'] },
  relay2: { up: ['relay2', 'eth0'], down: ['core', 'relay2'] },
} satisfies Record<string, Cable>;
export type CableName = keyof typeof CABLES;

/**
 * Good Wi-Fi at home and a computer behind another router: 30 ms there and back, 21 ms to the relay, 43 ms through it.
 * Mobile data: 57 ms there and back.
 */
const USUAL: Record<CableName, Quality> = {
  wifi: { delay: 2, mbit: 200 },
  cellular: { delay: 20, mbit: 20 },
  home: { delay: 5.5, mbit: 100 },
  office: { delay: 7.5, mbit: 50 },
  relay1: { delay: 3, mbit: 1000 },
  relay2: { delay: 12, mbit: 1000 },
};

const TAILSCALE_ENDS = [
  ['phone', 'tun0'],
  ['pc', 'tailscale0'],
] as const;

export class Network {
  private readonly processes: Bun.Subprocess[] = [];

  constructor(
    private readonly built: Built,
    private readonly folder: string
  ) {
    mkdirSync(folder, { recursive: true });
    run(['sh', join(LAB, 'src/network.sh'), folder, join(built.tools, 'labnet')]);
    for (const [name, quality] of Object.entries(USUAL)) this.cable(name as CableName, quality);
  }

  in(space: string, command: string[], input?: string): string {
    return run(['ip', 'netns', 'exec', space, ...command], input);
  }

  spawn(space: string, command: string[], options: { env?: Record<string, string>; log: string }): Bun.Subprocess {
    const log = Bun.file(join(this.folder, `${options.log}.log`));
    const started = Bun.spawn(['ip', 'netns', 'exec', space, ...command], {
      env: { ...process.env, ...options.env },
      stdin: 'ignore',
      stdout: log,
      stderr: log,
    });
    this.processes.push(started);
    return started;
  }

  cable(name: CableName, quality: Quality): void {
    for (const [space, device] of [CABLES[name].up, CABLES[name].down]) this.oneWay(space, device, quality);
  }

  usual(name: CableName): void {
    this.cable(name, USUAL[name]);
  }

  /** Both ends of the Tailscale stand-in keep everything back and lose nothing, or let all of it go at once. */
  tailscaleHolds(on: boolean): void {
    for (const [space, device] of TAILSCALE_ENDS) {
      // A new plug lets nothing through.
      const order = on ? ['replace', 'plug', 'limit', '100000000'] : ['change', 'plug', 'release_indefinite'];
      run(['tc', '-n', space, 'qdisc', order[0]!, 'dev', device, 'root', ...order.slice(1)]);
    }
  }

  /** For `ms` nothing gets through this cable, and nothing is lost: then all of it arrives at once, as after a router or a mobile network that stood still. */
  async holds(name: CableName, ms: number): Promise<void> {
    const until = Date.now() + ms;
    // netem gives each packet its delay as it comes in, so the delay shrinks with the time that is left.
    for (let left = ms; left > 0; left = until - Date.now()) {
      this.cable(name, { ...USUAL[name], delay: USUAL[name].delay + left });
      await Bun.sleep(20);
    }
    this.usual(name);
  }

  /** Both ends of the Tailscale stand-in only this fast, whatever the cables carry; undefined: no limit of its own. */
  tailscaleSpeed(mbit?: number): void {
    for (const [space, device] of TAILSCALE_ENDS) {
      run(['ip', '-n', space, 'link', 'set', 'dev', device, 'gso_max_segs', mbit === undefined ? '65535' : '1']);
      if (mbit === undefined) run(['tc', '-n', space, 'qdisc', 'delete', 'dev', device, 'root']);
      else this.oneWay(space, device, { delay: 0, mbit });
    }
  }

  private oneWay(space: string, device: string, { delay, jitter, loss, mbit }: Quality): void {
    // A queue of about a quarter of a second, as in a router: a slow link then also answers late while it is busy.
    const limit =
      mbit === undefined ? 10_000 : Math.max(20, Math.round((mbit * 1e6 * (0.25 + delay / 1000)) / 8 / 1500));
    run([
      'tc',
      '-n',
      space,
      'qdisc',
      'replace',
      'dev',
      device,
      'root',
      'netem',
      'limit',
      String(limit),
      'delay',
      `${delay}ms`,
      ...(jitter === undefined ? [] : [`${jitter}ms`]),
      ...(loss === undefined ? [] : ['loss', `${loss}%`]),
      ...(mbit === undefined ? [] : ['rate', `${mbit * 1000}kbit`]),
    ]);
  }

  /** Bytes and packets that left and reached the phone over both of its networks. */
  counters(): { sent: number; received: number; packets: number } {
    const devices = JSON.parse(run(['ip', '-n', 'phone', '-s', '-j', 'link'])) as {
      ifname: string;
      stats64: { tx: { bytes: number; packets: number }; rx: { bytes: number; packets: number } };
    }[];
    const total = { sent: 0, received: 0, packets: 0 };
    for (const { ifname, stats64 } of devices) {
      if (ifname !== 'wlan0' && ifname !== 'cell0') continue;
      total.sent += stats64.tx.bytes;
      total.received += stats64.rx.bytes;
      total.packets += stats64.tx.packets + stats64.rx.packets;
    }
    return total;
  }

  /** Packets that left the phone over one of its devices. */
  sentOver(device: 'wlan0' | 'cell0'): number {
    return JSON.parse(run(['ip', '-n', 'phone', '-s', '-j', 'link', 'show', 'dev', device]))[0].stats64.tx.packets;
  }

  /** Names, both relays with certificates of the lab's own, and the map a public address is made from. */
  async services(): Promise<void> {
    const certificates = join(this.folder, 'certificates');
    mkdirSync(certificates, { recursive: true });
    const at = (name: string) => join(certificates, name);
    run([
      'openssl',
      'req',
      '-x509',
      '-newkey',
      'ec',
      '-pkeyopt',
      'ec_paramgen_curve:P-256',
      '-nodes',
      '-days',
      '30',
      '-subj',
      '/CN=net lab',
      '-keyout',
      at('ca.key'),
      '-out',
      at('ca.pem'),
    ]);
    for (const [relay, host] of Object.entries(RELAYS)) {
      writeFileSync(at(`${host}.ext`), `subjectAltName=DNS:${host}\n`);
      run([
        'openssl',
        'req',
        '-newkey',
        'ec',
        '-pkeyopt',
        'ec_paramgen_curve:P-256',
        '-nodes',
        '-subj',
        `/CN=${host}`,
        '-keyout',
        at(`${host}.key`),
        '-out',
        at(`${host}.csr`),
      ]);
      run([
        'openssl',
        'x509',
        '-req',
        '-in',
        at(`${host}.csr`),
        '-CA',
        at('ca.pem'),
        '-CAkey',
        at('ca.key'),
        '-CAcreateserial',
        '-days',
        '30',
        '-extfile',
        at(`${host}.ext`),
        '-out',
        at(`${host}.crt`),
      ]);
      this.relay(relay as keyof typeof RELAYS);
    }
    const map = {
      Regions: {
        900: {
          RegionID: 900,
          RegionCode: 'lab',
          RegionName: 'net lab',
          Nodes: [{ Name: '900a', RegionID: 900, HostName: RELAYS.relay2, IPv4: '20.0.5.2' }],
        },
      },
    };
    mkdirSync(join(this.folder, 'web'), { recursive: true });
    writeFileSync(join(this.folder, 'web/derpmap.json'), JSON.stringify(map));
    this.spawn(
      'core',
      ['python3', '-m', 'http.server', '--directory', join(this.folder, 'web'), '--bind', '20.0.0.53', '80'],
      { log: 'derpmap' }
    );
    this.spawn(
      'core',
      [
        join(this.built.tools, 'labnet'),
        'dns',
        '20.0.0.53:53',
        `${RELAYS.relay1}=20.0.4.2`,
        `${RELAYS.relay2}=20.0.5.2`,
      ],
      { log: 'dns' }
    );
    await this.until(
      () =>
        this.in('phone', [
          'curl',
          '-sf',
          '--cacert',
          at('ca.pem'),
          `https://${RELAYS.relay1}/generate_204`,
          `https://${RELAYS.relay2}/generate_204`,
          DERP_MAP,
        ]) !== undefined,
      'the relays'
    );
    for (const computer of ['100.64.0.1', '100.64.0.3'])
      await this.until(
        () => this.in('phone', ['ping', '-c', '1', '-W', '1', computer]) !== '',
        'the link that stands for Tailscale'
      );
  }

  relay(name: keyof typeof RELAYS): Bun.Subprocess {
    return this.spawn(
      name,
      [
        join(this.built.tools, 'derper'),
        '-a',
        ':443',
        '-http-port',
        '-1',
        '-certmode',
        'manual',
        '-certdir',
        join(this.folder, 'certificates'),
        '-hostname',
        RELAYS[name],
        '-c',
        join(this.folder, `${name}.json`),
      ],
      { log: name }
    );
  }

  async until(ready: () => boolean, what: string, seconds = 30): Promise<void> {
    const end = Date.now() + seconds * 1000;
    let last: unknown;
    while (Date.now() < end) {
      try {
        if (ready()) return;
      } catch (error) {
        last = error;
      }
      await Bun.sleep(50);
    }
    throw new Error(`net-lab: ${what} did not start within ${seconds} s. ${last ?? ''}`);
  }

  get trust(): Record<string, string> {
    return { SSL_CERT_FILE: join(this.folder, 'certificates/ca.pem'), TAILCAT_DERPMAP_URL: DERP_MAP };
  }

  stop(): void {
    for (const one of this.processes) one.kill('SIGKILL');
  }
}

export const RELAYS = { relay1: 'relay-eu.ghostex.dev', relay2: 'relay.public.test' };
const DERP_MAP = 'http://20.0.0.53/derpmap.json';
