import { spawn, type ChildProcess } from 'node:child_process';
import { DEFAULT_PORT, dataDir, logFile } from './config.ts';
import { readCoreFile } from './core-file.ts';
import { parseArgs, runServer } from './commands.ts';
import { readDesktopFile } from './desktop-file.ts';
import { noDesktop as realNoDesktop } from './no-desktop.ts';
import { probe } from './probe.ts';
import { alive, kill, startTimes, verify } from './proc.ts';
import { desktopLoginItem } from './service/desktop-login-item.ts';
import { spawnEnv } from './spawn-env.ts';
import { isNewer } from './semver.ts';
import { url, type StatusJson } from './status.ts';
import { STOPPED_FORCED, stopCore } from './stop.ts';
import { readUpdateFile } from './update-file.ts';
import { API, VERSION } from './version.ts';
import { waitFor } from './wait.ts';

export type DesktopRuntime = { execPath: string; execArgs?: string[]; platform: NodeJS.Platform; env: NodeJS.ProcessEnv };
export type DesktopDeps = { noDesktop?: (env: NodeJS.ProcessEnv, platform: NodeJS.Platform) => Promise<boolean>; defaultPort?: number };

/** The installers match `"desktop":{"running":true}` as text, so this is printed with JSON.stringify and nothing else */
export type DesktopStatusJson = StatusJson & { desktop: { running: boolean } };

export const DESKTOP_APP_USAGE = `Alweice Hub ${VERSION}

Usage: alweice-hub <command>

  status [--json]   Is Alweice Hub running, and does it start at login
  start             Start Alweice Hub in the background
  stop              Quit Alweice Hub
  restart           Quit, then start
  run               Run only the core in the foreground (for debugging)
  version           Print the version
`;

const AUTOSTART_MESSAGE = 'Start at login is managed by the installer for the desktop app.';
const START_MS = 30000;
// `stop` worst case, app and core both hung: --quit 2 + app exit 8 + one start-time query 5 + port 3 = 18 s
const QUIT_PROCESS_MS = 2000;
const APP_EXIT_MS = 8000;
const POLL_MS = 500;
const PORT_FREE_MS = 3000;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function until(done: () => boolean, ms: number): Promise<void> {
  const end = Date.now() + ms;
  while (!done() && Date.now() < end) await sleep(POLL_MS);
}

/** `<app> ...execArgs <args>`, never through a shell, without the variables that make Electron act as Node */
function launch(rt: DesktopRuntime, args: string[]): ChildProcess {
  const all = [...(rt.execArgs ?? []), ...args, ...(rt.platform === 'linux' ? ['--no-sandbox'] : [])];
  const child = spawn(rt.execPath, all, { detached: true, stdio: 'ignore', env: spawnEnv(rt.env) });
  child.on('error', () => {});
  return child;
}

function appRunning(): boolean {
  const pid = readDesktopFile()?.pid;
  return pid != null && alive(pid);
}

async function status(json: boolean, defaultPort: number, platform: NodeJS.Platform): Promise<number> {
  const desktop = readDesktopFile();
  const port = desktop?.port ?? defaultPort;
  const [p, autostart] = await Promise.all([probe(port), desktopLoginItem.read(platform).catch(() => null)]);
  const s: DesktopStatusJson = {
    version: VERSION,
    api: API,
    port,
    state: p.state,
    ...(p.state === 'running' ? { runningVersion: p.version, runningApi: p.api, pid: p.pid, ...(p.execPath ? { runningExecPath: p.execPath } : {}) } : {}),
    manager: 'desktop',
    autostart,
    linger: null,
    launcher: null,
    dataDir: dataDir(),
    log: logFile(),
    desktop: { running: appRunning() },
  };
  if (json) {
    console.log(JSON.stringify(s));
    return 0;
  }
  // The running app's updater writes update.json; with the app not running, its offer can't be taken
  const latest = s.desktop.running ? readUpdateFile().latest : null;
  const update = latest && isNewer(latest, VERSION) ? [`Update:    ${latest} is available. Choose "Update to v${latest}" from the tray menu`] : [];
  const core =
    s.state === 'running' ? `yes, core ${s.runningVersion}, pid ${s.pid}, ${url(port)}` : s.state === 'stopped' ? 'no' : `no, port ${port} is used by another program`;
  console.log(
    [
      `Alweice Hub ${VERSION} (desktop app)`,
      `App:       ${s.desktop.running ? 'running' : 'not running'}`,
      `Core:      ${core}`,
      ...update,
      `At login:  ${autostart === null ? 'unknown' : autostart ? 'yes' : 'no'}`,
      `Data:      ${s.dataDir}`,
      `Log:       ${s.log}`,
    ].join('\n'),
  );
  return 0;
}

