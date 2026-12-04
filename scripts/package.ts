// Builds the Hub package for each platform: node scripts/package.ts [target...] [--skip-build]
// Output in release/: alweice-hub-<version>-win-x64.exe (installer), alweice-hub-<version>-<target>.tar.gz,
// alweice-hub-desktop-<version>-<target>.tar.gz (desktop app for install.sh --with-ui) and SHA256SUMS
import { execFileSync, execSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { tarGz, type Entry } from './archive.ts';

/** The Node version bundled into every package */
export const NODE_VERSION = '26.14.0';

export const TARGETS = {
  'win-x64': { node: 'win-x64', ext: 'exe', builder: ['--win', '--x64'] },
  'linux-x64': { node: 'linux-x64', ext: 'tar.gz', builder: ['--linux', '--x64'] },
  'linux-arm64': { node: 'linux-arm64', ext: 'tar.gz', builder: ['--linux', '--arm64'] },
  'darwin-x64': { node: 'darwin-x64', ext: 'tar.gz', builder: ['--mac', '--x64'] },
  'darwin-arm64': { node: 'darwin-arm64', ext: 'tar.gz', builder: ['--mac', '--arm64'] },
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

export const packageName = (version: string, target: Target) => `alweice-hub-${version}-${target}.${TARGETS[target].ext}`;
export const desktopName = (version: string, target: Target) => `alweice-hub-desktop-${version}-${target}.tar.gz`;

function writeTree(dir: string, list: Entry[]) {
  for (const e of list) {
    const p = join(dir, e.path);
    if ('dir' in e) mkdirSync(p, { recursive: true });
    else {
      mkdirSync(dirname(p), { recursive: true });
      writeFileSync(p, e.data);
    }
  }
}

/** The desktop app for a target as electron-builder leaves it unpacked */
function desktopApp(target: Target): string {
  const out = join(RELEASE, 'desktop', target);
  rmSync(out, { recursive: true, force: true });
  const cli = join(ROOT, 'node_modules', 'electron-builder', 'cli.js');
  execFileSync(process.execPath, [cli, '--dir', ...TARGETS[target].builder, `-c.directories.output=${out}`], { cwd: ROOT, stdio: 'inherit' });
  const dir = readdirSync(out).find((d) => d.endsWith('-unpacked') || d.startsWith('mac'));
  if (!dir) throw new Error(`electron-builder left no app in ${out}`);
  return join(out, dir);
}

/** Files at the top of a Linux Electron folder without an extension are its programs */
export const desktopMode = (rel: string) => (!rel.includes('/') && !rel.includes('.') ? 0o755 : 0o644);

function desktopArchive(target: Target, version: string) {
  const app = desktopApp(target);
  const file = join(RELEASE, desktopName(version, target));
  if (target.startsWith('darwin')) {
    execFileSync(TAR, ['-czf', file, '-C', app, 'Alweice Agent Hub.app']);
    return;
  }
  const top = 'alweice-hub-desktop';
  const list: Entry[] = [{ path: top, dir: true }, { path: `${top}/icon.png`, data: readFileSync(join(ROOT, 'packaging', 'icon.png')), mode: 0o644 }];
  for (const f of walk(app)) list.push({ path: `${top}/${f}`, data: readFileSync(join(app, f)), mode: desktopMode(f) });
  writeFileSync(file, tarGz(list));
}

function iscc(): string {
  const found = [
    process.env.ISCC,
    join(process.env.LOCALAPPDATA ?? '', 'Programs', 'Inno Setup 6', 'ISCC.exe'),
    join(process.env['ProgramFiles(x86)'] ?? 'C:/Program Files (x86)', 'Inno Setup 6', 'ISCC.exe'),
  ].find((c) => c && existsSync(c));
  if (!found) throw new Error('The Windows installer needs Inno Setup 6: winget install JRSoftware.InnoSetup, or set ISCC to its ISCC.exe');
  return found;
}

function windowsSetup(list: Entry[], version: string) {
  if (process.platform !== 'win32') throw new Error('The Windows installer can only be built on Windows');
  const stage = mkdtempSync(join(tmpdir(), 'hub-setup-'));
  writeTree(stage, list);
  const args = [`/DVersion=${version}`, `/DCore=${join(stage, 'alweice-hub')}`, `/DDesktop=${desktopApp('win-x64')}`, `/DOutDir=${RELEASE}`];
  execFileSync(iscc(), ['/Q', ...args, join(ROOT, 'packaging', 'setup', 'setup.iss')], { stdio: 'inherit' });
  rmSync(stage, { recursive: true, force: true });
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
    const name = packageName(version, target);
    if (target === 'win-x64') windowsSetup(list, version);
    else {
      writeFileSync(join(RELEASE, name), tarGz(list));
      if (target.startsWith('darwin') && process.platform !== 'darwin') console.log(`Skipped the ${target} desktop app: it can only be built on macOS`);
      else desktopArchive(target, version);
    }
    for (const f of [name, desktopName(version, target)])
      if (existsSync(join(RELEASE, f))) console.log(`${f}: ${(statSync(join(RELEASE, f)).size / 1048576).toFixed(1)} MB`);
  }
  writeFileSync(join(RELEASE, 'SHA256SUMS'), checksums(RELEASE, version));
}

/** sha256sum's format, for this version's packages and desktop apps found in the folder; machines check their download against it */
export function checksums(dir: string, version: string): string {
  const names = new Set((Object.keys(TARGETS) as Target[]).flatMap((t) => [packageName(version, t), desktopName(version, t)]));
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
