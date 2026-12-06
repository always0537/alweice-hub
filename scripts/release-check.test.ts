import { spawnSync } from 'node:child_process';
import { createHash, generateKeyPairSync } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterEach, describe, expect, it } from 'vitest';
import { verifyManifest } from '../core/src/update-manifest.ts';
import {
  ancestorError,
  checkVersions,
  expectedAssets,
  isLatest,
  missingArtifacts,
  missingAssets,
  npmDecision,
  parseTag,
  remoteShasumFrom,
  sameManifest,
  sha256sums,
  writeManifest,
  writeSums,
} from './release-check.ts';

const SHA256_ABC = 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad';
const SHA256_EMPTY = 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855';

describe('parseTag', () => {
  it('accepts v<major>.<minor>.<patch>', () => {
    expect(parseTag('v0.1.0')).toEqual({ version: '0.1.0' });
    expect(parseTag('v10.20.30')).toEqual({ version: '10.20.30' });
  });

  it.each(['v01.2.3', 'v1.0.0-beta.1', '0.1.0', 'v1.0'])('rejects %s', (tag) => {
    expect(parseTag(tag)).toHaveProperty('error', expect.stringContaining(tag));
  });
});

describe('checkVersions', () => {
  it('returns nothing when both match', () => {
    expect(checkVersions('1.2.3', '1.2.3', '1.2.3')).toEqual([]);
  });

  it('names core when it differs', () => {
    const errors = checkVersions('1.2.3', '1.2.0', '1.2.3');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('core/package.json has version 1.2.0');
  });

  it('names desktop when it differs', () => {
    const errors = checkVersions('1.2.3', '1.2.3', '0.9.0');
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('desktop/package.json has version 0.9.0');
  });
});

describe('ancestorError', () => {
  it('passes a tag on origin/master', () => {
    expect(ancestorError('v1.2.3', { status: 0, stdout: '', stderr: '' })).toBeNull();
  });

  it('names a tag off origin/master', () => {
    expect(ancestorError('v1.2.3', { status: 1, stdout: '', stderr: '' })).toBe(
      'Tag v1.2.3 points at a commit that is not on origin/master',
    );
  });

  it('reports a git error instead of calling it off master', () => {
    const error = ancestorError('v1.2.3', { status: 128, stdout: '', stderr: 'fatal: Not a valid object name' });
    expect(error).toContain('Could not check');
    expect(error).toContain('fatal: Not a valid object name');
  });
});

describe('remoteShasumFrom', () => {
  it('reads the shasum npm prints', () => {
    expect(remoteShasumFrom({ status: 0, stdout: 'abc123\n', stderr: '' })).toEqual({ shasum: 'abc123' });
  });

  it('treats empty output as no such version', () => {
    expect(remoteShasumFrom({ status: 0, stdout: '\n', stderr: '' })).toEqual({ shasum: null });
  });

  it('treats E404 as no such version', () => {
    const stderr = 'npm error code E404\nnpm error 404 Not Found - GET https://registry.npmjs.org/@alweice0537%2falweice-hub';
    expect(remoteShasumFrom({ status: 1, stdout: '', stderr })).toEqual({ shasum: null });
  });

  it('fails on other errors', () => {
    const result = remoteShasumFrom({ status: 1, stdout: '', stderr: 'npm error code ECONNRESET' });
    expect(result).toHaveProperty('error', expect.stringContaining('ECONNRESET'));
  });
});

describe('npmDecision', () => {
  it('publishes a version npm does not have', () => {
    expect(npmDecision(null, 'abc')).toBe('publish');
  });

  it('skips the same content', () => {
    expect(npmDecision('abc', 'abc')).toBe('skip');
  });

  it('fails on different content', () => {
    expect(npmDecision('abc', 'def')).toBe('fail');
  });
});

describe('expectedAssets', () => {
  it('lists the five installers', () => {
    expect(expectedAssets('1.2.3')).toEqual([
      'alweice-hub-1.2.3-win-x64.exe',
      'alweice-hub-1.2.3-mac-arm64.dmg',
      'alweice-hub-1.2.3-mac-x64.dmg',
      'alweice-hub-1.2.3-linux-x64.tar.gz',
      'alweice-hub-1.2.3-linux-arm64.tar.gz',
    ]);
  });
});

describe('missingAssets', () => {
  it('returns the expected ones not uploaded yet', () => {
    const expected = expectedAssets('1.2.3');
    const existing = [expected[0]!, expected[2]!, expected[4]!, 'SHA256SUMS'];
    expect(missingAssets(expected, existing)).toEqual([expected[1], expected[3]]);
  });
});