async function start(rt: DesktopRuntime, port: number | null, noDesktop: NonNullable<DesktopDeps['noDesktop']>): Promise<number> {
  const loginFirst = `Alweice Hub runs as a desktop app. Log in to the desktop first.\nLog: ${logFile()}`;
  if (await noDesktop(rt.env, rt.platform)) {
    console.error(loginFirst);
    return 1;
  }
  // When the app already runs, this second copy runs into its single-instance lock and does nothing
  launch(rt, ['--background', ...(port === null ? [] : ['--port', String(port)])]).unref();
  const until = Date.now() + START_MS;
  for (;;) {
    // The app writes the port its core got, which may differ from --port when that one is taken
    const corePort = readDesktopFile()?.port;
    if (corePort != null && (await probe(corePort)).state === 'running') {
      console.log(`Running: ${url(corePort)}`);
      return 0;
    }
    if (Date.now() >= until) break;
    await sleep(POLL_MS);
  }
  console.error(`Alweice Hub did not start within ${START_MS / 1000} seconds.\n${loginFirst}`);
  return 1;
}

async function waitExit(child: ChildProcess, ms: number): Promise<void> {
  if (child.exitCode !== null || child.signalCode !== null) return;
  await Promise.race([new Promise((r) => child.once('exit', r)), sleep(ms)]);
}

async function stop(rt: DesktopRuntime, defaultPort: number): Promise<number> {
  const before = readDesktopFile();
  const port = before?.port ?? defaultPort;
  const appPid = before?.pid ?? null;

  // Without a running copy, the --quit one finds nothing to tell and just exits
  const quitter = launch(rt, ['--quit']);
  await waitExit(quitter, QUIT_PROCESS_MS);
  if (quitter.exitCode === null && quitter.signalCode === null && quitter.pid) kill(quitter.pid);

  let forced = false;
  if (appPid !== null) {
    await until(() => !alive(appPid), APP_EXIT_MS);
    if (alive(appPid)) {
      const core = readCoreFile();
      const corePid = core && core.port === port ? core.pid : null;
      // One query for both: each start-time lookup can take seconds on Windows
      const times = await startTimes(corePid === null ? [appPid] : [appPid, corePid]);
      const app = before?.startedAt ? await verify(appPid, before.startedAt, times) : false;
      // A start time that could not be looked up is not proof the pid now belongs to another program
      const unknown = !app && (!before?.startedAt || times.get(appPid) == null);
      const targets = [...(app ? [appPid] : []), ...(corePid !== null && (await verify(corePid, core!.startedAt, times)) ? [corePid] : [])];
      for (const pid of targets) kill(pid);
      forced = targets.length > 0;
      if (forced) await Promise.all([waitFor(port, 'stopped', PORT_FREE_MS, POLL_MS), until(() => !alive(appPid), PORT_FREE_MS)]);
      if ((app || unknown) && alive(appPid)) {
        console.error(`Alweice Hub did not quit. See ${logFile()}`);
        return 1;
      }
    }
  }

  // A core left behind by an app that was killed earlier
  if ((await probe(port)).state !== 'stopped') {
    const r = await stopCore(port);
    if (!r.ok) {
      console.error(r.message);
      return 1;
    }
    if (r.foreign) {
      console.log(r.message);
      return 0;
    }
    forced ||= r.message === STOPPED_FORCED;
  }
  console.log(forced ? STOPPED_FORCED : 'Stopped.');
  return 0;
}

/** The desktop app's `alweice-hub`: start, stop and restart act on the whole app */
export async function desktopMain(argv: string[], rt: DesktopRuntime, deps: DesktopDeps = {}): Promise<number> {
  const defaultPort = deps.defaultPort ?? DEFAULT_PORT;
  const noDesktop = deps.noDesktop ?? realNoDesktop;
  // The npm package's hidden command; parseArgs knows it
  if (argv[0] === '_update-check') {
    console.error('Unknown command _update-check\n');
    console.error(DESKTOP_APP_USAGE);
    return 1;
  }
  if (argv[0] === 'autostart') {
    console.error(AUTOSTART_MESSAGE);
    return 1;
  }
  let args: ReturnType<typeof parseArgs>;
  try {
    args = parseArgs(argv);
  } catch (e) {
    console.error(`${(e as Error).message}\n`);
    console.error(DESKTOP_APP_USAGE);
    return 1;
  }
  // --port only means something to start and run: it picks the port the app's core tries first
  const port = argv.includes('--port') ? args.port : null;

  switch (args.command) {
    case 'help':
      console.log(DESKTOP_APP_USAGE);
      return 0;
    case 'version':
      console.log(VERSION);
      return 0;
    case 'run':
      return runServer(port ?? defaultPort);
    case 'status':
      return status(args.json, defaultPort, rt.platform);
    case 'start':
      return start(rt, port, noDesktop);
    case 'stop':
      return stop(rt, defaultPort);
    case 'restart': {
      const code = await stop(rt, defaultPort);
      return code === 0 ? start(rt, port, noDesktop) : code;
    }
  }
  return 1;
}
