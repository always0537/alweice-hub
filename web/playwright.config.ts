import { readFileSync } from 'node:fs'
import { defineConfig, devices } from '@playwright/test'

// `cargo xtask e2e` starts one core for each worker and passes, in HUB_E2E_CORES, the path of a
// JSON array whose element i (address, password, folders) is the core of the worker with
// parallelIndex i; e2e/helpers.ts gives each test its worker's core.
const coresFile = process.env.HUB_E2E_CORES
if (!coresFile) throw new Error('HUB_E2E_CORES is not set; run the end-to-end tests with cargo xtask e2e')
let cores: unknown
try {
  cores = JSON.parse(readFileSync(coresFile, 'utf8'))
} catch (e) {
  throw new Error(`cannot read the cores file ${coresFile}: ${e}`)
}
if (!Array.isArray(cores) || cores.length === 0) {
  throw new Error(`the cores file ${coresFile} does not hold an array of cores`)
}

export default defineConfig({
  testDir: 'e2e',
  // One worker for each core; each worker runs its files one test at a time against its own core
  // (and its sign-in lock).
  workers: cores.length,
  fullyParallel: false,
  retries: 0,
  // list for the log; json for `cargo xtask e2e`, which reads it after the run to list the
  // slowest tests (the path is relative to this file: the repo root's target/).
  reporter: [['list'], ['json', { outputFile: '../target/e2e-report.json' }]],
  // The app marks elements for tests with data-test.
  use: { trace: 'retain-on-failure', testIdAttribute: 'data-test' },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
})
