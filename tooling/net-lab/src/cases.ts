/** The cases: what happens to the phone, and which moments count. Times are in milliseconds from the case's own start. */
import { createHash, randomBytes } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';

import type { Session } from './computer';
import { SECOND_KEY_DUE, TAILSCALE_FOLLOWS_MS, type Lab, type Route } from './lab';
import type { Phone } from './phone';

export type Measures = Record<string, number | null>;
export type Outcome = {
  times: Measures;
  phone: string;
  roundTrips?: number;
  tooLarge?: number;
  replaced?: number;
  faults?: string[];
  notices?: string[];
  secondKey?: boolean;
  sentBytes: number;
  receivedBytes: number;
  packets: number;
  messages: {
    sent: number;
    arrived: number;
    inOrder: boolean;
    twice: number;
    returned?: number;
    both?: number;
    notSent?: number;
    notSentArrived?: number;
  };
};
type Case = {
  title: string;
  route: Route;
  /** Changes what the phone kept, before the app starts. */
  kept?(data: string): void;
  /** The phone knows no computer yet; `run` pairs it. */
  unpaired?: true;
  run(lab: Lab, phone: Phone, sent: string[]): Promise<Measures>;
};

/** After this long a person has given up; a run says so with null. */
const LIMIT = 60;

/** `event` in milliseconds after `from`; null when it never came. */
async function after(phone: Phone, event: string, from: number, seconds = LIMIT): Promise<number | null> {
  const report = await phone.maybe(event, seconds, from);
  return report === null ? null : report.at - from;
}

/** The app put this text back into the chat box. */
const wasReturned = (phone: Phone, text: string): boolean =>
  phone.reports.some((one) => one.event === 'returned' && String(one.text).includes(text));

/** The id Retry goes by while this message says "Not sent" in the chat (gx-chat-core, composer/delivery.rs). */
function notSent(phone: Phone, text: string): string | undefined {
  const last = phone.reports.findLast((one) => one.event === 'row' && one.text === text);
  return (last?.rows as string[] | undefined)?.find((row) => row.startsWith('failed unsent:'))?.slice('failed '.length);
}

/** Writes a message: until it stands in the conversation the computer has, as the phone shows it. */
async function send(lab: Lab, phone: Phone, sent: string[], seconds = LIMIT): Promise<number | null> {
  const text = lab.marker('message');
  sent.push(text);
  const from = Date.now();
  phone.tell('send', { text });
  const { at } = await phone.event('send', 10, from);
  let until = Date.now() + seconds * 1000;
  let returned = false;
  while (Date.now() < until) {
    const report = await phone.maybe(`inChat:${text}`, 1, at);
    if (report !== null) return report.at - at;
    if (returned || !(wasReturned(phone, text) || notSent(phone, text))) continue;
    // Back in the chat box, or "Not sent", it waits for the person; ten more seconds show whether it went out all the same.
    returned = true;
    until = Math.min(until, Date.now() + 10_000);
  }
  return null;
}

/** The app starts from nothing: the list, then a tap on the chat as soon as the list is there, then a message. */
async function coldStart(lab: Lab, phone: Phone, sent: string[], { title, answer } = lab.change()): Promise<Measures> {
  phone.tell('watch', { title });
  phone.tell('start');
  const { at: from } = await phone.event('app.start', 30);
  const listSaved = await after(phone, 'list.painted', from);
  phone.tell('open', { chat: lab.chat, marker: answer });
  const { at: tap } = await phone.event('chat.open', 10, from);
  const [listFresh, chatSaved, chatFresh] = await Promise.all([
    after(phone, 'list.fresh', from),
    after(phone, 'chat.painted', tap),
    after(phone, 'chat.live', from),
  ]);
  const sendAccepted = await send(lab, phone, sent);
  return { ...noticed(phone, from), listSaved, listFresh, chatSaved, chatFresh, sendAccepted };
}

/** Connected, with the chat open and up to date: where the later cases begin. */
async function chatOpen(lab: Lab, phone: Phone): Promise<void> {
  const { title, answer } = lab.change();
  phone.tell('watch', { title });
  phone.tell('start');
  await phone.event('list.fresh', LIMIT);
  phone.tell('open', { chat: lab.chat, marker: answer });
  await phone.event('chat.live', LIMIT);
  // The first burst after a connect is over.
  await Bun.sleep(1500);
}

/** The Easy Connect tunnel has left the relay for a direct path, some seconds after its start, and the chat's data takes it. */
async function goneDirect(phone: Phone): Promise<void> {
  for (let tries = 0; !phone.tunnelIsDirect(); tries++) {
    if (tries === 60)
      throw new Error(`Easy Connect found no direct path within 30 s; see ${phone.folder}/phone.bridge`);
    await Bun.sleep(500);
  }
  await Bun.sleep(1500);
}

/** The phone is put away for `ms` while something new comes on the computer: the new answer. */
async function sleep(
  lab: Lab,
  phone: Phone,
  ms: number,
  dead: boolean,
  meanwhile = async (): Promise<void> => undefined
): Promise<string> {
  phone.tell('background');
  await Bun.sleep(1000);
  phone.freeze();
  if (dead) lab.connectionDies();
  const { title, answer } = lab.change();
  // The phone sleeps for a few real seconds; only its own clocks are told the rest.
  const real = Math.min(ms, 10_000) - 1000;
  const began = Date.now();
  await meanwhile();
  if (Date.now() - began > real) throw new Error(`net-lab: what happened meanwhile took longer than ${real} ms`);
  await Bun.sleep(began + real - Date.now());
  phone.thaw();
  phone.tell('slept', { ms: ms - real - 1000 });
  phone.tell('watch', { title, answer });
  return answer;
}

const away = (ms: number, dead: boolean, route: Route): Case => ({
  title: `Back in front after ${ms < 60_000 ? `${ms / 1000} s` : ms < 3_600_000 ? `${ms / 60_000} min` : '1 h'}, old connection ${dead ? 'silently dead' : 'still alive'}`,
  route,
  async run(lab, phone, sent) {
    await chatOpen(lab, phone);
    await sleep(lab, phone, ms, dead);
    const told = Date.now();
    phone.tell('active');
    const { at: from } = await phone.event('app.resume', 10, told);
    const [listFresh, chatFresh] = await Promise.all([
      after(phone, 'list.fresh', from),
      after(phone, 'chat.live', from),
    ]);
    return { ...noticed(phone, from), listFresh, chatFresh, sendAccepted: await send(lab, phone, sent) };
  },
});

/** A computer that is there and must not be used: the person learns why, and from then on the app leaves it alone. */
const turnedAway = (
  title: string,
  route: Route,
  reason: string,
  change: (lab: Lab) => Promise<() => Promise<void>>
): Case => ({
  title,
  route,
  async run(lab, phone) {
    const undo = await change(lab);
    try {
      phone.tell('start');
      const { at: from } = await phone.event('app.start', 30);
      const listSaved = await after(phone, 'list.painted', from);
      const whyShown = await after(phone, `problem:${reason}`, from, 30);
      const known = Date.now();
      await Bun.sleep(20_000);
      const [dials, connected] = ['dial', 'connected'].map(
        (name) => phone.reports.filter(({ event, at }) => event === name && at > known).length
      );
      if (dials! > 0)
        phone.faults.push(
          `called the computer ${dials} more times within 20 s ${whyShown === null ? 'without ever saying why it fails' : 'after it had said why'}`
        );
      if (connected! > 0) phone.faults.push('connected all the same');
      const said = [
        ...new Set(
          phone.reports.filter(({ event }) => event.startsWith('problem:')).map(({ event }) => event.slice(8))
        ),
      ];
      if (said.join() !== reason) phone.faults.push(`gave as reason: ${said.join(', ') || 'nothing'}`);
      return { listSaved, whyShown };
    } finally {
      await undo();
    }
  },
});

/** Connected with one chat open; then a tap on the other, which this phone never showed before. */
const otherChat = (
  title: string,
  spoil: (lab: Lab, phone: Phone) => unknown,
  route: Route = 'tailscale',
  first: (lab: Lab) => void = () => undefined
): Case => ({
  title,
  route,
  async run(lab, phone, sent) {
    first(lab);
    await chatOpen(lab, phone);
    await spoil(lab, phone);
    const other = lab.computer.sessions[1]!;
    const answer = lab.marker('answer');
    lab.computer.appendAnswer(other, `Something new: ${answer}`);
    phone.tell('watch');
    const told = Date.now();
    phone.tell('open', { chat: other, marker: answer });
    const { at: tap } = await phone.event('chat.open', 10, told);
    const [chatSaved, chatFresh] = await Promise.all([
      after(phone, 'chat.painted', tap),
      after(phone, 'chat.live', tap),
    ]);
    const sendAccepted = await send(lab, phone, sent);
    return { ...noticed(phone, tap), chatSaved, chatFresh, sendAccepted };
  },
});

/** When the app heard that its connection had ended; nothing when it never did, because it went on over the same one. */
function noticed(phone: Phone, from: number): Measures {
  phone.brokenAt = from;
  const report = phone.reports.find(({ event, at }) => event === 'drop.noticed' && at >= from);
  return report === undefined ? {} : { dropNoticed: report.at - from };
}

/** A cold start with something wrong on the way from the first moment. */
const startWith = (title: string, route: Route, spoil: (lab: Lab, phone: Phone) => unknown): Case => ({
  title,
  route,
  async run(lab, phone, sent) {
    // Before the trouble: a locked database or a stuck server takes no changes.
    const change = lab.change();
    await spoil(lab, phone);
    return coldStart(lab, phone, sent, change);
  },
});

/** A chat is open, something breaks and comes back; `spoil` answers with the moment it was all right again. */
const breakWith = (
  title: string,
  route: Route,
  spoil: (lab: Lab, phone: Phone, sent: string[]) => Promise<number>,
  openForMs = 0
): Case => ({
  title,
  route,
  async run(lab, phone, sent) {
    await chatOpen(lab, phone);
    await Bun.sleep(openForMs);
    phone.tell('watch');
    const broken = Date.now();
    const from = await spoil(lab, phone, sent);
    const drop = noticed(phone, broken);
    phone.tell('watch', lab.change());
    const [listFresh, chatFresh] = await Promise.all([
      after(phone, 'list.fresh', from),
      after(phone, 'chat.live', from),
    ]);
    return { ...drop, listFresh, chatFresh, sendAccepted: await send(lab, phone, sent) };
  },
});

/**
 * No network at all for a while, then the same Wi-Fi is back. `newAddress`: the phone comes back with another address, so
 * what was connected stays dead. How long the wait then is depends on where in the app's checks of the old connection the
 * return falls, so each run of a case takes the next of `lengths`: one length alone would show the same moment every time.
 */
