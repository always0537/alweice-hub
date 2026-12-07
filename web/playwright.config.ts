import { defineConfig, devices } from '@playwright/test'

// `cargo xtask e2e` starts the core and passes its address and password.
const baseURL = process.env.HUB_E2E_URL
if (!baseURL) throw new Error('HUB_E2E_URL is not set; run the end-to-end tests with cargo xtask e2e')

export default defineConfig({
  testDir: 'e2e',
  // The tests share one core (and its sign-in lock), so they run one at a time.
  workers: 1,
  fullyParallel: false,
  retries: 0,
  reporter: [['list']],
  // The app marks elements for tests with data-test.
  use: { baseURL, trace: 'retain-on-failure', testIdAttribute: 'data-test' },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
})
