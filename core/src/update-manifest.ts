import { createPublicKey, sign, verify } from 'node:crypto';
import { parseVersion } from './semver.ts';

export const PLATFORM_KEYS = ['win-x64', 'mac-arm64', 'mac-x64', 'linux-x64', 'linux-arm64'] as const;
export type PlatformKey = (typeof PLATFORM_KEYS)[number];
export type ManifestFile = { name: string; sha256: string; size: number };
export type Manifest = { schema: 1; version: string; files: Record<PlatformKey, ManifestFile> };
export type SignedManifest = { payload: string; signature: string };

const SUFFIX: Record<PlatformKey, string> = {
  'win-x64': 'win-x64.exe',
  'mac-arm64': 'mac-arm64.dmg',
  'mac-x64': 'mac-x64.dmg',
  'linux-x64': 'linux-x64.tar.gz',
  'linux-arm64': 'linux-arm64.tar.gz',
};

/** The installer's file name on the Release */
export const installerName = (version: string, key: PlatformKey): string => `alweice-hub-${version}-${SUFFIX[key]}`;

export const MANIFEST_NAME = 'update-manifest.json';
export const MANIFEST_MAX_BYTES = 64 * 1024;

/** The payload text that gets signed; keys always in this order, so a rerun gives the same text */
export function buildPayload(version: string, files: Record<PlatformKey, ManifestFile>): string {
  const ordered = Object.fromEntries(PLATFORM_KEYS.map((k) => [k, { name: files[k].name, sha256: files[k].sha256, size: files[k].size }]));
  return JSON.stringify({ schema: 1, version, files: ordered });
}

/** Ed25519 takes no digest: the algorithm argument must be null */
export function signManifest(payload: string, privateKeyPem: string): SignedManifest {
  return { payload, signature: sign(null, Buffer.from(payload, 'utf8'), privateKeyPem).toString('base64') };
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === 'object' && v !== null && !Array.isArray(v);

function fileError(version: string, key: PlatformKey, f: unknown): string | null {
  if (!isObject(f)) return `files.${key} is missing`;
  // The updater joins the name onto its download folder, so only the exact installer name is safe
  if (f.name !== installerName(version, key)) return `files.${key}.name is not ${installerName(version, key)}`;
  if (typeof f.sha256 !== 'string' || !/^[0-9a-f]{64}$/.test(f.sha256)) return `files.${key}.sha256 is not 64 lowercase hex digits`;
  if (!Number.isSafeInteger(f.size) || (f.size as number) < 0) return `files.${key}.size is not a whole number of bytes`;
  return null;
}

/** Checks the size, the signature, then the payload's shape; returns the manifest or why it was refused */
export function verifyManifest(text: string, publicKeyPem: string): Manifest | { error: string } {
  if (Buffer.byteLength(text, 'utf8') > MANIFEST_MAX_BYTES) return { error: `the manifest is larger than ${MANIFEST_MAX_BYTES} bytes` };
  let outer: unknown;
  try {
    outer = JSON.parse(text);
  } catch {
    return { error: 'the manifest is not JSON' };
  }
  if (!isObject(outer) || typeof outer.payload !== 'string' || typeof outer.signature !== 'string') {
    return { error: 'the manifest needs a payload and a signature' };
  }
  let key: ReturnType<typeof createPublicKey>;
  try {
    key = createPublicKey(publicKeyPem);
  } catch {
    return { error: 'the public key is not a PEM public key' };
  }
  if (key.asymmetricKeyType !== 'ed25519') return { error: 'the public key is not an Ed25519 key' };
  let good: boolean;
  try {
    good = verify(null, Buffer.from(outer.payload, 'utf8'), key, Buffer.from(outer.signature, 'base64'));
  } catch {
    good = false;
  }
  if (!good) return { error: 'the signature does not match the payload' };

  let m: unknown;
  try {
    m = JSON.parse(outer.payload);
  } catch {
    return { error: 'the payload is not JSON' };
  }
  if (!isObject(m)) return { error: 'the payload is not an object' };
  if (m.schema !== 1) return { error: `schema ${JSON.stringify(m.schema)} is not 1` };
  if (typeof m.version !== 'string' || !parseVersion(m.version)) return { error: 'version is not x.y.z' };
  const all = m.files;
  if (!isObject(all)) return { error: 'files is missing' };
  for (const key of PLATFORM_KEYS) {
    const error = fileError(m.version, key, all[key]);
    if (error) return { error };
  }
  const files = Object.fromEntries(
    PLATFORM_KEYS.map((k) => {
      const f = all[k] as ManifestFile;
      return [k, { name: f.name, sha256: f.sha256, size: f.size }];
    }),
  ) as Record<PlatformKey, ManifestFile>;
  return { schema: 1, version: m.version, files };
}

/** The manifest key for this machine, or null on a platform there is no installer for */
export function platformKey(platform: NodeJS.Platform, arch: string): PlatformKey | null {
  const os = platform === 'win32' ? 'win' : platform === 'darwin' ? 'mac' : platform === 'linux' ? 'linux' : null;
  if (!os) return null;
  const key = `${os}-${arch}`;
  return (PLATFORM_KEYS as readonly string[]).includes(key) ? (key as PlatformKey) : null;
}
