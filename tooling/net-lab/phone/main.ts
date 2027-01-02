/**
 * The person with the phone: starts the app, looks at the list, opens a chat, writes, puts the phone away, and says when
 * each thing was there. Commands come as lines of JSON on stdin, what happened goes out the same way. Every time is
 * this computer's own clock, also while the app is told that hours have passed.
 */
import { own as bun } from './environment';
import './system';
// The app's surroundings are complete from here on.
import { failures, hangUp, loadApp, setAppState, startApp, traceChatBox } from './app';
import { navigation } from './navigation';
import { GhostexNative, lab, prepareNative, startNative } from './native';
import { leaving } from './requests';

const RealDate = Date;
const clock = () => performance.timeOrigin + performance.now();
/** gxserver's port on the computer, which the phone forwards. */
const SERVER_PORT = 58744;
const say = (event: string, more: object = {}) =>
  process.stdout.write(`${JSON.stringify({ event, at: clock(), ...more })}\n`);

/** The app's clock runs ahead by the time the phone was "away": its own code decides by the time of day. */
let ahead = 0;
class PhoneDate extends RealDate {
  constructor(...args: any[]) {
    super(...((args.length === 0 ? [RealDate.now() + ahead] : args) as [number]));
  }
  static override now(): number {
    return RealDate.now() + ahead;
  }
}
globalThis.Date = PhoneDate as DateConstructor;

type Chat = { projectId: string; sessionId: string; title: string };
let app: any;
let pairing: { privateKey: string; publicKey: string; tailcatClientKey: string } | null = null;
const seen = new Set<string>();
/** Each moment counts once, the first time after `watch` asked for it. */
const once = (event: string, more?: object) => {
  if (seen.has(event)) return;
  seen.add(event);
  say(event, more);
};

/** A finger on the screen, as the app's own root view reports one. The keyboard is a window of its own and counts for nothing. */
const finger = (): void => app.personWaits?.notePersonActive?.();

const machineId = (): string => app.useMachinesStore.getState().machines[0]?.id;
const inventory = () => app.useInventoryStore.getState().inventoriesByMachineId[machineId()];

let freshTitle: string | null = null;
/** Why the computer can't be reached, as the list says it. */
let problem: string | null = null;
function lookAtList(): void {
  if (app === undefined) return;
  const why: string | null = inventory()?.lastErrorCode ?? null;
  if (why !== problem && why !== null) say(`problem:${why}`);
  problem = why;
  app.useMachinesStore.getState().machines.forEach(({ id }: { id: string }, index: number) => {
    const list = app.useInventoryStore.getState().inventoriesByMachineId[id];
    if (list?.summary != null && !list.fromCache) once(`list.live:${index}`);
  });
  const list = inventory();
  if (list?.summary == null || !navigation.isReady()) return;
  once('list.painted', { fromCache: list.fromCache });
  if (!list.fromCache && (freshTitle === null || JSON.stringify(list.summary.sessions).includes(freshTitle)))
    once('list.fresh');
}