const airplane = (lengths: number[], route: Route, newAddress: boolean): Case => {
  const seconds = lengths.map((ms) => ms / 1000);
  const long =
    lengths.length === 1 ? `${seconds[0]} s` : `${seconds[0]} to ${seconds.at(-1)} s (another length each run)`;
  const connection = newAddress
    ? 'the phone comes back with another address, so the old connection stays dead'
    : 'the old connection carries again';
  const taken = new WeakMap<Lab, number>();
  return breakWith(
    `Airplane mode for ${long} with a chat open, ${connection}${route === 'addressOnly' ? '; without Easy Connect' : ''}`,
    route,
    async (lab, phone) => {
      const run = taken.get(lab) ?? 0;
      taken.set(lab, run + 1);
      if (newAddress) lab.killConnections();
      lab.noNetwork(phone, true, route === 'tailscale');
      await Bun.sleep(lengths[run % lengths.length]!);
      return lab.noNetwork(phone, false, false);
    }
  );
};
// Not whole seconds: the app's own checks come in whole and half ones, and would always be met at the same point.
const SHORT = [3000, 4100, 5200, 6300, 7400];
const LONG = [8000, 9100, 10_200, 11_300, 12_400];

async function restart(lab: Lab): Promise<number> {
  await lab.computer.stopServer();
  await lab.computer.startServer();
  return Date.now();
}

/**
 * A phone paired through Easy Connect alone whose computer has no key of its own there (a Ghostex before 11.2.2), and whose
 * keep-alive was changed in Settings after the last connection, so the app's first dial is not the one it wants.
 */
function sharedKeyAndOtherKeepAlive(data: string): void {
  const change = (file: string, edit: (saved: any) => void) => {
    const saved = JSON.parse(readFileSync(join(data, file), 'utf8'));
    edit(saved);
    writeFileSync(join(data, file), JSON.stringify(saved));
  };
  change('async-storage.json', (saved) => delete saved['easyConnect.linkKeys.v1']);
  change('files/early-connect.v1.json', ({ computers }) => {
    if (computers.length === 0) throw new Error('the phone kept no first dial');
    for (const one of computers) {
      one.ownKey = false;
      one.config.keepAliveIntervalSec += 15;
    }
  });
}

/** The same on a network that is bad in some way from the first moment. */
const on = (spoil: (lab: Lab) => void, one: Case): Case => ({
  ...one,
  run(lab, phone, sent) {
    spoil(lab);
    return one.run(lab, phone, sent);
  },
});

/**
 * The same, and the app stays open for 25 s more, while a title in the list and a line in the chat change about every second.
 * How long the slowest change took is the longest gap, a switch from one way to the other included.
 */
const andStays = (one: Case): Case => ({
  ...one,
  title: `${one.title}; then 25 s in use, the longest gap in the list and the chat`,
  async run(lab, phone, sent) {
    const times = await one.run(lab, phone, sent);
    const listGaps: (number | null)[] = [];
    const chatGaps: (number | null)[] = [];
    const until = Date.now() + 25_000;
    while (Date.now() < until) {
      const change = lab.change();
      const from = Date.now();
      phone.tell('watch', change);
      const [list, chat] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
      phone.note('lab.change', { since: from, list, chat });
      listGaps.push(list);
      chatGaps.push(chat);
      await Bun.sleep(Math.max(0, from + 1000 - Date.now()));
    }
    const longest = (gaps: (number | null)[]) => (gaps.includes(null) ? null : Math.max(...(gaps as number[])));
    return { ...times, listGap: longest(listGaps), chatGap: longest(chatGaps) };
  },
});

/** A message about every two seconds for that long; the slowest one counts. */
async function inUse(lab: Lab, phone: Phone, sent: string[], ms: number): Promise<Measures> {
  const from = Date.now();
  const times: (number | null)[] = [];
  while (Date.now() - from < ms && !times.includes(null)) {
    times.push(await send(lab, phone, sent));
    await Bun.sleep(2000);
  }
  return { sendAccepted: times.includes(null) ? null : Math.max(...(times as number[])), ...noticed(phone, from) };
}

/** Writes without waiting; the case's end checks that it arrived once and in order. */
function sendBlind(lab: Lab, phone: Phone, sent: string[]): void {
  const text = lab.marker('message');
  sent.push(text);
  phone.tell('send', { text });
}

async function nothingFor20s(lab: Lab, phone: Phone, sent: string[]): Promise<number> {
  lab.noNetwork(phone, true, true);
  await Bun.sleep(5000);
  sendBlind(lab, phone, sent);
  await Bun.sleep(15_000);
  return lab.noNetwork(phone, false, false);
}

async function wifiEmptyFor20s(lab: Lab, phone: Phone, sent: string[]): Promise<number> {
  lab.wifi(phone, false);
  await Bun.sleep(5000);
  sendBlind(lab, phone, sent);
  await Bun.sleep(15_000);
  return lab.wifi(phone, true);
}

/**
 * The network is away for `ms`, and a message is sent 1 s into it. `told`: the phone hears that it has none; `lost`: every
 * packet is lost in silence; `held`: none is lost, all of them arrive at the end.
 */
const sentWhileAway = (title: string, ms: number, how: 'told' | 'lost' | 'held', route: Route = 'tailscale'): Case => ({
  title,
  route,
  async run(lab, phone, sent) {
    await chatOpen(lab, phone);
    const broken = Date.now();
    let held: Promise<void> | undefined;
    if (how === 'told') lab.noNetwork(phone, true, true);
    else if (how === 'lost') lab.network.cable('wifi', { delay: 2, loss: 100 });
    else held = lab.network.holds('wifi', ms);
    await Bun.sleep(1000);
    const accepted = send(lab, phone, sent);
    await Bun.sleep(Math.max(0, broken + ms - Date.now()));
    if (how === 'told') lab.noNetwork(phone, false, false);
    else if (how === 'lost') lab.network.usual('wifi');
    await held;
    return { ...noticed(phone, broken), sendAccepted: await accepted };
  },
});

/** The rows of a queued message, as the phone shows them now. */
const queueRows = (phone: Phone, text: string): string[] =>
  (phone.reports.findLast((one) => one.event === 'queue.rows' && one.text === text)?.rows as string[] | undefined) ??
  [];

const SAFE = 'paused on the computer';

/**
 * A message is queued behind the agent's turn and paused, and the network goes away around that; `during` answers when it was
 * back. The agent then ends its turn: it must not get the message before Resume, and exactly once after it.
 */
const pausedMessage = (
  title: string,
  during: (lab: Lab, phone: Phone, text: string) => Promise<number | { back: number; phone: Phone }>
): Case => ({
  title,
  route: 'tailscale',
  async run(lab, first, sent) {
    await chatOpen(lab, first);
    lab.computer.agentWorks(true);
    if ((await send(lab, first, sent)) === null) throw new Error('the agent got no work');
    const text = lab.marker('paused');
    const came = () => lab.computer.received().some((one) => one.text.includes(text));
    const end = await during(lab, first, text);
    const { back, phone } = typeof end === 'number' ? { back: end, phone: first } : end;
    let retried: string | undefined;
    const safe = () => queueRows(phone, text).join() === SAFE;
    while (!safe() && !came() && Date.now() < back + LIMIT * 1000) {
      const id = notSent(phone, text);
      if (id !== undefined && id !== retried) phone.tell('retry', { promptId: (retried = id) });
      await Bun.sleep(100);
    }
    const pausedThere = safe()
      ? phone.reports.findLast((one) => one.event === 'queue.rows' && one.text === text)!.at - back
      : null;
    lab.computer.agentWorks(false);
    // With its turn over, the computer sends the agent what waits in the queue.
    await Bun.sleep(8000);
    sent.push(text);
    if (!first.reports.some((one) => one.event === 'pause.tap'))
      throw new Error('the row never had a Pause button to tap');
    if (came()) phone.faults.push('the agent got the message although it was paused');
    const rows = queueRows(phone, text);
    if (!came() && rows.join() !== SAFE)
      phone.faults.push(`in the queue it stands as: ${rows.join(', ') || 'nothing'}`);
    if (came() || rows.length === 0) return { pausedThere, sendAccepted: null };
    const tap = Date.now();
    phone.tell('pause', { text, paused: false });
    return {
      pausedThere: pausedThere === null ? null : Math.max(0, pausedThere),
      sendAccepted: await after(phone, `inChat:${text}`, tap),
    };
  },
});

/** No network, and a message queued and paused, until it says "Not sent". */
async function queuedWithoutNetwork(lab: Lab, phone: Phone, text: string): Promise<void> {
  lab.wifi(phone, false);
  await Bun.sleep(1000);
  phone.tell('queue', { text, pause: true });
  for (let waited = 0; waited < 150 && notSent(phone, text) === undefined; waited++) await Bun.sleep(1000);
  if (notSent(phone, text) === undefined) throw new Error('the message never said "Not sent"');
}

/** Case 5 with another time until Tailscale follows: repeats of lost packets come at fixed moments, so one time alone can favour a version. */
const followsAfter = (ms: number): Case => ({
  title: `Wi-Fi to mobile data with a chat open, over Tailscale, which follows after ${ms / 1000} s`,
  route: 'tailscale',
  run: (lab, phone, sent) => moveToCellular(lab, phone, sent, ms),
});

/** The network gone for that long, as the phone hears it from Android. */
async function noNetworkFor(lab: Lab, phone: Phone, ms: number): Promise<number> {
  lab.wifi(phone, false);
  await Bun.sleep(ms);
  lab.answersLost(false);
  return lab.wifi(phone, true);
}

/**
 * The app starts on a slow line, and a chat that wasn't open before is tapped 0.1 s after the app has begun to read one
 * ahead: its rows, or a whole chat. An app that doesn't read ahead gets the tap `orMs` after the fresh list. The run goes
 * on until 25 s after the list, for what is read ahead later.
 */
/** Somebody types without a pause, a few letters at a time. */
async function keepsWriting(phone: Phone, ms: number): Promise<void> {
  const words = 'The rye needs a longer rest tonight, and the small oven runs hot on the left side. ';
  for (let letters = 4, until = Date.now() + ms; Date.now() < until; letters += 4) {
    phone.tell('type', { text: words.repeat(Math.ceil(letters / words.length)).slice(0, letters) });
    await Bun.sleep(400);
  }
}

