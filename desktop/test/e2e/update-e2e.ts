// update-e2e (CI only): installs a 0.0.1 test build, lets it find 0.0.2 on a local release server and update
// itself, then checks the result. The builds carry autoInstall, a test key and http://127.0.0.1:7899/.
//   node desktop/test/e2e/update-e2e.ts keys          writes $E2E/key.pem and $E2E/pub.pem
//   node desktop/test/e2e/update-e2e.ts release       $E2E/release: the 0.0.2 installer plus stand-ins for the others
//   node desktop/test/e2e/update-e2e.ts run           every round for this platform
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { generateKeyPairSync } from 'node:crypto';
import { chmodSync, copyFileSync, existsSync, mkdirSync, openSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer, type Server } from 'node:http';
import { homedir, tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { installerName, MANIFEST_NAME, PLATFORM_KEYS, platformKey } from '../../../core/src/update-manifest.ts';

const E2E = process.env.E2E ?? join(process.env.RUNNER_TEMP ?? tmpdir(), 'update-e2e');
const DATA = process.env.HUB_DATA_DIR;
const SERVICE = process.env.HUB_SERVICE_NAME;
const PORT = 7801;
const SERVER_PORT = 7899;
/** A hang becomes a failure with a log instead of the job's time limit */
const HUB_TIMEOUT_MS = 60 * 1000;
const INSTALL_TIMEOUT_MS = 10 * 60 * 1000;
const OLD = '0.0.1';
const NEW = '0.0.2';
const KEY = platformKey(process.platform, process.arch);
const win = process.platform === 'win32';
const mac = process.platform === 'darwin';

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
const say = (text: string) => console.log(`[update-e2e ${new Date().toISOString()}] ${text}`);

async function until<T>(what: string, ms: number, check: () => T | null | undefined | false | Promise<T | null | undefined | false>): Promise<T> {
  const end = Date.now() + ms;
  for (;;) {
    try {
      const v = await check();
      if (v) return v;
    } catch {
      // The app may be between versions
    }
    if (Date.now() > end) throw new Error(`timed out after ${ms / 1000} s waiting for ${what}`);
    await sleep(3000);
  }
}

function check(ok: boolean, text: string): void {
  if (!ok) throw new Error(text);
  say(`ok: ${text}`);
}

// ---- keys and release ----

function keys(): void {
  mkdirSync(E2E, { recursive: true });
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  writeFileSync(join(E2E, 'pub.pem'), publicKey.export({ type: 'spki', format: 'pem' }));
  writeFileSync(join(E2E, 'key.pem'), privateKey.export({ type: 'pkcs8', format: 'pem' }), { mode: 0o600 });
  say(`wrote a test key pair in ${E2E}`);
}

function release(): void {
  if (!KEY) throw new Error(`no installer for ${process.platform}-${process.arch}`);
  const dir = join(E2E, 'release');
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  copyFileSync(join(E2E, NEW, installerName(NEW, KEY)), join(dir, installerName(NEW, KEY)));
  // The manifest needs all five; only this platform's is ever downloaded
  for (const k of PLATFORM_KEYS) if (k !== KEY) writeFileSync(join(dir, installerName(NEW, k)), `stand-in for ${k}\n`);
  say(`release folder ${dir}: ${readdirSync(dir).join(', ')}`);
}

// ---- the release server ----

const serving = { armed: false, bad: false };

function startServer(): Promise<Server> {
  const dir = join(E2E, 'release');
  const name = installerName(NEW, KEY!);
  const good = readFileSync(join(dir, name));
  // Same size, other bytes: only the hash tells them apart
  const bad = Buffer.from(good);
  for (let i = 0; i < bad.length; i += 4096) bad[i] = bad[i]! ^ 0xff;
  const manifest = readFileSync(join(dir, MANIFEST_NAME));
  const server = createServer((req, res) => {
    say(`server: ${req.method} ${req.url} (armed ${serving.armed}, bad ${serving.bad})`);
    if (req.url === `/latest/download/${MANIFEST_NAME}` && serving.armed) {
      res.writeHead(200, { 'content-type': 'application/json' }).end(manifest);
    } else if (req.url === `/download/v${NEW}/${name}` && serving.armed) {
      res.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': good.length }).end(serving.bad ? bad : good);
    } else {
      res.writeHead(404).end('Not Found');
    }
  });
  return new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(SERVER_PORT, '127.0.0.1', () => resolve(server));
  });
}

// ---- the installed app ----

