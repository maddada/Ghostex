/**
 * Builds what one checkout needs to run in the lab, once per content: the phone's native module for a plain JVM, the
 * phone's Go bridge as a process, and the lab's own network helpers. Results are kept in ~/.cache/ghostex-net-lab.
 */
import { createHash } from 'node:crypto';
import {
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { homedir } from 'node:os';
import { dirname, join } from 'node:path';

export const LAB = dirname(import.meta.dir);
const CACHE = join(process.env.XDG_CACHE_HOME ?? join(homedir(), '.cache'), 'ghostex-net-lab');
/** Scratch space in memory: a busy disk would otherwise show up in the lab's times. */
export const MEMORY = `/dev/shm/ghostex-net-lab-${process.getuid?.()}`;

const KOTLIN = '2.2.21';
const COMPILER = [
  `org.jetbrains.kotlin:kotlin-compiler-embeddable:${KOTLIN}`,
  `org.jetbrains.kotlin:kotlin-stdlib:${KOTLIN}`,
  `org.jetbrains.kotlin:kotlin-script-runtime:${KOTLIN}`,
  'org.jetbrains.kotlin:kotlin-reflect:2.2.10',
  `org.jetbrains.kotlin:kotlin-daemon-embeddable:${KOTLIN}`,
  'org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm:1.8.0',
  'org.jetbrains:annotations:23.0.0',
];
/** The versions of modules/ghostex-native/android/build.gradle, and what they bring along. */
const LIBRARIES = [
  `org.jetbrains.kotlin:kotlin-stdlib:${KOTLIN}`,
  'org.jetbrains.kotlin:kotlin-reflect:2.2.10',
  'org.jetbrains.kotlinx:kotlinx-coroutines-core-jvm:1.8.0',
  'com.hierynomus:sshj:0.40.0',
  'com.hierynomus:asn-one:0.6.0',
  'org.bouncycastle:bcprov-jdk15to18:1.81',
  'org.bouncycastle:bcpkix-jdk15to18:1.81',
  'org.bouncycastle:bcutil-jdk15to18:1.81',
  'org.slf4j:slf4j-api:2.0.17',
  'org.json:json:20180813',
  'com.squareup.okhttp3:okhttp:4.9.2',
  'com.squareup.okio:okio:2.9.0',
  'androidx.annotation:annotation-jvm:1.9.1',
];
/** Android libraries the module's screens and notifications name; only their classes are used, to compile against. */
const ANDROID_LIBRARIES = [
  'androidx.core:core:1.16.0',
  'androidx.biometric:biometric:1.1.0',
  'androidx.fragment:fragment:1.6.1',
  'androidx.activity:activity:1.8.0',
  'androidx.lifecycle:lifecycle-common:2.6.2',
  'androidx.lifecycle:lifecycle-viewmodel:2.6.2',
  'androidx.savedstate:savedstate:1.2.1',
  'com.facebook.react:react-android:0.88.2',
];

async function sh(command: string[], options: { cwd?: string; env?: Record<string, string> } = {}): Promise<string> {
  const run = Bun.spawn(command, {
    cwd: options.cwd,
    env: { ...process.env, ...options.env },
    stdout: 'pipe',
    stderr: 'pipe',
  });
  const [out, err, code] = await Promise.all([
    new Response(run.stdout).text(),
    new Response(run.stderr).text(),
    run.exited,
  ]);
  if (code !== 0) {
    writeFileSync(join(MEMORY, 'last-error.log'), err + out);
    throw new Error(
      `${command.slice(0, 3).join(' ').slice(0, 200)} … ended with ${code}; all of it is in ${MEMORY}/last-error.log\n${(err + out).slice(-3000)}`
    );
  }
  return out;
}

function files(folder: string, wanted: RegExp): string[] {
  if (!existsSync(folder)) return [];
  return readdirSync(folder, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && wanted.test(entry.name))
    .map((entry) => join(entry.parentPath, entry.name))
    .sort();
}

function digest(parts: string[], salt = ''): string {
  const hash = createHash('sha256').update(salt);
  for (const part of parts) hash.update(part.slice(part.lastIndexOf('/'))).update(readFileSync(part));
  return hash.digest('hex').slice(0, 16);
}

/** Runs `make` into a folder that appears only when it is complete, or returns the one made before. */
async function once(name: string, make: (folder: string) => Promise<void>): Promise<string> {
  const done = join(CACHE, name);
  if (existsSync(done)) return done;
  const work = join(MEMORY, `making-${name}-${process.pid}`);
  mkdirSync(work, { recursive: true });
  mkdirSync(CACHE, { recursive: true });
  try {
    const began = Date.now();
    await make(work);
    const near = `${done}.${process.pid}`;
    cpSync(work, near, { recursive: true });
    renameSync(near, done);
    console.error(`net-lab: made ${name} in ${((Date.now() - began) / 1000).toFixed(1)} s`);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
  return done;
}

/** A library from Gradle's cache, or from the network when this computer never built the phone app. */
async function library(coordinate: string, kind: 'jar' | 'aar'): Promise<string> {
  const [group, name, wanted] = coordinate.split(':') as [string, string, string?];
  const cached = join(homedir(), '.gradle/caches/modules-2/files-2.1', group, name);
  const versions =
    wanted === undefined ? (existsSync(cached) ? readdirSync(cached).sort(Bun.semver.order).reverse() : []) : [wanted];
  for (const version of versions) {
    const found = files(join(cached, version), new RegExp(`^${name}(-jvm)?-${version}(-release)?\\.${kind}$`))[0];
    if (found !== undefined) return found;
  }
  if (wanted === undefined)
    throw new Error(`net-lab: ${coordinate} is not in Gradle's cache; build the phone app once.`);
  const file = `${name}-${wanted}.${kind}`;
  // React Native's own library has no plain name there.
  const names = [file, `${name}-${wanted}-release.${kind}`];
  const folder = await once(`library-${file}`, async (work) => {
    for (const host of ['https://repo1.maven.org/maven2', 'https://dl.google.com/dl/android/maven2']) {
      for (const one of names) {
        const answer = await fetch(`${host}/${group.replaceAll('.', '/')}/${name}/${wanted}/${one}`);
        if (answer.ok) return void (await Bun.write(join(work, file), answer));
      }
    }
    throw new Error(`net-lab: could not download ${coordinate}`);
  });
  return join(folder, file);
}

const jars = (list: string[]) => Promise.all(list.map((one) => library(one, 'jar')));

export async function javaHome(): Promise<string> {
  const kept = process.env.JAVA_HOME;
  if (kept !== undefined && existsSync(join(kept, 'bin/javac'))) return kept;
  const mise = join(homedir(), '.local/share/mise/installs/java');
  const own = existsSync(mise) ? readdirSync(mise).map((name) => join(mise, name)) : [];
  const found = [...own, '/usr/lib/jvm/default', '/usr/lib/jvm/default-java'].find((home) =>
    existsSync(join(home, 'bin/javac'))
  );
  if (found === undefined) throw new Error('net-lab: needs a JDK 17 or later; set JAVA_HOME.');
  return found;
}

/** android.jar with quiet methods in place of its stubs (android/tools). */
async function quietAndroid(java: string): Promise<string> {
  const sdk = process.env.ANDROID_HOME ?? join(homedir(), 'Android/Sdk');
  const platform = existsSync(join(sdk, 'platforms')) ? readdirSync(join(sdk, 'platforms')).sort().at(-1) : undefined;
  if (platform === undefined) throw new Error('net-lab: needs an Android SDK platform; set ANDROID_HOME.');
  const source = join(LAB, 'android/tools/netlab/MockAndroid.java');
  const folder = await once(`${platform}-${digest([source])}`, async (work) => {
    const compiler = (await jars(COMPILER)).join(':');
    await sh([join(java, 'bin/javac'), '-cp', compiler, '-d', join(work, 'tools'), source]);
    await sh([
      join(java, 'bin/java'),
      '-cp',
      `${join(work, 'tools')}:${compiler}`,
      'netlab.MockAndroid',
      join(sdk, 'platforms', platform, 'android.jar'),
      join(work, 'android.jar'),
    ]);
  });
  return join(folder, 'android.jar');
}

async function androidClasses(): Promise<string[]> {
  const found = await Promise.all(ANDROID_LIBRARIES.map((one) => library(one, 'aar').catch(() => library(one, 'jar'))));
  return Promise.all(
    found.map(async (file) => {
      if (file.endsWith('.jar')) return file;
      const name = file.slice(file.lastIndexOf('/') + 1);
      return join(
        await once(
          `classes-${name}`,
          async (work) => void (await sh(['unzip', '-q', file, 'classes.jar', '-d', work]))
        ),
        'classes.jar'
      );
    })
  );
}

/** Kotlin only needs to know that the resources exist; no screen of the module is ever drawn here. */
function resourceClass(sources: string[]): string {
  const kinds = new Map<string, Set<string>>();
  for (const source of sources) {
    for (const [, kind, name] of readFileSync(source, 'utf8').matchAll(
      /(?<!android\.)\bR\.([a-z]+)\.([a-zA-Z_][a-zA-Z0-9_]*)/g
    )) {
      kinds.set(kind!, (kinds.get(kind!) ?? new Set()).add(name!));
    }
  }
  const inner = [...kinds].map(
    ([kind, names]) => `  public static final class ${kind} { public static int ${[...names].join(', ')}; }`
  );
  return `package expo.modules.ghostexnative;\n\npublic final class R {\n${inner.join('\n')}\n}\n`;
}

async function buildBridge(checkout: string): Promise<string> {
  const bridge = join(checkout, 'apps/mobile/tailcat-bridge');
  const inputs = [
    ...files(bridge, /^(?!.*_test\.go$).*\.go$|^go\.(mod|sum)$/),
    join(LAB, 'bridge/gen/main.go'),
    join(LAB, 'bridge/host/main.go'),
  ];
  return once(`bridge-${digest(inputs)}`, async (work) => {
    const env = { GOTMPDIR: work, GOFLAGS: '-mod=mod' };
    await sh(['go', 'run', join(LAB, 'bridge/gen/main.go'), bridge, work], { env });
    cpSync(join(LAB, 'bridge/host/main.go'), join(work, 'go/main.go'));
    await sh(['go', 'build', '-trimpath', '-ldflags=-s -w', '-o', join(work, 'bridge'), '.'], {
      cwd: join(work, 'go'),
      env,
    });
    rmSync(join(work, 'go'), { recursive: true });
  });
}

async function buildNative(app: string, java: string, bridge: string): Promise<string> {
  const module = join(app, 'modules/ghostex-native/android/src/main/java');
  // The Android Keystore key has a stand-in (android/host/DeviceKey.kt).
  const own = files(module, /\.(kt|java)$/).filter((file) => !file.endsWith('/GhostexDeviceKey.kt'));
  if (own.length === 0)
    throw new Error(`net-lab: no phone app in ${app}; run: cargo xtask setup-worktree --with apps/mobile/app`);
  const lab = [...files(join(LAB, 'android/kotlin'), /\.kt$/), ...files(join(LAB, 'android/host'), /\.kt$/)];
  const runtime = files(join(LAB, 'android/runtime'), /\.java$/);
  const stubs = files(join(bridge, 'java'), /\.java$/);
  const android = await quietAndroid(java);
  const libraries = [...(await jars(LIBRARIES)), ...(await androidClasses())];
  return once(`native-${digest([...own, ...lab, ...runtime, ...stubs], android + libraries.join())}`, async (work) => {
    const classes = join(work, 'classes');
    const generated = join(work, 'R.java');
    mkdirSync(classes);
    mkdirSync(join(work, 'runtime'));
    writeFileSync(generated, resourceClass(own));
    // The lab's own android.* classes come first everywhere, in place of the quiet ones.
    await sh([
      join(java, 'bin/javac'),
      '-nowarn',
      '-cp',
      [android, ...libraries].join(':'),
      '-d',
      join(work, 'runtime'),
      ...runtime,
      ...stubs,
    ]);
    const path = [join(work, 'runtime'), ...libraries, android].join(':');
    const compiler = (await jars(COMPILER)).join(':');
    const javaSources = [...own.filter((file) => file.endsWith('.java')), generated];
    await sh([
      join(java, 'bin/java'),
      '-Xmx1500m',
      '-cp',
      compiler,
      'org.jetbrains.kotlin.cli.jvm.K2JVMCompiler',
      '-no-stdlib',
      '-no-reflect',
      '-nowarn',
      '-jvm-target',
      '17',
      '-cp',
      path,
      '-d',
      classes,
      ...own,
      ...lab,
      generated,
    ]);
    await sh([join(java, 'bin/javac'), '-nowarn', '-cp', `${classes}:${path}`, '-d', classes, ...javaSources]);
    // Two files instead of some three thousand: kind to the disk, and quicker to start from.
    for (const folder of ['classes', 'runtime']) {
      await sh([
        join(java, 'bin/jar'),
        '--create',
        '--no-compress',
        '--file',
        join(work, `${folder}.jar`),
        '-C',
        join(work, folder),
        '.',
      ]);
      rmSync(join(work, folder), { recursive: true });
    }
    writeFileSync(join(work, 'libraries'), [...libraries, android].join(':'));
  });
}

/** The relay (Tailscale's own derper, as Easy Connect uses it) and the lab's small network helpers. */
async function buildTools(checkout: string): Promise<string> {
  const version = /tailscale\.com (v\S+)/.exec(
    readFileSync(join(checkout, 'apps/mobile/tailcat-bridge/go.mod'), 'utf8')
  )![1]!;
  const sources = files(join(LAB, 'tools'), /\.go$|^go\.(mod|sum)$/);
  return once(`tools-${digest(sources, version)}`, async (work) => {
    const env = { GOTMPDIR: work, GOBIN: work };
    await Promise.all([
      sh(['go', 'install', '-trimpath', '-ldflags=-s -w', `tailscale.com/cmd/derper@${version}`], { env }),
      sh(['go', 'build', '-trimpath', '-ldflags=-s -w', '-o', join(work, 'labnet'), '.'], {
        cwd: join(LAB, 'tools'),
        env,
      }),
    ]);
  });
}

export type Built = { java: string; bridge: string; native: string; classPath: string; tools: string };

export async function build(checkout: string, app = join(checkout, 'apps/mobile/app')): Promise<Built> {
  mkdirSync(MEMORY, { recursive: true, mode: 0o700 });
  if (statSync(MEMORY).uid !== process.getuid?.()) throw new Error(`net-lab: ${MEMORY} belongs to somebody else.`);
  const java = await javaHome();
  const [bridge, tools] = [await buildBridge(checkout), await buildTools(checkout)];
  const native = await buildNative(app, java, bridge);
  const classPath = [
    join(native, 'classes.jar'),
    join(native, 'runtime.jar'),
    readFileSync(join(native, 'libraries'), 'utf8'),
  ].join(':');
  return { java, bridge: join(bridge, 'bridge'), native, classPath, tools };
}

if (import.meta.main) console.log(JSON.stringify(await build(process.argv[2]!), null, 2));
