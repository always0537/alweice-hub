import { execFileSync } from 'node:child_process';
import { chmodSync, cpSync, existsSync, readFileSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { STAGE, stageCore } from './stage-core.ts';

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

const RELEASE = join(DESKTOP, 'release');
const VERSION: string = JSON.parse(readFileSync(join(DESKTOP, 'package.json'), 'utf8')).version;

function findIscc(): string {
  const candidates = [
    join(process.env.LOCALAPPDATA ?? '', 'Programs', 'Inno Setup 6', 'ISCC.exe'),
    'C:\\Program Files (x86)\\Inno Setup 6\\ISCC.exe',
  ];
  const found = candidates.find((c) => existsSync(c));
  if (!found) throw new Error(`Inno Setup 6 is not installed (looked for ${candidates.join(', ')})`);
  return found;
}

function windowsSetup(): void {
  if (arch !== 'x64') throw new Error('The Windows installer is x64 only');
  const iss = join(DESKTOP, 'packaging', 'windows', 'setup.iss');
  execFileSync(findIscc(), [`/DVersion=${VERSION}`, `/DOutDir=${RELEASE}`, iss], { stdio: 'inherit' });
}

/** linux-unpacked plus install.sh and friends, as one top-level folder in a tar.gz that keeps execute bits */
function linuxTarball(): void {
  const unpacked = join(RELEASE, arch === 'x64' ? 'linux-unpacked' : `linux-${arch}-unpacked`);
  const name = `alweice-hub-${VERSION}-linux-${arch}`;
  const top = join(RELEASE, name);
  rmSync(top, { recursive: true, force: true });
  cpSync(unpacked, top, { recursive: true, verbatimSymlinks: true });
  const linux = join(DESKTOP, 'packaging', 'linux');
  for (const f of ['install.sh', 'uninstall.sh']) {
    cpSync(join(linux, f), join(top, f));
    chmodSync(join(top, f), 0o755);
  }
  cpSync(join(STAGE, 'launchers', 'linux', 'launcher.template'), join(top, 'launcher.template'));
  cpSync(join(DESKTOP, 'resources', 'icon.png'), join(top, 'icon.png'));
  execFileSync('tar', ['-czf', join(RELEASE, `${name}.tar.gz`), '-C', RELEASE, name], { stdio: 'inherit' });
  rmSync(top, { recursive: true, force: true });
}

stageCore();
if (values.dir) {
  electronBuilder([platformFlag, 'dir']);
} else if (process.platform === 'win32') {
  electronBuilder([platformFlag, 'dir']);
  windowsSetup();
} else if (process.platform === 'darwin') {
  // dmg.artifactName in electron-builder.yml names it alweice-hub-<version>-mac-<arch>.dmg
  electronBuilder([platformFlag, 'dmg']);
} else {
  electronBuilder([platformFlag, 'dir']);
  linuxTarball();
}