const winDir = join(process.env.RUNNER_TEMP ?? tmpdir(), 'app');
const linuxDir = join(homedir(), '.local', 'share', 'alweice-hub', 'desktop');
const macApps = join(homedir(), 'Applications');
const macApp = join(macApps, 'Alweice Hub.app');
const agentLabel = 'com.alweice.e2e-launcher';
const agentPlist = join(homedir(), 'Library', 'LaunchAgents', `${agentLabel}.plist`);
const fakeBin = join(E2E, 'fake-bin');
const openLog = join(E2E, 'open.log');
const agentLog = join(E2E, 'agent.log');

const appExe = (): string => (win ? join(winDir, 'Alweice Hub.exe') : mac ? join(macApp, 'Contents', 'MacOS', 'Alweice Hub') : join(linuxDir, 'alweice-hub-desktop'));
const installed = (): boolean => existsSync(appExe());

/** The installed alweice-hub; a .cmd on Windows, which only cmd.exe runs */
function hub(args: string[]): { code: number; out: string; err: string } {
  const r = win
    ? spawnSync('cmd.exe', ['/d', '/c', join(winDir, 'bin', 'alweice-hub.cmd'), ...args], { encoding: 'utf8', windowsHide: true, timeout: HUB_TIMEOUT_MS })
    : spawnSync(mac ? join(macApp, 'Contents', 'Resources', 'bin', 'alweice-hub') : join(linuxDir, 'bin', 'alweice-hub'), args, { encoding: 'utf8', timeout: HUB_TIMEOUT_MS });
  return { code: r.status ?? -1, out: r.stdout ?? '', err: r.stderr ?? '' };
}

type Status = { runningVersion?: string; desktop: { running: boolean } };
function status(): Status | null {
  const r = hub(['status', '--json']);
  return r.code === 0 ? (JSON.parse(r.out.trim().split(/\r?\n/).pop()!) as Status) : null;
}

function readJson<T>(file: string): T | null {
  try {
    return JSON.parse(readFileSync(file, 'utf8')) as T;
  } catch {
    return null;
  }
}

const desktopFile = () => readJson<{ pid: number | null; windowOpen: boolean }>(join(DATA!, 'desktop.json'));
const updateFile = () => readJson<{ failed?: { log: string } | null; pending?: unknown; latest?: string }>(join(DATA!, 'update.json'));

function alive(pid: number | null | undefined): boolean {
  if (!pid) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (e) {
    return (e as NodeJS.ErrnoException).code === 'EPERM';
  }
}

/** Starts the installed app on its own, outside this process's group */
function startApp(args: string[], env: NodeJS.ProcessEnv = {}): void {
  const all = [...args, '--port', String(PORT), ...(process.platform === 'linux' ? ['--no-sandbox'] : [])];
  say(`starting ${appExe()} ${all.join(' ')}`);
  const child = spawn(appExe(), all, { detached: true, stdio: 'ignore', env: { ...process.env, ...env } });
  child.unref();
}

function runToEnd(command: string, args: string[]): number {
  say(`running ${command} ${args.join(' ')}`);
  const r = spawnSync(command, args, { stdio: 'inherit', windowsHide: true, timeout: INSTALL_TIMEOUT_MS });
  if (r.error) say(`${command}: ${r.error.message}`);
  return r.status ?? -1;
}

function runValue(): string | null {
  const r = spawnSync('reg', ['query', 'HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run', '/v', `${SERVICE}-desktop`], { encoding: 'utf8', windowsHide: true, timeout: 10000 });
  return r.status === 0 ? (r.stdout.split(/\r?\n/).find((l) => l.includes(`${SERVICE}-desktop`))?.trim() ?? null) : null;
}

/** Copies the app out of the dmg, as a user dragging it would */
function macCopyFrom(dmg: string): void {
  const mnt = join(E2E, 'mnt');
  execFileSync('hdiutil', ['attach', dmg, '-nobrowse', '-readonly', '-mountpoint', mnt]);
  try {
    mkdirSync(macApps, { recursive: true });
    execFileSync('cp', ['-R', join(mnt, 'Alweice Hub.app'), `${macApps}/`]);
  } finally {
    execFileSync('hdiutil', ['detach', mnt, '-force']);
  }
}

function agentAvailable(): boolean {
  const uid = process.getuid!();
  const r = spawnSync('launchctl', ['print', `gui/${uid}`], { encoding: 'utf8' });
  return r.status === 0;
}

