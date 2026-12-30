import { readFileSync } from 'node:fs'
import { defineConfig, devices } from '@playwright/test'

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
  workers: cores.length,
  fullyParallel: false,
  retries: 0,
  // The path is relative to this file; `cargo xtask e2e` reads the report.
  reporter: [['list'], ['json', { outputFile: '../target/e2e-report.json' }]],
  use: { trace: 'retain-on-failure', testIdAttribute: 'data-test' },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
})
