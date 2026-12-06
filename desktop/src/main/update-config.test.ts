import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { readUpdateConfig } from './update-config.ts';

const dirs: string[] = [];
afterEach(() => {
  for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true });
});

function dirWith(content: string | null): string {
  const dir = mkdtempSync(join(tmpdir(), 'alweice-hub-test-config-'));
  dirs.push(dir);
  if (content !== null) writeFileSync(join(dir, 'update-config.json'), content);
  return dir;
}

const KEY = '-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n';
const withBase = (baseUrl: string) => dirWith(JSON.stringify({ baseUrl, publicKey: KEY }));

describe('readUpdateConfig', () => {
  it('is null without the file or with a file it cannot read, and says why in the log', () => {
    const lines: string[] = [];
    expect(readUpdateConfig(dirWith(null), (t) => lines.push(t))).toBeNull();
    expect(readUpdateConfig(dirWith('{not json'), (t) => lines.push(t))).toBeNull();
    expect(readUpdateConfig(dirWith(JSON.stringify({ baseUrl: 'https://example.com/' })), (t) => lines.push(t))).toBeNull();
    expect(lines).toHaveLength(3);
    for (const l of lines) expect(l).toContain('updates are off');
  });

  it('refuses any address that is not https or plain http to 127.0.0.1', () => {
    for (const bad of ['ftp://127.0.0.1/', 'http://example.com/', 'http://127.0.0.1.evil.com/', 'http://localhost:7899/', 'file:///etc/', 'not a url']) {
      expect(readUpdateConfig(withBase(bad)), bad).toBeNull();
    }
  });

  it('accepts https anywhere and http://127.0.0.1 on any port', () => {
    expect(readUpdateConfig(withBase('http://127.0.0.1:7899/'))).toEqual({ baseUrl: 'http://127.0.0.1:7899/', publicKey: KEY, autoInstall: false });
    expect(readUpdateConfig(withBase('https://github.com/always0537/alweice-hub/releases'))?.baseUrl).toBe('https://github.com/always0537/alweice-hub/releases/');
  });

  it('reads autoInstall only when it is true', () => {
    expect(readUpdateConfig(dirWith(JSON.stringify({ baseUrl: 'https://x.test/', publicKey: KEY, autoInstall: true })))?.autoInstall).toBe(true);
    expect(readUpdateConfig(dirWith(JSON.stringify({ baseUrl: 'https://x.test/', publicKey: KEY, autoInstall: 'yes' })))?.autoInstall).toBe(false);
  });
});