let open: { chat: Chat; host: any; marker: string | null; release: () => void } | null = null;
/** The most rows the open chat had so far. */
let most = 0;
const sending = new Map<string, number>();
/** Every message written in this run, and how it stands in the chat now: in the transcript, waiting, or "Not sent". */
const rows = new Map<string, string>();
/** The card above the chat box, "Bakery is offline" for example; empty while there is none. */
let notice = '';
function lookAtChat(): void {
  if (open === null) return;
  const state = open.host.getState();
  // A message stands inside its row; the answer of a finished turn is that row's last line, under the folded work.
  const items = (state.items as any[]).flatMap((item) => (item.final ? [item, item.final] : [item.message ?? item]));
  if (items.length > 0) once('chat.painted', { by: 'core' });
  if (items.length > most) say('chat.rows', { count: (most = items.length) });
  const title: string = state.document?.computerNotice?.title ?? '';
  if (title !== notice && title !== '') say('notice', { title });
  notice = title;
  if (open.marker !== null && items.some((item) => String(item.text ?? '').includes(open!.marker!))) {
    once('chat.live');
    // Whether the chat's socket went beside SSH, where the connection doesn't count what comes in.
    const machine = app.useMachinesStore.getState().machines[0];
    once('chat.way', { besideSsh: app.machineLink.chatMachineLink(machine).besideSsh === true });
  }
  for (const [text, before] of rows) {
    const now = items
      .filter((item) => String(item.text ?? '').includes(text))
      .map(({ startupDelivery: waits }) => (waits ? `${waits.state} ${waits.promptId}` : 'in the transcript'));
    if (now.join() === before) continue;
    rows.set(text, now.join());
    say('row', { text, rows: now });
  }
  for (const [text] of sending) {
    const row = items.findLast((item) => String(item.text ?? '').includes(text));
    if (row === undefined) continue;
    once(`shown:${text}`);
    const waiting =
      row.source === 'client' && ['queued', 'sending', 'reconnecting', 'failed'].includes(row.startupDelivery?.state);
    if (row.source !== 'client') once(`inChat:${text}`);
    if (!waiting && row.source !== 'client') sending.delete(text);
  }
}

/** Messages put behind the agent's turn, and their rows in the queue now. */
const queued = new Map<string, string>();
/** Those whose Pause is tapped as soon as the row has that button. */
const pausing = new Set<string>();
const rowsOf = (text: string): any[] =>
  (open?.host.getState().document?.queue?.prompts ?? []).filter((one: object) => JSON.stringify(one).includes(text));
function lookAtQueue(): void {
  for (const [text, before] of queued) {
    const mine = rowsOf(text);
    if (mine[0]?.canPause === true && pausing.delete(text))
      bun.setTimeout(() => commands.pause!({ text, paused: true }), 0);
    // Until the computer has answered for it, a row has a name of the phone's own.
    const now = mine.map(
      ({ id, paused, state }) =>
        `${paused === true ? 'paused' : state} ${String(id).startsWith('queueing:') ? 'on the phone' : 'on the computer'}`
    );
    if (now.join() === before) continue;
    queued.set(text, now.join());
    say('queue.rows', { text, rows: now });
  }
}