describe('missingArtifacts', () => {
  const installers = expectedAssets('1.2.3');
  const tgz = 'alweice0537-alweice-hub-1.2.3.tgz';

  it('is empty when the five installers and a tgz are there', () => {
    expect(missingArtifacts('1.2.3', [...installers, tgz])).toEqual([]);
  });

  it('names a missing tgz', () => {
    expect(missingArtifacts('1.2.3', installers)).toEqual(['the core .tgz']);
  });

  it('names missing installers', () => {
    expect(missingArtifacts('1.2.3', [installers[0]!, tgz])).toEqual(installers.slice(1));
  });

  it('does not take installers of another version', () => {
    expect(missingArtifacts('1.2.3', [...expectedAssets('1.2.2'), tgz])).toEqual(installers);
  });
});

describe('sha256sums', () => {
  let dir: string;
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  it('writes sorted sha256sum lines', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    writeFileSync(join(dir, 'b'), 'abc');
    writeFileSync(join(dir, 'a'), '');
    const text = sha256sums([
      { name: 'b', path: join(dir, 'b') },
      { name: 'a', path: join(dir, 'a') },
    ]);
    expect(text).toBe(`${SHA256_EMPTY}  a\n${SHA256_ABC}  b\n`);
  });

  it('covers only the five installers of the version', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const names = expectedAssets('1.2.3');
    names.forEach((name, i) => writeFileSync(join(dir, name), i % 2 === 0 ? 'abc' : ''));
    writeFileSync(join(dir, 'SHA256SUMS'), `${SHA256_ABC}  stale\n`);
    writeFileSync(join(dir, 'notes.txt'), 'unrelated');
    writeFileSync(join(dir, 'alweice-hub-1.2.2-win-x64.exe'), 'older');

    const result = writeSums('1.2.3', dir);

    const lines = [...names].sort().map((name) => {
      const hash = names.indexOf(name) % 2 === 0 ? SHA256_ABC : SHA256_EMPTY;
      return `${hash}  ${name}\n`;
    });
    expect(result).toEqual({ text: lines.join('') });
    expect(readFileSync(join(dir, 'SHA256SUMS'), 'utf8')).toBe(lines.join(''));
  });

  it('reports missing installers and writes nothing', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const names = expectedAssets('1.2.3');
    writeFileSync(join(dir, names[0]!), 'abc');
    expect(writeSums('1.2.3', dir)).toEqual({ missing: names.slice(1) });
    expect(() => readFileSync(join(dir, 'SHA256SUMS'))).toThrow();
  });
});

const SCRIPT = fileURLToPath(new URL('./release-check.ts', import.meta.url));
const PUBLIC_KEY = fileURLToPath(new URL('../desktop/update/public-key.pem', import.meta.url));

function keyPair() {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  return { pub: publicKey.export({ type: 'spki', format: 'pem' }).toString(), priv: privateKey.export({ type: 'pkcs8', format: 'pem' }).toString() };
}

/** Runs a command of the script the way the workflow does; GITHUB_OUTPUT goes to a file in dir */
function script(args: string[], dir: string, key?: string) {
  const env: NodeJS.ProcessEnv = { ...process.env, GITHUB_OUTPUT: join(dir, 'github-output') };
  delete env.UPDATE_SIGNING_KEY;
  if (key !== undefined) env.UPDATE_SIGNING_KEY = key;
  const r = spawnSync(process.execPath, [SCRIPT, ...args], { env, encoding: 'utf8' });
  const outputs = existsSync(env.GITHUB_OUTPUT!) ? readFileSync(env.GITHUB_OUTPUT!, 'utf8') : '';
  return { status: r.status, all: `${r.stdout}${r.stderr}`, outputs };
}

/** The base64 body of a PEM, which must never be printed */
const pemBody = (pem: string) =>
  pem
    .split(/\r?\n/)
    .filter((line) => line !== '' && !line.startsWith('-----'))
    .join('');

