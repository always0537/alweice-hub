import { readFileSync } from 'node:fs';

// Both src/ and dist/ sit directly under the package root
const packageJsonUrl = new URL('../package.json', import.meta.url);

export const VERSION: string = JSON.parse(readFileSync(packageJsonUrl, 'utf8')).version;

/** Goes up by one only when the HTTP interface breaks compatibility */
export const API = 1;
