import { defineConfig } from 'vitest/config';

// Runs the unpackaged app under Electron: npm run build first. The tests share ports and processes, so one file at a time.
export default defineConfig({
  test: {
    root: import.meta.dirname,
    include: ['test/lifecycle/**/*.lifecycle.ts'],
    globalSetup: ['test/lifecycle/global-setup.ts'],
    fileParallelism: false,
    testTimeout: 120000,
    hookTimeout: 60000,
  },
});
