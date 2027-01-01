/** One running lab: the network, the computer, a phone that has used both, and what a case can do with them. */
import { spawnSync } from 'node:child_process';
import { cpSync, readFileSync, rmSync } from 'node:fs';
import { basename, join } from 'node:path';

import type { Built } from './build';
import { LAB } from './build';
import { Computer, type Session } from './computer';
import { Network, run } from './network';
import { Phone, type AppBuild } from './phone';

export type Setup = {
  built: Built;
  app: AppBuild;
  programs: string;
  folder: string;
  turns: number;
  /**
   * What the chats say: `docs` is another piece of a manual in every answer, which packs as real chats do; `pages` the same,
   * ten times as long; otherwise one text over and over.
   */
  text: string;
  sessions: number;
  /** So many of them have a chat of their own. */
  chats: number;
  keep: boolean;
  capture?: boolean;
};
/** Which way the phone reached the computer last, so what its next start tries first. */
/** `easyConnectNew` is `easyConnect` on a phone that has not been connected long enough to register a second key. */
/** `addressOnly`: a computer the phone knows by its address (Tailscale's here), approved, but without Easy Connect. */
export type Route =
  | 'tailscale'
  | 'addressOnly'
  | 'easyConnect'
  | 'easyConnectNew'
  | 'easyConnectOnly'
  | 'threeComputers'
  | 'fourComputers';

const WIFI = { name: 'wlan0', address: '192.168.1.50', transport: 'wifi' };
const CELLULAR = { name: 'cell0', address: '10.64.0.50', transport: 'cellular' };
/** What the phone knows beside the first computer. */
const MORE: Partial<Record<Route, string[]>> = {
  threeComputers: ['Van', 'Shop'],
  fourComputers: ['Van', 'Shop', 'Mill'],
};
const MOBILE_ROUTE = ['default', 'via', '10.64.0.1', 'dev', 'cell0', 'metric', '600'];

/** The phone's own port of the stand-in for Tailscale (src/network.sh). */
const TAILSCALE_PORT = '41641';
/** An assumption: how long Tailscale on a phone takes to find its way over the new network. Case 5s takes twice that. */
export const TAILSCALE_FOLLOWS_MS = 1000;
/** So long after a chat's handshake with the computer, a phone that leaves the app over Easy Connect registers its second key. */
export const SECOND_KEY_DUE = 17_000;

export class Lab {
  readonly network: Network;
  readonly computer: Computer;
  /** Only there once a case needs it: what the phone takes for three more computers. */
  private second?: Computer;
  private readonly key: string;
  private readonly kept = new Map<Route, string>();
  /** What a phone keeps that was paired, and later used over Easy Connect until it had all its keys. */
  private used!: string;
  /** The token of the first phone this computer paired with. */
  private pairedToken?: string;
  private count = 0;

  private tailscaleIsSlow = false;
  private stillUnderWayMs = 0;
  /** The way of the phone that runs now. */
  private route: Route = 'tailscale';

