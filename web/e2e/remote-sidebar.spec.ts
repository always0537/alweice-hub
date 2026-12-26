import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { APIResponse } from '@playwright/test'
import { coreUrl, dataDir, expect, openSettings, sidebarOf, signIn, test } from './helpers'
import { containerUnavailable, REMOTE_E2E, Sshd } from './sshd'

// Adding a machine in the browser and seeing it in the sidebar (PRD-33): what only a real browser
// with a real core and a real machine show together, from the machines dialog's add flow to the
// machine's title row, connected, after a reload too, and its New conversation reading the
// machine's own folders. The rows' states, texts and buttons are in tests/sidebar.test.ts. Linux
// only, with HUB_TEST_SSHD_IMAGE (CI's e2e job builds it).
//
// Slow on purpose: it starts a container with a Hub installed in it (sshd.ts) and adds it over
// SSH, which takes up to a few minutes, so it is marked slow. The Hub is installed beforehand, so
// the add flow only connects to it.

let sshd: Sshd | null = null
let machineId: string | null = null

/** What every write to this core carries: it takes a browser's own origin only. */
const write = { headers: { Origin: coreUrl, 'Content-Type': 'application/json' } }

async function json<T>(res: APIResponse, what: string): Promise<T> {
  expect(res.ok(), `${what}: ${res.status()} ${await res.text()}`).toBe(true)
  return (await res.json()) as T
}

test.afterEach(async ({ page }, testInfo) => {
  if (testInfo.status !== testInfo.expectedStatus && sshd) {
    const local = join(dataDir, 'logs', 'core.log')
    const body = [
      '--- local core.log',
      existsSync(local) ? readFileSync(local, 'utf8').slice(-8000) : '(none)',
      sshd.diagnostics(),
    ].join('\n')
    await testInfo.attach('cores and sshd', { body, contentType: 'text/plain' })
    console.log(body)
  }
  if (machineId !== null) {
    await page.request.delete(`/api/machines/${machineId}`, { ...write, timeout: 60_000 }).catch(() => {})
    machineId = null
  }
  sshd?.remove()
  sshd = null
})

test('a machine added in the browser shows in the sidebar, connected', async ({ page }) => {
  const why = containerUnavailable()
  test.skip(why !== null, why ?? '')
  test.slow()
  test.setTimeout(8 * 60_000)

  sshd = await Sshd.start(dataDir)
  await signIn(page)

  // The add flow of Machines: target, Next, the host key and a name, Add.
  await openSettings(page, 'machines')
  await page.getByTestId('machine-add').click()
  await page.getByTestId('add-machine-target').fill(sshd.target)
  await page.getByTestId('add-machine-next').click()
  await expect(page.getByTestId('add-machine-fingerprint')).toContainText('SHA256:', { timeout: 60_000 })
  await page.getByTestId('add-machine-name').fill('box')
  await page.getByTestId('add-machine-confirm').click()

  const sidebar = sidebarOf(page)
  const box = sidebar.locator('[data-test=rail-machine-row]', {
    has: page.getByTestId('rail-machine-name').getByText('box', { exact: true }),
  })
  await expect
    .poll(
      async () => {
        // Waiting is no use of the page: without this the device locks after 5 minutes.
        await page.request.post('/api/activity', write)
        return (await box.getByTestId('rail-machine-state').textContent().catch(() => null)) ?? ''
      },
      { timeout: 300_000, intervals: [1000] },
    )
    .toBe('Connected')
  const { machines } = await json<{ machines: { id: string; name: string }[] }>(
    await page.request.get('/api/machines'),
    'GET /api/machines',
  )
  machineId = machines.find((m) => m.name === 'box')?.id ?? null
  expect(machineId).not.toBeNull()
  await expect(sidebar.getByTestId('rail-machine-name')).toHaveText(['This computer', 'box'])

  // New conversation needs an agent there; registering one is Agent settings' business.
  const agent = await json<{ status: string }>(
    await page.request.post(`/api/machines/${machineId}/api/agents`, {
      data: { kind: 'claude', dir: '~/.claude-e2e', name: 'e2e remote' },
      ...write,
    }),
    'POST agents',
  )
  expect(agent.status).toBe('ok')

  await page.reload()
  await expect(box.getByTestId('rail-machine-state')).toHaveText('Connected')

  // New conversation from the machine's row reads the machine's folders, not this computer's.
  await box.getByTestId('rail-machine-new').click()
  await expect(page.getByTestId('new-conversation-form')).toBeVisible()
  await page.getByTestId('browse-working-folder').click()
  const path = page.locator('#folder-path')
  await expect(path).toHaveValue(new RegExp(`^${REMOTE_E2E}/`))
  await path.fill(REMOTE_E2E)
  await path.press('Enter')
  await expect(page.getByTestId('folder-entry').filter({ hasText: 'work' })).toBeVisible()
})
