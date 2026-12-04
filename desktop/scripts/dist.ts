import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { stageCore } from './stage-core.ts';

const DESKTOP = join(import.meta.dirname, '..');

const { values } = parseArgs({
  options: { dir: { type: 'boolean', default: false }, arch: { type: 'string', default: process.arch } },
});
const arch = values.arch!;
if (arch !== 'x64' && arch !== 'arm64') throw new Error(`Unsupported --arch ${arch}`);

const PLATFORM_FLAG: Partial<Record<NodeJS.Platform, string>> = { win32: '--win', darwin: '--mac', linux: '--linux' };
const platformFlag = PLATFORM_FLAG[process.platform];
if (!platformFlag) throw new Error(`Unsupported platform ${process.platform}`);

const require = createRequire(import.meta.url);

function electronBuilder(args: string[]): void {
  // electron-builder can't read the version of an Electron hoisted to the workspace root
  const electronVersion = JSON.parse(readFileSync(require.resolve('electron/package.json'), 'utf8')).version;
  const cli = require.resolve('electron-builder/cli.js');
  // A GH_TOKEN in CI would otherwise make electron-builder publish
  const all = [cli, ...args, `--${arch}`, '--publish', 'never', `--config.electronVersion=${electronVersion}`];
  execFileSync(process.execPath, all, { cwd: DESKTOP, stdio: 'inherit' });
}

stageCore();
electronBuilder([platformFlag, 'dir']);