function writeAgent(): void {
  const env: Record<string, string> = { HUB_DATA_DIR: DATA!, HUB_SERVICE_NAME: SERVICE!, PATH: `${fakeBin}:${process.env.PATH}`, TMPDIR: tmpdir() };
  const xml = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  mkdirSync(join(homedir(), 'Library', 'LaunchAgents'), { recursive: true });
  writeFileSync(
    agentPlist,
    `<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>${agentLabel}</string>
  <key>ProgramArguments</key>
  <array>
    <string>${xml(appExe())}</string>
    <string>--background</string>
    <string>--port</string>
    <string>${PORT}</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>StandardOutPath</key>
  <string>${xml(agentLog)}</string>
  <key>StandardErrorPath</key>
  <string>${xml(agentLog)}</string>
  <key>EnvironmentVariables</key>
  <dict>
${Object.entries(env)
  .map(([k, v]) => `    <key>${k}</key>\n    <string>${xml(v)}</string>`)
  .join('\n')}
  </dict>
</dict>
</plist>
`,
  );
  const r = spawnSync('launchctl', ['bootstrap', `gui/${process.getuid!()}`, agentPlist], { encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`launchctl bootstrap failed: ${r.stderr}`);
  say(`bootstrapped ${agentLabel}`);
}

function removeAgent(): void {
  if (!mac || !existsSync(agentPlist)) return;
  spawnSync('launchctl', ['bootout', `gui/${process.getuid!()}/${agentLabel}`]);
  rmSync(agentPlist, { force: true });
}

/** Stops whatever runs, removes the app and wipes the data folder */
async function uninstall(): Promise<void> {
  removeAgent();
  // Read while the app runs; after a forced stop desktop.json can keep a pid the OS has since given to another process
  const pid = desktopFile()?.pid ?? null;
  if (installed()) {
    const stop = hub(['stop']);
    if (stop.code !== 0) say(`alweice-hub stop ended with ${stop.code}: ${stop.out}${stop.err}`);
  }
  if (win && existsSync(join(winDir, 'unins000.exe'))) {
    const code = runToEnd(join(winDir, 'unins000.exe'), ['/VERYSILENT', '/SUPPRESSMSGBOXES', `/PORT=${PORT}`]);
    if (code !== 0) throw new Error(`the uninstaller ended with ${code}`);
    // Measured on the runner: unins000.exe hands over to a copy of itself in %TEMP% and ends at once
    await until('the uninstaller to finish', 2 * 60000, () => !existsSync(join(winDir, 'unins000.exe')) && !existsSync(appExe()));
  } else if (process.platform === 'linux' && existsSync(join(linuxDir, 'uninstall.sh'))) {
    runToEnd('/bin/sh', [join(linuxDir, 'uninstall.sh'), '--port', String(PORT)]);
  } else if (mac) {
    if (existsSync(macApps)) chmodSync(macApps, 0o755);
    rmSync(macApp, { recursive: true, force: true });
    rmSync(join(homedir(), 'Library', 'LaunchAgents', `com.alweice.${SERVICE}.desktop.plist`), { force: true });
  }
  // Never killed here: a pid alone can name a process that is not the app
  await until(`the app (pid ${pid}) to end`, 30000, () => !alive(pid));
  rmSync(DATA!, { recursive: true, force: true });
  mkdirSync(DATA!, { recursive: true });
  for (const name of readdirSync(tmpdir())) if (name.startsWith('alweice-hub-update-')) rmSync(join(tmpdir(), name), { recursive: true, force: true });
}

/** Installs 0.0.1 the way a user would; Setup and install.sh start it in the background */
function installOld(): void {
  const file = join(E2E, OLD, installerName(OLD, KEY!));
  if (win) {
    const code = runToEnd(file, ['/VERYSILENT', '/SUPPRESSMSGBOXES', `/DIR=${winDir}`, `/PORT=${PORT}`]);
    if (code !== 0) throw new Error(`Setup ended with ${code}`);
  } else if (mac) {
    macCopyFrom(file);
  } else {
    const dir = join(E2E, 'linux-old');
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir, { recursive: true });
    execFileSync('tar', ['-xzf', file, '-C', dir]);
    const code = runToEnd('/bin/sh', [join(dir, basename(file, '.tar.gz'), 'install.sh'), '--port', String(PORT)]);
    if (code !== 0) throw new Error(`install.sh ended with ${code}`);
  }
}

const running = (version: string) => until(`the app running ${version}`, 5 * 60000, () => {
  const s = status();
  return s?.desktop.running && s.runningVersion === version ? s : null;
});

function leftovers(): string[] {
  return readdirSync(tmpdir()).filter((n) => n.startsWith('alweice-hub-update-'));
}