const tapWhileAhead = (
  title: string,
  /** What the tap comes 0.1 s behind; `loads`: rows or a whole chat, whichever is first; `nothing`: always at `orMs`. */
  behind: 'asks' | 'whole' | 'loads' | 'nothing',
  orMs: number,
  slow: (lab: Lab) => void,
  /** `dies`: so long after the tap every connection of the phone goes silent, in the middle of loading. */
  { threeTabs = false, writes = false, waits = 0, dies = 0 } = {}
): Case => ({
  title,
  route: 'tailscale',
  async run(lab, phone, sent) {
    slow(lab);
    const other = lab.computer.sessions[1]!;
    const answer = lab.marker('answer');
    lab.computer.appendAnswer(other, `Something new: ${answer}`);
    phone.tell('watch', { title: lab.change().title });
    phone.tell('start');
    phone.tell('ahead', { chats: lab.computer.sessions });
    const { at: from } = await phone.event('app.start', 30);
    const listSaved = await after(phone, 'list.painted', from);
    const listFresh = await after(phone, 'list.fresh', from);
    if (listFresh === null) return { listSaved, listFresh };
    // An app that never reads ahead is tapped at `orMs`, when the others usually begin; those have until `waits` for it.
    const never = (await phone.maybe('ahead.never', 0, from)) !== null;
    const until = from + listFresh + (never ? orMs : Math.max(orMs, waits));
    const began = await phone.maybe(`ahead.${behind}`, Math.max(0, until - Date.now()) / 1000, from);
    await Bun.sleep(Math.max(0, (began === null ? until : began.at + 100) - Date.now()));
    phone.tell('open', { chat: other, marker: answer });
    if (threeTabs) phone.tell('beside', { chats: [lab.computer.sessions[2]!, lab.chat] });
    const { at: tap } = await phone.event('chat.open', 10, from);
    if (dies > 0) {
      await Bun.sleep(Math.max(0, tap + dies - Date.now()));
      if (phone.reports.some(({ event, at }) => event === 'chat.live' && at >= tap))
        throw new Error(`The chat was there before its connection could go silent ${dies} ms after the tap.`);
      lab.connectionDies();
    }
    const silentAt = Date.now();
    const [chatSaved, chatFresh] = await Promise.all([
      after(phone, 'chat.painted', tap),
      after(phone, 'chat.live', tap),
    ]);
    // Somebody reads for a moment before writing; that is when the chats beside come.
    if (threeTabs && !writes) await Bun.sleep(1500);
    if (writes) await keepsWriting(phone, 12_000);
    const sendAccepted = await send(lab, phone, sent);
    if (writes) await keepsWriting(phone, 8000);
    await Bun.sleep(Math.max(0, Math.max(from + listFresh + 25_000, tap + 10_000) - Date.now()));
    return { ...noticed(phone, dies > 0 ? silentAt : from), listSaved, listFresh, chatSaved, chatFresh, sendAccepted };
  },
});

/** Good mobile data: what a phone has most of the day. */
const goodMobileData = (lab: Lab) => lab.slowLine(50, 20);
const GOOD_MOBILE = '50 ms and 20 Mbit/s';
const OVER = { easyConnectOnly: 'paired through Easy Connect only', threeComputers: 'over Tailscale, three computers' };
const lasted = (ms: number) =>
  ms < 120_000 ? `${ms / 1000} s` : ms < 3_600_000 ? `${ms / 60_000} min` : `${ms / 3_600_000} h`;

/** The list on screen and no chat open, the app is left for `ms` and comes back; its connection was kept. Wants a long list: --sessions 400. */
const listAfter = (ms: number, route: keyof typeof OVER): Case => ({
  title: `${GOOD_MOBILE}: back in front after ${lasted(ms)} with the list on screen, connection kept; ${OVER[route]}`,
  route,
  async run(lab, phone) {
    goodMobileData(lab);
    phone.tell('watch', { title: lab.change().title });
    phone.tell('start');
    await phone.event('list.fresh', LIMIT);
    // What the app reads by itself after a start is over.
    await Bun.sleep(8000);
    await sleep(lab, phone, ms, false);
    const told = Date.now();
    phone.tell('active');
    const { at: from } = await phone.event('app.resume', 10, told);
    const listFresh = await after(phone, 'list.fresh', from);
    await Bun.sleep(3000);
    return { ...noticed(phone, from), listFresh };
  },
});

/** What happened to the long chat before the tap. Without it nobody ever had it open. */
const BEFORE = {
  secondsAgo: ', which another phone had open a few seconds ago, with nothing new in it since',
  minuteAgo: ', which another phone had open more than a minute ago, with nothing new in it since',
};
/** What happens after the tap. */
const THEN = {
  writes: ', and a message sent as soon as its newest one is there',
  writesMeanwhile: ', and a message sent 3 s after the tap, while it loads',
  dies: ', and the connection goes silent 3 s after the tap, in the middle of its rows',
  diesEarly: ', and the connection goes silent 0.5 s after the tap',
};
type LongChat = {
  line?: { title: string; set: (lab: Lab) => void };
  before?: keyof typeof BEFORE;
  then?: keyof typeof THEN;
};
/** At 400 kbit/s such a chat takes up to 50 s, twice its size on the line. */
const LONG_LIMIT = 120;
/** All of the chat tapped at `tap` is there when no more rows have come for 4 s; its rows, each time they grew. */
async function allRows(phone: Phone, tap: number, fresh: number | null): Promise<{ at: number; count: number }[]> {
  const rows = () =>
    phone.reports.filter(({ event, at }) => event === 'chat.rows' && at >= tap) as unknown as {
      at: number;
      count: number;
    }[];
  for (const until = Date.now() + LONG_LIMIT * 1000; Date.now() < until; await Bun.sleep(200))
    if (Date.now() - Math.max(rows().at(-1)?.at ?? Infinity, tap + (fresh ?? 0)) > 4000) break;
  return rows();
}

/**
 * A long chat that this phone never had anything of is tapped: until its newest message is there, and until the last of its
 * rows are. `away` 0: the first chat after a start, 1 s after the list; otherwise 3 s after coming back from so long away,
 * with the connection kept. Wants chats as large as the longest people have: --text pages.
 */
const newLongChat = (
  away: number,
  route: keyof typeof OVER | 'tailscale',
  { line = { title: GOOD_MOBILE, set: goodMobileData }, before, then }: LongChat = {}
): Case => ({
  title: `${line.title}: a long chat this phone never had, tapped ${
    away === 0
      ? 'as the first one 1 s after the list of a cold start'
      : `3 s after coming back from ${lasted(away)} away, connection kept`
  }${before === undefined ? '' : BEFORE[before]}${then === undefined ? '' : THEN[then]}; ${route === 'tailscale' ? 'over Tailscale' : OVER[route]}`,
  route,
  async run(lab, phone, sent) {
    goodMobileData(lab);
    const make = async () => {
      const chat = await lab.computer.newChat(lab.marker('New'));
      const answer = lab.marker('answer');
      lab.computer.appendAnswer(chat, `Something new: ${answer}`);
      return { chat, answer };
    };
    let made = away === 0 ? await make() : undefined;
    if (before !== undefined) {
      // The first time a chat is open anywhere, the server numbers its messages and then sends all of it again.
      phone.tell('start');
      await phone.event('list.fresh', LIMIT);
      phone.tell('open', { chat: made!.chat, marker: made!.answer });
      const { at } = await phone.event('chat.open', 10);
      await allRows(phone, at, await after(phone, 'chat.live', at));
      // It hangs up first: a phone that only falls silent counts as there for 120 s more (PHONE_SILENT_LIMIT,
      // server/src/server/phone_link_log.rs). After the last one left the server follows a chat for another 60 s
      // (FOLLOWER_LINGER_MS, server/src/session_chat_follower/registry.rs).
      phone.tell('leave');
      await phone.event('chat.left', 10);
      await Bun.sleep(before === 'minuteAgo' ? 65_000 : 2000);
      await phone.stop();
      phone = phone.next = await lab.phone(route);
    }
    line.set(lab);
    phone.tell('watch', { title: lab.change().title });
    phone.tell('start');
    let { at: from } = await phone.event('app.start', 30);
    let listFresh = await after(phone, 'list.fresh', from);
    if (listFresh === null) return { listFresh };
    if (away > 0) {
      await Bun.sleep(8000);
      // Somebody began it on the computer meanwhile.
      await sleep(lab, phone, away, false, async () => void (made = await make()));
      const told = Date.now();
      phone.tell('active');
      ({ at: from } = await phone.event('app.resume', 10, told));
    }
    await Bun.sleep(Math.max(0, from + (away > 0 ? 3000 : listFresh + 1000) - Date.now()));
    const { chat, answer } = made!;
    phone.tell('open', { chat, marker: answer });
    const { at: tap } = await phone.event('chat.open', 10, from);
    const dies = then === 'dies' ? 3000 : then === 'diesEarly' ? 500 : 0;
    if (dies > 0) {
      await Bun.sleep(Math.max(0, tap + dies - Date.now()));
      if (phone.reports.some(({ event, at }) => event === 'chat.live' && at >= tap))
        throw new Error('The chat was there before its connection could go silent.');
      lab.connectionDies();
    }
    const silentAt = Date.now();
    const meanwhile =
      then === 'writesMeanwhile' ? Bun.sleep(3000).then(() => send(lab, phone, sent, LONG_LIMIT)) : undefined;
    const [chatSaved, chatFresh] = await Promise.all([
      after(phone, 'chat.painted', tap, LONG_LIMIT),
      after(phone, 'chat.live', tap, LONG_LIMIT),
    ]);
    if (phone.reports.some(({ event, at, by }) => event === 'chat.painted' && at >= tap && by === 'saved rows'))
      phone.faults.push('the phone had rows of this chat before the tap');
    // While the rest of it may still be on its way.
    const early = then === 'writes' ? await send(lab, phone, sent, LONG_LIMIT) : await meanwhile;
    // The message sent meanwhile and its answer are up to three more.
    const rows = await allRows(phone, tap, chatFresh);
    const all = rows.at(-1)?.count ?? Infinity;
    const chatWhole = (rows.find(({ count }) => count >= all - 3)?.at ?? NaN) - tap || null;
    if (away > 0) listFresh = await after(phone, 'list.fresh', from);
    const sendAccepted = early === undefined ? await send(lab, phone, sent, LONG_LIMIT) : early;
    return {
      ...noticed(phone, dies > 0 ? silentAt : from),
      listFresh,
      chatSaved,
      chatFresh,
      chatWhole,
      sendAccepted,
    };
  },
});

