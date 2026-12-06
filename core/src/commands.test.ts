import { existsSync, rmSync } from 'node:fs';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { DESKTOP_APP_USAGE } from './desktop-commands.ts';
import { main, parseArgs, runServer, USAGE } from './commands.ts';
import { removeDesktopFile, writeDesktopFile } from './desktop-file.ts';
import { getStatus } from './status.ts';
import { updateFilePath, writeUpdateFile } from './update-file.ts';
import { VERSION } from './version.ts';

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllEnvs();
});

const desktop = { platform: process.platform, execPath: process.execPath, electron: true };

function capture() {
  const out = vi.spyOn(console, 'log').mockImplementation(() => {});
  const err = vi.spyOn(console, 'error').mockImplementation(() => {});
  return { out: () => out.mock.calls.flat().join('\n'), err: () => err.mock.calls.flat().join('\n') };
}

describe('parseArgs', () => {
  it('reads the command and options', () => {
    expect(parseArgs([])).toEqual({ command: 'help', port: 7800, json: false });
    expect(parseArgs(['--help'])).toEqual({ command: 'help', port: 7800, json: false });
    expect(parseArgs(['status', '--json', '--port', '7801'])).toEqual({ command: 'status', port: 7801, json: true });
    expect(parseArgs(['start', '--port', '1']).port).toBe(1);
    expect(parseArgs(['start', '--port', '65535']).port).toBe(65535);
  });

  it('rejects bad input', () => {
    expect(() => parseArgs(['open'])).toThrow('Unknown command open');
    expect(() => parseArgs(['--port', '7801'])).toThrow('Unknown command --port');
    expect(() => parseArgs(['start', '--json'])).toThrow('Unknown option --json');
    expect(() => parseArgs(['start', '--force'])).toThrow('Unknown option --force');
    expect(() => parseArgs(['start', 'now'])).toThrow('Unexpected argument now');
    for (const p of ['0', '65536', 'x', '7801.5', '-1']) expect(() => parseArgs(['start', '--port', p])).toThrow('--port');
    expect(() => parseArgs(['start', '--port'])).toThrow('--port');
  });

  it('reads autostart on and off, with a port for on', () => {
    expect(parseArgs(['autostart', 'on'])).toEqual({ command: 'autostart', port: 7800, json: false, autostart: 'on' });
    expect(parseArgs(['autostart', 'off'])).toMatchObject({ command: 'autostart', autostart: 'off' });
    expect(parseArgs(['autostart', 'on', '--port', '7810'])).toMatchObject({ autostart: 'on', port: 7810 });
    expect(() => parseArgs(['autostart'])).toThrow('autostart needs on or off');
    expect(() => parseArgs(['autostart', 'maybe'])).toThrow('autostart needs on or off');
    expect(() => parseArgs(['autostart', '--port', '7810'])).toThrow('autostart needs on or off');
    expect(parseArgs(['autostart', '--port', '7810', 'on'])).toMatchObject({ autostart: 'on', port: 7810 });
    expect(() => parseArgs(['autostart', 'on', 'off'])).toThrow('Unexpected argument off');
  });

  it('has no install or uninstall', () => {
    expect(() => parseArgs(['install'])).toThrow('Unknown command install');
    expect(() => parseArgs(['install', '--if-none'])).toThrow('Unknown command install');
    expect(() => parseArgs(['uninstall'])).toThrow('Unknown command uninstall');
    expect(() => parseArgs(['status', '--if-none'])).toThrow('Unknown option --if-none');
  });
});

describe('main', () => {
  it('prints the usage with no command or --help', async () => {
    const io = capture();
    expect(await main([])).toBe(0);
    expect(await main(['--help'])).toBe(0);
    expect(io.out()).toContain(USAGE);
    expect(USAGE).toContain('autostart on|off');
    expect(USAGE).not.toContain('install');
  });

  it('prints the desktop app usage in the desktop copy', async () => {
    const io = capture();
    expect(await main(['--help'], desktop)).toBe(0);
    expect(io.out()).toBe(DESKTOP_APP_USAGE);
  });

  it('prints the version', async () => {
    const io = capture();
    expect(await main(['version'])).toBe(0);
    expect(io.out()).toBe(VERSION);
  });

  it('prints an error and the usage for bad input', async () => {
    const io = capture();
    expect(await main(['frobnicate'])).toBe(1);
    expect(io.err()).toContain('Unknown command frobnicate');
    expect(io.err()).toContain('Usage: alweice-hub');
    expect(await main(['start', '--json'])).toBe(1);
    expect(await main(['stop', '--port', '70000'])).toBe(1);
  });

  it('calls install and uninstall unknown in the npm copy', async () => {
    const io = capture();
    expect(await main(['install', '--port', '7801'])).toBe(1);
    expect(await main(['uninstall'])).toBe(1);
    expect(await main(['autostart', 'maybe'])).toBe(1);
    const err = io.err();
    expect(err).toContain('Unknown command install');
    expect(err).toContain('Unknown command uninstall');
    expect(err).toContain('autostart needs on or off');
    expect(err).toContain('autostart on|off');
  });
});

