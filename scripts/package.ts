// Builds the Hub package for each platform: node scripts/package.ts [target...] [--skip-build]
// Output: release/alweice-hub-<version>-<target>.(zip|tar.gz) and release/SHA256SUMS
import { execFileSync, execSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { tarGz, zip, type Entry } from './archive.ts';

/** The Node version bundled into every package */
export const NODE_VERSION = '26.14.0';

export const TARGETS = {
  'win-x64': { node: 'win-x64', ext: 'zip' },
  'linux-x64': { node: 'linux-x64', ext: 'tar.gz' },
  'linux-arm64': { node: 'linux-arm64', ext: 'tar.gz' },
  'darwin-x64': { node: 'darwin-x64', ext: 'tar.gz' },
  'darwin-arm64': { node: 'darwin-arm64', ext: 'tar.gz' },
} as const;
export type Target = keyof typeof TARGETS;

const ROOT = fileURLToPath(new URL('..', import.meta.url));
const CACHE = join(ROOT, '.cache', 'node');
const RELEASE = join(ROOT, 'release');
// Git Bash puts GNU tar first on PATH, which reads D: as a remote host
const TAR = process.platform === 'win32' ? join(process.env.SystemRoot || 'C:/Windows', 'System32', 'tar.exe') : 'tar';

const posix = (p: string) => p.split('\\').join('/');

function walk(dir: string, skip: (rel: string) => boolean = () => false, base = dir): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((d) => {
    const full = join(dir, d.name);
    const rel = posix(relative(base, full));
    if (skip(rel)) return [];
    return d.isDirectory() ? walk(full, skip, base) : [rel];
  });
}

async function download(url: string, file: string) {
  const r = await fetch(url);
  if (!r.ok) throw new Error(`${url}: HTTP ${r.status}`);
  writeFileSync(file, Buffer.from(await r.arrayBuffer()));
}

/** The node binary for a target, downloaded once and checked against nodejs.org's SHASUMS256.txt */
async function nodeBinary(target: Target): Promise<Buffer> {
  const name = `node-v${NODE_VERSION}-${TARGETS[target].node}`;
  const archive = `${name}.${target === 'win-x64' ? 'zip' : 'tar.gz'}`;
  const base = `https://nodejs.org/dist/v${NODE_VERSION}`;
  mkdirSync(CACHE, { recursive: true });
  const file = join(CACHE, archive);
  if (!existsSync(file)) {
    console.log(`Downloading ${archive}`);
    await download(`${base}/${archive}`, file);
  }
  const sums = join(CACHE, `SHASUMS256-${NODE_VERSION}.txt`);
  if (!existsSync(sums)) await download(`${base}/SHASUMS256.txt`, sums);
  const expected = readFileSync(sums, 'utf8')
    .split('\n')
    .find((l) => l.endsWith(`  ${archive}`))
    ?.split(' ')[0];
  const actual = createHash('sha256').update(readFileSync(file)).digest('hex');
  if (!expected || expected !== actual) {
    rmSync(file);
    throw new Error(`Checksum mismatch for ${archive}; deleted it, run again`);
  }

  const member = target === 'win-x64' ? `${name}/node.exe` : `${name}/bin/node`;
  const out = mkdtempSync(join(tmpdir(), 'hub-node-'));
  if (archive.endsWith('.zip') && process.platform !== 'win32') execFileSync('unzip', ['-q', file, member, '-d', out]);
  else execFileSync(TAR, ['-xf', file, '-C', out, member]);
  const data = readFileSync(join(out, member));
  rmSync(out, { recursive: true, force: true });
  return data;
}

/** Production dependencies, installed once without the per-platform optional binaries */
function nodeModules(): string {
  const dir = join(ROOT, '.cache', 'prod');
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  for (const f of ['package.json', 'package-lock.json']) writeFileSync(join(dir, f), readFileSync(join(ROOT, f)));
  execSync('npm ci --omit=dev --omit=optional --ignore-scripts --no-audit --no-fund', { cwd: dir, stdio: 'inherit' });
  return join(dir, 'node_modules');
}