/** Away for 5 min on a slow line, then another chat is tapped 0.1 s behind the first messages that try the line, or 3.3 s after the return. */
const tapAfterReturn = (dead: boolean): Case => ({
  title: `400 kbit/s and 300 ms: back in front after 5 min, old connection ${dead ? 'silently dead' : 'still alive'}, a chat tapped about 3 s later`,
  route: 'tailscale',
  async run(lab, phone, sent) {
    slowWay(lab);
    const other = lab.computer.sessions[1]!;
    phone.tell('watch', { title: lab.change().title });
    phone.tell('start');
    phone.tell('ahead', { chats: lab.computer.sessions });
    await phone.event('list.fresh', LIMIT);
    await Bun.sleep(1500);
    await sleep(lab, phone, 300_000, dead);
    const answer = lab.marker('answer');
    lab.computer.appendAnswer(other, `Something new: ${answer}`);
    const told = Date.now();
    phone.tell('active');
    const { at: from } = await phone.event('app.resume', 10, told);
    // 0.1 s behind the first messages that try the line; an app that doesn't try it yet is tapped when the others do.
    const asked = await phone.maybe('ahead.asks', Math.max(0, from + 3300 - Date.now()) / 1000, from);
    await Bun.sleep(Math.max(0, (asked === null ? from + 3300 : asked.at + 100) - Date.now()));
    phone.tell('open', { chat: other, marker: answer });
    const { at: tap } = await phone.event('chat.open', 10, from);
    const [listFresh, chatSaved, chatFresh] = await Promise.all([
      after(phone, 'list.fresh', from),
      after(phone, 'chat.painted', tap),
      after(phone, 'chat.live', tap),
    ]);
    const sendAccepted = await send(lab, phone, sent);
    return { ...noticed(phone, from), listFresh, chatSaved, chatFresh, sendAccepted };
  },
});

/**
 * A long chat is on its way over Tailscale on a slow line when the app has to go over to Easy Connect, and the connection before
 * goes on beside the new one.
 * `network`: the phone changes from Wi-Fi to mobile data, which is as slow, and Tailscale follows once the new one is in use.
 * Were it faster, the app would keep the one before.
 * `stall`: Tailscale stands still and loses nothing. The new one goes silent as soon as it is in use, and 0.5 s later Tailscale
 * goes on with what it held. After a change of network the one before would speak too late: TCP waits longer with each resend.
 */
const changeWhileLoading = (mbit: number, afterTap: number, why: 'network' | 'stall'): Case => ({
  title: `${mbit * 1000} kbit/s and 300 ms, a long chat loads: ${
    why === 'network'
      ? 'Wi-Fi to mobile data; Easy Connect is there first, then Tailscale follows'
      : 'Tailscale stands still, the new connection over Easy Connect goes silent as soon as it is in use, then Tailscale goes on'
  }`,
  route: 'tailscale',
  async run(lab, phone, sent) {
    lab.slowLine(300, mbit);
    const other = lab.computer.sessions[1]!;
    const answer = lab.marker('answer');
    lab.computer.appendAnswer(other, `Something new: ${answer}`);
    phone.tell('watch', { title: lab.change().title });
    phone.tell('start');
    phone.tell('ahead', { chats: lab.computer.sessions });
    const { at: start } = await phone.event('app.start', 30);
    const first = await after(phone, 'list.fresh', start);
    if (first === null) return { listFresh: first };
    await Bun.sleep(Math.max(0, start + first + 7500 - Date.now()));
    phone.tell('open', { chat: other, marker: answer });
    const { at: tap } = await phone.event('chat.open', 10, start);
    await Bun.sleep(Math.max(0, tap + afterTap - Date.now()));
    if (phone.reports.some(({ event, at }) => event === 'chat.live' && at >= tap))
      throw new Error(`The chat was there before its connection could stand still ${afterTap} ms after the tap.`);
    const from = Date.now();
    if (why === 'network') lab.toCellular(phone, null);
    else lab.tailscaleHolds(true);
    phone.tell('watch', { title: lab.change().title });
    let inUse: number | undefined;
    for (const until = from + 30_000; inUse === undefined && Date.now() < until; await Bun.sleep(20))
      inUse = phone.links(from).find(({ state }) => state === 'connected')?.at;
    const silentAt = Date.now();
    if (why === 'network') lab.tailscaleMoves();
    else {
      if (inUse !== undefined) lab.tunnelDies();
      await Bun.sleep(500);
      lab.tailscaleHolds(false);
    }
    const [listFresh, chatFresh] = await Promise.all([
      after(phone, 'list.fresh', from),
      after(phone, 'chat.live', tap),
    ]);
    if (inUse !== undefined && chatFresh !== null && tap + chatFresh < inUse)
      phone.faults.push(`the chat was there ${Math.round(inUse - tap - chatFresh)} ms before the new connection`);
    const sendAccepted = await send(lab, phone, sent);
    // Whatever the app dials once more comes by then.
    await Bun.sleep(Math.max(0, tap + 30_000 - Date.now()));
    return {
      ...noticed(phone, why === 'stall' ? silentAt : from),
      newInUse: inUse === undefined ? null : inUse - from,
      listFresh,
      chatFresh,
      sendAccepted,
    };
  },
});

/** Three tabs over a slow line, and a tap on one of the two beside while the last rows of the other are read. */
const tapWhileBesideReads: Case = {
  title: '400 kbit/s and 300 ms: a tab tapped while the last rows of another are read',
  route: 'tailscale',
  async run(lab, phone, sent) {
    slowWay(lab);
    const [beside, other] = lab.computer.sessions as [Session, Session];
    const first = lab.computer.longestAsleep();
    const answer = lab.marker('answer');
    lab.computer.appendAnswer(other, `Something new: ${answer}`);
    const { title } = lab.change();
    // A whole turn while nobody looked: only a chat with news has its last rows read.
    await lab.computer.turn(beside);
    phone.tell('watch', { title });
    phone.tell('start');
    const { at: from } = await phone.event('app.start', 30);
    const listFresh = await after(phone, 'list.fresh', from);
    if (listFresh === null) return { listFresh };
    await Bun.sleep(Math.max(0, from + listFresh + 7500 - Date.now()));
    phone.tell('open', { chat: first });
    phone.tell('beside', { chats: [other, beside] });
    const { at: opened } = await phone.event('chat.open', 10, from);
    // An app that reads nothing there is tapped when the others usually do.
    const never = (await phone.maybe('beside.never', 1, from)) !== null;
    const until = opened + (never ? 10_700 : 30_000);
    const began = await phone.maybe('beside.reads', Math.max(0, until - Date.now()) / 1000, opened);
    await Bun.sleep(Math.max(0, (began === null ? until : began.at + 100) - Date.now()));
    const told = Date.now();
    phone.tell('open', { chat: other, marker: answer });
    const { at: tap } = await phone.event('chat.open', 10, told);
    const [chatSaved, chatFresh] = await Promise.all([
      after(phone, 'chat.painted', tap),
      after(phone, 'chat.live', tap),
    ]);
    const sendAccepted = await send(lab, phone, sent);
    await Bun.sleep(3000);
    return { ...noticed(phone, from), listFresh, chatSaved, chatFresh, sendAccepted };
  },
};

/** The same steps with this round trip to the computer from the start of the app on, over the Wi-Fi at home and over mobile data. */
const onSlowLine = (one: Case, roundTrip: number): Case => ({
  ...one,
  title: `${one.title}; ${roundTrip} ms round trip`,
  run(lab, phone, sent) {
    lab.slowLine(roundTrip);
    return one.run(lab, phone, sent);
  },
});

/** The phone is paired through Easy Connect alone, by scanning the computer's code; from the Approve on. */
const afterPairing = (what: string, { oneWay, tap }: { oneWay?: number; tap?: true } = {}): Case => ({
  title: `The first 25 s after a pairing through Easy Connect only was approved, ${what}`,
  route: 'easyConnectOnly',
  unpaired: true,
  async run(lab, phone) {
    if (oneWay !== undefined) lab.network.cable('home', { delay: oneWay, mbit: 100 });
    const { answer } = lab.change();
    const from = await lab.scanAndApprove(phone);
    const pairingSaved = await after(phone, 'pairing.done', from);
    const listFresh = await after(phone, 'list.fresh', from);
    let chat: Measures = {};
    if (tap && listFresh !== null) {
      await Bun.sleep(Math.max(0, from + listFresh + 1000 - Date.now()));
      phone.tell('open', { chat: lab.chat, marker: answer });
      const { at } = await phone.event('chat.open', 10, from);
      chat = { chatAfterTap: await after(phone, 'chat.live', at) };
    }
    await Bun.sleep(Math.max(0, from + 25_000 - Date.now()));
    const links = phone.links(from);
    const first = links.find(({ state }) => state === 'connected');
    const ended = first && links.find(({ at, state }) => at > first.at && state === 'disconnected');
    const again = ended && links.find(({ at, state }) => at > ended.at && state === 'connected');
    if (links.findLast(({ state }) => !state.startsWith('connecting'))?.state !== 'connected')
      phone.faults.push('not connected after 25 s');
    return {
      pairingSaved,
      listFresh,
      linkUp: first === undefined ? null : first.at - from,
      // Left out when the first connection holds all the time.
      ...(ended === undefined
        ? {}
        : { linkEnded: ended.at - from, linkAgain: again === undefined ? null : again.at - from }),
      ...chat,
    };
  },
});

/**
 * On a slow way the list still loads when, one second after it was asked for, the terminal of another session is
 * opened. A connection that is only slow must stay. Needs a long list: --sessions 400.
 */
const slowList = (title: string, terminal: boolean, slow: (lab: Lab) => void): Case => ({
  title,
  route: 'tailscale',
  async run(lab, phone) {
    slow(lab);
    phone.tell('watch', { title: lab.change().title });
    phone.tell('start');
    const { at: from } = await phone.event('connected', LIMIT);
    let terminalOpen: Measures = {};
    if (terminal) {
      await Bun.sleep(Math.max(0, from + 1000 - Date.now()));
      phone.tell('terminal', { chat: lab.computer.sessions[1] });
      const { at: tap } = await phone.event('terminal.tap', 10);
      terminalOpen = { terminalOpen: await after(phone, 'terminal.open', tap) };
    }
    return { ...noticed(phone, from), listFresh: await after(phone, 'list.fresh', from), ...terminalOpen };
  },
});
/**
 * A file on its way over 400 kbit/s in an open chat, while the list is read as well. Both must arrive, whatever the
 * phone thinks of its connection meanwhile. `move` starts it and answers when the whole file was there.
 */
const slowFile = (title: string, move: (lab: Lab, phone: Phone) => Promise<Measures>): Case => ({
  title,
  route: 'tailscale',
  async run(lab, phone) {
    await chatOpen(lab, phone);
    slowWay(lab);
    const from = Date.now();
    const moved = move(lab, phone);
    await Bun.sleep(1000);
    phone.tell('watch', { title: lab.change().title });
    phone.tell('refresh');
    const { at: pulled } = await phone.event('refresh', 10);
    const listFresh = await after(phone, 'list.fresh', pulled, FILE_LIMIT);
    return { ...(await moved), listFresh, ...noticed(phone, from) };
  },
});
/** 3 MB take 84 s at this speed as the text they are sent as. */
const FILE_LIMIT = 300;

/** So many bytes that don't get smaller on the way, with the head of a PNG. */
const photo = (bytes: number): Buffer =>
  Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), randomBytes(bytes - 8)]);

