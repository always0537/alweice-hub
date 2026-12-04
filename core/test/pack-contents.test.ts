import { execSync } from 'node:child_process';
import { join } from 'node:path';
import { expect, it } from 'vitest';

const core = join(import.meta.dirname, '..');

it('publishes only the entry, the compiled JavaScript and the package docs', () => {
  // Windows' npm is npm.cmd, which execFile can't start without a shell
  const out = execSync('npm pack --dry-run --json', { cwd: core, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  const files: string[] = JSON.parse(out)[0].files.map((f: { path: string }) => f.path.replaceAll('\\', '/'));
  expect(files).toContain('bin/alweice-hub.js');
  expect(files).toContain('dist/cli.js');
  // The desktop app starts its bundled core from this entry
  expect(files).toContain('dist/desktop-core.js');
  const allowed = (f: string) => ['package.json', 'README.md', 'LICENSE'].includes(f) || f.startsWith('bin/') || f.startsWith('dist/');
  expect(files.filter((f) => !allowed(f))).toEqual([]);
  const dist = files.filter((f) => f.startsWith('dist/'));
  expect(dist.filter((f) => f.endsWith('.test.js') || f.endsWith('.ts'))).toEqual([]);
  expect(files.filter((f) => f.endsWith('.d.ts'))).toEqual(['bin/check-node.d.ts']);
}, 60000);