async function noLeftovers(): Promise<void> {
  // Windows removes a download Setup still holds a minute later
  await until('the download folder to be removed', 3 * 60000, () => leftovers().length === 0);
  check(true, `no alweice-hub-update-* left in ${tmpdir()}`);
}

// ---- rounds ----

type Round = {
  name: string;
  /** installer: as Setup or install.sh leaves it (macOS: started in the background); normal: with its window; agent: by a LaunchAgent */
  start: 'installer' | 'normal' | 'agent';
  bad?: boolean;
  readOnlyApps?: boolean;
  /** macOS: no update; the installed swap.sh is run with a bad argument and has to start the app again */
  swapArgs?: boolean;
};

const ROUNDS: Round[] = [
  { name: 'with the window open', start: 'normal' },
  { name: 'in the background', start: 'installer' },
  { name: 'with a download that does not match', start: 'installer', bad: true },
  ...(mac
    ? ([
        { name: 'when the app can not be replaced', start: 'agent', readOnlyApps: true },
        { name: 'started by a LaunchAgent', start: 'agent' },
        { name: 'when swap.sh gets a bad argument', start: 'installer', swapArgs: true },
      ] as Round[])
    : []),
];

async function round(r: Round): Promise<'passed' | 'skipped'> {
  say(`==== round: ${r.name}`);
  if (r.start === 'agent' && !agentAvailable()) {
    say(`SKIPPED: launchctl has no gui/${process.getuid!()} domain on this runner`);
    return 'skipped';
  }
  await uninstall();
  serving.armed = false;
  serving.bad = r.bad === true;
  rmSync(openLog, { force: true });
  rmSync(agentLog, { force: true });
  rmSync(join(homedir(), 'Downloads', installerName(NEW, KEY!)), { force: true });

  installOld();
  if (r.start === 'installer') {
    // Armed before the app's first check, 30 s after it starts
    serving.armed = !r.swapArgs;
    if (mac) startApp(['--background']);
  } else if (r.start === 'agent') {
    serving.armed = true;
    if (r.readOnlyApps) chmodSync(macApps, 0o555);
    writeAgent();
  } else if (!mac) {
    // The app the installer started has not checked yet, and the server answers 404 until armed
    await running(OLD);
    const stop = hub(['stop']);
    check(stop.code === 0, `stopped the app the installer started ${stop.err}`);
  }
  if (r.start === 'normal') {
    startApp([]);
    serving.armed = true;
  }
  await running(OLD);
  const runBefore = win ? runValue() : null;

  if (r.swapArgs) {
    const before = desktopFile()?.pid;
    const dir = join(E2E, 'swap-args');
    rmSync(dir, { recursive: true, force: true });
    mkdirSync(dir, { recursive: true });
    // A copy, as the updater runs it
    copyFileSync(join(macApp, 'Contents', 'Resources', 'swap.sh'), join(dir, 'swap.sh'));
    const out = join(dir, 'swap.log');
    const args = [join(dir, 'swap.sh'), macApp, join(dir, 'missing.dmg'), String(before), '--port', String(PORT), '--unknown'];
    say(`running /bin/sh ${args.join(' ')}`);
    const fd = openSync(out, 'a');
    spawn('/bin/sh', args, { detached: true, stdio: ['ignore', fd, fd] }).unref();
    // What the updater does right after swap.sh starts; swap.sh only cares that the old process ends
    const stop = hub(['stop']);
    say(`alweice-hub stop ended with ${stop.code}: ${stop.out}${stop.err}`);
    await until('the old app to end', 30000, () => !alive(before));
    check(true, 'the old app ended');
    const s = await until('the app to be started again', 2 * 60000, () => {
      const st = status();
      const pid = desktopFile()?.pid;
      return st?.desktop.running && st.runningVersion === OLD && pid && pid !== before ? st : null;
    });
    check(s.runningVersion === OLD, `swap.sh started ${OLD} again after a bad argument`);
    const text = readFileSync(out, 'utf8');
    console.log(text);
    check(text.includes("unknown argument '--unknown'") && text.includes('putting the old app back'), 'swap.sh logged the bad argument and put the old app back');
    check(!existsSync(openLog), 'no dmg was opened (there was none)');
    return 'passed';
  }

  if (r.bad) {
    const file = await until('update.json to record the failure', 5 * 60000, () => (updateFile()?.failed ? updateFile() : null));
    const s = status();
    check(s?.runningVersion === OLD && s.desktop.running, `still running ${OLD} after a download that does not match`);
    check(!file?.pending, 'no pending update');
    check(!existsSync(join(DATA!, 'logs', 'update.log')), 'no installer was started (no update.log)');
    if (win) check(!existsSync(join(DATA!, 'logs', 'update-setup.log')), 'Setup did not run (no update-setup.log)');
    await noLeftovers();
    return 'passed';
  }

  if (r.readOnlyApps) {
    await until('swap.sh to open the dmg', 5 * 60000, () => existsSync(openLog));
    const s = await running(OLD);
    check(s.runningVersion === OLD, `the old app ${OLD} is back`);
    const kept = join(homedir(), 'Downloads', installerName(NEW, KEY!));
    check(existsSync(kept), `the dmg is in ${kept}`);
    const opened = readFileSync(openLog, 'utf8').trim().split('\n');
    check(opened.length === 1 && opened[0] === kept, `open was called once with the dmg (${opened.join(' | ')})`);
    await until('update.json to record the failure', 60000, () => updateFile()?.failed);
    check(existsSync(macApp) && !existsSync(join(macApps, '.Alweice Hub.app.new')), 'one app, nothing half-copied');
    chmodSync(macApps, 0o755);
    await noLeftovers();
    return 'passed';
  }

  const s = await running(NEW);
  check(s.runningVersion === NEW && s.desktop.running, `running ${NEW}`);
  // While the new version runs: it removes a download Setup still holds a minute later
  await noLeftovers();
  check(hub(['stop']).code === 0, 'stopped the new version');
  const windowOpen = desktopFile()?.windowOpen;
  check(windowOpen === (r.start === 'normal'), `windowOpen is ${windowOpen} after the update, as before it`);
  if (win) {
    const after = runValue();
    check(after === runBefore, `the Run value is unchanged: ${after}`);
  }
  if (mac) check(!existsSync(join(macApps, '.Alweice Hub.app.old')) && !existsSync(join(macApps, '.Alweice Hub.app.new')), 'no second copy of the app');
  const log = join(DATA!, 'logs', 'update.log');
  check(existsSync(log) && readFileSync(log, 'utf8').trim() !== '', `${log} has content`);
  if (win) {
    const setupLog = join(DATA!, 'logs', 'update-setup.log');
    check(existsSync(setupLog) && readFileSync(setupLog, 'utf8').trim() !== '', `Setup wrote its log to ${setupLog}${DATA!.includes(' ') ? ' (a path with a space)' : ''}`);
  }
  return 'passed';
}

