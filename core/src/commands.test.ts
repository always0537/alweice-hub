import { afterEach, describe, expect, it, vi } from 'vitest';
import { main, parseArgs, USAGE } from './commands.ts';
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
    expect(parseArgs(['install', '--if-none'])).toEqual({ command: 'install', port: 7800, json: false, ifNone: true });
    expect(parseArgs(['start', '--port', '1']).port).toBe(1);
    expect(parseArgs(['start', '--port', '65535']).port).toBe(65535);
  });

  it('rejects bad input', () => {
    expect(() => parseArgs(['open'])).toThrow('Unknown command open');
    expect(() => parseArgs(['--port', '7801'])).toThrow('Unknown command --port');
    expect(() => parseArgs(['start', '--json'])).toThrow('Unknown option --json');
    expect(() => parseArgs(['status', '--if-none'])).toThrow('Unknown option --if-none');
    expect(() => parseArgs(['start', '--force'])).toThrow('Unknown option --force');
    expect(() => parseArgs(['start', 'now'])).toThrow('Unexpected argument now');
    for (const p of ['0', '65536', 'x', '7801.5', '-1']) expect(() => parseArgs(['start', '--port', p])).toThrow('--port');
    expect(() => parseArgs(['start', '--port'])).toThrow('--port');
  });
});

describe('main', () => {
  it('prints the usage with no command or --help', async () => {
    const io = capture();
    expect(await main([])).toBe(0);
    expect(await main(['--help'])).toBe(0);
    expect(io.out()).toContain(USAGE);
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
});
