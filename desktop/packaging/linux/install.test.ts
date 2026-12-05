import { spawnSync } from 'node:child_process';
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { linuxLauncherTemplate } from '../../src/launcher.ts';
import { PATH_LINE } from '../../src/shell-profile.ts';

// The app's executable is replaced by a script that records how it was run: through the launcher
// (`<cli.js> <command> ...`) or directly by install.sh (`--background`/`--resume ...`)
const FAKE_APP = `#!/bin/sh
echo "\${ALWEICE_HUB_LAUNCHER:-}|$*" >>"$HOME/calls.log"
if [ "$2" = status ] && [ -f "$HOME/status.json" ]; then cat "$HOME/status.json"; fi
if [ "$2" = stop ] && [ -f "$HOME/fail-stop" ]; then exit 1; fi
exit 0
`;

const RUNNING = JSON.stringify({ state: 'running', desktop: { running: true } });
const NOT_RUNNING = JSON.stringify({ state: 'stopped', desktop: { running: false } });

let root = '';
let home = '';
let pkg = '';
let dest = '';

/**
 * Each run gets a PATH of its own: the test runner's PATH has node_modules/.bin/alweice-hub, which would make every
 * fresh install look like the npm version is there.
 */
function run(script: string, args: string[] = [], env: NodeJS.ProcessEnv = {}) {
  const base: NodeJS.ProcessEnv = { PATH: '/usr/bin:/bin', HOME: home, HUB_DATA_DIR: join(home, 'data'), HUB_SERVICE_NAME: SERVICE, DISPLAY: ':99' };
  const all = { ...base, ...env };
  for (const [k, v] of Object.entries(all)) if (v === undefined) delete all[k];
  const r = spawnSync('sh', [script, ...args], { env: all, encoding: 'utf8' });
  return { code: r.status, out: r.stdout + r.stderr };
}
const calls = () => (existsSync(join(home, 'calls.log')) ? readFileSync(join(home, 'calls.log'), 'utf8').trim().split('\n') : []);
/** The command of each call: status, stop, --background, --resume */
const commands = () => calls().map((c) => (c.startsWith('|') ? c.slice(1).split(' ')[0] : c.split(' ')[1]));
const hub = () => join(dest, 'bin', 'alweice-hub');
const SERVICE = 'alweice-hub-test-linux';
const autostart = (name = SERVICE) => join(home, '.config', 'autostart', `${name}.desktop`);

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
/** install.sh starts the app in the background; waits until it has recorded the call */
async function waitFor(command: string) {
  for (let i = 0; i < 50 && !commands().includes(command); i++) await sleep(100);
}

function fakeOnPath(): string {
  const dir = join(root, 'npm-bin');
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, 'alweice-hub'), '#!/bin/sh\nexit 0\n');
  chmodSync(join(dir, 'alweice-hub'), 0o755);
  return dir;
}

async function installed(args: string[] = []) {
  const r = run(join(pkg, 'install.sh'), args);
  expect(r.code, r.out).toBe(0);
  await waitFor('--background');
  rmSync(join(home, 'calls.log'), { force: true });
}

