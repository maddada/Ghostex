/** The lab's computer: a real sshd and a real gxserver with a real Easy Connect, in a file system of their own. */
import { randomBytes } from 'node:crypto';
import {
  chmodSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  readlinkSync,
  renameSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { spawnSync } from 'node:child_process';
import { availableParallelism } from 'node:os';
import { join } from 'node:path';

import { LAB } from './build';
import { run, type Network } from './network';

export const UID = 1000;
/** Where gxserver keeps its state (packages/paths); computer/*.py name it too. */
const STATE = '~/.local/state/ghostex/gxserver';
const TOKEN = `${STATE}/auth/token`;

/** What a phone paired for Easy Connect leaves on its computer. */
export type PairedPhone = { sshPublicKey: string; tailcatClientKey: string };
export type Session = { projectId: string; sessionId: string; title: string };

/** A process and everything it started, children first. */
function family(pid: number): number[] {
  try {
    // Each thread has a list of its own: a program can start another one from any of them.
    const children = readdirSync(`/proc/${pid}/task`).flatMap((thread) =>
      readFileSync(`/proc/${pid}/task/${thread}/children`, 'utf8').split(' ').filter(Boolean).map(Number)
    );
    return [...children.flatMap(family), pid];
  } catch {
    return []; // It ended meanwhile.
  }
}

export class Computer {
  private init!: Bun.Subprocess;
  private server?: Bun.Subprocess;
  private sshd?: Bun.Subprocess;
  readonly folder: string;
  sessions: Session[] = [];

  constructor(
    private readonly network: Network,
    folder: string,
    private readonly programs: string,
    private readonly space = 'pc'
  ) {
    this.folder = folder;
  }

  private enter(command: string[], env: Record<string, string> = {}): string[] {
    const own = {
      HOME: '/home/lab',
      USER: 'lab',
      LOGNAME: 'lab',
      SHELL: '/bin/bash',
      LANG: 'C.UTF-8',
      PATH: '/home/lab/.local/bin:/usr/local/bin:/usr/bin:/bin',
      ...env,
    };
    return [
      'nsenter',
      '-t',
      String(this.init.pid),
      '-U',
      '-m',
      '-n',
      '--preserve-credentials',
      '--wdns=/home/lab',
      'env',
      '-i',
      ...Object.entries(own).map(([key, value]) => `${key}=${value}`),
      ...command,
    ];
  }

  /** Runs a command as the computer's person would, and answers what it prints. */
  do(command: string[], input?: string): string {
    return run(this.enter(command), input);
  }

  ghostex(...args: string[]): any {
    const text = this.do(['ghostex', ...args]);
    try {
      return JSON.parse(text);
    } catch {
      return text;
    }
  }

  async start(): Promise<void> {
    mkdirSync(this.folder, { recursive: true });
    this.init = Bun.spawn(
      [
        'ip',
        'netns',
        'exec',
        this.space,
        'unshare',
        '-m',
        '--propagation',
        'private',
        'sh',
        join(LAB, 'computer/sealed.sh'),
        this.folder,
        this.programs,
        String(UID),
      ],
      {
        stdin: 'ignore',
        stdout: 'inherit',
        stderr: 'inherit',
      }
    );
    await this.network.until(
      () => readFileSync(`/proc/${this.init.pid}/comm`, 'utf8').trim() === 'sleep',
      'the computer'
    );
    if (readlinkSync(`/proc/${this.init.pid}/ns/mnt`) === readlinkSync('/proc/self/ns/mnt'))
      throw new Error('net-lab: the computer is not sealed off.');
    for (const file of ['agent.py', 'append.py'])
      writeFileSync(join(this.folder, file), readFileSync(join(LAB, 'computer', file)), { mode: 0o755 });
    symlinkSync('/mnt/bin/ghostex', join(this.folder, 'home/.local/bin/ghostex'));
    writeFileSync(join(this.folder, 'home/.local/bin/git'), readFileSync(join(LAB, 'computer/git')), { mode: 0o755 });
    writeFileSync(join(this.folder, 'network-status'), 'online\n');
    run(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', join(this.folder, 'host_key')]);
    writeFileSync(join(this.folder, 'home/.ssh/authorized_keys'), '', { mode: 0o600 });
    writeFileSync(
      join(this.folder, 'sshd_config'),
      [
        'Port 22',
        'HostKey /mnt/lab/host_key',
        'PidFile none',
        'AuthorizedKeysFile .ssh/authorized_keys',
        'StrictModes no',
        'UsePAM no',
        'PasswordAuthentication no',
        'KbdInteractiveAuthentication no',
        'AllowTcpForwarding yes',
        'Subsystem sftp internal-sftp',
        '',
      ].join('\n')
    );
    this.startSshd();
    await this.startServer();
  }

  private spawn(command: string[], log: string, env?: Record<string, string>): Bun.Subprocess {
    const file = Bun.file(join(this.folder, `${log}.log`));
    return Bun.spawn(this.enter(command, env), { stdin: 'ignore', stdout: file, stderr: file });
  }

  /** A file on the computer; answers where its programs find it. */
  leave(name: string, bytes: Buffer): string {
    writeFileSync(join(this.folder, name), bytes);
    return `/mnt/lab/${name}`;
  }

  /** Asked for its system, it says it is a Mac (sealed.sh): the phone then sends a file in one go and not in pieces. */
  saysMac(mac: boolean): void {
    const file = join(this.folder, 'mac');
    if (mac) writeFileSync(file, '');
    else rmSync(file, { force: true });
  }

  startSshd(): void {
    this.sshd = this.spawn(['/usr/bin/sshd', '-D', '-e', '-f', '/mnt/lab/sshd_config'], 'sshd');
  }

  /** The computer shows another host key than the one the phone knows; the answer undoes it. */
  async changeHostKey(): Promise<() => Promise<void>> {
    const [key, kept] = ['host_key', 'host_key.kept'].map((name) => join(this.folder, name)) as [string, string];
    const restart = async () => {
      this.sshd.kill();
      await this.sshd.exited;
      this.startSshd();
      await this.network.until(() => this.do(['ssh-keyscan', '-T', '1', '127.0.0.1']) !== '', 'sshd', 15);
    };
    renameSync(key, kept);
    run(['ssh-keygen', '-q', '-t', 'ed25519', '-N', '', '-f', key]);
    await restart();
    return async () => {
      renameSync(kept, key);
      await restart();
    };
  }

  /** The computer takes none of the phone's SSH keys any more; the answer undoes it. */
  async refuseKeys(): Promise<() => Promise<void>> {
    const file = join(this.folder, 'home/.ssh/authorized_keys');
    const kept = readFileSync(file, 'utf8');
    writeFileSync(file, '');
    return async () => writeFileSync(file, kept);
  }

  async startServer(env: Record<string, string> = {}): Promise<void> {
    // NETLAB_HELPER_PORTS=22: Easy Connect's helper serves only these ports. The server itself always asks for its own port
    // too, so they are changed where it starts the helper.
    const ports = process.env.NETLAB_HELPER_PORTS;
    const helper =
      ports === undefined
        ? '/mnt/bin/tailcat'
        : this.leave(
            'tailcat',
            Buffer.from(
              `#!/bin/bash\n[[ " $* " == *" serve "* ]] && set -- "\${@:1:$#-1}" ${ports}\nexec /mnt/bin/tailcat "$@"\n`
            )
          );
    if (ports !== undefined) chmodSync(join(this.folder, 'tailcat'), 0o755);
    // As `cargo xtask test-server` starts one; its own home folder comes from the sealed file system instead.
    this.server = this.spawn(
      ['/mnt/bin/gxserver', '--foreground', '--network-status-file', '/mnt/lab/network-status'],
      'gxserver',
      {
        GHOSTEX_TAILCAT_BIN: helper,
        GHOSTEX_TELEMETRY_DISABLED: '1',
        GHOSTEX_AGENT_SKILLS_REMOTE: 'off',
        GHOSTEX_OWNER_KEYS_STORE: 'file',
        ...this.network.trust,
        SSL_CERT_FILE: '/mnt/lab/ca.pem',
        ...env,
      }
    );
    await this.network.until(
      () => this.do(['curl', '-sf', 'http://127.0.0.1:58744/api/health']) !== '',
      'gxserver',
      45
    );
  }

  async stopServer(signal: NodeJS.Signals = 'SIGTERM'): Promise<void> {
    this.server?.kill(signal);
    await this.server?.exited;
  }

  allowKey(publicKey: string): void {
    const file = join(this.folder, 'home/.ssh/authorized_keys');
    writeFileSync(file, `${readFileSync(file, 'utf8')}${publicKey.trim()}\n`);
  }

  /** Chats the lab's agent answers in, with `turns` earlier messages each. */
  startChats(titles: string[], turns: number, text = ''): void {
    const { project } = this.ghostex('add-project', '/mnt/lab/projects/bakery', '--json');
    this.ghostex(
      'acp-agents',
      'add',
      '--id',
      'lab',
      '--name',
      'Lab',
      '--json',
      '--command',
      `LAB_OUT=/mnt/lab/out LAB_TURNS=${turns} LAB_TEXT=${text} /usr/bin/python3 /mnt/lab/agent.py`
    );
    for (const title of titles) {
      const { session } = this.ghostex(
        'create-agent',
        'acp-lab',
        '--project-id',
        project.projectId,
        '--title',
        title,
        '--json'
      );
      this.sessions.push({ projectId: project.projectId, sessionId: session.sessionId, title });
    }
  }

  /** One more session, made now, with a long chat that no phone has anything of. */
  async newChat(title: string): Promise<Session> {
    const { projectId } = this.sessions[0]!;
    const made = this.ghostex('create-agent', 'acp-lab', '--project-id', projectId, '--title', title, '--json');
    const { sessionId } = made.session;
    const size = () =>
      Number(this.do(['sh', '-c', `cat ${STATE}/acp-mirror/*-${sessionId}.jsonl 2>/dev/null | wc -c`]).trim());
    for (let before = -1, now = 0, tries = 0; now === 0 || now !== before; tries++) {
      if (tries === 100) throw new Error(`net-lab: the new session ${sessionId} got no chat within 20 s`);
      await Bun.sleep(200);
      [before, now] = [now, size()];
    }
    return { projectId, sessionId, title };
  }

  /** So many more sessions in the list, all asleep like the third one; the first `chats` of them have a chat of their own. */
  async addSleeping(count: number, chats = 0): Promise<void> {
    await this.stopServer();
    this.do([
      'python3',
      '-c',
      readFileSync(join(LAB, 'computer/more.py'), 'utf8'),
      this.sessions[2]!.sessionId,
      String(count),
      String(chats),
    ]);
    await this.startServer();
  }

  /** No phone's second Easy Connect key is accepted any more. */
  async forgetSecondKeys(): Promise<void> {
    await this.stopServer();
    const gone = Number(this.do(['python3', '-c', readFileSync(join(LAB, 'computer/forget.py'), 'utf8')]));
    if (gone === 0) throw new Error('net-lab: the computer had no second key to forget');
    await this.startServer();
  }

  /** A request as the computer's own programs send it, or as the phone that `token` belongs to. */
  api(method: string, params: object, token = ''): any {
    const script = `curl -s "http://127.0.0.1:58744/api/$1" -H "Authorization: Bearer \${3:-$(cat ${TOKEN})}" -H 'Content-Type: application/json' -H 'x-gxserver-protocol-version: 1' -d "$2"`;
    const answer = JSON.parse(
      this.do(['sh', '-c', script, 'sh', method, JSON.stringify({ protocolVersion: 1, params }), token])
    );
    return answer.result ?? answer;
  }

  /** The one with the longest chat among the sessions that `addSleeping` made. */
  longestAsleep(): Session {
    const files = this.do(['sh', '-c', `ls -S ${STATE}/acp-mirror`]).split('\n');
    const ids = files.map((file) => /-(G[a-z0-9]+)\.jsonl$/.exec(file)?.[1]).filter((id) => id !== undefined);
    const sessionId = ids.find((id) => !this.sessions.some((session) => session.sessionId === id));
    if (sessionId === undefined) throw new Error('net-lab: no sleeping session has a chat of its own (--chats).');
    return { projectId: this.sessions[0]!.projectId, sessionId, title: 'The longest of the sleeping ones' };
  }

  /** One more answer in the chat, as its agent writes it. */
  appendAnswer(session: Session, text: string): void {
    const [file] = this.do(['sh', '-c', `ls ${STATE}/acp-mirror/*-${session.sessionId}.jsonl`]).split('\n');
    this.do(['python3', '/mnt/lab/append.py', file!, text]);
  }

  /** A whole turn in this chat, asked for on the computer itself: a message, and its agent's answer. */
  async turn({ projectId, sessionId }: Session): Promise<void> {
    const text = `On the computer: ${randomBytes(6).toString('hex')}`;
    this.api('sendSessionChatMessage', { projectId, sessionId, text });
    for (let waited = 0; !this.received().some((one) => one.text.includes(text)); waited += 100) {
      if (waited > 15_000) throw new Error('net-lab: the agent did not get the message from the computer.');
      await Bun.sleep(100);
    }
    // Its answer, and the server's look at it.
    await Bun.sleep(2000);
  }

  /** While on, the agent does not finish the turn it is in, so what is queued behind it waits. */
  agentWorks(on: boolean): void {
    const file = join(this.folder, 'out/works');
    if (on) writeFileSync(file, '');
    else rmSync(file, { force: true });
  }

  received(): { at: number; session: string; text: string }[] {
    try {
      return readFileSync(join(this.folder, 'out/received.jsonl'), 'utf8')
        .split('\n')
        .filter(Boolean)
        .map((line) => JSON.parse(line));
    } catch {
      return [];
    }
  }

  /** Easy Connect's helper dies on the computer; gxserver starts it again. Only programs that this gxserver started. */
  killHelper(): void {
    const helpers = family(this.server!.pid).filter((pid) =>
      /tailcat\0(?:.*\0)?serve\0/.test(readFileSync(`/proc/${pid}/cmdline`, 'utf8'))
    );
    if (helpers.length === 0) throw new Error('gxserver has no running Easy Connect helper');
    for (const pid of helpers) process.kill(pid, 'SIGKILL');
  }

  /** The computer loses its power: the server, sshd and every login it serves, and nothing that is not the lab's own. */
  async stopAll(): Promise<void> {
    if (this.sshd !== undefined) for (const pid of family(this.sshd.pid)) process.kill(pid, 'SIGKILL');
    await this.stopServer('SIGKILL');
  }

  private readonly load: Bun.Subprocess[] = [];
  /** The computer has one core left for everything, and eight programs that want it. */
  busy(on: boolean): void {
    if (!on) {
      for (const one of this.load.splice(0)) one.kill('SIGKILL');
      this.pin('0-255');
      return;
    }
    const core = String(availableParallelism() - 1);
    this.pin(core);
    for (let i = 0; i < 8; i++)
      this.load.push(this.spawn(['taskset', '-c', core, 'sh', '-c', 'while :; do :; done'], 'load'));
  }

  private pin(cores: string): void {
    for (const pid of [this.server?.pid, this.sshd?.pid])
      if (pid !== undefined && this.pinned !== cores) spawnSync('taskset', ['-a', '-c', '-p', cores, String(pid)]);
    this.pinned = cores;
  }
  private pinned = '0-255';

  /** A project whose folder holds a repository of its own (a session folder): its repoStates call runs git. */
  private addSlowProject(): string {
    const folder = '/mnt/lab/projects/deliveries';
    const record = {
      kind: 'ghostexMultiRepoWorktree',
      version: 1,
      projectPath: folder,
      projectRel: '',
      branch: 'main',
      repos: [{ name: 'van', rel: 'van', source: `${folder}/van`, kind: 'folder' }],
      createdAt: new Date().toISOString(),
    };
    this.do(
      ['sh', '-c', 'mkdir -p "$1/van" && cd "$1/van" && git init -q && cat > ../.ghostex-worktree.json', 'sh', folder],
      JSON.stringify(record)
    );
    return this.ghostex('add-project', folder, '--json').project.projectId;
  }

  private slowProject?: string;
  private stuckCalls?: Bun.Subprocess;
  /**
   * gxserver does its slow work on 48 threads (server/src/main.rs), and 80 git calls that never answer hold them all, as
   * with a disk or a remote that hangs. computer/git waits while the file `git-hangs` is there.
   */
  async stuck(on: boolean, calls = 80): Promise<void> {
    const hangs = join(this.folder, 'git-hangs');
    if (!on) {
      if (this.stuckCalls === undefined) return;
      rmSync(hangs);
      await this.stuckCalls.exited;
      this.stuckCalls = undefined;
      return;
    }
    this.slowProject ??= this.addSlowProject();
    writeFileSync(hangs, '');
    const body = JSON.stringify({ protocolVersion: 1, params: { action: 'repoStates', projectId: this.slowProject } });
    const script = `t=$(cat ${TOKEN}); for i in $(seq ${calls}); do curl -s -o /dev/null http://127.0.0.1:58744/api/runGitAction -H "Authorization: Bearer $t" -H 'Content-Type: application/json' -H 'x-gxserver-protocol-version: 1' -d "$1" & done; wait`;
    this.stuckCalls = this.spawn(['sh', '-c', script, 'sh', body], 'stuck');
    await Bun.sleep(1500);
  }

  private lock?: Bun.Subprocess;
  /**
   * Another program holds the server's database, so nothing can be written, while one row wants to be: its folder is
   * gone, and reading the list mends that. Both at once, or a read in between mends it; the server mends a row at most
   * every 5 seconds, so the case begins after that.
   */
  async databaseLocked(on: boolean): Promise<void> {
    if (!on) {
      this.lock?.kill('SIGKILL');
      this.lock = undefined;
      return;
    }
    const script = [
      'import os, sqlite3, sys, time',
      `db = sqlite3.connect('file:' + os.path.expanduser('${STATE}/state.db') + '?mode=rw', uri=True, timeout=30, isolation_level=None)`,
      "db.execute('BEGIN IMMEDIATE')",
      "db.execute('UPDATE sessions SET cwd = NULL WHERE sessionId = ?', (sys.argv[1],))",
      "db.execute('COMMIT')",
      "db.execute('BEGIN IMMEDIATE')",
      'time.sleep(3600)',
    ].join('\n');
    // A sleeping session: nothing else gives it its folder back.
    this.lock = this.spawn(['python3', '-c', script, this.sessions[2]!.sessionId], 'lock');
    await Bun.sleep(5500);
  }

  stop(): void {
    for (const one of this.load) one.kill('SIGKILL');
    // The namespaces go with their last process.
    for (const one of [this.server, this.sshd, this.init]) one?.kill('SIGKILL');
  }
}
