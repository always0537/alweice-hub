import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, expect, it } from 'vitest';
import { macLauncher, windowsLauncher } from '../src/launcher.ts';
import { REPO, stageCore } from './stage-core.ts';

const stage = mkdtempSync(join(tmpdir(), 'alweice-hub-stage-'));
afterAll(() => rmSync(stage, { recursive: true, force: true }));

const version = (file: string) => JSON.parse(readFileSync(file, 'utf8')).version;

it('copies the built core with the same version and writes the launchers', () => {
  stageCore(REPO, stage);
  expect(version(join(stage, 'core', 'package.json'))).toBe(version(join(REPO, 'core', 'package.json')));
  expect(existsSync(join(stage, 'core', 'dist', 'cli.js'))).toBe(true);
  expect(existsSync(join(stage, 'core', 'node_modules'))).toBe(true);
  expect(readFileSync(join(stage, 'launchers', 'win', 'alweice-hub.cmd'), 'utf8')).toBe(windowsLauncher());
  expect(readFileSync(join(stage, 'launchers', 'mac', 'alweice-hub'), 'utf8')).toBe(macLauncher());
  expect(readFileSync(join(stage, 'launchers', 'linux', 'launcher.template'), 'utf8')).toContain('@@APP_DIR@@');
});