describe.skipIf(process.platform === 'win32')('install.sh and uninstall.sh', () => {
  beforeEach(() => {
    root = mkdtempSync(join(tmpdir(), 'alweice-hub-linux-'));
    home = join(root, 'home');
    pkg = join(root, 'alweice-hub-0.1.0-linux-x64');
    dest = join(home, '.local', 'share', 'alweice-hub', 'desktop');
    mkdirSync(home);
    mkdirSync(join(pkg, 'resources', 'core', 'dist'), { recursive: true });
    writeFileSync(join(pkg, 'alweice-hub-desktop'), FAKE_APP);
    chmodSync(join(pkg, 'alweice-hub-desktop'), 0o755);
    writeFileSync(join(pkg, 'launcher.template'), linuxLauncherTemplate());
    writeFileSync(join(pkg, 'icon.png'), '');
    for (const f of ['install.sh', 'uninstall.sh']) cpSync(join(import.meta.dirname, f), join(pkg, f));
  });
  afterEach(() => rmSync(root, { recursive: true, force: true }));

  it('refuses a fresh install when the npm version is on PATH, and changes nothing', () => {
    const r = run(join(pkg, 'install.sh'), ['--port', '7801'], { PATH: `${fakeOnPath()}:/usr/bin:/bin` });
    expect(r.code).toBe(1);
    for (const s of ['alweice-hub stop', 'alweice-hub autostart off', 'npm uninstall -g @alweice0537/alweice-hub', 'run this installer again', 'cancel this installation']) {
      expect(r.out).toContain(s);
    }
    expect(existsSync(join(home, '.local'))).toBe(false);
    expect(existsSync(join(home, '.config'))).toBe(false);
    expect(existsSync(join(home, '.bashrc'))).toBe(false);
    expect(calls()).toEqual([]);
  });

  it('installs, writes the login item and starts the app in the background', async () => {
    writeFileSync(join(home, '.bashrc'), 'alias ll="ls -l"');
    const r = run(join(pkg, 'install.sh'), ['--port', '7801']);
    expect(r.code, r.out).toBe(0);

    expect(readFileSync(hub(), 'utf8')).toBe(linuxLauncherTemplate().replaceAll('@@APP_DIR@@', dest));
    expect(statSync(hub()).mode & 0o111).not.toBe(0);
    expect(existsSync(join(dest, 'uninstall.sh'))).toBe(true);
    expect(existsSync(join(dest, 'install.sh'))).toBe(false);
    expect(readFileSync(join(home, '.local', 'share', 'applications', 'alweice-hub.desktop'), 'utf8')).toContain(
      `Exec="${dest}/alweice-hub-desktop" --no-sandbox\n`,
    );
    expect(readFileSync(autostart(), 'utf8')).toBe(
      [
        '[Desktop Entry]',
        'Type=Application',
        'Name=Alweice Hub',
        `Icon=${dest}/icon.png`,
        `Exec="${dest}/alweice-hub-desktop" --background --no-sandbox --port 7801`,
        'X-GNOME-Autostart-enabled=true',
        '',
      ].join('\n'),
    );
    expect(readlinkSync(join(home, '.local', 'bin', 'alweice-hub'))).toBe(hub());
    expect(readFileSync(join(home, '.bashrc'), 'utf8')).toBe(`alias ll="ls -l"\n${PATH_LINE}\n`);
    expect(existsSync(join(home, '.zshrc'))).toBe(false);
    await waitFor('--background');
    // A fresh install has no installed copy to ask
    expect(calls()).toEqual(['|--background --no-sandbox --port 7801']);
  });

  it('names the login item alweice-hub without HUB_SERVICE_NAME and leaves --port out without it', async () => {
    // Under a temporary HOME, so the real name touches nothing of the user's
    const r = run(join(pkg, 'install.sh'), [], { HUB_SERVICE_NAME: undefined });
    expect(r.code, r.out).toBe(0);
    expect(existsSync(autostart())).toBe(false);
    expect(readFileSync(autostart('alweice-hub'), 'utf8')).toContain(`Exec="${dest}/alweice-hub-desktop" --background --no-sandbox\n`);
    await waitFor('--background');
    expect(calls()).toEqual(['|--background --no-sandbox']);
  });

  it('does not count its own link on PATH as the npm version', async () => {
    await installed();
    // Without the launcher this counts as a fresh install, while ~/.local/bin/alweice-hub still leads into the install folder
    rmSync(hub());
    rmSync(join(home, '.local', 'bin', 'alweice-hub'));
    symlinkSync(join(dest, 'alweice-hub-desktop'), join(home, '.local', 'bin', 'alweice-hub'));
    const r = run(join(pkg, 'install.sh'), [], { PATH: `${join(home, '.local', 'bin')}:/usr/bin:/bin` });
    expect(r.code, r.out).toBe(0);
  });

  it('does not start the app without a display', () => {
    const r = run(join(pkg, 'install.sh'), [], { DISPLAY: undefined, WAYLAND_DISPLAY: undefined });
    expect(r.code, r.out).toBe(0);
    expect(r.out).toContain('It will start the next time you log in to the desktop.');
    expect(existsSync(autostart())).toBe(true);
    expect(calls()).toEqual([]);
  });

  it('starts the app on Wayland too', async () => {
    expect(run(join(pkg, 'install.sh'), [], { DISPLAY: undefined, WAYLAND_DISPLAY: 'wayland-0' }).code).toBe(0);
    await waitFor('--background');
    expect(commands()).toEqual(['--background']);
  });

  it('quits a running app before an update and brings it back with --resume', async () => {
    await installed(['--port', '7801']);
    writeFileSync(join(home, 'status.json'), RUNNING);
    const r = run(join(pkg, 'install.sh'), ['--port', '7801']);
    expect(r.code, r.out).toBe(0);
    await waitFor('--resume');
    expect(calls().map((c) => c.split('|')[1]!.replace(`${dest}/resources/core/dist/cli.js `, ''))).toEqual([
      'status --json --port 7801',
      'stop --port 7801',
      '--resume --no-sandbox --port 7801',
    ]);
    expect(existsSync(`${dest}.previous`)).toBe(false);
  });

  it('leaves an app that was not running stopped after an update', async () => {
    await installed();
    writeFileSync(join(home, 'status.json'), NOT_RUNNING);
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    await sleep(500);
    expect(commands()).toEqual(['status']);
  });

  it('changes nothing when the running app does not quit', async () => {
    await installed();
    writeFileSync(join(dest, 'previous-version'), '');
    writeFileSync(join(home, 'status.json'), RUNNING);
    writeFileSync(join(home, 'fail-stop'), '');
    const r = run(join(pkg, 'install.sh'));
    expect(r.code).toBe(1);
    expect(r.out).toContain('nothing was changed');
    expect(existsSync(join(dest, 'previous-version'))).toBe(true);
    await sleep(500);
    expect(commands()).toEqual(['status', 'stop']);
  });

  it('puts the previous version back and brings the app back when the update fails', async () => {
    await installed();
    writeFileSync(join(dest, 'previous-version'), '');
    writeFileSync(join(home, 'status.json'), RUNNING);
    rmSync(join(pkg, 'launcher.template'));
    const r = run(join(pkg, 'install.sh'));
    expect(r.code).not.toBe(0);
    expect(r.out).toContain('Put the previous version back.');
    expect(existsSync(join(dest, 'previous-version'))).toBe(true);
    expect(existsSync(`${dest}.previous`)).toBe(false);
    await waitFor('--resume');
    expect(commands()).toEqual(['status', 'stop', '--resume']);
  });

  it('adds the PATH line once and to an existing .zshrc, and keeps an existing link', async () => {
    writeFileSync(join(home, '.zshrc'), '');
    mkdirSync(join(home, '.local', 'bin'), { recursive: true });
    writeFileSync(join(home, '.local', 'bin', 'alweice-hub'), 'mine');
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(readFileSync(join(home, '.bashrc'), 'utf8')).toBe(`${PATH_LINE}\n`);
    expect(readFileSync(join(home, '.zshrc'), 'utf8')).toBe(`${PATH_LINE}\n`);
    expect(readFileSync(join(home, '.local', 'bin', 'alweice-hub'), 'utf8')).toBe('mine');
  });

  it('installs even when a shell profile can not be changed', () => {
    mkdirSync(join(home, '.bashrc'));
    const r = run(join(pkg, 'install.sh'));
    expect(r.code, r.out).toBe(0);
    expect(r.out).toContain('add this line to it yourself');
  });

  it('uninstall quits the app and removes its login item and desktop.json, keeping the data and the PATH line', async () => {
    await installed(['--port', '7801']);
    mkdirSync(join(home, 'data', 'logs'), { recursive: true });
    writeFileSync(join(home, 'data', 'desktop.json'), '{}');
    const r = run(join(dest, 'uninstall.sh'), ['--port', '7801']);
    expect(r.code, r.out).toBe(0);
    expect(calls().map((c) => c.split(' ').slice(1).join(' '))).toEqual(['stop --port 7801']);
    expect(existsSync(dest)).toBe(false);
    expect(existsSync(autostart())).toBe(false);
    expect(existsSync(join(home, 'data', 'desktop.json'))).toBe(false);
    expect(existsSync(join(home, 'data', 'logs'))).toBe(true);
    expect(existsSync(join(home, '.local', 'bin', 'alweice-hub'))).toBe(false);
    expect(existsSync(join(home, '.local', 'share', 'applications', 'alweice-hub.desktop'))).toBe(false);
    expect(readFileSync(join(home, '.bashrc'), 'utf8')).toBe(`${PATH_LINE}\n`);
  });

  it('uninstall goes on when stop fails, and leaves a login item that starts something else', async () => {
    await installed();
    writeFileSync(join(home, 'fail-stop'), '');
    writeFileSync(autostart(), '[Desktop Entry]\nExec="/opt/other/alweice-hub-desktop" --background\n');
    const r = run(join(dest, 'uninstall.sh'));
    expect(r.code, r.out).toBe(0);
    expect(existsSync(dest)).toBe(false);
    expect(existsSync(autostart())).toBe(true);
  });

  it('refuses unknown options', () => {
    const r = run(join(pkg, 'install.sh'), ['--prefix', '/usr']);
    expect(r.code).not.toBe(0);
    expect(r.out).toContain('Unknown option --prefix');
    for (const bad of ['x', '0', '65536', '999999']) expect(run(join(pkg, 'install.sh'), ['--port', bad]).out).toContain('--port needs a number from 1 to 65535');
    expect(existsSync(dest)).toBe(false);
  });

  it('refuses a home folder whose path can not be quoted in the launcher', () => {
    const odd = join(root, 'a%b');
    mkdirSync(odd);
    const r = spawnSync('sh', [join(pkg, 'install.sh')], { env: { PATH: '/usr/bin:/bin', HOME: odd }, encoding: 'utf8' });
    expect(r.status).not.toBe(0);
    expect(r.stderr).toContain("Can't install into");
    expect(existsSync(join(odd, '.local'))).toBe(false);
  });

  it('refuses to run from a folder that is not an installation', () => {
    const r = run(join(pkg, 'uninstall.sh'));
    expect(r.code).not.toBe(0);
    expect(existsSync(pkg)).toBe(true);
  });
});
