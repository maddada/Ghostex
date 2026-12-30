/** The cases: what happens to the phone, and which moments count. Times are in milliseconds from the case's own start. */
import type { Lab, Route } from './lab';
import type { Phone } from './phone';

export type Measures = Record<string, number | null>;
export type Outcome = { times: Measures; roundTrips?: number; sentBytes: number; receivedBytes: number; packets: number; messages: { sent: number; arrived: number; inOrder: boolean; twice: number } };
type Case = { title: string; route: Route; run(lab: Lab, phone: Phone, sent: string[]): Promise<Measures> };

/** After this long a person has given up; a run says so with null. */
const LIMIT = 60;

/** `event` in milliseconds after `from`; null when it never came. */
async function after(phone: Phone, event: string, from: number, seconds = LIMIT): Promise<number | null> {
  const report = await phone.maybe(event, seconds, from);
  return report === null ? null : report.at - from;
}

/** Writes a message: until it stands in the conversation the computer has, as the phone shows it. */
async function send(lab: Lab, phone: Phone, sent: string[]): Promise<number | null> {
  const text = lab.marker('message');
  sent.push(text);
  const from = Date.now();
  phone.tell('send', { text });
  const { at } = await phone.event('send', 10, from);
  return after(phone, `inChat:${text}`, at);
}

/** The app starts from nothing: the list, then a tap on the chat as soon as the list is there, then a message. */
async function coldStart(lab: Lab, phone: Phone, sent: string[]): Promise<Measures> {
  const { title, answer } = lab.change();
  phone.tell('watch', { title });
  phone.tell('start');
  const { at: from } = await phone.event('app.start', 30);
  const listSaved = await after(phone, 'list.painted', from);
  phone.tell('open', { chat: lab.chat, marker: answer });
  const { at: tap } = await phone.event('chat.open', 10, from);
  const [listFresh, chatSaved, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.painted', tap), after(phone, 'chat.live', from)]);
  return { listSaved, listFresh, chatSaved, chatFresh, sendAccepted: await send(lab, phone, sent) };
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

const away = (ms: number, dead: boolean, route: Route): Case => ({
  title: `Back in front after ${ms < 60_000 ? `${ms / 1000} s` : ms < 3_600_000 ? `${ms / 60_000} min` : '1 h'}, old connection ${dead ? 'silently dead' : 'still alive'}`,
  route,
  async run(lab, phone, sent) {
    await chatOpen(lab, phone);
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
    const told = Date.now();
    phone.tell('active');
    const { at: from } = await phone.event('app.resume', 10, told);
    const [listFresh, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
    return { listFresh, chatFresh, sendAccepted: await send(lab, phone, sent) };
  },
});

const cases: Record<string, Case> = {
  '1': { title: 'Cold start, good Wi-Fi, over Tailscale', route: 'tailscale', run: coldStart },
  '2': { title: 'Cold start over Easy Connect', route: 'easyConnect', run: coldStart },
  '4a': away(10_000, true, 'tailscale'),
  '4b': away(10_000, false, 'tailscale'),
  '4c': away(300_000, true, 'tailscale'),
  '4d': away(300_000, false, 'tailscale'),
  '4e': away(3_600_000, true, 'tailscale'),
  '4f': away(3_600_000, false, 'tailscale'),
  '5': {
    title: 'Wi-Fi to mobile data with a chat open, over Tailscale',
    route: 'tailscale',
    run: moveToCellular,
  },
  '5e': { title: 'Wi-Fi to mobile data with a chat open, over Easy Connect', route: 'easyConnect', run: moveToCellular },
};

async function moveToCellular(lab: Lab, phone: Phone, sent: string[]): Promise<Measures> {
  await chatOpen(lab, phone);
  const from = Date.now();
  lab.toCellular(phone);
  const { title, answer } = lab.change();
  phone.tell('watch', { title, answer });
  // The person goes on writing: this message is already on its way when the phone has not noticed yet.
  const sendAccepted = send(lab, phone, sent);
  const [listFresh, chatFresh] = await Promise.all([after(phone, 'list.fresh', from), after(phone, 'chat.live', from)]);
  return { listFresh, chatFresh, sendAccepted: await sendAccepted };
}

export const CASES: Readonly<Record<string, Case>> = cases;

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
    done = true;
    return {
      times,
      sentBytes: up - before.sent, receivedBytes: down - before.received, packets: packets - before.packets,
      messages: { sent: sent.length, arrived: new Set(arrived).size, inOrder: arrived.every((at, i) => i === 0 || at >= arrived[i - 1]!), twice: arrived.length - new Set(arrived).size },
    };
  } finally {
    await phone.stop();
    if (done) lab.forget(phone);
  }
}
