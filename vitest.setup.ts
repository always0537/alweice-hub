import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll } from 'vitest';

const dataDir = mkdtempSync(join(tmpdir(), 'alweice-hub-test-'));
process.env.HUB_DATA_DIR = dataDir;
process.env.HUB_SERVICE_NAME = 'alweice-hub-test';
process.env.HUB_UPDATE_CHECK ??= 'off';

afterAll(() => {
  try {
    rmSync(dataDir, { recursive: true, force: true });
  } catch {
    // Windows may keep files open until the worker exits
  }
});
