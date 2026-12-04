import { chmodSync, cpSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { linuxLauncherTemplate, macLauncher, windowsLauncher } from '../src/launcher.ts';

const DESKTOP = join(import.meta.dirname, '..');
export const REPO = join(DESKTOP, '..');
export const STAGE = join(DESKTOP, '.stage');

type PackageJson = { name: string; version: string; dependencies?: Record<string, string> };

const readPackage = (dir: string): PackageJson => JSON.parse(readFileSync(join(dir, 'package.json'), 'utf8'));

/** Finds a package the way Node does: in node_modules of `from` or any folder above it */
function findPackage(name: string, from: string): string {
  for (let dir = from; ; dir = dirname(dir)) {
    const candidate = join(dir, 'node_modules', name);
    if (existsSync(join(candidate, 'package.json'))) return candidate;
    if (dirname(dir) === dir) throw new Error(`Cannot find ${name} (needed by ${from})`);
  }
}

/** The core's production dependencies and theirs, flattened into one node_modules */
function copyDependencies(coreDir: string, out: string): void {
  const seen = new Map<string, string>();
  const queue: [string, string][] = Object.keys(readPackage(coreDir).dependencies ?? {}).map((n) => [n, coreDir]);
  mkdirSync(join(out, 'node_modules'), { recursive: true });
  while (queue.length > 0) {
    const [name, from] = queue.shift()!;
    const dir = findPackage(name, from);
    const earlier = seen.get(name);
    if (earlier === dir) continue;
    // One flat node_modules can hold only one copy of each package
    if (earlier !== undefined) throw new Error(`Two copies of ${name} are needed (${earlier}, ${dir}); stage-core can't flatten them`);
    seen.set(name, dir);
    cpSync(dir, join(out, 'node_modules', name), { recursive: true, dereference: true });
    for (const dep of Object.keys(readPackage(dir).dependencies ?? {})) queue.push([dep, dir]);
  }
}

/** Copies the built core into <stage>/core and writes the launchers into <stage>/launchers */
export function stageCore(repo: string = REPO, stage: string = STAGE): void {
  const coreDir = join(repo, 'core');
  if (!existsSync(join(coreDir, 'dist', 'cli.js'))) throw new Error('core/dist is missing; run npm run build first.');
  rmSync(stage, { recursive: true, force: true });
  const out = join(stage, 'core');
  mkdirSync(out, { recursive: true });
  cpSync(join(coreDir, 'dist'), join(out, 'dist'), { recursive: true });
  cpSync(join(coreDir, 'package.json'), join(out, 'package.json'));
  copyDependencies(coreDir, out);

  const launchers = join(stage, 'launchers');
  for (const d of ['win', 'mac', 'linux']) mkdirSync(join(launchers, d), { recursive: true });
  writeFileSync(join(launchers, 'win', 'alweice-hub.cmd'), windowsLauncher());
  const mac = join(launchers, 'mac', 'alweice-hub');
  writeFileSync(mac, macLauncher());
  chmodSync(mac, 0o755);
  writeFileSync(join(launchers, 'linux', 'launcher.template'), linuxLauncherTemplate());
}

if (process.argv[1] === import.meta.filename) stageCore();
