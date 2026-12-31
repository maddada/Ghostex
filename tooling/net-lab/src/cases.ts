/** The cases: what happens to the phone, and which moments count. Times are in milliseconds from the case's own start. */
import { createHash, randomBytes } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { basename, join } from 'node:path';

import { TAILSCALE_FOLLOWS_MS, type Lab, type Route } from './lab';
import type { Phone } from './phone';

export type Measures = Record<string, number | null>;
export type Outcome = { times: Measures; phone: string; roundTrips?: number; tooLarge?: number; replaced?: number; sentBytes: number; receivedBytes: number; packets: number; messages: { sent: number; arrived: number; inOrder: boolean; twice: number; returned?: number; both?: number; notSent?: number; notSentArrived?: number } };
type Case = { title: string; route: Route; run(lab: Lab, phone: Phone, sent: string[]): Promise<Measures> };

/** After this long a person has given up; a run says so with null. */
const LIMIT = 60;

/** `event` in milliseconds after `from`; null when it never came. */
async function after(phone: Phone, event: string, from: number, seconds = LIMIT): Promise<number | null> {
  const report = await phone.maybe(event, seconds, from);
  return report === null ? null : report.at - from;
}

/** The app put this text back into the chat box. */
const wasReturned = (phone: Phone, text: string): boolean => phone.reports.some((one) => one.event === 'returned' && String(one.text).includes(text));

/** The id Retry goes by while this message says "Not sent" in the chat (gx-chat-core, composer/delivery.rs). */
function notSent(phone: Phone, text: string): string | undefined {
  const last = phone.reports.findLast((one) => one.event === 'row' && one.text === text);
  return (last?.rows as string[] | undefined)?.find((row) => row.startsWith('failed unsent:'))?.slice('failed '.length);
}

/** Writes a message: until it stands in the conversation the computer has, as the phone shows it. */
async function send(lab: Lab, phone: Phone, sent: string[]): Promise<number | null> {
  const text = lab.marker('message');
  sent.push(text);
  const from = Date.now();
  phone.tell('send', { text });
  const { at } = await phone.event('send', 10, from);
  let until = Date.now() + LIMIT * 1000;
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
  const [listFresh, chatSaved, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.painted', tap), after(phone, 'chat.live', from)]);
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
    if (tries === 60) throw new Error(`Easy Connect found no direct path within 30 s; see ${phone.folder}/phone.bridge`);
    await Bun.sleep(500);
  }
  await Bun.sleep(1500);
}

/** The phone is put away for `ms` while something new comes on the computer: the new answer. */
async function sleep(lab: Lab, phone: Phone, ms: number, dead: boolean): Promise<string> {
  phone.tell('background');
  await Bun.sleep(1000);
  phone.freeze();
  if (dead) lab.killConnections();
  const { title, answer } = lab.change();
  // The phone sleeps for a few real seconds; only its own clocks are told the rest.
  const real = Math.min(ms, 10_000) - 1000;
  await Bun.sleep(real);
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
    const [listFresh, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
    return { ...noticed(phone, from), listFresh, chatFresh, sendAccepted: await send(lab, phone, sent) };
  },
});

/** Connected with one chat open; then a tap on the other, which this phone never showed before. */
const otherChat = (title: string, spoil: (lab: Lab, phone: Phone) => unknown, route: Route = 'tailscale', first: (lab: Lab) => void = () => undefined): Case => ({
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
    const [chatSaved, chatFresh] = await Promise.all([after(phone, 'chat.painted', tap), after(phone, 'chat.live', tap)]);
    const sendAccepted = await send(lab, phone, sent);
    return { ...noticed(phone, tap), chatSaved, chatFresh, sendAccepted };
  },
});

/** When the app heard that its connection had ended; nothing when it never did, because it went on over the same one. */
function noticed(phone: Phone, from: number): Measures {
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
const breakWith = (title: string, route: Route, spoil: (lab: Lab, phone: Phone, sent: string[]) => Promise<number>): Case => ({
  title,
  route,
  async run(lab, phone, sent) {
    await chatOpen(lab, phone);
    phone.tell('watch');
    const broken = Date.now();
    const from = await spoil(lab, phone, sent);
    const drop = noticed(phone, broken);
    phone.tell('watch', lab.change());
    const [listFresh, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
    return { ...drop, listFresh, chatFresh, sendAccepted: await send(lab, phone, sent) };
  },
});

/** Writes without waiting; the case's end checks that it arrived once and in order. */
function sendBlind(lab: Lab, phone: Phone, sent: string[]): void {
  const text = lab.marker('message');
  sent.push(text);
  phone.tell('send', { text });
}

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
const photo = (bytes: number): Buffer => Buffer.concat([Buffer.from('89504e470d0a1a0a', 'hex'), randomBytes(bytes - 8)]);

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
    if (there !== createHash('sha256').update(bytes).digest('hex')) throw new Error(`The file that arrived in ${path} is not the one that was sent`);
  }
  return { uploadDone };
};