function showLogs(): void {
  for (const p of [...['logs/hub.log', 'logs/update.log', 'logs/update-setup.log', 'update.json', 'desktop.json'].map((f) => join(DATA!, f)), agentLog]) {
    if (existsSync(p)) console.log(`---- ${p}\n${readFileSync(p, 'utf8').slice(-20000)}`);
  }
}

async function run(): Promise<void> {
  // The app installs only into its fixed places (~/.local/share/alweice-hub, ~/Applications), so a run replaces and
  // then removes the copy a person uses
  if (process.env.GITHUB_ACTIONS !== 'true') throw new Error('update-e2e installs into the real app locations: it only runs on CI runners');
  if (!DATA || !SERVICE?.startsWith('alweice-hub-test')) throw new Error('set HUB_DATA_DIR and a HUB_SERVICE_NAME starting with alweice-hub-test');
  if (process.env.HUB_UPDATE_CHECK === 'off') throw new Error('HUB_UPDATE_CHECK=off would turn the updater off');
  if (mac) {
    mkdirSync(fakeBin, { recursive: true });
    writeFileSync(join(fakeBin, 'open'), `#!/bin/sh\nprintf '%s\\n' "$*" >> '${openLog}'\n`, { mode: 0o755 });
  }
  const server = await startServer();
  const results: string[] = [];
  let failed = false;
  try {
    for (const r of ROUNDS) {
      try {
        results.push(`${await round(r)}: ${r.name}`);
      } catch (e) {
        failed = true;
        results.push(`FAILED: ${r.name}: ${(e as Error).message}`);
        showLogs();
      }
    }
  } finally {
    try {
      await uninstall();
    } catch (e) {
      say(`cleanup: ${(e as Error).message}`);
    }
    // An app's keep-alive connection would otherwise keep this process running
    server.closeAllConnections();
    server.close();
  }
  console.log(`\n${results.join('\n')}`);
  if (failed) process.exitCode = 1;
}

const command = process.argv[2];
if (command === 'keys') keys();
else if (command === 'release') release();
else if (command === 'run') await run();
else throw new Error('Usage: update-e2e.ts keys | release | run');
