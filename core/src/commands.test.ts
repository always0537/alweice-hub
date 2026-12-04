import { afterEach, describe, expect, it, vi } from 'vitest';
import { DESKTOP_USAGE, main, parseArgs, USAGE } from './commands.ts';
import { VERSION } from './version.ts';

afterEach(() => vi.restoreAllMocks());

function capture() {
  const out = vi.spyOn(console, 'log').mockImplementation(() => {});
  const err = vi.spyOn(console, 'error').mockImplementation(() => {});
  return { out: () => out.mock.calls.flat().join('\n'), err: () => err.mock.calls.flat().join('\n') };
}

describe('parseArgs', () => {
  it('reads the command and options', () => {
    expect(parseArgs([])).toEqual({ command: 'help', port: 7800, json: false, ifNone: false });
    expect(parseArgs(['--help'])).toEqual({ command: 'help', port: 7800, json: false, ifNone: false });
    expect(parseArgs(['status', '--json', '--port', '7801'])).toEqual({ command: 'status', port: 7801, json: true, ifNone: false });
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
    expect(parseArgs(['autostart', 'on'])).toEqual({ command: 'autostart', port: 7800, json: false, ifNone: false, autostart: 'on' });
    expect(parseArgs(['autostart', 'off'])).toMatchObject({ command: 'autostart', autostart: 'off' });
    expect(parseArgs(['autostart', 'on', '--port', '7810'])).toMatchObject({ autostart: 'on', port: 7810 });
    expect(() => parseArgs(['autostart'])).toThrow('autostart needs on or off');
    expect(() => parseArgs(['autostart', 'maybe'])).toThrow('autostart needs on or off');
    expect(() => parseArgs(['autostart', '--port', '7810'])).toThrow('autostart needs on or off');
    expect(parseArgs(['autostart', '--port', '7810', 'on'])).toMatchObject({ autostart: 'on', port: 7810 });
    expect(() => parseArgs(['autostart', 'on', 'off'])).toThrow('Unexpected argument off');
  });

  it('has no install or uninstall in the npm copy', () => {
    expect(() => parseArgs(['install'])).toThrow('Unknown command install');
    expect(() => parseArgs(['install', '--if-none'])).toThrow('Unknown command install');
    expect(() => parseArgs(['uninstall'])).toThrow('Unknown command uninstall');
  });

  it('keeps install and uninstall in the desktop copy, without autostart', () => {
    expect(parseArgs(['install', '--if-none'], 'desktop')).toEqual({ command: 'install', port: 7800, json: false, ifNone: true });
    expect(parseArgs(['uninstall', '--port', '7801'], 'desktop')).toMatchObject({ command: 'uninstall', port: 7801 });
    expect(() => parseArgs(['status', '--if-none'], 'desktop')).toThrow('Unknown option --if-none');
    expect(() => parseArgs(['autostart', 'on'], 'desktop')).toThrow('Unknown command autostart');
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

  it('prints the old usage in the desktop copy', async () => {
    const io = capture();
    expect(await main(['--help'], { platform: process.platform, execPath: process.execPath, electron: true })).toBe(0);
    expect(io.out()).toBe(DESKTOP_USAGE);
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
