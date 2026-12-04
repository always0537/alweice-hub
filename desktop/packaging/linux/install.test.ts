import { spawnSync } from 'node:child_process';
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, realpathSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { linuxLauncherTemplate } from '../../src/launcher.ts';
import { PATH_LINE } from '../../src/shell-profile.ts';

// The app's executable is replaced by a script that records how the launcher ran it
const FAKE_APP = `#!/bin/sh
echo "$ALWEICE_HUB_LAUNCHER|$*" >>"$HOME/calls.log"
if [ "$2" = status ] && [ -f "$HOME/status.json" ]; then cat "$HOME/status.json"; fi
if [ "$2" = install ] && [ -f "$HOME/fail-install" ]; then exit 1; fi
exit 0
`;

let root = '';
let home = '';
let pkg = '';
let dest = '';

function run(script: string, ...args: string[]) {
  const r = spawnSync('sh', [script, ...args], { env: { ...process.env, HOME: home }, encoding: 'utf8' });
  return { code: r.status, out: r.stdout + r.stderr };
}
const calls = () => (existsSync(join(home, 'calls.log')) ? readFileSync(join(home, 'calls.log'), 'utf8').trim().split('\n') : []);
const hub = () => join(dest, 'bin', 'alweice-hub');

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

  it('installs into the user folder and registers through the launcher', () => {
    writeFileSync(join(home, '.bashrc'), 'alias ll="ls -l"');
    const r = run(join(pkg, 'install.sh'), '--port', '7801');
    expect(r.code, r.out).toBe(0);

    expect(readFileSync(hub(), 'utf8')).toBe(linuxLauncherTemplate().replaceAll('@@APP_DIR@@', dest));
    expect(statSync(hub()).mode & 0o111).not.toBe(0);
    expect(existsSync(join(dest, 'uninstall.sh'))).toBe(true);
    expect(existsSync(join(dest, 'install.sh'))).toBe(false);
    expect(readFileSync(join(home, '.local', 'share', 'applications', 'alweice-hub.desktop'), 'utf8')).toContain(
      `Exec="${dest}/alweice-hub-desktop" --no-sandbox\n`,
    );
    expect(readlinkSync(join(home, '.local', 'bin', 'alweice-hub'))).toBe(hub());
    expect(readFileSync(join(home, '.bashrc'), 'utf8')).toBe(`alias ll="ls -l"\n${PATH_LINE}\n`);
    expect(existsSync(join(home, '.zshrc'))).toBe(false);
    expect(calls()).toEqual([
      `${hub()}|${dest}/resources/core/dist/cli.js status --json --port 7801`,
      `${hub()}|${dest}/resources/core/dist/cli.js install --if-none --port 7801`,
    ]);
  });

  it('adds the PATH line once and to an existing .zshrc, and keeps an existing link', () => {
    writeFileSync(join(home, '.zshrc'), '');
    mkdirSync(join(home, '.local', 'bin'), { recursive: true });
    writeFileSync(join(home, '.local', 'bin', 'alweice-hub'), 'mine');
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(readFileSync(join(home, '.bashrc'), 'utf8')).toBe(`${PATH_LINE}\n`);
    expect(readFileSync(join(home, '.zshrc'), 'utf8')).toBe(`${PATH_LINE}\n`);
    expect(readFileSync(join(home, '.local', 'bin', 'alweice-hub'), 'utf8')).toBe('mine');
  });

  it('stops the core this installation registered before upgrading', () => {
    expect(run(join(pkg, 'install.sh'), '--port', '7801').code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: [hub()] }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(pkg, 'install.sh'), '--port', '7801').code).toBe(0);
    expect(calls().map((c) => c.split(' ').slice(1).join(' '))).toEqual([
      'status --json --port 7801',
      'stop --port 7801',
      'status --json --port 7801',
      'install --if-none --port 7801',
    ]);
    expect(existsSync(`${dest}.previous`)).toBe(false);
  });

  it('puts the previous version back and stops the new core when install fails', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(dest, 'previous-version'), '');
    writeFileSync(join(home, 'fail-install'), '');
    rmSync(join(home, 'calls.log'));
    const r = run(join(pkg, 'install.sh'));
    expect(r.code).not.toBe(0);
    expect(r.out).toContain('Put the previous version back.');
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status', 'status', 'install', 'stop']);
    expect(existsSync(join(dest, 'previous-version'))).toBe(true);
    expect(existsSync(`${dest}.previous`)).toBe(false);
  });

  it('leaves a core it did not start running when install fails', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: null }));
    writeFileSync(join(home, 'fail-install'), '');
    rmSync(join(home, 'calls.log'));
    expect(run(join(pkg, 'install.sh')).code).not.toBe(0);
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status', 'status', 'install']);
  });

  it('installs even when a shell profile can not be changed', () => {
    mkdirSync(join(home, '.bashrc'));
    const r = run(join(pkg, 'install.sh'));
    expect(r.code, r.out).toBe(0);
    expect(r.out).toContain('add this line to it yourself');
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status', 'install']);
  });

  it('leaves a core registered by another copy running', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: ['/usr/bin/node', '/x/alweice-hub.js'] }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status', 'status', 'install']);
  });

  it('stops a core started from this folder without a login item before upgrading', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: null, runningExecPath: `${realpathSync(dest)}/alweice-hub-desktop` }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status', 'stop', 'status', 'install']);
  });

  it('leaves a core started from elsewhere without a login item running', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: null, runningExecPath: '/usr/bin/node' }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status', 'status', 'install']);
  });

  it('uninstall stops a core started from this folder without a login item, and only that one', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: null, runningExecPath: '/usr/bin/node' }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(dest, 'uninstall.sh')).code).toBe(0);
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status']);

    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: null, runningExecPath: `${realpathSync(dest)}/alweice-hub-desktop` }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(dest, 'uninstall.sh'), '--port', '7801').code).toBe(0);
    expect(calls().map((c) => c.split(' ').slice(1).join(' '))).toEqual(['status --json --port 7801', 'stop --port 7801']);
    expect(existsSync(dest)).toBe(false);
  });

  it('refuses unknown options', () => {
    const r = run(join(pkg, 'install.sh'), '--prefix', '/usr');
    expect(r.code).not.toBe(0);
    expect(r.out).toContain('Unknown option --prefix');
    expect(run(join(pkg, 'install.sh'), '--port', 'x').code).not.toBe(0);
    expect(existsSync(dest)).toBe(false);
  });

  it('refuses a home folder whose path can not be quoted in the launcher', () => {
    const odd = join(root, 'a%b');
    mkdirSync(odd);
    const r = spawnSync('sh', [join(pkg, 'install.sh')], { env: { ...process.env, HOME: odd }, encoding: 'utf8' });
    expect(r.status).not.toBe(0);
    expect(r.stderr).toContain("Can't install into");
    expect(existsSync(join(odd, '.local'))).toBe(false);
  });

  it('uninstalls the login item only when it points here, and keeps the PATH line', () => {
    expect(run(join(pkg, 'install.sh'), '--port', '7801').code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: [hub()] }));
    rmSync(join(home, 'calls.log'));
    const r = run(join(dest, 'uninstall.sh'), '--port', '7801');
    expect(r.code, r.out).toBe(0);
    expect(calls().map((c) => c.split(' ').slice(1).join(' '))).toEqual(['status --json --port 7801', 'uninstall --port 7801']);
    expect(existsSync(dest)).toBe(false);
    expect(existsSync(join(home, '.local', 'bin', 'alweice-hub'))).toBe(false);
    expect(existsSync(join(home, '.local', 'share', 'applications', 'alweice-hub.desktop'))).toBe(false);
    expect(readFileSync(join(home, '.bashrc'), 'utf8')).toBe(`${PATH_LINE}\n`);
  });

  it('does not uninstall a login item registered by another copy', () => {
    expect(run(join(pkg, 'install.sh')).code).toBe(0);
    writeFileSync(join(home, 'status.json'), JSON.stringify({ state: 'running', launcher: ['/usr/bin/node', '/x/alweice-hub.js'] }));
    rmSync(join(home, 'calls.log'));
    expect(run(join(dest, 'uninstall.sh')).code).toBe(0);
    expect(calls().map((c) => c.split(' ')[1])).toEqual(['status']);
    expect(existsSync(dest)).toBe(false);
  });

  it('refuses to run from a folder that is not an installation', () => {
    const r = run(join(pkg, 'uninstall.sh'));
    expect(r.code).not.toBe(0);
    expect(existsSync(pkg)).toBe(true);
  });
});
