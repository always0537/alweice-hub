import { existsSync } from 'node:fs';
import { createRequire } from 'node:module';
import type { TestProject } from 'vitest/node';

declare module 'vitest' {
  export interface ProvidedContext {
    electron: string;
  }
}

const HINT = 'Run node node_modules/electron/install.js (npm ci skips the download when ELECTRON_SKIP_BINARY_DOWNLOAD is set).';

export default function setup(project: TestProject): void {
  let electron: string;
  try {
    // Under Node, the electron package exports the path of its executable
    electron = createRequire(import.meta.url)('electron') as string;
  } catch (e) {
    throw new Error(`The Electron executable is missing. ${HINT}\n${(e as Error).message}`);
  }
  if (!existsSync(electron)) throw new Error(`The Electron executable is missing: ${electron}. ${HINT}`);
  project.provide('electron', electron);
}
