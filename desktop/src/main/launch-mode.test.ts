import { describe, expect, it } from 'vitest';
import { activateGate, launchMode, secondInstanceAction } from './launch-mode.ts';

describe('launchMode', () => {
  it('opens normally without flags', () => {
    expect(launchMode(['Alweice Hub.exe'])).toEqual({ mode: 'normal', port: null });
    expect(launchMode(['electron', '.'])).toEqual({ mode: 'normal', port: null });
  });

  it('reads each mode', () => {
    expect(launchMode(['app', '--background'])).toEqual({ mode: 'background', port: null });
    expect(launchMode(['app', '--resume'])).toEqual({ mode: 'resume', port: null });
    expect(launchMode(['app', '--quit'])).toEqual({ mode: 'quit', port: null });
  });

  it('reads --port wherever it is', () => {
    expect(launchMode(['app', '--port', '7801', '--background'])).toEqual({ mode: 'background', port: 7801 });
    expect(launchMode(['app', '--background', '--port', '7801'])).toEqual({ mode: 'background', port: 7801 });
    expect(launchMode(['app', '--port', '65535'])).toEqual({ mode: 'normal', port: 65535 });
  });

  it('refuses a --port that is not 1 to 65535', () => {
    for (const bad of [['--port'], ['--port', 'abc'], ['--port', '0'], ['--port', '65536'], ['--port', '1e3'], ['--port', '--background']]) {
      const r = launchMode(['app', ...bad]);
      expect('error' in r && r.error).toMatch(/--port needs a number from 1 to 65535/);
    }
  });

  it('ignores Chromium switches, the app folder and the program path', () => {
    expect(launchMode(['/opt/electron', '/repo/desktop', '--no-sandbox', '--remote-debugging-port=9222', '--background', '--port', '7801'])).toEqual({
      mode: 'background',
      port: 7801,
    });
  });

  it('prefers --resume over --background', () => {
    expect(launchMode(['app', '--background', '--resume'])).toEqual({ mode: 'resume', port: null });
    expect(launchMode(['app', '--resume', '--background', '--port', '7801'])).toEqual({ mode: 'resume', port: 7801 });
  });

  it('lets --quit win over everything else, a bad --port included', () => {
    expect(launchMode(['app', '--background', '--quit', '--resume'])).toEqual({ mode: 'quit', port: null });
    expect(launchMode(['app', '--port', 'x', '--quit'])).toEqual({ mode: 'quit', port: null });
  });
});

describe('secondInstanceAction', () => {
  it('quits when the other copy asks through the lock data', () => {
    expect(secondInstanceAction(['app', '--quit'], { quit: true })).toBe('quit');
    expect(secondInstanceAction(['app'], { quit: true })).toBe('quit');
  });

  it('does not take --quit in argv as the request', () => {
    expect(secondInstanceAction(['app', '--quit'], {})).toBe('show');
    expect(secondInstanceAction(['app'], { quit: 'true' })).toBe('show');
  });

  it('does nothing for a login item or alweice-hub start', () => {
    expect(secondInstanceAction(['app', '--background', '--port', '7801'], {})).toBe('none');
    expect(secondInstanceAction(['app', '--port', '7801', '--background'], null)).toBe('none');
  });

  it('shows the window for anything else', () => {
    expect(secondInstanceAction(['app'], undefined)).toBe('show');
    expect(secondInstanceAction(['app', '--resume'], {})).toBe('show');
  });
});

describe('activateGate', () => {
  it('ignores activate before the app is up', () => {
    const g = activateGate(false);
    expect(g.activate()).toBe(false);
    g.ready();
    expect(g.activate()).toBe(true);
    expect(g.activate()).toBe(true);
  });

  it('started in the background, also ignores the first one after that', () => {
    const g = activateGate(true);
    expect(g.activate()).toBe(false);
    g.ready();
    expect(g.activate()).toBe(false);
    expect(g.activate()).toBe(true);
  });
});
