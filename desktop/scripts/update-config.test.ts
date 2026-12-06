import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { DEFAULT_PUBLIC_KEY_FILE, makeUpdateConfig } from './update-config.ts';

const realRead = (f: string) => readFileSync(f, 'utf8');

describe('makeUpdateConfig', () => {
  it('defaults to the real Releases and the public key in the repo, with LF line ends and no autoInstall', () => {
    const c = makeUpdateConfig({ env: {}, readFile: realRead });
    expect(c.baseUrl).toBe('https://github.com/always0537/alweice-hub/releases/');
    expect(c.publicKey).toBe(readFileSync(DEFAULT_PUBLIC_KEY_FILE, 'utf8').replace(/\r\n/g, '\n'));
    expect(c.publicKey).toContain('-----BEGIN PUBLIC KEY-----\n');
    expect(c.publicKey).not.toContain('\r');
    expect(c).not.toHaveProperty('autoInstall');
  });

  it('takes the address and key file from the build environment, adds the ending slash and turns CRLF into LF', () => {
    const read: string[] = [];
    const c = makeUpdateConfig({
      env: { ALWEICE_UPDATE_BASE_URL: 'http://127.0.0.1:7899', ALWEICE_UPDATE_PUBLIC_KEY_FILE: '/keys/test.pem' },
      readFile: (f) => {
        read.push(f);
        return '-----BEGIN PUBLIC KEY-----\r\nAAAA\r\n-----END PUBLIC KEY-----\r\n';
      },
    });
    expect(read).toEqual(['/keys/test.pem']);
    expect(c).toEqual({ baseUrl: 'http://127.0.0.1:7899/', publicKey: '-----BEGIN PUBLIC KEY-----\nAAAA\n-----END PUBLIC KEY-----\n' });
  });

  it('refuses at build time an address the app would turn updates off for', () => {
    for (const bad of ['http://example.com/', 'ftp://127.0.0.1/', 'not a url']) {
      expect(() => makeUpdateConfig({ env: { ALWEICE_UPDATE_BASE_URL: bad }, readFile: realRead }), bad).toThrow(/must be https/);
    }
  });

  it('adds autoInstall only for ALWEICE_UPDATE_TEST_AUTO_INSTALL=1', () => {
    expect(makeUpdateConfig({ env: { ALWEICE_UPDATE_TEST_AUTO_INSTALL: '1' }, readFile: realRead }).autoInstall).toBe(true);
    expect(makeUpdateConfig({ env: { ALWEICE_UPDATE_TEST_AUTO_INSTALL: 'true' }, readFile: realRead })).not.toHaveProperty('autoInstall');
  });
});