const pictureDown = async (lab: Lab, phone: Phone): Promise<Measures> => {
  const bytes = 3_000_000;
  const path = lab.computer.leave('projects/bakery/photo.png', photo(bytes));
  phone.tell('picture', { path });
  const { at: tap } = await phone.event('picture.tap', 10);
  const pictureShown = await after(phone, 'picture', tap, FILE_LIMIT);
  const got = phone.reports.findLast(({ event }) => event === 'picture')?.bytes;
  if (pictureShown !== null && got !== bytes) throw new Error(`The picture has ${bytes} bytes, the phone got ${got}`);
  return { pictureShown };
};

const pictureUp = async (lab: Lab, phone: Phone): Promise<Measures> => {
  const file = join(phone.folder, 'photo.png');
  const bytes = photo(1_000_000);
  writeFileSync(file, bytes);
  phone.tell('upload', { file });
  const { at: tap } = await phone.event('upload.tap', 10);
  const uploadDone = await after(phone, 'upload', tap, FILE_LIMIT);
  if (uploadDone !== null) {
    const { path } = phone.reports.findLast(({ event }) => event === 'upload') as unknown as { path: string };
    const there = lab.computer.do(['sha256sum', path]).split(' ')[0];
    if (there !== createHash('sha256').update(bytes).digest('hex'))
      throw new Error(`The file that arrived in ${path} is not the one that was sent`);
  }
  return { uploadDone };
};

const slowWay = (lab: Lab) => lab.network.cable('wifi', { delay: 137, mbit: 0.4 });
const slowerWay = (lab: Lab) => lab.network.cable('wifi', { delay: 137, mbit: 0.2 });
/** Where the size of its try decides whether an app reads chats ahead. */
const middlingWay = (lab: Lab) => lab.network.cable('wifi', { delay: 37, mbit: 1.2 });
const SLOW = { title: '400 kbit/s and 300 ms', set: slowWay };
const MIDDLING = {
  title: '1.5 Mbit/s and 100 ms',
  set: (lab: Lab) => lab.network.cable('wifi', { delay: 37, mbit: 1.5 }),
};
/** Just above the speed from which an app reads chats ahead (src/chat/rust/lineSpeed.ts: about 2.7 Mbit/s). */
const fairWay = (lab: Lab) => lab.network.cable('wifi', { delay: 37, mbit: 3 });

/**
 * No answer comes back to the phone for a fixed time, with a chat open and a message just sent, and Android says nothing about it.
 * 18r and 18q wait for what the app says, so two versions start again at different moments there; here both start at the same one.
 */
const silentFor = (seconds: number): Case =>
  breakWith(
    `No answer gets through for ${seconds} s with a chat open and a message on its way, and the phone hears nothing of it`,
    'tailscale',
    async (lab, phone, sent) => {
      const from = Date.now();
      sendBlind(lab, phone, sent);
      await phone.event('message.leaves', 30, from);
      lab.answersLost(true);
      await Bun.sleep(seconds * 1000);
      lab.answersLost(false);
      return Date.now();
    }
  );

/**
 * The message reaches the agent and only its answer is lost. `then` is what the person does once the network is back.
 * One copy with the agent and one in the chat is right; "Not sent" or a text back in the chat box is not, at the end.
 */
const lostAnswer = (title: string, then: (phone: Phone, text: string) => Promise<unknown>): Case => ({
  title,
  route: 'tailscale',
  async run(lab, phone, sent) {
    await chatOpen(lab, phone);
    const from = Date.now();
    sendBlind(lab, phone, sent);
    await phone.event('message.leaves', 30, from);
    lab.answersLost(true);
    const text = sent[0]!;
    for (let waited = 0; waited < 90 && notSent(phone, text) === undefined && !wasReturned(phone, text); waited++)
      await Bun.sleep(1000);
    const back = Date.now();
    lab.answersLost(false);
    await then(phone, text);
    // Where the computer first says it does not have the message, the phone asks again after 2 minutes.
    const sendAccepted = await after(phone, `inChat:${text}`, back, 150);
    // A second copy would be typed soon after.
    await Bun.sleep(5000);
    return { ...noticed(phone, from), sendAccepted };
  },
});

/** Behind most routers with a small packet limit: TCP is made to fit, large UDP packets vanish. */
function udpLimit(lab: Lab): void {
  lab.fitTcp(1280);
  lab.dropAbove(1280);
}