  constructor(private readonly setup: Setup) {
    this.network = new Network(setup.built, join(setup.folder, 'network'));
    this.computer = new Computer(this.network, join(setup.folder, 'computer'), setup.programs);
    const file = join(setup.folder, 'phone_key');
    run(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-C', 'Lab phone', '-f', file]);
    this.key = readFileSync(file, 'utf8');
  }

  get chat(): Session {
    return this.computer.sessions[0]!;
  }

  async start(): Promise<void> {
    await this.network.services();
    await this.computer.start();
    cpSync(join(this.setup.folder, 'network/certificates/ca.pem'), join(this.setup.folder, 'computer/ca.pem'));
    this.computer.allowKey(readFileSync(join(this.setup.folder, 'phone_key.pub'), 'utf8'));
    this.computer.startChats(['Oven schedule', 'Order list', 'Last winter'], this.setup.turns, this.setup.text);
    this.computer.ghostex('sleep', this.computer.sessions[2]!.sessionId);
    if (this.setup.sessions > 0) await this.computer.addSleeping(this.setup.sessions, this.setup.chats);
    this.used = await this.usedOverEasyConnect(await this.pairedPhone('first-use'));
  }

  private warmUp(): object {
    return {
      config: {
        host: '100.64.0.1',
        port: 22,
        username: 'lab',
        privateKey: this.key,
        keepAliveEnabled: true,
        keepAliveIntervalSec: 15,
      },
      rounds: 5,
    };
  }

  /**
   * The phone adds the computer over Tailscale and is paired for Easy Connect; answers what it keeps. The app's own pairing
   * screens don't run here, so for the app it is a phone that was paired by an earlier version.
   */
  private async pairedPhone(name: string, addressOnly = false): Promise<string> {
    const first = new Phone(this.network, this.setup.built, this.setup.app, join(this.setup.folder, name));
    await first.prepare(this.warmUp());
    first.tell('network', { ...WIFI, up: true });
    first.tell('start');
    first.tell('addComputer', {
      machine: {
        name: 'Bakery',
        host: '100.64.0.1',
        username: 'lab',
        port: 22,
        savePassword: false,
        syncsSettings: false,
      },
      key: this.key,
    });
    const paired = await this.pair(first);
    const told = Date.now();
    first.tell('paired', { ...paired, addressOnly });
    await first.event('done', 30, told);
    await this.leave(first);
    await first.stop();
    return join(first.folder, 'data');
  }

  /** The app is left, and has a second for what it still saves: from when it noticed, as a busy phone may take a while for that. */
  private async leave(phone: Phone): Promise<void> {
    // Past the answer to the command before this one.
    await Bun.sleep(20);
    const told = Date.now();
    phone.tell('background');
    await phone.event('done', 30, told);
    await Bun.sleep(1000);
  }

  /** A chat over Easy Connect, then the app is left: from then on a phone has its second key, in versions that register one. */
  private async usedOverEasyConnect(data: string): Promise<string> {
    const phone = await this.phone('easyConnect', data);
    phone.tell('start');
    await phone.event('list.fresh', 60);
    phone.tell('open', { chat: this.chat });
    await phone.event('chat.painted', 30);
    await Bun.sleep(SECOND_KEY_DUE);
    await this.leave(phone);
    for (let waited = 0; waited < 8000 && !phone.hasSecondKey(); waited += 100) await Bun.sleep(100);
    await phone.stop();
    return join(phone.folder, 'data');
  }

  /** The computer accepts the keys this phone shows: its id, its token and the computer's Easy Connect addresses. */
  private async pair(phone: Phone): Promise<object> {
    const { sshPublicKey, tailcatClientKey, deviceKey } = await phone.event('keys', 30);
    await this.computer.stopServer();
    const paired = JSON.parse(
      this.computer.do(
        ['python3', '-c', readFileSync(join(import.meta.dir, '../computer/pair.py'), 'utf8')],
        JSON.stringify({ sshPublicKey, tailcatClientKey, deviceKey })
      )
    );
    await this.computer.startServer();
    this.pairedToken ??= paired.token;
    const addresses = await this.easyConnectUp();
    return { ...paired, addresses };
  }

  /** The app open on Wi-Fi, without a computer. */
  async unpaired(): Promise<Phone> {
    this.restore();
    const phone = new Phone(
      this.network,
      this.setup.built,
      this.setup.app,
      join(this.setup.folder, `phone-${++this.count}`)
    );
    this.tailscale(true);
    await this.tailscaleOnWifi();
    await phone.prepare(this.warmUp());
    this.tailscale(false);
    phone.tell('network', { ...WIFI, up: true });
    phone.tell('start');
    await phone.event('app.loaded', 30);
    return phone;
  }

  /** Pairs it with the computer through Easy Connect alone; answers when the phone had what the pairing gives it. */
  async pairNow(phone: Phone): Promise<number> {
    phone.tell('pairingKeys');
    const paired = await this.pair(phone);
    const from = Date.now();
    phone.tell('pairedOnly', paired);
    return from;
  }

  /**
   * The phone scans the computer's code and the app pairs itself, all of it real; the phone that was paired before gives the
   * Approve. Answers when that was given.
   */
  async scanAndApprove(phone: Phone): Promise<number> {
    // A computer lets only a few phones ask in a quarter of an hour, and here each run is the first one to ask.
    await this.computer.stopServer();
    await this.computer.startServer();
    await this.easyConnectUp();
    const { easyConnect } = this.computer.api('remotePairingCode', { openTunnel: true }, this.pairedToken);
    if (easyConnect?.payload === undefined) throw new Error('net-lab: the computer shows no pairing code');
    phone.tell('scan', { payload: easyConnect.payload });
    const { pin } = await phone.event('pairing.pending', 60);
    const waiting = this.computer.api('pairedDevices', {}, this.pairedToken).pending ?? [];
    const asked = waiting.find((one: { pin?: string }) => one.pin === pin);
    if (asked === undefined) throw new Error(`net-lab: nobody with the PIN ${pin} waits: ${JSON.stringify(waiting)}`);
    const from = Date.now();
    const answer = this.computer.api('approveApprovalRequest', { id: asked.approvalId }, this.pairedToken);
    if (answer.request?.status !== 'approved')
      throw new Error(`net-lab: the computer did not take the Approve: ${JSON.stringify(answer)}`);
    return from;
  }

  /** The computer's Easy Connect addresses, once it has them all. */
  private async easyConnectUp(): Promise<unknown[]> {
    let addresses: unknown[] = [];
    await this.network.until(
      () => {
        addresses = this.computer.api('easyConnectAddresses', {}).addresses ?? [];
        return addresses.length >= 2;
      },
      'Easy Connect',
      60
    );
    return addresses;
  }

  /** A phone that knows the computer through Easy Connect alone, paired and used once. */
  private async pairedOnly(): Promise<Phone> {
    const phone = await this.unpaired();
    await this.pairNow(phone);
    await phone.event('list.fresh', 60);
    phone.tell('ownKey');
    await phone.event('ownKey', 60);
    // The new key ended the tunnel; the next one is up when the list was read again.
    await Bun.sleep(5000);
    return phone;
  }

  /** What the phone kept after it last used this route with everything well; made the first time a case asks. */
  private async keptFor(route: Route): Promise<string> {
    const known = this.kept.get(route);
    if (known !== undefined) return known;
    if (MORE[route] !== undefined && this.second === undefined) {
      this.second = new Computer(this.network, join(this.setup.folder, 'computer2'), this.setup.programs, 'pc2');
      await this.second.start();
      this.second.allowKey(readFileSync(join(this.setup.folder, 'phone_key.pub'), 'utf8'));
      this.second.startChats(['Van'], 5);
    }
    const only = route === 'easyConnectOnly';
    let first = this.used;
    if (route === 'easyConnectNew') {
      // A pairing of its own: the key that its runs register must not take the place of the other phone's.
      this.restore();
      this.tailscale(true);
      await this.tailscaleOnWifi();
      first = await this.pairedPhone('first-use-new');
    }
    if (route === 'addressOnly') {
      this.restore();
      this.tailscale(true);
      await this.tailscaleOnWifi();
      first = await this.pairedPhone('first-use-address', true);
    }
    const phone = only ? await this.pairedOnly() : await this.phone(route, first);
    if (!only) phone.tell('start');
    await this.useOnce(phone, MORE[route] ?? [], route !== 'easyConnectNew');
    const kept = join(this.setup.folder, `kept-${route}`);
    await phone.stop();
    cpSync(join(phone.folder, 'data'), kept, { recursive: true, filter: (path) => !path.endsWith('.sock') });
    this.kept.set(route, kept);
    return kept;
  }

  /** A copy of what the phone kept from this route, after `change`. */
  async keptButChanged(route: Route, change: (data: string) => void): Promise<string> {
    const copy = join(this.setup.folder, `kept-${route}-changed-${this.count}`);
    cpSync(await this.keptFor(route), copy, { recursive: true });
    change(copy);
    return copy;
  }

  /** Until the list and the chat are fresh and saved on the phone. One that never leaves the app has no second key yet. */
  private async useOnce(phone: Phone, more: string[], leaves = true): Promise<void> {
    await phone.event('list.fresh', 60);
    for (const [index, name] of more.entries()) {
      phone.tell('addComputer', {
        machine: {
          name,
          host: `100.64.0.${3 + index}`,
          username: 'lab',
          port: 22,
          savePassword: false,
          syncsSettings: false,
        },
        key: this.key,
      });
      await phone.event(`list.live:${index + 1}`, 60);
    }
    // Saved rows show at once; a message can go only when the chat itself is there.
    phone.tell('open', { chat: this.chat, marker: this.change().answer });
    await phone.event('chat.live', 30);
    const text = this.marker('first');
    phone.tell('send', { text });
    await phone.event(`inChat:${text}`, 30);
    // The phone saves the list and the chat's rows a little after they changed, and in the background at the latest.
    if (leaves) phone.tell('background');
    await Bun.sleep(3000);
  }

  tailscale(on: boolean): void {
    run(['ip', '-n', 'phone', 'link', 'set', 'tun0', on ? 'up' : 'down']);
  }

  /** The stand-in for Tailscale takes the phone's present network, and the computer hears from there. */
  tailscaleMoves(): void {
    this.network.in('phone', [join(this.setup.built.tools, 'labnet'), 'moved', 'tun0']);
    spawnSync('ip', ['netns', 'exec', 'phone', 'ping', '-c', '1', '-W', '1', '100.64.0.1']);
  }

  /** This round trip to the computer and, with `mbit`, no more than this speed, over the Wi-Fi at home and over mobile data. */
  slowLine(roundTrip: number, mbit?: number): void {
    // What is left for the slow cable after the Wi-Fi's 2 ms and the office's 7.5 ms each way.
    this.network.cable('home', { delay: roundTrip / 2 - 9.5, mbit: mbit ?? 100 });
    this.network.cable('cellular', { delay: roundTrip / 2 - 7.5, mbit: mbit ?? 20 });
    // A slow cable also has up to 20 packets of 12,000 bits waiting.
    this.stillUnderWayMs = roundTrip + (mbit === undefined ? 0 : (20 * 12) / mbit);
  }

  /** Back on Wi-Fi for the next phone; a path that stayed on mobile data would make every slow Wi-Fi look fast. */
  private async tailscaleOnWifi(): Promise<void> {
    // A packet that is still on its way over a slow mobile line would turn the phone back to it.
    await Bun.sleep(this.stillUnderWayMs);
    this.stillUnderWayMs = 0;
    await this.network.until(
      () => {
        this.tailscaleMoves();
        const before = this.network.sentOver('cell0');
        this.network.in('phone', ['ping', '-c', '1', '-W', '1', '100.64.0.1']);
        return this.network.sentOver('cell0') === before;
      },
      'Tailscale over Wi-Fi',
      15
    );
  }

  /** A phone just before the app's first line, as it was left after its last use over `route`. */
  async phone(route: Route, data?: string): Promise<Phone> {
    data ??= await this.keptFor(route);
    this.restore();
    this.route = route;
    const phone = new Phone(
      this.network,
      this.setup.built,
      this.setup.app,
      join(this.setup.folder, `phone-${++this.count}`)
    );
    this.tailscale(true);
    await this.tailscaleOnWifi();
    await phone.prepare(this.warmUp(), data);
    this.tailscale(!route.startsWith('easyConnect'));
    phone.tell('network', { ...WIFI, up: true });
    return phone;
  }

  /** With `--capture`: the time and length of every packet of this run, beside the phone's logs; Wi-Fi, mobile data, Tailscale and the computer's own ports. */
  async capture(phone: Phone): Promise<Bun.Subprocess[]> {
    if (this.setup.capture !== true) return [];
    const devices = [
      ['phone', 'wlan0'],
      ['phone', 'cell0'],
      ['phone', 'tun0'],
      ['pc', 'tailscale0'],
      ['pc', 'lo', '22', '58744'],
    ] as const;
    const started = devices.map(([space, ...what]) =>
      this.network.spawn(space, ['python3', '-I', join(LAB, 'computer/capture.py'), ...what], {
        log: `../${basename(phone.folder)}/packets-${space}-${what[0]}`,
      })
    );
    await Bun.sleep(700);
    return started;
  }

  /** The app is swiped away and opened again: what the phone kept, on its usual network. */
  async reopened(phone: Phone, route: Route): Promise<Phone> {
    await phone.stop();
    phone.next = await this.phone(route, join(phone.folder, 'data'));
    return phone.next;
  }

  /** The phone's open connections to the relays carry nothing more and nobody says so; new ones work. */
  relayLinksDie(): void {
    const open = this.network
      .in('phone', ['ss', '-Htn', 'state', 'established'])
      .split('\n')
      .map((line) => line.trim().split(/\s+/));
    const ports = open
      .filter(([, , , peer]) => /^20\.0\.[45]\.2:/.test(peer ?? ''))
      .map(([, , own]) => own!.split(':').at(-1)!);
    if (ports.length === 0) throw new Error('the phone has no open connection to a relay');
    for (const port of ports) {
      for (const end of ['sport', 'dport'])
        this.network.in('home', ['nft', 'add', 'rule', 'inet', 'lab', 'forward', 'tcp', end, port, 'drop']);
    }
  }

  /** What the phone sends still arrives, but nothing comes back any more. */
  answersLost(lost: boolean): void {
    this.network.in('home', [
      'nft',
      ...(lost
        ? ['add', 'rule', 'inet', 'lab', 'forward', 'oifname', 'lan', 'drop']
        : ['flush', 'chain', 'inet', 'lab', 'forward']),
    ]);
  }

  /** Tailscale works but is slow, as over a busy relay of its own; Easy Connect has the whole network. */
  slowTailscale(mbit: number): void {
    this.network.tailscaleSpeed(mbit);
    this.tailscaleIsSlow = true;
  }

  /** Tailscale stands still and loses nothing, or goes on with all it held; Easy Connect works. */
  tailscaleHolds(on: boolean): void {
    this.network.tailscaleHolds(on);
    // For `restore`, which takes the queue away.
    this.tailscaleIsSlow = true;
  }

  /**
   * A phone with a kernel before Linux 6.5, as most have: a connection request that was lost goes out again after 1, 3 and
   * 7 s. This computer's kernel, which is the lab phone's too, repeats it every second at first.
   */
  olderPhoneKernel(older: boolean): void {
    this.network.in('phone', ['sh', '-c', `echo ${older ? 0 : 4} > /proc/sys/net/ipv4/tcp_syn_linear_timeouts`]);
  }

  /** The network as it usually is, after a case that changed it. */
  private restore(): void {
    this.olderPhoneKernel(false);
    this.unreachable(false);
    if (this.tailscaleIsSlow) this.network.tailscaleSpeed();
    this.tailscaleIsSlow = false;
    for (const cable of ['wifi', 'cellular', 'home', 'office', 'relay1', 'relay2'] as const) this.network.usual(cable);
    for (const chain of ['in', 'out']) this.network.in('phone', ['nft', 'flush', 'chain', 'inet', 'lab', chain]);
    for (const space of ['home', 'carrier', 'office'])
      this.network.in(space, ['nft', 'flush', 'chain', 'inet', 'lab', 'forward']);
    this.network.in('pc2', ['nft', 'flush', 'chain', 'inet', 'lab', 'in']);
    run(['ip', '-n', 'phone', 'route', 'replace', 'default', 'via', '192.168.1.1', 'dev', 'wlan0', 'metric', '100']);
    run(['ip', '-n', 'phone', 'route', 'replace', ...MOBILE_ROUTE]);
  }

  /** How many connections of the app run through its forwards right now. */
  async throughForward(phone: Phone): Promise<number> {
    const asked = Date.now();
    phone.tell('forwards');
    const { ports } = await phone.event('forwards', 10, asked);
    const ends = this.network
      .in('phone', ['ss', '-Htn', 'state', 'established'])
      .split('\n')
      .map((line) => line.trim().split(/\s+/)[3] ?? '');
    return ends.filter((to) => (ports as number[]).some((port) => to.endsWith(`:${port}`))).length;
  }

  /** Every connection the phone has now goes silent: no answer and no error, as after a router forgot it. `needed`: having none is a fault of the lab. */
  killConnections(needed = true): string[] {
    const ports = this.outsidePorts();
    if (ports.length === 0 && !needed) return ports;
    if (ports.length === 0) throw new Error('net-lab: the phone has no connection to silence.');
    this.silence('tcp', ports);
    return ports;
  }

  /** What the app is connected through goes silent, Tailscale or its tunnel over Easy Connect; whatever it opens anew works. */
  connectionDies(): void {
    if (this.route === 'easyConnectOnly') this.tunnelDies();
    else this.killConnections();
  }

  /** Nothing comes or goes any more at these ports of the phone. */
  private silence(protocol: 'tcp' | 'udp', ports: string[]): void {
    // Never on the phone itself: the app reaches the server through ports of its own.
    for (const [chain, device, end] of [
      ['out', 'oifname', 'sport'],
      ['in', 'iifname', 'dport'],
    ] as const)
      this.network.in('phone', [
        ...['nft', 'add', 'rule', 'inet', 'lab', chain, device, '!=', 'lo', protocol, end],
        `{ ${ports.join(', ')} }`,
        'drop',
      ]);
  }

  /** The app's tunnel over Easy Connect goes silent, its relay and any direct path; a new tunnel works, and so does Tailscale. */
  tunnelDies(): void {
    const local = (...what: string[]) =>
      this.network
        .in('phone', ['ss', ...what])
        .split('\n')
        .map((line) => line.trim().split(/\s+/).slice(-2))
        .filter(([own]) => own !== undefined && own.includes(':'));
    const portOf = (address: string) => address.slice(address.lastIndexOf(':') + 1);
    const relay = local('-Htn', 'state', 'established')
      .filter(([, peer]) => /^(\[::ffff:)?20\.0\.[45]\.2\]?:/.test(peer!))
      .map(([own]) => portOf(own!));
    if (relay.length === 0) throw new Error('net-lab: the phone has no tunnel over Easy Connect to silence.');
    this.silence('tcp', [...new Set(relay)]);
    const direct = local('-Huan')
      .map(([own]) => portOf(own!))
      .filter((port) => port !== TAILSCALE_PORT);
    if (direct.length > 0) this.silence('udp', [...new Set(direct)]);
  }

  /** The phone's own ports of its connections to the outside. */
  private outsidePorts(): string[] {
    const outside = this.network
      .in('phone', ['ss', '-Htn', 'state', 'established'])
      .split('\n')
      .map((line) => line.trim().split(/\s+/)[2] ?? '')
      .filter((local) => local !== '' && !/127\.0\.0\.1|\[::1\]/.test(local));
    return [...new Set(outside.map((local) => local.slice(local.lastIndexOf(':') + 1)))];
  }

  /** The phone's connections at these ports end so that the app sees it at once, as after a reset. */
  breakOff(ports: string[]): void {
    for (const port of ports)
      this.network.in('phone', ['ss', '-K', '-Htn', 'state', 'established', 'sport', '=', `:${port}`]);
  }

  /** Tailscale runs on the phone, and nothing it sends reaches the computer. */
  tailscaleSilent(): void {
    this.network.in('office', ['nft', 'add', 'rule', 'inet', 'lab', 'forward', 'udp', 'dport', '41641', 'drop']);
  }

  /** Two of the four computers are off: nothing comes back from them. */
  silenceTwo(): void {
    this.network.in('pc2', [
      'nft',
      'add',
      'rule',
      'inet',
      'lab',
      'in',
      'ip',
      'daddr',
      '{ 100.64.0.3, 100.64.0.4 }',
      'drop',
    ]);
  }

  /** Names still work, their answers too; everything else over UDP is dropped, as in some offices and hotels. */
  blockUdp(): void {
    this.network.in('home', [
      'nft',
      'add',
      'rule',
      'inet',
      'lab',
      'forward',
      'udp',
      'dport',
      '!=',
      '53',
      'udp',
      'sport',
      '!=',
      '53',
      'drop',
    ]);
  }

  /**
   * Larger packets vanish without the message that would tell the sender. Most such routers also do `fitTcp`, so only
   * large UDP packets are lost; without that hardly any website loads there either.
   */
  dropAbove(bytes: number): void {
    this.network.in('home', [
      'nft',
      'add',
      'rule',
      'inet',
      'lab',
      'forward',
      'meta',
      'length',
      '>',
      String(bytes),
      'counter',
      'drop',
    ]);
  }

  /** TCP connections that start from now on use segments that fit into packets of this size. */
  fitTcp(bytes: number): void {
    this.network.in('home', [
      'nft',
      'add',
      'rule',
      'inet',
      'lab',
      'forward',
      'tcp',
      'flags',
      'syn',
      'tcp',
      'option',
      'maxseg',
      'size',
      'set',
      String(bytes - 40),
    ]);
  }

  /** How many packets were too large so far in this run; undefined where there is no such limit. */
  tooLarge(): number | undefined {
    const counted = /counter packets (\d+)/.exec(
      this.network.in('home', ['nft', 'list', 'chain', 'inet', 'lab', 'forward'])
    );
    return counted === null ? undefined : Number(counted[1]);
  }

  /** The phone's only network goes or comes back, and Android tells the app; answers when. */
  wifi(phone: Phone, up: boolean): number {
    if (up) this.network.usual('wifi');
    else this.network.cable('wifi', { delay: 2, loss: 100 });
    phone.tell('network', { ...WIFI, up });
    return Date.now();
  }

  /**
   * The phone has no network at all, or its Wi-Fi again: what the app dials meanwhile fails at once ("Network is
   * unreachable"), the relay and the direct way of Easy Connect too. Tailscale's own device stays on a phone, so with
   * `tailscaleStays` a dial through it goes into silence instead. Unlike `wifi`, which only loses every packet.
   */
  noNetwork(phone: Phone, gone: boolean, tailscaleStays: boolean): number {
    this.unreachable(gone, tailscaleStays);
    phone.tell('network', { ...WIFI, up: !gone });
    return Date.now();
  }

  private unreachable(gone: boolean, tailscaleStays = false): void {
    for (const order of ['10', '11']) spawnSync('ip', ['-n', 'phone', 'rule', 'delete', 'pref', order]);
    if (!gone) return;
    if (tailscaleStays)
      run(['ip', '-n', 'phone', 'rule', 'add', 'pref', '10', 'to', '100.64.0.0/10', 'lookup', 'main']);
    run(['ip', '-n', 'phone', 'rule', 'add', 'pref', '11', 'unreachable']);
  }

  /** Back from mobile data to the usual Wi-Fi, which Android then prefers. */
  toWifi(phone: Phone): number {
    this.network.usual('wifi');
    run(['ip', '-n', 'phone', 'route', 'replace', 'default', 'via', '192.168.1.1', 'dev', 'wlan0', 'metric', '100']);
    this.tailscaleMoves();
    phone.tell('network', { ...WIFI, up: true });
    return Date.now();
  }

  /** Wi-Fi goes out of reach and mobile data takes over; Tailscale, where it is on, follows a second later (README), or with null only when the case says so. */
  toCellular(phone: Phone, tailscaleFollowsMs: number | null = TAILSCALE_FOLLOWS_MS, mobileLaterMs = 0): void {
    if (tailscaleFollowsMs !== null) setTimeout(() => this.tailscaleMoves(), tailscaleFollowsMs + mobileLaterMs);
    this.network.cable('wifi', { delay: 2, loss: 100 });
    run(['ip', '-n', 'phone', 'route', 'delete', 'default', 'dev', 'wlan0', 'metric', '100']);
    // Android keeps mobile data up beside Wi-Fi unless a setting turns that off; then there is no network in between.
    if (mobileLaterMs > 0) run(['ip', '-n', 'phone', 'route', 'delete', ...MOBILE_ROUTE]);
    else phone.tell('network', { ...CELLULAR, up: true });
    phone.tell('network', { ...WIFI, up: false });
    if (mobileLaterMs === 0) return;
    setTimeout(() => {
      run(['ip', '-n', 'phone', 'route', 'replace', ...MOBILE_ROUTE]);
      phone.tell('network', { ...CELLULAR, up: true });
    }, mobileLaterMs);
  }

  marker(word: string): string {
    return `${word}-${Bun.randomUUIDv7().slice(-12)}`;
  }

  /** Something new on the computer that only a fresh list, and only a live chat, can show. */
  change(): { title: string; answer: string } {
    const title = this.marker('Oven');
    const answer = this.marker('answer');
    this.computer.ghostex('rename-session', this.chat.sessionId, title);
    this.computer.appendAnswer(this.chat, `Something new while nobody looked: ${answer}`);
    return { title, answer };
  }

  stop(): void {
    this.computer.stop();
    this.second?.stop();
    this.network.stop();
  }

  /** A phone whose run went well; with --keep its logs stay all the same. */
  forget(phone: Phone): void {
    if (this.setup.keep) return;
    rmSync(phone.folder, { recursive: true, force: true });
  }
}
