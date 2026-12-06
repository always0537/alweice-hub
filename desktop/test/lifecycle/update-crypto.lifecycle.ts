import { spawnSync } from 'node:child_process';
import { join } from 'node:path';
import { describe, expect, inject, it } from 'vitest';
import { DESKTOP, REPO } from './helpers.ts';

describe('the manifest check under Electron', () => {
  it("verifies an Ed25519 signature with Electron's crypto and refuses a changed payload", () => {
    const r = spawnSync(inject('electron'), [join(DESKTOP, 'test', 'lifecycle', 'fixtures', 'verify-manifest.mjs'), join(REPO, 'core', 'dist')], {
      env: { ...process.env, ELECTRON_RUN_AS_NODE: '1' },
      encoding: 'utf8',
      windowsHide: true,
    });
    expect(r.status, r.stderr).toBe(0);
    const out = JSON.parse(r.stdout);
    expect(out.electron).toMatch(/^\d+\./);
    expect(out.good).toMatchObject({ schema: 1, version: '0.3.0' });
    expect(out.tampered).toEqual({ error: 'the signature does not match the payload' });
  });
});
