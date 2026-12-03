import { defineConfig } from 'vitest/config';

// Separate from vite.config.ts, which loads the server and opens the real database
export default defineConfig({
  test: {
    include: ['server/**/*.test.ts', 'src/**/*.test.ts', 'scripts/**/*.test.ts', 'electron/**/*.test.ts'],
    setupFiles: ['./vitest.setup.ts'],
    // Node's own localStorage would shadow happy-dom's
    execArgv: ['--no-experimental-webstorage'],
  },
});