describe('the update manifest commands', () => {
  let dir: string;
  const keys = keyPair();
  afterEach(() => rmSync(dir, { recursive: true, force: true }));

  it('key-check fails without the secret or with another key, and never prints the key', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const pub = join(dir, 'public-key.pem');
    writeFileSync(pub, keys.pub);
    const missing = script(['key-check', pub], dir);
    expect(missing.status).toBe(1);
    expect(missing.all).toContain('UPDATE_SIGNING_KEY is not set');

    const good = script(['key-check', pub], dir, keys.priv.replace(/\n/g, '\r\n'));
    expect(good.status, good.all).toBe(0);

    const other = keyPair();
    const wrong = script(['key-check', pub], dir, other.priv);
    expect(wrong.status).toBe(1);
    expect(wrong.all).toContain('does not match');

    const garbage = script(['key-check', pub], dir, 'not a key');
    expect(garbage.status).toBe(1);
    expect(garbage.all).toContain('not a PEM private key');

    writeFileSync(pub, 'truncated');
    const badPublic = script(['key-check', pub], dir, keys.priv);
    expect(badPublic.status).toBe(1);
    expect(badPublic.all).toBe('The public key file is not a PEM public key\n');
    writeFileSync(pub, keys.pub);

    expect(good.all).not.toContain(pemBody(keys.priv));
    expect(wrong.all).not.toContain(pemBody(other.priv));
    expect(script(['key-check', PUBLIC_KEY], dir, keys.priv).status).toBe(1);
  });

  it('manifest hashes the five installers in the folder and signs them', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const names = expectedAssets('1.2.3');
    names.forEach((name, i) => writeFileSync(join(dir, name), 'x'.repeat(i)));
    const r = script(['manifest', '1.2.3', dir], dir, keys.priv);
    expect(r.status, r.all).toBe(0);
    expect(r.all).not.toContain(pemBody(keys.priv));

    const m = verifyManifest(readFileSync(join(dir, 'update-manifest.json'), 'utf8'), keys.pub);
    if ('error' in m) throw new Error(m.error);
    expect(m.version).toBe('1.2.3');
    expect(Object.values(m.files).map((f) => [f.name, f.size, f.sha256])).toEqual(
      names.map((name, i) => [name, i, createHash('sha256').update('x'.repeat(i)).digest('hex')]),
    );
  });

  it('manifest lists the missing installers and writes nothing', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    const names = expectedAssets('1.2.3');
    for (const name of names.slice(0, 4)) writeFileSync(join(dir, name), 'x');
    const r = script(['manifest', '1.2.3', dir], dir, keys.priv);
    expect(r.status).toBe(1);
    expect(r.all).toContain(`Missing: ${names[4]}`);
    expect(existsSync(join(dir, 'update-manifest.json'))).toBe(false);
    expect(script(['manifest', '1.2.3', dir], dir).status).toBe(1);
  });

  it('manifest-same compares payloads, not signatures', () => {
    dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    for (const name of expectedAssets('1.2.3')) writeFileSync(join(dir, name), 'x');
    const a = join(dir, 'a.json');
    const b = join(dir, 'b.json');
    writeManifest('1.2.3', dir, keys.priv);
    renameSync(join(dir, 'update-manifest.json'), a);
    // Another key gives another signature over the same payload
    writeManifest('1.2.3', dir, keyPair().priv);
    renameSync(join(dir, 'update-manifest.json'), b);
    expect(sameManifest(a, b)).toBe(true);
    expect(script(['manifest-same', a, b], dir)).toMatchObject({ status: 0, outputs: 'same=true\n' });

    writeFileSync(join(dir, expectedAssets('1.2.3')[0]!), 'changed');
    writeManifest('1.2.3', dir, keys.priv);
    expect(sameManifest(a, join(dir, 'update-manifest.json'))).toBe(false);
    expect(sameManifest(a, join(dir, 'nowhere.json'))).toBe(false);
    rmSync(join(dir, 'github-output'));
    expect(script(['manifest-same', a, join(dir, 'nowhere.json')], dir)).toMatchObject({ status: 0, outputs: 'same=false\n' });
  });
});

describe('isLatest', () => {
  it('compares with the published releases other than this one', () => {
    expect(isLatest('0.2.1', ['v0.3.0'])).toBe(false);
    expect(isLatest('0.3.1', ['v0.3.0', 'v0.2.0'])).toBe(true);
    expect(isLatest('0.3.0', ['v0.3.0'])).toBe(true);
    expect(isLatest('0.3.0', [])).toBe(true);
    expect(isLatest('0.3.0', ['v0.4.0-beta', 'foo', 'v0.2.0'])).toBe(true);
    expect(isLatest('0.10.0', ['v0.9.0'])).toBe(true);
  });

  it('writes latest to GITHUB_OUTPUT', () => {
    const dir = mkdtempSync(join(tmpdir(), 'release-check-'));
    try {
      expect(script(['latest', '0.2.1', '--published', 'v0.3.0'], dir)).toMatchObject({ status: 0, outputs: 'latest=false\n' });
      expect(script(['latest', 'v0.2.1', '--published'], dir).status).toBe(1);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
