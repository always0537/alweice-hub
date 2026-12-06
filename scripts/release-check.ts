import { spawnSync } from 'node:child_process';
import { createHash, createPrivateKey, createPublicKey } from 'node:crypto';
import { appendFileSync, existsSync, readdirSync, readFileSync, realpathSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { isNewer, parseVersion } from '../core/src/semver.ts';
import { buildPayload, MANIFEST_NAME, PLATFORM_KEYS, signManifest, type ManifestFile, type PlatformKey } from '../core/src/update-manifest.ts';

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

const ASSET_SUFFIX: Record<PlatformKey, string> = {
  'win-x64': 'win-x64.exe',
  'mac-arm64': 'mac-arm64.dmg',
  'mac-x64': 'mac-x64.dmg',
  'linux-x64': 'linux-x64.tar.gz',
  'linux-arm64': 'linux-arm64.tar.gz',
};

const assetName = (version: string, key: PlatformKey): string => `alweice-hub-${version}-${ASSET_SUFFIX[key]}`;

export function expectedAssets(version: string): string[] {
  return PLATFORM_KEYS.map((key) => assetName(version, key));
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

/** Why the signing key can't be used, or null; never includes any of the key */
export function signingKeyError(privateKeyPem: string | undefined, publicKeyPem: string): string | null {
  if (!privateKeyPem?.trim()) return 'The secret UPDATE_SIGNING_KEY is not set';
  let derived: ReturnType<typeof createPublicKey>;
  try {
    derived = createPublicKey(createPrivateKey(privateKeyPem));
  } catch {
    return 'UPDATE_SIGNING_KEY is not a PEM private key';
  }
  // Compares keys, not text: a PEM from a secret may have other line endings
  if (derived.asymmetricKeyType !== 'ed25519' || !derived.equals(createPublicKey(publicKeyPem))) {
    return 'UPDATE_SIGNING_KEY does not match the public key in the repository';
  }
  return null;
}

function keyCheck(args: string[]): void {
  const file = args[0];
  if (!file) fail('Usage: key-check <public-key.pem>');
  const error = signingKeyError(process.env.UPDATE_SIGNING_KEY, readFileSync(file, 'utf8'));
  if (error) fail(error);
  console.log(`UPDATE_SIGNING_KEY matches ${file}`);
}

/** Hashes the five installers in dir (downloaded from the Release) and writes the signed manifest next to them */
export function writeManifest(version: string, dir: string, privateKeyPem: string): { text: string } | { missing: string[] } {
  const missing = PLATFORM_KEYS.map((key) => assetName(version, key)).filter((name) => !existsSync(join(dir, name)));
  if (missing.length > 0) return { missing };
  const files = Object.fromEntries(
    PLATFORM_KEYS.map((key): [PlatformKey, ManifestFile] => {
      const name = assetName(version, key);
      const path = join(dir, name);
      return [key, { name, sha256: createHash('sha256').update(readFileSync(path)).digest('hex'), size: statSync(path).size }];
    }),
  ) as Record<PlatformKey, ManifestFile>;
  const text = JSON.stringify(signManifest(buildPayload(version, files), privateKeyPem));
  writeFileSync(join(dir, MANIFEST_NAME), text);
  return { text };
}

function manifest(args: string[]): void {
  const [version, dir] = args;
  if (!version || !dir) fail('Usage: manifest <version> <dir>');
  const key = process.env.UPDATE_SIGNING_KEY;
  if (!key?.trim()) fail('The secret UPDATE_SIGNING_KEY is not set');
  const result = writeManifest(version, dir, key);
  if ('missing' in result) fail(`Missing: ${result.missing.join(', ')}`);
  console.log(`Wrote ${join(dir, MANIFEST_NAME)}`);
}

/** Whether two manifest files carry the same payload; signatures are not compared */
export function sameManifest(a: string, b: string): boolean {
  try {
    const payload = (file: string): unknown => JSON.parse(JSON.parse(readFileSync(file, 'utf8')).payload);
    return isDeepStrictEqual(payload(a), payload(b));
  } catch {
    return false;
  }
}

function manifestSame(args: string[]): void {
  const [a, b] = args;
  if (!a || !b) fail('Usage: manifest-same <a.json> <b.json>');
  const same = sameManifest(a, b);
  console.log(`same=${same}`);
  output('same', String(same));
}

/** Whether version should be the Release marked latest, given the tags of the published Releases */
export function isLatest(version: string, publishedTags: string[]): boolean {
  const others = publishedTags.flatMap((tag) => {
    const parsed = parseTag(tag);
    return 'version' in parsed && parsed.version !== version ? [parsed.version] : [];
  });
  return others.every((other) => !isNewer(other, version));
}

function latest(args: string[]): void {
  const version = args[0];
  const at = args.indexOf('--published');
  if (!version || !parseVersion(version) || at !== 1) fail('Usage: latest <version> --published <tag...>');
  const result = isLatest(version, args.slice(at + 1));
  console.log(`latest=${result}`);
  output('latest', String(result));
}

const COMMANDS: Record<string, (args: string[]) => void> = {
  verify,
  'npm-decision': npmDecisionCommand,
  missing: missingCommand,
  'check-artifacts': checkArtifacts,
  sums,
  'key-check': keyCheck,
  manifest,
  'manifest-same': manifestSame,
  latest,
};

// argv[1] keeps a symlinked path while import.meta.filename resolves it
if (process.argv[1] && realpathSync(process.argv[1]) === import.meta.filename) {
  const [command, ...rest] = process.argv.slice(2);
  const run = command ? COMMANDS[command] : undefined;
  if (!run) fail(`Usage: release-check.ts <${Object.keys(COMMANDS).join('|')}> ...`);
  run(rest);
}
