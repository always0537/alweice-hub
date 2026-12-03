import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { errorPage, locateCore, logFile, portArg } from './core.ts';
import { fill, stringsFor } from './strings.ts';

const base = { home: '/home/u', localAppData: 'C:\\Users\\u\\AppData\\Local', repo: '/src/hub' };

describe('locateCore', () => {
  it('uses the repo CLI with the PATH node in development', () => {
    expect(locateCore({ ...base, packaged: false, platform: 'win32' })).toEqual({ node: 'node', cli: join('/src/hub', 'server', 'cli.ts') });
  });

  it('uses the Windows install folder when packaged', () => {
    const root = join(base.localAppData, 'Programs', 'AlweiceHub');
    expect(locateCore({ ...base, packaged: true, platform: 'win32' })).toEqual({
      node: join(root, 'runtime', 'node.exe'),
      cli: join(root, 'app', 'server', 'cli.ts'),
    });
  });

  it.each(['linux', 'darwin'] as const)('uses ~/.local/share/alweice-hub on %s', (platform) => {
    const root = join('/home/u', '.local', 'share', 'alweice-hub');
    expect(locateCore({ ...base, packaged: true, platform })).toEqual({ node: join(root, 'runtime', 'bin', 'node'), cli: join(root, 'app', 'server', 'cli.ts') });
  });
});

describe('portArg', () => {
  it('reads --port and falls back to 7800', () => {
    expect(portArg(['electron', '.', '--port', '7801'])).toBe(7801);
    expect(portArg(['electron', '.'])).toBe(7800);
    expect(portArg(['electron', '.', '--port', 'x'])).toBe(7800);
    expect(portArg(['electron', '.', '--port', '70000'])).toBe(7800);
  });
});

describe('errorPage', () => {
  it('escapes the text it shows', () => {
    const page = decodeURIComponent(errorPage('<b>', 'a & "c"').replace(/^data:text\/html;charset=utf-8,/, ''));
    expect(page).toContain('&lt;b&gt;');
    expect(page).toContain('a &amp; &quot;c&quot;');
    expect(page).not.toContain('<b>');
  });
});

describe('logFile', () => {
  it('follows HUB_DATA_DIR like the core does', () => {
    expect(logFile({}, '/home/u')).toBe(join('/home/u', '.alweice-agent-hub', 'logs', 'hub.log'));
    expect(logFile({ HUB_DATA_DIR: '/tmp/d' }, '/home/u')).toBe(join('/tmp/d', 'logs', 'hub.log'));
  });
});

describe('strings', () => {
  it('picks Traditional Chinese for zh-TW and English otherwise', () => {
    expect(stringsFor('zh-TW').open).toBe('開啟視窗');
    expect(stringsFor('en-US').open).toBe('Open window');
    expect(stringsFor('ja').open).toBe('Open window');
  });

  it('fills placeholders and keeps unknown ones', () => {
    expect(fill('{a} {b}', { a: 'x' })).toBe('x {b}');
  });
});