const commands: Record<string, (args: any) => unknown> = {
  /** The app from its first line: everything before this is Android loading it. */
  async start() {
    say('app.start');
    app = await startApp();
    app.useInventoryStore.subscribe(lookAtList);
    app.useMachinesStore.subscribe(lookAtList);
    say('app.loaded');
    // As the app hears it, and only for the first computer: not a dial beside the connection in use, a check, or a dead neighbour.
    app.native.addListener(
      'onConnectionState',
      ({ machineId: id, state }: { machineId: string; state: string }) =>
        id !== machineId() || state.startsWith('connect') || once('drop.noticed')
    );
    // The same, each time it changes.
    app.native.addListener(
      'onConnectionState',
      ({ machineId: id, state }: { machineId: string; state: string }) => id === machineId() && say('link', { state })
    );
    // The saved list is there before the screen that shows it, and no store changes when that comes.
    const looking = bun.setInterval(() => {
      lookAtList();
      if (seen.has('list.painted')) bun.clearInterval(looking);
    }, 5);
  },
  /** From now on, what counts as fresh: this title in the list, this answer in the open chat. */
  watch({ title, answer }: { title?: string; answer?: string }) {
    seen.clear();
    if (title !== undefined) freshTitle = title;
    if (answer !== undefined && open !== null) open.marker = answer;
    lookAtList();
    lookAtChat();
  },
  /** Says what the app reads of these chats before anybody opens one: their rows, or a whole chat that runs hidden. */
  async ahead({ chats }: { chats: Chat[] }) {
    while (!app.useMachinesStore.getState().hydrated) await Bun.sleep(5);
    const machine = app.useMachinesStore.getState().machines[0];
    const rowsOfChat = (chat: Chat) => app.readPaintedChat(machine.id, app.rustChatKey({ machine, ...chat }));
    const before = new Set(chats.filter((chat) => rowsOfChat(chat) !== null));
    const whole = new Set<Chat>();
    if (app.chatHosts.runningRustChatHost === undefined) say('ahead.never');
    bun.setInterval(() => {
      for (const chat of chats) {
        if (open?.chat.sessionId === chat.sessionId) continue;
        if (!before.has(chat) && rowsOfChat(chat) !== null) {
          before.add(chat);
          say('ahead.rows', { title: chat.title });
        }
        const runs = (app.chatHosts.runningRustChatHost?.({ machine, ...chat }) ?? null) !== null;
        if (runs && !whole.has(chat)) {
          say('ahead.whole', { title: chat.title });
          say('ahead.loads');
        }
        if (runs) whole.add(chat);
        else whole.delete(chat);
      }
    }, 20);
  },
  /**
   * The chats in the tabs beside the open one, which newer apps start before anybody goes there. The lab draws no screens, so
   * this is `useChatsAhead` (src/chat/native/WarmChats.tsx) once more: one after the other, each once the open chat is there
   * for 0.7 s, no chat is opening and, where the app asks that, its line is fast enough. Apps without it do nothing here.
   */
  beside({ chats }: { chats: Chat[] }) {
    const { anyRustChatOpening, acquireRustChatHost } = app.chatHosts;
    if (anyRustChatOpening === undefined) return say('beside.never');
    if (app.besideAhead?.lineIsSlow === undefined) say('beside.never');
    const machine = app.useMachinesStore.getState().machines[0];
    const shownAt = clock();
    const look = async (left: Chat[]): Promise<void> => {
      while (left.length > 0) {
        const targetOf = ({ projectId, sessionId }: Chat) => ({ machine, projectId, sessionId });
        // Over a line known to be slow newer apps look once a second.
        await Bun.sleep(app.besideAhead?.lineIsSlow?.(targetOf(left[0]!)) ? 1000 : 250);
        if (clock() - shownAt < 700 || anyRustChatOpening()) continue;
        // Each of them is asked about: over a slow line that reads the last rows of the one with news.
        const next = left.findIndex((chat) => app.besideAhead?.besideMayLoad(targetOf(chat)) ?? true);
        if (next === -1) continue;
        const [chat] = left.splice(next, 1);
        say('beside.starts', { title: chat!.title });
        acquireRustChatHost(targetOf(chat!), true).host.setShown(false);
      }
    };
    // The next commands don't wait for it.
    void look([...chats]);
  },
  /** Adds the computer with an SSH key, as after typing its details; `route` adds the paired Easy Connect to it. */
  async addComputer({ machine, key }: { machine: object; key: string }) {
    while (!app.useMachinesStore.getState().hydrated) await Bun.sleep(5);
    // Unsend holds each message back for 5 seconds; the lab measures what comes after.
    app.setUnsendOn(false);
    const saved = await app.useMachinesStore.getState().addMachine(machine);
    if (!saved.ok) throw new Error(JSON.stringify(saved.errors));
    await app.credentials.setSshKey(saved.machine.id, key);
    const own = await GhostexNative.generateSshKey('ed25519', 'Lab phone');
    const tailcatClientKey =
      GhostexNative.tailcatMachineClientKey === undefined
        ? await GhostexNative.tailcatClientPublicKey()
        : await GhostexNative.tailcatMachineClientKey(saved.machine.id);
    pairing = { ...own, tailcatClientKey };
    say('keys', { sshPublicKey: own.publicKey, tailcatClientKey, deviceKey: await app.deviceKeyPublic() });
  },
  /** What the phone keeps of an approved pairing with Easy Connect (src/machines/sshPairing.ts). */
  async paired({ deviceId, token, expiresAtMs, addresses, addressOnly }: any) {
    const id = machineId();
    await app.credentials.setDeviceApiToken(id, token);
    await app.credentials.setDeviceTokenExpiresAt(id, String(expiresAtMs));
    app.useMachinesStore.getState().setMachineDeviceId(id, deviceId);
    if (addressOnly === true) return;
    await app.saveRegistered((current: object) => ({ ...current, [id]: pairing!.tailcatClientKey }));
    await app.route.saveEasyConnectRoute(id, pairing, () => app.saveEasyConnectAddresses(id, addresses, null));
    app.route.setFallbackChoice(id, 'yes');
  },
  /** The keys a phone shows when it is paired through Easy Connect alone (src/machines/pairing.ts). */
  async pairingKeys() {
    while (!app.useMachinesStore.getState().hydrated) await Bun.sleep(5);
    app.setUnsendOn(false);
    const own = await GhostexNative.generateSshKey('ed25519', 'Lab phone');
    const tailcatClientKey: string = await GhostexNative.tailcatClientPublicKey();
    pairing = { ...own, tailcatClientKey };
    say('keys', { sshPublicKey: own.publicKey, tailcatClientKey, deviceKey: await app.deviceKeyPublic() });
  },
  /** The person scans the computer's code. The app's own pairing does the rest, and waits until the computer approves it. */
  scan({ payload }: { payload: string }) {
    app.setUnsendOn(false);
    const read = app.readPairingCode(payload);
    if (read?.kind !== 'easyConnect') throw new Error(`The app can't read this code: ${payload}`);
    const onPending = ({ pin }: { pin?: string }) => say('pairing.pending', { pin });
    // The next commands don't wait for it.
    void app
      .pairEasyConnect(read.code, { syncsSettings: false, onPending })
      .then((result: { ok: boolean; reason?: string; message?: string }) =>
        result.ok ? say('pairing.done') : say('error', { name: 'scan', error: `${result.reason}: ${result.message}` })
      );
  },
  /** What the phone keeps of that pairing; the app then registers a key of its own for this computer by itself. */
  async pairedOnly({ deviceId, token, expiresAtMs, addresses }: any) {
    const saved = await app.useMachinesStore.getState().addMachine({
      name: 'Bakery',
      computerName: 'Bakery',
      host: '',
      username: 'lab',
      port: 22,
      savePassword: false,
      transport: 'tailcat',
      tailcatToken: addresses[0].address,
      deviceId,
      pairedAt: new Date().toISOString(),
      gxserverPort: SERVER_PORT,
      syncsSettings: false,
    });
    if (!saved.ok) throw new Error(JSON.stringify(saved.errors));
    const { id } = saved.machine;
    await app.credentials.setSshKey(id, pairing!.privateKey);
    await app.credentials.setPublicKey(id, pairing!.publicKey);
    await app.credentials.setPassphrase(id, '');
    await app.credentials.setDeviceApiToken(id, token);
    await app.credentials.setDeviceTokenExpiresAt(id, String(expiresAtMs));
    await app.saveEasyConnectAddresses(id, addresses, addresses[0].address);
  },
  /** What the chat link's repair does first when a request or its socket was lost (src/chat/rust/machine-link.ts). */
  async stopForward() {
    say('forward.stopping');
    void GhostexNative.stopPortForward(machineId(), SERVER_PORT).then(() => say('forward.stopped'));
  },
  /** The phone's own ends of its forwards. */
  async forwards() {
    say('forwards', {
      ports: (await GhostexNative.listPortForwards(machineId())).map(
        ({ localPort }: { localPort: number }) => localPort
      ),
    });
  },
  /** Asks the native side something small again and again, about a computer it does not know: it answers at once unless its one thread for such questions is held up. */
  askNative({ forMs }: { forMs: number }) {
    // The next commands don't wait for it.
    void (async () => {
      const end = clock() + forMs;
      let slowest = 0;
      let asked = 0;
      while (clock() < end) {
        const from = clock();
        const stuck = setTimeout(() => say('native.stuck'), 1500);
        await GhostexNative.isConnected('a computer that is not there');
        clearTimeout(stuck);
        slowest = Math.max(slowest, clock() - from);
        asked += 1;
        await Bun.sleep(50);
      }
      say('native.asked', { slowest, asked });
    })();
  },
  /** Until the computer took the phone's own key for it, which ends the tunnel once. */
  async ownKey() {
    while ((await app.loadRegistered())[machineId()] === undefined) await Bun.sleep(50);
    say('ownKey');
  },
  open({ chat, marker }: { chat: Chat; marker?: string }) {
    say('chat.open', { chat: chat.sessionId });
    finger();
    // What the chat before this one showed does not count for it.
    seen.delete('chat.painted');
    seen.delete('chat.live');
    seen.delete('chat.way');
    const machine = app.useMachinesStore.getState().machines[0];
    const painted = app.readPaintedChat(machine.id, app.rustChatKey({ machine, ...chat }));
    if (painted !== null) once('chat.painted', { by: 'saved rows' });
    // A tap on a chat's row (screens/sessions-screen/use-sessions-screen-actions.ts).
    app.useTerminalStore.getState().openChatTab(machine, chat);
    navigation.navigate('Terminal', {
      sessionKey: app.attachSessionKey(machine.id, chat.sessionId),
      machineId: machine.id,
      title: chat.title,
    });
    const { host, release } = app.acquireRustChatHost({
      machine,
      projectId: chat.projectId,
      sessionId: chat.sessionId,
    });
    if (open?.host !== host) traceChatBox(host, (text) => say('returned', { text }));
    open = { chat, host, marker: marker ?? null, release };
    most = 0;
    host.subscribe(lookAtChat);
    host.subscribe(lookAtQueue);
    lookAtChat();
  },
  /** The chat's screen closes, and the phone is gone for the computer. */
  leave() {
    const { host, release } = open!;
    open = null;
    release();
    // Why a chat is still held that nobody shows any more (`closeOnceSettled` in the app's host.ts).
    const held = () => ({
      disposed: host.disposed === true,
      uploading: host.uploading(),
      holdingMessage: host.holdingMessage(),
      finishing: host.finishing(),
    });
    bun.setTimeout(() => {
      say('chat.left', held());
      hangUp();
    }, 300);
    for (const ms of [6000, 30_000, 60_000]) bun.setTimeout(() => say('chat.stillHeld', { ms, ...held() }), ms);
  },
  /** What somebody has typed so far; the app saves it as a draft. */
  type({ text }: { text: string }) {
    open!.host.composerInput.replace(text);
  },
  send({ text }: { text: string }) {
    finger();
    sending.set(text, clock());
    rows.set(text, '');
    say('send', { text });
    open!.host.composerInput.replace(text);
    if (open!.host.composerInput.submit('send') === false) say('send.refused', { text });
  },
  /** A message for after the agent's turn; `pause` taps Pause on it as soon as that is possible. */
  async queue({ text, pause }: { text: string; pause: boolean }) {
    sending.set(text, clock());
    rows.set(text, '');
    queued.set(text, '');
    if (pause) pausing.add(text);
    open!.host.composerInput.replace(text);
    // The chat takes none before it has read its queue.
    for (let tries = 0; open!.host.composerInput.submit('queue') === false; tries++) {
      if (tries === 200) throw new Error('the chat took no message for its queue');
      await Bun.sleep(50);
    }
    say('queue', { text });
    lookAtQueue();
  },
  /** A message written before the app was closed: how it stands now, in the chat and in the queue. */
  follow({ text }: { text: string }) {
    sending.set(text, clock());
    rows.set(text, '');
    queued.set(text, '');
    lookAtChat();
    lookAtQueue();
  },
  /** Pause or Resume, as a tap on the row (QueueList.tsx in the app). */
  pause({ text, paused }: { text: string; paused: boolean }) {
    const row = rowsOf(text)[0];
    if (row === undefined) throw new Error('no row to pause or resume');
    say(paused ? 'pause.tap' : 'resume.tap', { text });
    open!.host.dispatch({ type: 'pauseQueue', promptId: row.id, paused });
  },
  /** A tap on a session whose terminal is shown. */
  terminal({ chat }: { chat: Chat }) {
    say('terminal.tap');
    const machine = app.useMachinesStore.getState().machines[0];
    app.useTerminalStore
      .getState()
      .attachSession(machine, chat)
      .then(
        () => say('terminal.open'),
        (error: Error) => say('terminal.failed', { error: error.message })
      );
  },
  /** The list pulled down: read again now. */
  refresh() {
    say('refresh');
    void app.useInventoryStore.getState().refreshMachine(app.useMachinesStore.getState().machines[0]);
  },
  /** A picture on the computer comes into view in the open chat, which then asks for its bytes. */
  picture({ path }: { path: string }) {
    say('picture.tap');
    open!.host.dispatch({ type: 'loadImage', path });
    const looking = bun.setInterval(() => {
      const image = open?.host.getState().images?.[path];
      if (image?.status !== 'loaded' && image?.status !== 'failed') return;
      bun.clearInterval(looking);
      if (image.status === 'loaded') say('picture', { bytes: Buffer.from(image.base64Data, 'base64').length });
      else say('picture.failed', { error: image.error, reason: image.reason });
    }, 20);
  },
  /** A picture on the phone attached in the chat box. */
  upload({ file }: { file: string }) {
    say('upload.tap');
    const machine = app.useMachinesStore.getState().machines[0];
    app
      .uploadSessionChatLocalFile(
        machine,
        `file://${file}`,
        'photo.png',
        'image',
        { origin: 'chat' },
        app.pairingEpoch(machine.id)
      )
      .then(
        (path: string) => say('upload', { path }),
        (error: Error) => say('upload.failed', { error: error.message })
      );
  },
  /** Retry under a message that says "Not sent", as a tap on it. */
  retry({ promptId }: { promptId: string }) {
    say('retry', { promptId });
    open!.host.dispatch({ type: 'retryQueue', promptId });
  },
  background() {
    lab.front(false);
    setAppState('background');
  },
  /** The phone slept for `ms`: only clocks that run on during sleep move. */
  slept({ ms }: { ms: number }) {
    ahead += ms;
    lab.slept(ms);
  },
  active() {
    say('app.resume');
    lab.front(true);
    setAppState('active');
  },
  network: (change: any) => lab.network(change),
  state() {
    const machine = app.useMachinesStore.getState().machines[0];
    const chat = open?.host.getState();
    say('state', {
      machine,
      routes: navigation.getState().routes.map((route: any) => route.name),
      failures,
      list: {
        fromCache: inventory()?.fromCache,
        error: inventory()?.lastError,
        sessions: inventory()?.summary?.sessions?.length,
      },
      chat: chat && {
        status: chat.status,
        box: open!.host.composer?.state?.text,
        items: chat.items.length,
        error: chat.error,
        last: chat.items.slice(-3).map((item: any) => item.message ?? item),
        core: app.wasmCoreBridge.phase,
      },
    });
  },
};

