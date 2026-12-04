import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect, it } from 'vitest';
import { VERSION } from './version.ts';

it('matches the version in desktop/package.json', () => {
  const pkg = JSON.parse(readFileSync(join(process.cwd(), 'desktop', 'package.json'), 'utf8'));
  expect(VERSION).toBe(pkg.version);
});
