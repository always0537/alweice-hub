import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import type { APIResponse, Locator, Page } from '@playwright/test'
import {
  addAgent,
  agentIdOf,
  coreUrl,
  dataDir,
  expect,
  removeAgents,
  sidebarOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'
import { containerUnavailable, REMOTE_WORK, Sshd } from './sshd'

// The usage panel with another machine's conversation (PRD-34): how a block's name, its machine's
// label and `Current` sit on one line, which only a real browser lays out. Which blocks, labels
// and words the panel draws is in tests/usage-panel.test.ts; the numbers are not looked at here.
// Linux only, with HUB_TEST_SSHD_IMAGE (CI's e2e job builds it).
//
// Slow on purpose: it starts a container with a Hub installed in it (sshd.ts) and adds it over
// SSH, which takes up to a few minutes, so it is marked slow.
const LOCAL_AGENT = 'e2e usage here'
// Both wider than the sidebar's line, and as long as a name may be (40).
const MACHINE = 'a-machine-whose-name-is-forty-characters'
const REMOTE_AGENT = 'the agent on the other machine, 40 chars'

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
  writeScript({})
  await removeAgents((name) => name === LOCAL_AGENT)
})

/** Adds the container as `name` and waits until it is connected; its id. */
async function addMachine(page: Page, box: Sshd, name: string): Promise<string> {
  const probed = await json<{ probe: string; keyWorks: boolean }>(
    await page.request.post('/api/machines/probe', { data: { target: box.target }, ...write, timeout: 60_000 }),
    'POST /api/machines/probe',
  )
  expect(probed.keyWorks).toBe(true)
  const added = await page.request.post('/api/machines', { data: { probe: probed.probe, name }, ...write })
  expect(added.status(), await added.text()).toBe(202)
  let id = ''
  await expect
    .poll(
      async () => {
        // Polling is no use of the page: without this the device locks after 5 minutes.
        await page.request.post('/api/activity', write)
        const { machines } = await json<{ machines: { id: string; name: string; state: string }[] }>(
          await page.request.get('/api/machines'),
          'GET /api/machines',
        )
        const found = machines.find((m) => m.name === name)
        id = found?.id ?? ''
        return found?.state ?? 'not added yet'
      },
      { timeout: 300_000, intervals: [1000] },
    )
    .toBe('connected')
  return id
}

/** Starts a conversation of agent `agentId` in `cwd` through `prefix` (`/api` or a forward). */
async function startSession(page: Page, prefix: string, agentId: string, cwd: string): Promise<string> {
  const session = await json<{ id: string }>(
    await page.request.post(`${prefix}/sessions`, {
      data: { agentId, cwd, text: '' },
      ...write,
      timeout: 60_000,
    }),
    `POST ${prefix}/sessions`,
  )
  return session.id
}

/** The vertical middle of `el`. */
async function middleOf(el: Locator): Promise<number> {
  const box = (await el.boundingBox())!
  return box.y + box.height / 2
}

test("a remote block's name, label and Current share one line", async ({ page }) => {
  const why = containerUnavailable()
  test.skip(why !== null, why ?? '')
  test.slow()
  test.setTimeout(8 * 60_000)

  sshd = await Sshd.start(dataDir)
  writeScript({ live: { prompts: [] } })
  sshd.writeScript({ live: { prompts: [] } })
  await signIn(page)
  const width = await sidebarOf(page).evaluate((el) => el.getBoundingClientRect().width)

  // A conversation here and one there.
  await addAgent(page, '~/.claude-e2e', LOCAL_AGENT)
  await startSession(page, '/api', await agentIdOf(page, LOCAL_AGENT), work)
  const id = await addMachine(page, sshd, MACHINE)
  machineId = id
  const there = `/api/machines/${id}/api`
  const agent = await json<{ id: string }>(
    await page.request.post(`${there}/agents`, {
      data: { kind: 'claude', dir: '~/.claude-e2e', name: REMOTE_AGENT },
      ...write,
    }),
    'POST agents',
  )
  const remote = await startSession(page, there, agent.id, REMOTE_WORK)

  await page.goto(`/m/${id}/sessions/${remote}`)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  const panel = sidebarOf(page).getByTestId('usage-panel')
  const toggle = panel.getByTestId('usage-toggle')
  if ((await toggle.getAttribute('aria-expanded')) !== 'true') await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')

  const block = panel.locator(`[data-test=usage-row][data-machine="${id}"]`)
  const local = panel.locator('[data-test=usage-row][data-machine="local"]')
  const name = block.getByTestId('usage-name')
  const label = block.getByTestId('usage-machine')
  const current = block.getByTestId('usage-current')
  await expect(name).toHaveText(REMOTE_AGENT)
  await expect(label).toHaveText(MACHINE)
  await expect(current).toBeVisible()
  await expect(local.getByTestId('usage-machine')).toHaveText('This computer')

  // The name gives way; the label and Current stay on its line.
  expect(await name.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true)
  const middle = await middleOf(name)
  expect(Math.abs((await middleOf(label)) - middle)).toBeLessThanOrEqual(1)
  expect(Math.abs((await middleOf(current)) - middle)).toBeLessThanOrEqual(1)
  // One line high, as this machine's block with its short name. Only the remote block has
  // Current, whose border may make its line a pixel taller; a second line would add a whole one.
  const lineOf = (row: Locator) => row.getByTestId('usage-name').locator('..')
  const height = (await lineOf(block).boundingBox())!.height
  const localHeight = (await lineOf(local).boundingBox())!.height
  expect(Math.abs(height - localHeight)).toBeLessThanOrEqual(1)
  // Nothing wider than the panel, nor the sidebar.
  for (const el of [panel.getByTestId('usage-body'), panel]) {
    expect(await el.evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(true)
  }
  const after = await sidebarOf(page).evaluate((el) => el.getBoundingClientRect().width)
  expect(Math.abs(after - width)).toBeLessThanOrEqual(0.5)
})