leaving.add((method) => method === 'sendSessionChatMessage' && say('message.leaves'));
leaving.add((method, limit) => {
  if (method !== 'readSessionChat') return;
  // Some last rows of a tab beside the open chat (src/chat/rust/besideAhead.ts).
  if (limit === 12) say('beside.reads');
  if (open !== null) return;
  // One message only times the way there and back (src/chat/rust/lineSpeed.ts).
  if (limit !== 1) say('ahead.asks', { limit });
  if (limit >= 300) say('ahead.loads');
});
await loadApp();
const pids = await prepareNative();
await startNative();
GhostexNative.addListener(
  'onConnectionState',
  ({ state }: { state: string }) =>
    state.startsWith('connect') && once(state === 'connected' ? 'connected' : 'dialling')
);
say('ready', { pids: [process.pid, ...pids] });

const decoder = new TextDecoder();
let rest = '';
for await (const chunk of Bun.stdin.stream()) {
  const lines = (rest + decoder.decode(chunk, { stream: true })).split('\n');
  rest = lines.pop()!;
  for (const line of lines) {
    if (line === '') continue;
    const { do: name, ...args } = JSON.parse(line);
    try {
      await commands[name]!(args);
      say('done', { name });
    } catch (error) {
      say('error', { name, error: error instanceof Error ? (error.stack ?? error.message) : String(error) });
    }
  }
}
process.exit(0);
