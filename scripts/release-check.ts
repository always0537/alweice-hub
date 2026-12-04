import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { appendFileSync, existsSync, readdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

export const PACKAGE = '@alweice0537/alweice-hub';
const ROOT = join(import.meta.dirname, '..');

export type Parsed = { version: string } | { error: string };

export function parseTag(tag: string): Parsed {
  if (!/^v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(tag)) {
    return { error: `Tag ${tag} is not v<major>.<minor>.<patch> (pre-release and other formats are not released)` };
  }
  return { version: tag.slice(1) };
}

export function checkVersions(tagVersion: string, coreVersion: string, desktopVersion: string): string[] {
  const errors: string[] = [];
  if (coreVersion !== tagVersion) errors.push(`core/package.json has version ${coreVersion}, the tag has ${tagVersion}`);
  if (desktopVersion !== tagVersion) {
    errors.push(`desktop/package.json has version ${desktopVersion}, the tag has ${tagVersion}`);
  }
  return errors;
}

export type NpmDecision = 'publish' | 'skip' | 'fail';

export function npmDecision(remoteShasum: string | null, localShasum: string): NpmDecision {
  if (remoteShasum === null) return 'publish';
  return remoteShasum === localShasum ? 'skip' : 'fail';
}

export function expectedAssets(version: string): string[] {
  return ['win-x64.exe', 'mac-arm64.dmg', 'mac-x64.dmg', 'linux-x64.tar.gz', 'linux-arm64.tar.gz'].map(
    (suffix) => `alweice-hub-${version}-${suffix}`,
  );
}

export function missingAssets(expected: string[], existing: string[]): string[] {
  return expected.filter((name) => !existing.includes(name));
}

export function sha256sums(files: { name: string; path: string }[]): string {
  return [...files]
    .sort((a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
    .map((f) => `${createHash('sha256').update(readFileSync(f.path)).digest('hex')}  ${f.name}\n`)
    .join('');
}

export type Run = { status: number | null; stdout: string; stderr: string };

/** From `git merge-base --is-ancestor <tag> origin/master` */
export function ancestorError(tag: string, git: Run): string | null {
  if (git.status === 0) return null;
  if (git.status === 1) return `Tag ${tag} points at a commit that is not on origin/master`;
  return `Could not check whether tag ${tag} is on origin/master:\n${git.stderr}`;
}

/** From `npm view <package>@<version> dist.shasum` */
export function remoteShasumFrom(npm: Run): { shasum: string | null } | { error: string } {
  if (npm.status === 0) return { shasum: npm.stdout.trim() || null };
  // npm 11 exits 1 with E404 when the package or the version does not exist
  if (npm.stderr.includes('E404')) return { shasum: null };
  return { error: `npm view failed:\n${npm.stderr}` };
}

function run(file: string, args: string[]): Run {
  const r = spawnSync(file, args, { cwd: ROOT, encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
  return { status: r.status, stdout: r.stdout ?? '', stderr: (r.stderr ?? '') + (r.error ? String(r.error) : '') };
}

function packageVersion(dir: string): string {
  return JSON.parse(readFileSync(join(ROOT, dir, 'package.json'), 'utf8')).version;
}

function output(key: string, value: string): void {
  if (process.env.GITHUB_OUTPUT) appendFileSync(process.env.GITHUB_OUTPUT, `${key}=${value}\n`);
}

function fail(message: string): never {
  console.error(message);
  process.exit(1);
}

function verify(args: string[]): void {
  const tag = args[0];
  if (!tag) fail('Usage: verify <tag> [--skip-ancestor]');
  const parsed = parseTag(tag);
  if ('error' in parsed) fail(parsed.error);
  const errors = checkVersions(parsed.version, packageVersion('core'), packageVersion('desktop'));
  if (errors.length > 0) fail(errors.join('\n'));
  if (!args.includes('--skip-ancestor')) {
    const error = ancestorError(tag, run('git', ['merge-base', '--is-ancestor', `${tag}^{commit}`, 'origin/master']));
    if (error) fail(error);
  }
  console.log(`${tag} is ready to release`);
}

function npmCommand(): string[] {
  if (process.platform !== 'win32') return ['npm'];
  // npm is npm.cmd on Windows, which execFile cannot start without a shell
  return [process.execPath, join(dirname(process.execPath), 'node_modules', 'npm', 'bin', 'npm-cli.js')];
}

function remoteShasum(version: string): string | null {
  const [file, ...pre] = npmCommand();
  const result = remoteShasumFrom(run(file!, [...pre, 'view', `${PACKAGE}@${version}`, 'dist.shasum']));
  if ('error' in result) fail(result.error);
  return result.shasum;
}

function npmDecisionCommand(args: string[]): void {
  const tgz = args[0];
  if (!tgz) fail('Usage: npm-decision <tgz>');
  const version = packageVersion('core');
  const remote = remoteShasum(version);
  const local = createHash('sha1').update(readFileSync(tgz)).digest('hex');
  const decision = npmDecision(remote, local);
  if (decision === 'fail') {
    fail(`${PACKAGE}@${version} is already on npm with shasum ${remote}, but this build has ${local}`);
  }
  console.log(decision);
  output('decision', decision);
}

function missingCommand(args: string[]): void {
  const version = args[0];
  const at = args.indexOf('--existing');
  if (!version || at === -1) fail('Usage: missing <version> --existing <file...>');
  const missing = missingAssets(expectedAssets(version), args.slice(at + 1));
  for (const name of missing) console.log(name);
  output('missing', missing.join(' '));
}

export function missingArtifacts(version: string, files: string[]): string[] {
  const missing = missingAssets(expectedAssets(version), files);
  if (!files.some((f) => f.endsWith('.tgz'))) missing.push('the core .tgz');
  return missing;
}

function checkArtifacts(args: string[]): void {
  const [version, dir] = args;
  if (!version || !dir) fail('Usage: check-artifacts <version> <dir>');
  const missing = missingArtifacts(version, existsSync(dir) ? readdirSync(dir) : []);
  if (missing.length > 0) {
    fail(`Missing: ${missing.join(', ')}\nArtifacts from this attempt are missing; use Re-run all jobs`);
  }
  console.log('All artifacts are here');
}

export function writeSums(version: string, dir: string): { text: string } | { missing: string[] } {
  const files = expectedAssets(version).map((name) => ({ name, path: join(dir, name) }));
  const missing = files.filter((f) => !existsSync(f.path)).map((f) => f.name);
  if (missing.length > 0) return { missing };
  const text = sha256sums(files);
  writeFileSync(join(dir, 'SHA256SUMS'), text);
  return { text };
}

function sums(args: string[]): void {
  const [version, dir] = args;
  if (!version || !dir) fail('Usage: sums <version> <dir>');
  const result = writeSums(version, dir);
  if ('missing' in result) fail(`Missing: ${result.missing.join(', ')}`);
  process.stdout.write(result.text);
}

const COMMANDS: Record<string, (args: string[]) => void> = {
  verify,
  'npm-decision': npmDecisionCommand,
  missing: missingCommand,
  'check-artifacts': checkArtifacts,
  sums,
};

// argv[1] keeps a symlinked path while import.meta.filename resolves it
if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) {
  const [command, ...rest] = process.argv.slice(2);
  const run = command ? COMMANDS[command] : undefined;
  if (!run) fail(`Usage: release-check.ts <${Object.keys(COMMANDS).join('|')}> ...`);
  run(rest);
}
