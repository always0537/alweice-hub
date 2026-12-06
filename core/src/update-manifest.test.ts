import { generateKeyPairSync } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import { buildPayload, platformKey, signManifest, verifyManifest, type ManifestFile, type PlatformKey } from './update-manifest.ts';

const pair = () => {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  return { pub: publicKey.export({ type: 'spki', format: 'pem' }).toString(), priv: privateKey.export({ type: 'pkcs8', format: 'pem' }).toString() };
};
const keys = pair();

const file = (name: string, n: number): ManifestFile => ({ name, sha256: n.toString(16).padStart(64, '0'), size: 1000 + n });
const FILES: Record<PlatformKey, ManifestFile> = {
  'win-x64': file('alweice-hub-0.3.0-win-x64.exe', 1),
  'mac-arm64': file('alweice-hub-0.3.0-mac-arm64.dmg', 2),
  'mac-x64': file('alweice-hub-0.3.0-mac-x64.dmg', 3),
  'linux-x64': file('alweice-hub-0.3.0-linux-x64.tar.gz', 4),
  'linux-arm64': file('alweice-hub-0.3.0-linux-arm64.tar.gz', 5),
};

const signed = (payload: unknown, priv = keys.priv) => JSON.stringify(signManifest(typeof payload === 'string' ? payload : JSON.stringify(payload), priv));
const payloadObject = () => JSON.parse(buildPayload('0.3.0', FILES));

describe('buildPayload', () => {
  it('always puts the keys in the same order', () => {
    const shuffled = Object.fromEntries(Object.entries(FILES).reverse()) as Record<PlatformKey, ManifestFile>;
    const text = buildPayload('0.3.0', shuffled);
    expect(text).toBe(buildPayload('0.3.0', FILES));
    expect(text.startsWith('{"schema":1,"version":"0.3.0","files":{"win-x64":{"name":"alweice-hub-0.3.0-win-x64.exe","sha256":')).toBe(true);
    expect(Object.keys(JSON.parse(text).files)).toEqual(['win-x64', 'mac-arm64', 'mac-x64', 'linux-x64', 'linux-arm64']);
  });
});

describe('verifyManifest', () => {
  it('accepts a manifest signed with the matching key', () => {
    expect(verifyManifest(signed(buildPayload('0.3.0', FILES)), keys.pub)).toEqual({ schema: 1, version: '0.3.0', files: FILES });
  });

  it('gives the same signature for the same payload', () => {
    const payload = buildPayload('0.3.0', FILES);
    expect(signManifest(payload, keys.priv)).toEqual(signManifest(payload, keys.priv));
  });

  it('refuses a changed payload, another signature or another public key', () => {
    const good = signManifest(buildPayload('0.3.0', FILES), keys.priv);
    const changed = { ...good, payload: good.payload.replace('0.3.0', '0.3.1') };
    expect(verifyManifest(JSON.stringify(changed), keys.pub)).toEqual({ error: 'the signature does not match the payload' });
    const other = pair();
    const foreign = { ...good, signature: signManifest(good.payload, other.priv).signature };
    expect(verifyManifest(JSON.stringify(foreign), keys.pub)).toHaveProperty('error');
    expect(verifyManifest(JSON.stringify(good), other.pub)).toHaveProperty('error');
    expect(verifyManifest(JSON.stringify({ ...good, signature: 'not base64 at all' }), keys.pub)).toHaveProperty('error');
  });

  it.each([
    ['schema 2', (p: Record<string, any>) => ({ ...p, schema: 2 }), 'schema'],
    ['version 0.3', (p: Record<string, any>) => ({ ...p, version: '0.3' }), 'version'],
    ['a missing platform', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'mac-x64': undefined } }), 'mac-x64'],
    ['a size that is not whole', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'win-x64': { ...p.files['win-x64'], size: 1.5 } } }), 'size'],
    ['an uppercase hash', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'win-x64': { ...p.files['win-x64'], sha256: 'A'.repeat(64) } } }), 'sha256'],
    ['a name with a path', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'win-x64': { ...p.files['win-x64'], name: '../x.exe' } } }), 'name'],
    ['the name ..', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'win-x64': { ...p.files['win-x64'], name: '..' } } }), 'name'],
    ['another version’s installer', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'win-x64': { ...p.files['win-x64'], name: 'alweice-hub-0.2.0-win-x64.exe' } } }), 'name'],
    ['another platform’s installer', (p: Record<string, any>) => ({ ...p, files: { ...p.files, 'win-x64': p.files['linux-x64'] } }), 'name'],
  ])('refuses a signed payload with %s', (_, change, word) => {
    const r = verifyManifest(signed(change(payloadObject())), keys.pub);
    expect(r).toHaveProperty('error', expect.stringContaining(word));
  });

  it('refuses more than 64 KB before checking anything else', () => {
    const big = JSON.stringify({ ...signManifest(buildPayload('0.3.0', FILES), keys.priv), padding: 'x'.repeat(64 * 1024) });
    expect(verifyManifest(big, keys.pub)).toEqual({ error: 'the manifest is larger than 65536 bytes' });
  });

  it('says so when the public key itself is broken or not Ed25519', () => {
    const text = signed(buildPayload('0.3.0', FILES));
    expect(verifyManifest(text, 'not a key')).toEqual({ error: 'the public key is not a PEM public key' });
    const rsa = generateKeyPairSync('rsa', { modulusLength: 2048 }).publicKey.export({ type: 'spki', format: 'pem' }).toString();
    expect(verifyManifest(text, rsa)).toEqual({ error: 'the public key is not an Ed25519 key' });
  });

  it('refuses text that is not a signed manifest', () => {
    expect(verifyManifest('nope', keys.pub)).toHaveProperty('error');
    expect(verifyManifest('{"payload":1,"signature":"x"}', keys.pub)).toHaveProperty('error');
    expect(verifyManifest(signed('not json'), keys.pub)).toEqual({ error: 'the payload is not JSON' });
  });
});

describe('platformKey', () => {
  it('names the five installers and nothing else', () => {
    expect(platformKey('win32', 'x64')).toBe('win-x64');
    expect(platformKey('darwin', 'arm64')).toBe('mac-arm64');
    expect(platformKey('darwin', 'x64')).toBe('mac-x64');
    expect(platformKey('linux', 'x64')).toBe('linux-x64');
    expect(platformKey('linux', 'arm64')).toBe('linux-arm64');
    expect(platformKey('win32', 'arm64')).toBeNull();
    expect(platformKey('freebsd', 'x64')).toBeNull();
  });
});

describe('the release public key', () => {
  it('is an Ed25519 SPKI public key', async () => {
    const { createPublicKey } = await import('node:crypto');
    const key = createPublicKey(readFileSync(new URL('../../desktop/update/public-key.pem', import.meta.url), 'utf8'));
    expect(key.type).toBe('public');
    expect(key.asymmetricKeyType).toBe('ed25519');
  });
});