const cases: Record<string, Case> = {
  '1': { title: 'Cold start, good Wi-Fi, over Tailscale', route: 'tailscale', run: coldStart },
  '1h': {
    title: 'Cold start, good Wi-Fi, a computer known by its address only, without Easy Connect',
    route: 'addressOnly',
    run: coldStart,
  },
  '1w': andStays({ title: 'Cold start, good Wi-Fi, over Tailscale', route: 'tailscale', run: coldStart }),
  '2': { title: 'Cold start over Easy Connect', route: 'easyConnect', run: coldStart },
  '2o': { title: 'Cold start, a computer paired through Easy Connect only', route: 'easyConnectOnly', run: coldStart },
  '2k': {
    title:
      'Cold start, a computer paired through Easy Connect only, without a key of its own, after the keep-alive was changed',
    route: 'easyConnectOnly',
    kept: sharedKeyAndOtherKeepAlive,
    run: coldStart,
  },
  '2p': afterPairing('the list on screen'),
  '2p3': afterPairing('300 ms round trip', { oneWay: 140.5 }),
  '2p6': afterPairing('600 ms round trip', { oneWay: 290.5 }),
  '2pc': afterPairing('a chat tapped 1 s after the list was fresh', { tap: true }),
  '23a': turnedAway(
    'Cold start, the computer shows another host key than before, without Easy Connect',
    'addressOnly',
    'hostKeyChanged',
    (lab) => lab.computer.changeHostKey()
  ),
  '23b': turnedAway(
    'Cold start, the computer shows another host key than before, on both ways to it',
    'tailscale',
    'hostKeyChanged',
    (lab) => lab.computer.changeHostKey()
  ),
  '23c': turnedAway(
    'Cold start, the computer no longer takes the phone’s SSH key, without Easy Connect',
    'addressOnly',
    'authFailed',
    (lab) => lab.computer.refuseKeys()
  ),
  '22a': pausedMessage(
    'A message queued and paused at once, both on their way when the network goes for 20 s',
    async (lab, phone, text) => {
      // The computer gets both, and the phone does not hear of it.
      lab.answersLost(true);
      const from = Date.now();
      phone.tell('queue', { text, pause: true });
      await phone.event('queue', 15, from);
      await Bun.sleep(1000);
      return noNetworkFor(lab, phone, 20_000);
    }
  ),
  '22b': pausedMessage('A message queued, then no network for 20 s, and paused meanwhile', async (lab, phone, text) => {
    lab.answersLost(true);
    const from = Date.now();
    phone.tell('queue', { text, pause: false });
    await phone.event('queue', 15, from);
    await Bun.sleep(1000);
    const back = noNetworkFor(lab, phone, 20_000);
    await Bun.sleep(1000);
    phone.tell('pause', { text, paused: true });
    return back;
  }),
  '22c': pausedMessage(
    'A message queued and paused without a network, until it says "Not sent"; then Retry',
    async (lab, phone, text) => {
      await queuedWithoutNetwork(lab, phone, text);
      return lab.wifi(phone, true);
    }
  ),
  '22d': pausedMessage(
    'The same, but the app is closed at "Not sent" and opened again, with the network back, before Retry',
    async (lab, phone, text) => {
      await queuedWithoutNetwork(lab, phone, text);
      const next = await lab.reopened(phone, 'tailscale');
      next.tell('start');
      await next.event('list.painted', 30);
      next.tell('open', { chat: lab.chat });
      const { at: back } = await next.event('connected', 60);
      next.tell('follow', { text });
      return { back, phone: next };
    }
  ),
  '3': startWith('Cold start, Tailscale on but the computer silent there, Easy Connect works', 'tailscale', (lab) =>
    lab.tailscaleSilent()
  ),
  '4a': away(10_000, true, 'tailscale'),
  '4a3': onSlowLine(away(10_000, true, 'tailscale'), 300),
  '4a6': onSlowLine(away(10_000, true, 'tailscale'), 600),
  '4b': away(10_000, false, 'tailscale'),
  '4h': {
    ...away(10_000, true, 'addressOnly'),
    title: 'Back in front after 10 s, old connection silently dead, without Easy Connect',
  },
  '4c': away(300_000, true, 'tailscale'),
  '4d': away(300_000, false, 'tailscale'),
  '4e': away(3_600_000, true, 'tailscale'),
  '4f': away(3_600_000, false, 'tailscale'),
  '4t': {
    title: 'Back in front after 5 min with a silently dead connection, a chat tapped at once',
    route: 'tailscale',
    async run(lab, phone, sent) {
      const { title } = lab.change();
      phone.tell('watch', { title });
      phone.tell('start');
      await phone.event('list.fresh', LIMIT);
      await Bun.sleep(1500);
      const answer = await sleep(lab, phone, 300_000, true);
      const told = Date.now();
      phone.tell('active');
      phone.tell('open', { chat: lab.chat, marker: answer });
      const { at: from } = await phone.event('chat.open', 10, told);
      const [listFresh, chatSaved, chatFresh] = await Promise.all([
        after(phone, 'list.fresh', from),
        after(phone, 'chat.painted', from),
        after(phone, 'chat.live', from),
      ]);
      return { ...noticed(phone, from), listFresh, chatSaved, chatFresh, sendAccepted: await send(lab, phone, sent) };
    },
  },
  '4u': tapAfterReturn(true),
  '4v': tapAfterReturn(false),
  '5': {
    title: 'Wi-Fi to mobile data with a chat open, over Tailscale',
    route: 'tailscale',
    run: moveToCellular,
  },
  '5y': {
    title:
      'Wi-Fi to mobile data with a chat open; the old connection ends for good to see at the moment the new one takes its place',
    route: 'tailscale',
    async run(lab, phone, sent) {
      await chatOpen(lab, phone);
      const { title, answer } = lab.change();
      const old = lab.killConnections();
      const from = Date.now();
      phone.tell('watch', { title, answer });
      phone.tell('askNative', { forMs: 20_000 });
      void phone.maybe('native.stuck', 60, from).then((stuck) => stuck !== null && phone.threads('threads-stuck.txt'));
      lab.toCellular(phone);
      // The new connection is put in use 70 to 205 ms after this line. Without a pause in the app's own listener for the
      // end (a build made for it) both meet only by chance: a run without a fault proves nothing then.
      if ((await phone.nativeSays('transport up for', from, 30)) === null) throw new Error('no new connection came up');
      lab.breakOff(old);
      const sendAccepted = send(lab, phone, sent);
      const [listFresh, chatFresh] = await Promise.all([
        after(phone, 'list.fresh', from),
        after(phone, 'chat.live', from),
      ]);
      const asked = await phone.maybe('native.asked', 60, from);
      if (asked === null) phone.faults.push('the native side never answered again');
      return {
        ...noticed(phone, from),
        listFresh,
        chatFresh,
        sendAccepted: await sendAccepted,
        nativeAnswer: asked?.slowest ?? null,
      };
    },
  },
  '5z': {
    title:
      "The chat's connection silently dead, the app gives up its forward, 1 s later Wi-Fi to mobile data; the native side must go on answering; without Easy Connect",
    // The only way in: over a tunnel the chat would not go through the forward, and no second way can win.
    route: 'addressOnly',
    async run(lab, phone, sent) {
      await chatOpen(lab, phone);
      const through = await lab.throughForward(phone);
      if (through === 0) throw new Error('no connection runs through the forward, so stopping it shows nothing');
      const { title, answer } = lab.change();
      lab.killConnections();
      // From the stop on, not from the change of network: the chat's own repair may dial before that.
      const from = Date.now();
      phone.tell('watch', { title, answer });
      phone.tell('askNative', { forMs: 40_000 });
      phone.tell('stopForward');
      // Who holds whom up shows only while it lasts.
      void phone.maybe('native.stuck', 45, from).then((stuck) => stuck !== null && phone.threads('threads-stuck.txt'));
      await Bun.sleep(1000);
      lab.toCellular(phone);
      const sendAccepted = send(lab, phone, sent);
      const [listFresh, chatFresh, forwardStopped] = await Promise.all([
        after(phone, 'list.fresh', from),
        after(phone, 'chat.live', from),
        after(phone, 'forward.stopped', from),
      ]);
      // Up to 30 s for each open channel.
      const { slowest } = await phone.event('native.asked', 240, from);
      if (slowest > 1000) phone.faults.push(`the native side answered nothing for ${(slowest / 1000).toFixed(1)} s`);
      return {
        ...noticed(phone, from),
        listFresh,
        chatFresh,
        sendAccepted: await sendAccepted,
        nativeAnswer: slowest,
        forwardStopped,
      };
    },
  },
  '5e': {
    title: 'Wi-Fi to mobile data with a chat open, over Easy Connect, still on the relay',
    route: 'easyConnect',
    run: moveToCellular,
  },
  '5d': {
    title: 'Wi-Fi to mobile data with a chat open, over Easy Connect with a direct path',
    route: 'easyConnect',
    run: (lab, phone, sent) => moveToCellular(lab, phone, sent, undefined, true),
  },
  '5en': {
    title:
      'Wi-Fi to mobile data with a chat open over Easy Connect, still on the relay; the first time after the update, without a second key',
    route: 'easyConnectNew',
    async run(lab, phone, sent) {
      const times = phone.hasSecondKey() ? null : await moveToCellular(lab, phone, sent);
      if (times === null || phone.hasSecondKey()) throw new Error('this phone has registered a second key');
      return times;
    },
  },
  '5el': {
    title:
      'Wi-Fi to mobile data with a chat open over Easy Connect, still on the relay; mobile data was off and is up 1.5 s after Wi-Fi is lost',
    route: 'easyConnect',
    run: (lab, phone, sent) => moveToCellular(lab, phone, sent, undefined, false, 1500),
  },
  '5k': {
    title:
      'A chat in use over Easy Connect for its first 30 s after the update, when the second key is due; the slowest of its messages',
    route: 'easyConnectNew',
    async run(lab, phone, sent) {
      await chatOpen(lab, phone);
      return inUse(lab, phone, sent, 30_000);
    },
  },
  '5kb': {
    title:
      'Back in front after 10 s over Easy Connect, the first time after the update; the second key is registered meanwhile',
    route: 'easyConnectNew',
    async run(lab, phone, sent) {
      await chatOpen(lab, phone);
      await Bun.sleep(SECOND_KEY_DUE);
      phone.tell('background');
      // Android lets an app run on for some seconds.
      await Bun.sleep(5000);
      phone.freeze();
      const change = lab.change();
      await Bun.sleep(5000);
      phone.thaw();
      phone.tell('watch', change);
      const told = Date.now();
      phone.tell('active');
      const { at: from } = await phone.event('app.resume', 10, told);
      const [listFresh, chatFresh] = await Promise.all([
        after(phone, 'list.fresh', from),
        after(phone, 'chat.live', from),
      ]);
      return { ...noticed(phone, from), listFresh, chatFresh, sendAccepted: await send(lab, phone, sent) };
    },
  },
  '5km': {
    title:
      'A message sent over Easy Connect just before the person leaves the app, when the second key is due; back after 10 s',
    route: 'easyConnectNew',
    async run(lab, phone, sent) {
      await chatOpen(lab, phone);
      await Bun.sleep(SECOND_KEY_DUE);
      const from = Date.now();
      sendBlind(lab, phone, sent);
      await Bun.sleep(300);
      phone.tell('background');
      await Bun.sleep(5000);
      phone.freeze();
      await Bun.sleep(5000);
      phone.thaw();
      phone.tell('active');
      return { sendAccepted: await after(phone, `inChat:${sent[0]!}`, from), ...noticed(phone, from) };
    },
  },
  '5kx': {
    title:
      'The computer no longer takes the second key: Wi-Fi to mobile data, the app left for 10 s, and a minute later back to Wi-Fi with a chat open, over Easy Connect',
    route: 'easyConnect',
    async run(lab, phone, sent) {
      if (!phone.hasSecondKey()) throw new Error('this phone has no second key to lose');
      await lab.computer.forgetSecondKeys();
      await chatOpen(lab, phone);
      const first = Date.now();
      lab.toCellular(phone);
      const change = lab.change();
      phone.tell('watch', change);
      if ((await after(phone, 'chat.live', first)) === null)
        throw new Error('no chat after the first change of network');
      await Bun.sleep(Math.max(0, first + 35_000 - Date.now()));
      await sleep(lab, phone, 10_000, false);
      phone.tell('active');
      await Bun.sleep(Math.max(0, first + 60_000 - Date.now()));
      const from = lab.toWifi(phone);
      const { title, answer } = lab.change();
      phone.tell('watch', { title, answer });
      const sendAccepted = send(lab, phone, sent);
      const [listFresh, chatFresh] = await Promise.all([
        after(phone, 'list.fresh', from),
        after(phone, 'chat.live', from),
      ]);
      const at = phone.logged("no longer takes this phone's second key", first);
      return {
        ...noticed(phone, from),
        listFresh,
        chatFresh,
        sendAccepted: await sendAccepted,
        keyRefused: at === null ? null : at - first,
      };
    },
  },
  '5k2': {
    title: 'A chat in use over Easy Connect while another phone registers its second key; the slowest of its messages',
    route: 'easyConnect',
    async run(lab, phone, sent) {
      const other = await lab.phone('easyConnectNew');
      try {
        await chatOpen(lab, other);
        const due = Date.now() + SECOND_KEY_DUE;
        await chatOpen(lab, phone);
        await Bun.sleep(Math.max(0, due - Date.now()));
        const from = Date.now();
        other.tell('background');
        let secondKey: number | null = null;
        const look = setInterval(() => {
          if (secondKey === null && other.hasSecondKey()) secondKey = Date.now() - from;
        }, 50);
        const times = await inUse(lab, phone, sent, 20_000).finally(() => clearInterval(look));
        return { ...times, secondKey };
      } finally {
        await other.stop();
      }
    },
  },
  '5em': {
    title:
      'Wi-Fi to mobile data with a chat open over Easy Connect, still on the relay; three more computers over Tailscale',
    route: 'fourComputers',
    run(lab, phone, sent) {
      lab.tailscaleSilent();
      return moveToCellular(lab, phone, sent);
    },
  },
  '5m': {
    title: 'Wi-Fi to mobile data with a chat open, four computers on the phone',
    route: 'fourComputers',
    run: moveToCellular,
  },
  '5o': {
    title: 'Wi-Fi to mobile data with a chat open, paired through Easy Connect only, still on the relay',
    route: 'easyConnectOnly',
    run: moveToCellular,
  },
  '5od': {
    title: 'Wi-Fi to mobile data with a chat open, paired through Easy Connect only, with a direct path',
    route: 'easyConnectOnly',
    run: (lab, phone, sent) => moveToCellular(lab, phone, sent, undefined, true),
  },
  '5h': {
    title: 'Wi-Fi to mobile data with a chat open, over Tailscale, without Easy Connect',
    route: 'addressOnly',
    run: moveToCellular,
  },
  '5s': {
    title: 'Wi-Fi to mobile data with a chat open, over Tailscale, which follows after 2 s',
    route: 'tailscale',
    run: (lab, phone, sent) => moveToCellular(lab, phone, sent, 2 * TAILSCALE_FOLLOWS_MS),
  },
  '5r3': onSlowLine(followsAfter(1000), 300),
  '5r6': onSlowLine(followsAfter(1000), 600),
  '5g4': changeWhileLoading(0.4, 1500, 'network'),
  '5g2': changeWhileLoading(0.2, 2000, 'network'),
  '5x4': changeWhileLoading(0.4, 2500, 'stall'),
  '5x2': changeWhileLoading(0.2, 5500, 'stall'),
  '5f600': followsAfter(600),
  '5f700': followsAfter(700),
  '5f800': followsAfter(800),
  '5f900': followsAfter(900),
  '5f1100': followsAfter(1100),
  '5f1200': followsAfter(1200),
  '5f1300': followsAfter(1300),
  '5f1400': followsAfter(1400),
  '5f1500': followsAfter(1500),
  '5f1600': followsAfter(1600),
  '5v': {
    title: 'Wi-Fi to mobile data with a chat open, over Tailscale, on a phone with a kernel before Linux 6.5',
    route: 'tailscale',
    run(lab, phone, sent) {
      lab.olderPhoneKernel(true);
      return moveToCellular(lab, phone, sent);
    },
  },
  '5sv': {
    title: 'The same, and Tailscale follows after 2 s',
    route: 'tailscale',
    run(lab, phone, sent) {
      lab.olderPhoneKernel(true);
      return moveToCellular(lab, phone, sent, 2 * TAILSCALE_FOLLOWS_MS);
    },
  },
  '6n': breakWith('No network at all for 20 s, then back', 'tailscale', nothingFor20s),
  '6': breakWith('Wi-Fi carries nothing for 20 s, then again', 'tailscale', wifiEmptyFor20s),
  '6no': breakWith(
    'No network at all for 20 s, then back; paired through Easy Connect only',
    'easyConnectOnly',
    nothingFor20s
  ),
  '6o': breakWith(
    'Wi-Fi carries nothing for 20 s, then again; paired through Easy Connect only',
    'easyConnectOnly',
    wifiEmptyFor20s
  ),
  '6h': sentWhileAway(
    'The network stands still for 3 s and loses nothing, and a message is sent 1 s into it',
    3000,
    'held'
  ),
  '6ho': sentWhileAway(
    'The network stands still for 3 s and loses nothing, and a message is sent 1 s into it; paired through Easy Connect only',
    3000,
    'held',
    'easyConnectOnly'
  ),
  '6s': sentWhileAway(
    'Every packet is lost for 5 s without the phone being told, and a message is sent 1 s into it',
    5000,
    'lost'
  ),
  '6t': sentWhileAway('No network at all for 5 s, and a message is sent 1 s into it', 5000, 'told'),
  '6so': sentWhileAway(
    'Every packet is lost for 5 s without the phone being told, and a message is sent 1 s into it; paired through Easy Connect only',
    5000,
    'lost',
    'easyConnectOnly'
  ),
  '6to': sentWhileAway(
    'No network at all for 5 s, and a message is sent 1 s into it; paired through Easy Connect only',
    5000,
    'told',
    'easyConnectOnly'
  ),
  '7': startWith('Cold start, 300 ms round trip, over Tailscale', 'tailscale', (lab) =>
    lab.network.cable('home', { delay: 140.5, mbit: 100 })
  ),
  '7s6': startWith('Cold start, 600 ms round trip, over Tailscale', 'tailscale', (lab) =>
    lab.network.cable('home', { delay: 290.5, mbit: 100 })
  ),
  '7w': andStays(
    startWith('Cold start, 300 ms round trip, over Tailscale', 'tailscale', (lab) =>
      lab.network.cable('home', { delay: 140.5, mbit: 100 })
    )
  ),
  '7e': startWith('Cold start, 300 ms round trip, over Easy Connect', 'easyConnect', (lab) =>
    lab.network.cable('home', { delay: 140.5, mbit: 100 })
  ),
  '7o': startWith('Cold start, 300 ms round trip, paired through Easy Connect only', 'easyConnectOnly', (lab) =>
    lab.network.cable('home', { delay: 140.5, mbit: 100 })
  ),
  '8a': startWith('Cold start, 3% loss each way, over Tailscale', 'tailscale', (lab) =>
    lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 3 })
  ),
  '8b': startWith('Cold start, 10% loss each way, over Tailscale', 'tailscale', (lab) =>
    lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 10 })
  ),
  '8w': andStays(
    startWith('Cold start, 10% loss each way, over Tailscale', 'tailscale', (lab) =>
      lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 10 })
    )
  ),
  '8e': startWith('Cold start, 10% loss each way, over Easy Connect', 'easyConnect', (lab) =>
    lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 10 })
  ),
  '9': startWith('Cold start, 400 kbit/s, over Tailscale', 'tailscale', (lab) =>
    lab.network.cable('wifi', { delay: 25, mbit: 0.4 })
  ),
  '9o': otherChat('Another long chat opened at 400 kbit/s; the connection must hold', (lab) =>
    lab.network.cable('wifi', { delay: 25, mbit: 0.4 })
  ),
  '7a': tapWhileAhead('600 ms round trip: a chat tapped while rows are read ahead', 'asks', 3850, (lab) =>
    lab.slowLine(600)
  ),
  '7b': tapWhileAhead('600 ms round trip: a chat tapped while a whole chat is read ahead', 'whole', 12_000, (lab) =>
    lab.slowLine(600)
  ),
  '9a': tapWhileAhead('400 kbit/s and 300 ms: a chat tapped while rows are read ahead', 'asks', 1700, slowWay),
  '1a': tapWhileAhead(
    '30 ms and no limit on the speed: a chat tapped while rows are read ahead',
    'asks',
    2700,
    () => undefined
  ),
  '1b': tapWhileAhead(
    '30 ms and no limit on the speed: a chat tapped while a whole chat is read ahead',
    'whole',
    2800,
    () => undefined,
    { waits: 7500 }
  ),
  '3a': tapWhileAhead('3 Mbit/s and 100 ms: a chat tapped while rows are read ahead', 'asks', 3100, fairWay),
  '3b': tapWhileAhead('3 Mbit/s and 100 ms: a chat tapped while a whole chat is read ahead', 'whole', 7500, fairWay),
  '3c': tapWhileAhead('3 Mbit/s and 100 ms: a chat opened between two other tabs', 'nothing', 7500, fairWay, {
    threeTabs: true,
  }),
  '9f': tapWhileAhead('400 kbit/s and 300 ms: a chat tapped 1.7 s after the list', 'nothing', 1700, slowWay),
  '9n': tapWhileBesideReads,
  '9z': tapWhileAhead(
    '200 kbit/s and 300 ms: the connection goes silent 6 s after the tap',
    'nothing',
    7500,
    slowerWay,
    {
      dies: 6000,
    }
  ),
  '9x': tapWhileAhead(
    '400 kbit/s and 300 ms: the connection goes silent 1.5 s after the tap',
    'nothing',
    7500,
    slowWay,
    {
      dies: 1500,
    }
  ),
  '9y': tapWhileAhead(
    '400 kbit/s and 300 ms: the connection goes silent 3.3 s after the tap',
    'nothing',
    7500,
    slowWay,
    {
      dies: 3300,
    }
  ),
  '9e': tapWhileAhead('400 kbit/s and 300 ms: a chat tapped while the line is tried', 'asks', 1800, slowWay, {
    waits: 5000,
  }),
  '9v': tapWhileAhead(
    '400 kbit/s and 300 ms: a tap right behind the first messages that try the line',
    'asks',
    4500,
    slowWay,
    {
      waits: 9000,
    }
  ),
  '9w': tapWhileAhead(
    '200 kbit/s and 300 ms: a tap right behind the first messages that try the line',
    'asks',
    4500,
    slowerWay,
    {
      waits: 9000,
    }
  ),
  '9d': tapWhileAhead('400 kbit/s and 300 ms: three tabs and somebody who keeps writing', 'nothing', 7500, slowWay, {
    threeTabs: true,
    writes: true,
  }),
  '8m': tapWhileAhead(
    '1.2 Mbit/s and 100 ms: a chat tapped while another is loaded ahead',
    'loads',
    3400,
    middlingWay,
    { waits: 7500 }
  ),
  '8n': tapWhileAhead('1.2 Mbit/s and 100 ms: a chat opened between two other tabs', 'nothing', 7500, middlingWay, {
    threeTabs: true,
  }),
  '1c': tapWhileAhead(
    '30 ms and no limit on the speed: a chat opened between two other tabs',
    'nothing',
    7500,
    () => undefined,
    { threeTabs: true }
  ),
  '25a': listAfter(75_000, 'easyConnectOnly'),
  '25b': listAfter(1_200_000, 'easyConnectOnly'),
  '25c': newLongChat(0, 'easyConnectOnly'),
  '25d': newLongChat(3_600_000, 'easyConnectOnly'),
  '25e': newLongChat(0, 'easyConnectOnly', { then: 'writes' }),
  '25f': newLongChat(0, 'easyConnectOnly', { before: 'secondsAgo' }),
  '25g': newLongChat(0, 'easyConnectOnly', { before: 'minuteAgo' }),
  // Whether the long chat loads once or twice where that costs seconds.
  '26a': newLongChat(0, 'easyConnectOnly', { line: SLOW, before: 'secondsAgo' }),
  '26b': newLongChat(0, 'easyConnectOnly', { line: SLOW, before: 'minuteAgo' }),
  '26c': newLongChat(0, 'easyConnectOnly', { line: MIDDLING, before: 'secondsAgo' }),
  '26d': newLongChat(0, 'easyConnectOnly', { line: MIDDLING, before: 'minuteAgo' }),
  '26e': newLongChat(0, 'easyConnectOnly', { line: SLOW, before: 'minuteAgo', then: 'writesMeanwhile' }),
  '26f': newLongChat(0, 'easyConnectOnly', { line: SLOW, before: 'minuteAgo', then: 'dies' }),
  '26g': newLongChat(0, 'easyConnectOnly', { line: SLOW, before: 'minuteAgo', then: 'diesEarly' }),
  '25at': listAfter(75_000, 'threeComputers'),
  '25bt': listAfter(1_200_000, 'threeComputers'),
  '25ct': newLongChat(0, 'tailscale'),
  '25dt': newLongChat(3_600_000, 'tailscale'),
  '9c': tapWhileAhead('400 kbit/s and 300 ms: a chat opened between two other tabs', 'nothing', 7500, slowWay, {
    threeTabs: true,
  }),
  '9b': tapWhileAhead('400 kbit/s and 300 ms: a chat tapped while a whole chat is read ahead', 'whole', 7500, slowWay),
  '9t': startWith('Cold start, Tailscale alone at 100 kbit/s, Easy Connect fast', 'tailscale', (lab) =>
    lab.slowTailscale(0.1)
  ),
  '9p': slowFile(
    'A 3 MB picture loads in the open chat at 400 kbit/s and 300 ms, the list read beside it',
    pictureDown
  ),
  '9pm': {
    title: 'A message sent while a 3 MB picture loads in the open chat, at 400 kbit/s and 300 ms',
    route: 'tailscale',
    async run(lab, phone, sent) {
      await chatOpen(lab, phone);
      slowWay(lab);
      const from = Date.now();
      const picture = pictureDown(lab, phone);
      await Bun.sleep(5000);
      const sendAccepted = await send(lab, phone, sent);
      return { sendAccepted, ...(await picture), ...noticed(phone, from) };
    },
  },
  '9u': slowFile(
    'A 1 MB picture goes up at 400 kbit/s and 300 ms, in pieces to a Linux computer, the list read beside it',
    pictureUp
  ),
  '9um': slowFile(
    'A 1 MB picture goes up at 400 kbit/s and 300 ms, in one go as to a Mac, the list read beside it',
    async (lab, phone) => {
      lab.computer.saysMac(true);
      return pictureUp(lab, phone);
    }
  ),
  '9l': slowList('The list alone, Tailscale at 100 kbit/s, Easy Connect fast', false, (lab) => lab.slowTailscale(0.1)),
  '9lt': slowList('A terminal opened while the list loads, Tailscale at 100 kbit/s, Easy Connect fast', true, (lab) =>
    lab.slowTailscale(0.1)
  ),
  '9s': slowList('The list alone, Tailscale at 30 kbit/s, Easy Connect fast', false, (lab) => lab.slowTailscale(0.03)),
  '9st': slowList('A terminal opened while the list loads, Tailscale at 30 kbit/s, Easy Connect fast', true, (lab) =>
    lab.slowTailscale(0.03)
  ),
  '9h': slowList('The list alone, everything at 400 kbit/s and 300 ms', false, slowWay),
  '9ht': slowList('A terminal opened while the list loads, everything at 400 kbit/s and 300 ms', true, slowWay),
  '10': breakWith('Computer off for 15 s, then on again', 'tailscale', async (lab) => {
    lab.network.cable('office', { delay: 7.5, loss: 100 });
    await lab.computer.stopAll();
    await Bun.sleep(15_000);
    lab.network.usual('office');
    lab.computer.startSshd();
    await lab.computer.startServer();
    return Date.now();
  }),
  // The app's connections are about 2 s old here, and it doesn't ask for such a young one at once (inventory/summaryStream.ts in the app).
  '11': breakWith('gxserver restarts', 'tailscale', restart),
  '11l': breakWith('gxserver restarts, with the chat open for 10 s already', 'tailscale', restart, 10_000),
  '11h': breakWith("Easy Connect's helper on the computer dies and is started again", 'easyConnect', async (lab) => {
    lab.computer.killHelper();
    return Date.now();
  }),
  '12': startWith('Cold start over Easy Connect, the preferred relay is down', 'easyConnect', (lab) =>
    lab.network.cable('relay1', { delay: 3, loss: 100 })
  ),
  '12d': on(
    (lab) => lab.blockUdp(),
    breakWith(
      "The phone's link to the relay dies silently with a chat open; UDP blocked, so there is no other way",
      'easyConnect',
      async (lab) => {
        lab.relayLinksDie();
        return Date.now();
      }
    )
  ),
  '13': startWith('Cold start over Easy Connect, UDP blocked', 'easyConnect', (lab) => lab.blockUdp()),
  '14': {
    title: 'Cold start with four computers, two of them silent',
    route: 'fourComputers',
    async run(lab, phone, sent) {
      lab.silenceTwo();
      const times = coldStart(lab, phone, sent);
      const { at: from } = await phone.event('app.start', 30);
      const secondList = await after(phone, 'list.live:3', from);
      return { ...(await times), secondList };
    },
  },
  '15': startWith('Cold start over Easy Connect, UDP packets above 1280 bytes vanish', 'easyConnect', udpLimit),
  '15d': otherChat(
    'Another chat opened over Easy Connect with a direct path, where from then on UDP packets above 1280 bytes vanish',
    async (lab, phone) => {
      await goneDirect(phone);
      lab.dropAbove(1280);
    },
    'easyConnect',
    (lab) => lab.fitTcp(1280)
  ),
  '15s': {
    title: 'Cold start over Tailscale, which signs in and from then on loses UDP packets above 1280 bytes',
    route: 'tailscale',
    async run(lab, phone, sent) {
      lab.fitTcp(1280);
      const times = coldStart(lab, phone, sent);
      await phone.event('connected', 30);
      lab.dropAbove(1280);
      return times;
    },
  },
  '15t': startWith('Cold start over Tailscale, UDP packets above 1280 bytes vanish', 'tailscale', udpLimit),
  '15x': startWith('Cold start over Easy Connect, all packets above 1280 bytes vanish, TCP too', 'easyConnect', (lab) =>
    lab.dropAbove(1280)
  ),
  '16': otherChat('Another chat opened while connected', () => undefined),
  '17': startWith('Cold start, the computer very busy', 'tailscale', (lab) => lab.computer.busy(true)),
  '18': breakWith('Wi-Fi carries nothing for 5 s, then again, three times', 'tailscale', async (lab, phone, sent) => {
    let back = 0;
    for (let round = 0; round < 3; round++) {
      lab.wifi(phone, false);
      sendBlind(lab, phone, sent);
      await Bun.sleep(5000);
      back = lab.wifi(phone, true);
      await Bun.sleep(round === 2 ? 0 : 5000);
    }
    return back;
  }),
  '18d': breakWith(
    'No network at all for 5 s, then back, three times, each time with another address, so what was connected stays dead',
    'tailscale',
    async (lab, phone, sent) => {
      let back = 0;
      for (let round = 0; round < 3; round++) {
        lab.killConnections(false);
        lab.noNetwork(phone, true, true);
        sendBlind(lab, phone, sent);
        await Bun.sleep(5000);
        back = lab.noNetwork(phone, false, false);
        await Bun.sleep(round === 2 ? 0 : 5000);
      }
      return back;
    }
  ),
  '24a': airplane([3000], 'tailscale', false),
  '24b': airplane([8000], 'tailscale', false),
  '24c': airplane(SHORT, 'tailscale', true),
  '24d': airplane(LONG, 'tailscale', true),
  '24e': airplane(SHORT, 'addressOnly', true),
  '24f': airplane(LONG, 'addressOnly', true),
  '18r': lostAnswer(
    'The answer to a sent message is lost; Retry where the phone then says "Not sent"',
    async (phone, text) => {
      // The person looks, and taps Retry if it still says so.
      await Bun.sleep(3000);
      const promptId = notSent(phone, text);
      if (promptId !== undefined) phone.tell('retry', { promptId });
    }
  ),
  '18q': lostAnswer('The answer to a sent message is lost, and nobody touches it afterwards', async () => undefined),
  '18f25': silentFor(25),
  '18f60': silentFor(60),
  '18f100': silentFor(100),
  '19': startWith('Cold start, server alive but its slow work stuck', 'tailscale', (lab) => lab.computer.stuck(true)),
  '20': startWith("Cold start, the server's database locked by another program", 'tailscale', (lab) =>
    lab.computer.databaseLocked(true)
  ),
  '21': {
    title: 'The agent writes a line into the open chat, over Tailscale; the median of nine lines',
    route: 'tailscale',
    async run(lab, phone) {
      await chatOpen(lab, phone);
      const times: number[] = [];
      while (times.length < 9) {
        const answer = lab.marker('answer');
        phone.tell('watch', { answer });
        // Not in step with a server that looks at the file once a second.
        await Bun.sleep(700 + Math.random() * 1000);
        const from = Date.now();
        lab.computer.appendAnswer(lab.chat, `One more line: ${answer}`);
        const shown = await after(phone, 'chat.live', from);
        if (shown === null) return { chatFresh: null };
        times.push(shown);
      }
      return { chatFresh: times.sort((a, b) => a - b)[4]! };
    },
  },
};