describe('main in the desktop copy', () => {
  it('has no install or uninstall: they are unknown commands', async () => {
    const io = capture();
    expect(await main(['install'], desktop)).toBe(1);
    expect(await main(['install', '--if-none', '--port', '7801'], desktop)).toBe(1);
    expect(await main(['uninstall', '--port', '7801'], desktop)).toBe(1);
    const err = io.err();
    expect(err).toContain('Unknown command install');
    expect(err).toContain('Unknown command uninstall');
    expect(err).toContain('Usage: alweice-hub');
  });

  it('refuses autostart: the installer manages it', async () => {
    const io = capture();
    expect(await main(['autostart', 'on'], desktop)).toBe(1);
    expect(await main(['autostart', 'off'], desktop)).toBe(1);
    expect(io.err()).toContain('managed by the installer');
  });

  it('reports whether the desktop app runs in status --json', async () => {
    // The desktop status probes the port desktop.json records (7800 without one): point it at a test port
    writeDesktopFile({ app: 'x', port: 7801 });
    try {
      const io = capture();
      expect(await main(['status', '--json'], desktop)).toBe(0);
      const s = JSON.parse(io.out());
      expect(s.port).toBe(7801);
      expect(s.desktop).toEqual({ running: false });
      expect(s.manager).toBe('desktop');
    } finally {
      removeDesktopFile();
    }
  });
});

describe('runServer', () => {
  const served = async () => ({ ok: true as const, close: async () => {} });

  it('starts the npm update check only when asked and not turned off', async () => {
    capture();
    vi.stubEnv('HUB_UPDATE_CHECK', '');
    const startUpdateCheck = vi.fn();
    expect(await runServer(7801, { updateCheck: true }, { serve: served, startUpdateCheck })).toBe(-1);
    expect(startUpdateCheck).toHaveBeenCalledTimes(1);

    startUpdateCheck.mockClear();
    expect(await runServer(7801, {}, { serve: served, startUpdateCheck })).toBe(-1);
    expect(await runServer(7801, undefined, { serve: served, startUpdateCheck })).toBe(-1);
    expect(startUpdateCheck).not.toHaveBeenCalled();

    vi.stubEnv('HUB_UPDATE_CHECK', 'off');
    expect(await runServer(7801, { updateCheck: true }, { serve: served, startUpdateCheck })).toBe(-1);
    expect(startUpdateCheck).not.toHaveBeenCalled();
  });

  it('does not start the check when the port is taken', async () => {
    capture();
    vi.stubEnv('HUB_UPDATE_CHECK', '');
    const startUpdateCheck = vi.fn();
    const error = Object.assign(new Error('in use'), { code: 'EADDRINUSE' });
    expect(await runServer(7801, { updateCheck: true }, { serve: async () => ({ ok: false, error }), startUpdateCheck })).toBe(1);
    expect(startUpdateCheck).not.toHaveBeenCalled();
  });
});

describe('the update check in the npm copy', () => {
  afterEach(() => rmSync(updateFilePath(), { force: true }));

  it('knows _update-check without listing it, and takes no arguments', () => {
    expect(parseArgs(['_update-check'])).toEqual({ command: '_update-check', port: 7800, json: false });
    expect(() => parseArgs(['_update-check', '--port', '7801'])).toThrow('Unexpected argument --port');
    expect(() => parseArgs(['_update-check', 'now'])).toThrow('Unexpected argument now');
    expect(USAGE).not.toContain('_update-check');
  });

  it('runs _update-check without asking npm when the check is off', async () => {
    capture();
    vi.stubEnv('HUB_UPDATE_CHECK', 'off');
    expect(await main(['_update-check'])).toBe(0);
    expect(existsSync(updateFilePath())).toBe(false);
  });

  it('prints the update line from update.json and leaves status --json as it was', async () => {
    // A login item name no other test file registers, so the output can't change between runs
    vi.stubEnv('HUB_SERVICE_NAME', 'alweice-hub-test-cmd-update');
    const run = async (argv: string[]) => {
      const io = capture();
      expect(await main(argv)).toBe(0);
      const out = io.out();
      vi.restoreAllMocks();
      return out;
    };
    const status = ['status', '--port', '7801'];
    const before = { text: await run(status), json: await run([...status, '--json']) };
    expect(before.text).not.toContain('Update:');

    writeUpdateFile({ attemptedAt: new Date().toISOString(), checkedAt: new Date().toISOString(), latest: '9.9.9' });
    const text = await run(status);
    expect(text).toContain('Update:    9.9.9 is available. Run npm i -g @alweice0537/alweice-hub@latest, then alweice-hub restart\nAt login:');
    expect(await run([...status, '--json'])).toBe(before.json);
    // What status --json printed before update.json existed: getStatus, stringified, nothing else
    expect(before.json).toBe(JSON.stringify(await getStatus(7801)));
    const known = ['version', 'api', 'port', 'state', 'runningVersion', 'runningApi', 'pid', 'runningExecPath', 'manager', 'autostart', 'linger', 'launcher', 'dataDir', 'log'];
    expect(Object.keys(JSON.parse(before.json)).filter((k) => !known.includes(k))).toEqual([]);
  });
});
