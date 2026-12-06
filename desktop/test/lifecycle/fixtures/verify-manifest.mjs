// Run by Electron as Node: signs a manifest with a fresh key and checks it with the core's verifyManifest,
// once as signed and once tampered with; prints both results as JSON
import { generateKeyPairSync } from 'node:crypto';
import { pathToFileURL } from 'node:url';

const [dist] = process.argv.slice(2);
const { buildPayload, installerName, PLATFORM_KEYS, signManifest, verifyManifest } = await import(pathToFileURL(`${dist}/update-manifest.js`).href);

const { publicKey, privateKey } = generateKeyPairSync('ed25519');
const pub = publicKey.export({ type: 'spki', format: 'pem' });
const priv = privateKey.export({ type: 'pkcs8', format: 'pem' });
const files = Object.fromEntries(PLATFORM_KEYS.map((k) => [k, { name: installerName('0.3.0', k), sha256: 'a'.repeat(64), size: 1 }]));
const signed = signManifest(buildPayload('0.3.0', files), priv);
const good = verifyManifest(JSON.stringify(signed), pub);
const tampered = verifyManifest(JSON.stringify({ ...signed, payload: signed.payload.replace('0.3.0', '0.3.1') }), pub);
console.log(JSON.stringify({ electron: process.versions.electron ?? null, good, tampered }));