async function moveToCellular(
  lab: Lab,
  phone: Phone,
  sent: string[],
  tailscaleFollowsMs = TAILSCALE_FOLLOWS_MS,
  direct = false,
  mobileLaterMs = 0
): Promise<Measures> {
  await chatOpen(lab, phone);
  if (direct) await goneDirect(phone);
  const from = Date.now();
  lab.toCellular(phone, tailscaleFollowsMs, mobileLaterMs);
  const { title, answer } = lab.change();
  phone.tell('watch', { title, answer });
  // The person goes on writing: this message is already on its way when the phone has not noticed yet.
  const sendAccepted = send(lab, phone, sent);
  const [listFresh, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
  return { ...noticed(phone, from), listFresh, chatFresh, sendAccepted: await sendAccepted };
}

/**
 * The same on a phone that was paired through Easy Connect alone. Only there an app reaches the server straight through its
 * tunnel, chats included; a computer with an address of its own is always reached through SSH, over Easy Connect as well.
 */
for (const name of ['1b', '1c', '4a', '4c', '4u', '8e', '8m', '9b', '9c', '9f', '9v', '9z', '12', '13']) {
  const one = cases[name]!;
  cases[`${name}o`] = { ...one, title: `${one.title}; paired through Easy Connect only`, route: 'easyConnectOnly' };
}

export const CASES: Readonly<Record<string, Case>> = cases;
/** Cases in their own order, not JavaScript's. */
export const NAMES = Object.keys(cases).sort((a, b) => a.localeCompare(b, 'en', { numeric: true }));

export async function runCase(lab: Lab, name: string): Promise<Outcome> {
  const { route, kept, unpaired, run } = CASES[name]!;
  let phone = unpaired ? await lab.unpaired() : await lab.phone(route, kept && (await lab.keptButChanged(route, kept)));
  const sent: string[] = [];
  const captures = await lab.capture(phone);
  const before = lab.network.counters();
  let done = false;
  try {
    const times = await run(lab, phone, sent);
    phone = phone.next ?? phone;
    const { sent: up, received: down, packets } = lab.network.counters();
    // A copy sent again would come shortly after the first.
    await Bun.sleep(1500);
    const received = lab.computer.received();
    const arrived = received.map(({ text }) => sent.findIndex((one) => text.includes(one))).filter((at) => at >= 0);
    // The way there alone, for the last message; `sendAccepted` has the way back and the server's own wait in it.
    const tap = phone.reports.findLast(({ event, text }) => event === 'send' && text === sent.at(-1))?.at;
    const there = received.find(({ text }) => text.includes(sent.at(-1)!))?.at;
    if (tap !== undefined) times.messageThere = there === undefined ? null : there - tap;
    const back = phone.reports.find(
      ({ event, at, text }) =>
        event === 'returned' && tap !== undefined && at >= tap && String(text).includes(sent.at(-1)!)
    )?.at;
    if (back !== undefined) times.messageBack = back - tap!;
    // The old connection may go on beside the new one, so its end ("drop noticed") does not say when the app began to help itself.
    const broken = phone.brokenAt ?? Infinity;
    const dial = phone.reports.find(({ event, at }) => event === 'dial' && at >= broken)?.at;
    if (dial !== undefined && phone.reports.some(({ event, at }) => event === 'connected' && at < broken))
      times.newDial = dial - broken;
    phone.tell('state');
    const { failures } = await phone.event('state', 10);
    if (failures.length > 0) throw new Error(`The app's screens failed: ${failures[0]}`);
    // The folder of a phone that waited in vain, or whose threads did, is kept.
    done = !phone.locked() && !Object.values(times).includes(null);
    // Texts the app put back into the chat box; one that arrived as well stands in two places, and the person sends it again.
    const returned = sent.filter((one) => wasReturned(phone, one));
    const unsent = sent.filter((one) => notSent(phone, one) !== undefined);
    const came = (texts: string[]) => texts.filter((one) => arrived.includes(sent.indexOf(one))).length;
    return {
      times,
      phone: basename(phone.folder),
      tooLarge: lab.tooLarge(),
      replaced: phone.replaced(),
      faults: phone.faults,
      secondKey: phone.hasSecondKey(),
      notices: phone.reports.filter(({ event }) => event === 'notice').map(({ title }) => String(title)),
      sentBytes: up - before.sent,
      receivedBytes: down - before.received,
      packets: packets - before.packets,
      messages: {
        sent: sent.length,
        arrived: new Set(arrived).size,
        inOrder: arrived.every((at, i) => i === 0 || at >= arrived[i - 1]!),
        twice: arrived.length - new Set(arrived).size,
        returned: returned.length,
        both: came(returned),
        notSent: unsent.length,
        notSentArrived: came(unsent),
      },
    };
  } catch (error) {
    if ([phone, phone.next].some((one) => one?.locked()))
      throw new Error(
        `the phone's native threads wait for each other for good; ${error instanceof Error ? error.message : String(error)}`
      );
    throw error;
  } finally {
    for (const one of captures) one.kill();
    await phone.stop();
    await phone.next?.stop();
    await lab.computer.stuck(false);
    await lab.computer.databaseLocked(false);
    lab.computer.busy(false);
    lab.computer.agentWorks(false);
    lab.computer.saysMac(false);
    if (done) lab.forget(phone);
  }
}
