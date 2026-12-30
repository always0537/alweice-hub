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

const LOCAL_AGENT = 'e2e usage here'
const MACHINE = 'a-machine-whose-name-is-forty-characters'
const REMOTE_AGENT = 'the agent on the other machine, 40 chars'

let sshd: Sshd | null = null
let machineId: string | null = null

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

  expect(await name.evaluate((el) => el.scrollWidth > el.clientWidth)).toBe(true)
  const middle = await middleOf(name)
  expect(Math.abs((await middleOf(label)) - middle)).toBeLessThanOrEqual(1)
  expect(Math.abs((await middleOf(current)) - middle)).toBeLessThanOrEqual(1)
  const lineOf = (row: Locator) => row.getByTestId('usage-name').locator('..')
  const height = (await lineOf(block).boundingBox())!.height
  const localHeight = (await lineOf(local).boundingBox())!.height
  expect(Math.abs(height - localHeight)).toBeLessThanOrEqual(1)
  for (const el of [panel.getByTestId('usage-body'), panel]) {
    expect(await el.evaluate((e) => e.scrollWidth <= e.clientWidth)).toBe(true)
  }
  const after = await sidebarOf(page).evaluate((el) => el.getBoundingClientRect().width)
  expect(Math.abs(after - width)).toBeLessThanOrEqual(0.5)
})