export function appPackageJson(pkg: { name: string; version: string; license: string; dependencies: Record<string, string> }) {
  const { name, version, license, dependencies } = pkg;
  return JSON.stringify({ name, version, private: true, type: 'module', license, dependencies }, null, 2) + '\n';
}

const lf = (b: Buffer) => Buffer.from(b.toString('utf8').replace(/\r\n/g, '\n'));

function entries(target: Target, node: Buffer, modules: string): Entry[] {
  const top = 'alweice-hub';
  const out: Entry[] = [{ path: top, dir: true }];
  const file = (path: string, data: Buffer, mode = 0o644) => out.push({ path: `${top}/${path}`, data, mode });
  const win = target === 'win-x64';

  file(win ? 'runtime/node.exe' : 'runtime/bin/node', node, 0o755);
  const pkg = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8'));
  file('app/package.json', Buffer.from(appPackageJson(pkg)));
  for (const f of walk(join(ROOT, 'server'), (rel) => rel.endsWith('.test.ts'))) file(`app/server/${f}`, readFileSync(join(ROOT, 'server', f)));
  for (const f of walk(join(ROOT, 'dist'))) file(`app/dist/${f}`, readFileSync(join(ROOT, 'dist', f)));
  for (const f of walk(modules)) file(`app/node_modules/${f}`, readFileSync(join(modules, f)), statSync(join(modules, f)).mode & 0o111 ? 0o755 : 0o644);
  for (const f of ['LICENSE', 'README.md']) file(f, readFileSync(join(ROOT, f)));

  const scripts = join(ROOT, 'packaging', win ? 'windows' : 'unix');
  for (const f of walk(scripts)) {
    const data = readFileSync(join(scripts, f));
    const executable = !win && (f.endsWith('.sh') || f.startsWith('bin/'));
    file(f, win ? data : lf(data), executable ? 0o755 : 0o644);
  }
  return out;
}

async function main(argv: string[]) {
  const skipBuild = argv.includes('--skip-build');
  const asked = argv.filter((a) => !a.startsWith('--'));
  for (const a of asked) if (!(a in TARGETS)) throw new Error(`Unknown target ${a}. Targets: ${Object.keys(TARGETS).join(', ')}`);
  const targets = (asked.length ? asked : Object.keys(TARGETS)) as Target[];

  if (!skipBuild) execSync('npm run build', { cwd: ROOT, stdio: 'inherit' });
  if (!existsSync(join(ROOT, 'dist', 'index.html'))) throw new Error('dist/ is missing; run npm run build');
  const modules = nodeModules();
  const version = JSON.parse(readFileSync(join(ROOT, 'package.json'), 'utf8')).version;

  mkdirSync(RELEASE, { recursive: true });
  for (const target of targets) {
    const list = entries(target, await nodeBinary(target), modules);
    const name = `alweice-hub-${version}-${target}.${TARGETS[target].ext}`;
    writeFileSync(join(RELEASE, name), TARGETS[target].ext === 'zip' ? zip(list) : tarGz(list));
    console.log(`${name}: ${(statSync(join(RELEASE, name)).size / 1048576).toFixed(1)} MB`);
  }
  writeFileSync(join(RELEASE, 'SHA256SUMS'), checksums(RELEASE, version));
}

/** sha256sum's format, for this version's package of each known target found in the folder; machines check their download against it */
export function checksums(dir: string, version: string): string {
  const names = new Set(Object.entries(TARGETS).map(([target, t]) => `alweice-hub-${version}-${target}.${t.ext}`));
  return readdirSync(dir)
    .filter((f) => names.has(f))
    .sort()
    .map((f) => `${createHash('sha256').update(readFileSync(join(dir, f))).digest('hex')}  ${f}\n`)
    .join('');
}

if (import.meta.main) {
  main(process.argv.slice(2)).catch((e: Error) => {
    console.error(e.message);
    process.exit(1);
  });
}