const slowWay = (lab: Lab) => lab.network.cable('wifi', { delay: 137, mbit: 0.4 });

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
    for (let waited = 0; waited < 90 && notSent(phone, text) === undefined && !wasReturned(phone, text); waited++) await Bun.sleep(1000);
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
  '2': { title: 'Cold start over Easy Connect', route: 'easyConnect', run: coldStart },
  '2o': { title: 'Cold start, a computer paired through Easy Connect only', route: 'easyConnectOnly', run: coldStart },
  '3': startWith('Cold start, Tailscale on but the computer silent there, Easy Connect works', 'tailscale', (lab) => lab.tailscaleSilent()),
  '4a': away(10_000, true, 'tailscale'),
  '4b': away(10_000, false, 'tailscale'),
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
      const [listFresh, chatSaved, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.painted', from), after(phone, 'chat.live', from)]);
      return { ...noticed(phone, from), listFresh, chatSaved, chatFresh, sendAccepted: await send(lab, phone, sent) };
    },
  },
  '5': {
    title: 'Wi-Fi to mobile data with a chat open, over Tailscale',
    route: 'tailscale',
    run: moveToCellular,
  },
  '5e': { title: 'Wi-Fi to mobile data with a chat open, over Easy Connect, still on the relay', route: 'easyConnect', run: moveToCellular },
  '5d': { title: 'Wi-Fi to mobile data with a chat open, over Easy Connect with a direct path', route: 'easyConnect', run: (lab, phone, sent) => moveToCellular(lab, phone, sent, undefined, true) },
  '5em': {
    title: 'Wi-Fi to mobile data with a chat open over Easy Connect, still on the relay; three more computers over Tailscale',
    route: 'fourComputers',
    run(lab, phone, sent) {
      lab.tailscaleSilent();
      return moveToCellular(lab, phone, sent);
    },
  },
  '5m': { title: 'Wi-Fi to mobile data with a chat open, four computers on the phone', route: 'fourComputers', run: moveToCellular },
  '5o': { title: 'Wi-Fi to mobile data with a chat open, paired through Easy Connect only, still on the relay', route: 'easyConnectOnly', run: moveToCellular },
  '5od': { title: 'Wi-Fi to mobile data with a chat open, paired through Easy Connect only, with a direct path', route: 'easyConnectOnly', run: (lab, phone, sent) => moveToCellular(lab, phone, sent, undefined, true) },
  '5s': { title: 'Wi-Fi to mobile data with a chat open, over Tailscale, which follows after 2 s', route: 'tailscale', run: (lab, phone, sent) => moveToCellular(lab, phone, sent, 2 * TAILSCALE_FOLLOWS_MS) },
  '6': breakWith('No network for 20 s, then back', 'tailscale', async (lab, phone, sent) => {
    lab.wifi(phone, false);
    await Bun.sleep(5000);
    sendBlind(lab, phone, sent);
    await Bun.sleep(15_000);
    return lab.wifi(phone, true);
  }),
  '7': startWith('Cold start, 300 ms round trip, over Tailscale', 'tailscale', (lab) => lab.network.cable('home', { delay: 140.5, mbit: 100 })),
  '7e': startWith('Cold start, 300 ms round trip, over Easy Connect', 'easyConnect', (lab) => lab.network.cable('home', { delay: 140.5, mbit: 100 })),
  '7o': startWith('Cold start, 300 ms round trip, paired through Easy Connect only', 'easyConnectOnly', (lab) => lab.network.cable('home', { delay: 140.5, mbit: 100 })),
  '8a': startWith('Cold start, 3% loss each way, over Tailscale', 'tailscale', (lab) => lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 3 })),
  '8b': startWith('Cold start, 10% loss each way, over Tailscale', 'tailscale', (lab) => lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 10 })),
  '8e': startWith('Cold start, 10% loss each way, over Easy Connect', 'easyConnect', (lab) => lab.network.cable('wifi', { delay: 2, mbit: 200, loss: 10 })),
  '9': startWith('Cold start, 400 kbit/s, over Tailscale', 'tailscale', (lab) => lab.network.cable('wifi', { delay: 25, mbit: 0.4 })),
  '9o': otherChat('Another long chat opened at 400 kbit/s; the connection must hold', (lab) => lab.network.cable('wifi', { delay: 25, mbit: 0.4 })),
  '9t': startWith('Cold start, Tailscale alone at 100 kbit/s, Easy Connect fast', 'tailscale', (lab) => lab.slowTailscale(0.1)),
  '9p': slowFile('A 3 MB picture loads in the open chat at 400 kbit/s and 300 ms, the list read beside it', pictureDown),
  '9u': slowFile('A 1 MB picture goes up at 400 kbit/s and 300 ms, in pieces to a Linux computer, the list read beside it', pictureUp),
  '9um': slowFile('A 1 MB picture goes up at 400 kbit/s and 300 ms, in one go as to a Mac, the list read beside it', async (lab, phone) => {
    lab.computer.saysMac(true);
    return pictureUp(lab, phone);
  }),
  '9l': slowList('The list alone, Tailscale at 100 kbit/s, Easy Connect fast', false, (lab) => lab.slowTailscale(0.1)),
  '9lt': slowList('A terminal opened while the list loads, Tailscale at 100 kbit/s, Easy Connect fast', true, (lab) => lab.slowTailscale(0.1)),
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
  '11': breakWith('gxserver restarts', 'tailscale', async (lab) => {
    await lab.computer.stopServer();
    await lab.computer.startServer();
    return Date.now();
  }),
  '12': startWith('Cold start over Easy Connect, the preferred relay is down', 'easyConnect', (lab) => lab.network.cable('relay1', { delay: 3, loss: 100 })),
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
  '15d': otherChat('Another chat opened over Easy Connect with a direct path, where from then on UDP packets above 1280 bytes vanish', async (lab, phone) => {
    await goneDirect(phone);
    lab.dropAbove(1280);
  }, 'easyConnect', (lab) => lab.fitTcp(1280)),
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
  '15x': startWith('Cold start over Easy Connect, all packets above 1280 bytes vanish, TCP too', 'easyConnect', (lab) => lab.dropAbove(1280)),
  '16': otherChat('Another chat opened while connected', () => undefined),
  '17': startWith('Cold start, the computer very busy', 'tailscale', (lab) => lab.computer.busy(true)),
  '18': breakWith('Network gone and back every 5 s for 30 s', 'tailscale', async (lab, phone, sent) => {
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
  '18r': lostAnswer('The answer to a sent message is lost; Retry where the phone then says "Not sent"', async (phone, text) => {
    // The person looks, and taps Retry if it still says so.
    await Bun.sleep(3000);
    const promptId = notSent(phone, text);
    if (promptId !== undefined) phone.tell('retry', { promptId });
  }),
  '18q': lostAnswer('The answer to a sent message is lost, and nobody touches it afterwards', async () => undefined),
  '19': startWith('Cold start, server alive but its slow work stuck', 'tailscale', (lab) => lab.computer.stuck(true)),
  '20': startWith("Cold start, the server's database locked by another program", 'tailscale', (lab) => lab.computer.databaseLocked(true)),
};

async function moveToCellular(lab: Lab, phone: Phone, sent: string[], tailscaleFollowsMs = TAILSCALE_FOLLOWS_MS, direct = false): Promise<Measures> {
  await chatOpen(lab, phone);
  if (direct) await goneDirect(phone);
  const from = Date.now();
  lab.toCellular(phone, tailscaleFollowsMs);
  const { title, answer } = lab.change();
  phone.tell('watch', { title, answer });
  // The person goes on writing: this message is already on its way when the phone has not noticed yet.
  const sendAccepted = send(lab, phone, sent);
  const [listFresh, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
  return { ...noticed(phone, from), listFresh, chatFresh, sendAccepted: await sendAccepted };
}

export const CASES: Readonly<Record<string, Case>> = cases;
/** Cases in their own order, not JavaScript's. */
export const NAMES = Object.keys(cases).sort((a, b) => a.localeCompare(b, 'en', { numeric: true }));

export async function runCase(lab: Lab, name: string): Promise<Outcome> {
  const { route, run } = CASES[name]!;
  const phone = await lab.phone(route);
  const sent: string[] = [];
  const before = lab.network.counters();
  let done = false;
  try {
    const times = await run(lab, phone, sent);
    const { sent: up, received: down, packets } = lab.network.counters();
    // A copy sent again would come shortly after the first.
    await Bun.sleep(1500);
    const arrived = lab.computer.received().map(({ text }) => sent.findIndex((one) => text.includes(one))).filter((at) => at >= 0);
    phone.tell('state');
    const { failures } = await phone.event('state', 10);
    if (failures.length > 0) throw new Error(`The app's screens failed: ${failures[0]}`);
    // The folder of a phone that waited in vain is kept.
    done = !Object.values(times).includes(null);
    // Texts the app put back into the chat box; one that arrived as well stands in two places, and the person sends it again.
    const returned = sent.filter((one) => wasReturned(phone, one));
    const unsent = sent.filter((one) => notSent(phone, one) !== undefined);
    const came = (texts: string[]) => texts.filter((one) => arrived.includes(sent.indexOf(one))).length;
    return {
      times,
      phone: basename(phone.folder),
      tooLarge: lab.tooLarge(),
      replaced: phone.replaced(),
      sentBytes: up - before.sent, receivedBytes: down - before.received, packets: packets - before.packets,
      messages: { sent: sent.length, arrived: new Set(arrived).size, inOrder: arrived.every((at, i) => i === 0 || at >= arrived[i - 1]!), twice: arrived.length - new Set(arrived).size, returned: returned.length, both: came(returned), notSent: unsent.length, notSentArrived: came(unsent) },
    };
  } finally {
    await phone.stop();
    await lab.computer.stuck(false);
    await lab.computer.databaseLocked(false);
    lab.computer.busy(false);
    lab.computer.saysMac(false);
    if (done) lab.forget(phone);
  }
}
