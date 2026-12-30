import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import {
  test as base,
  expect,
  request,
  type APIRequestContext,
  type APIResponse,
  type Locator,
  type Page,
} from '@playwright/test'

interface Core {
  url: string
  password: string
  sessionScript: string
  quotaScript: string
  workDir: string
  home: string
  dataDir: string
  servicesPort: string
}

/** Playwright's main process loads this file too, without TEST_PARALLEL_INDEX. */
function ownCore(): Core {
  const file = process.env.HUB_E2E_CORES
  if (!file) throw new Error('HUB_E2E_CORES is not set; run the end-to-end tests with cargo xtask e2e')
  const index = Number(process.env.TEST_PARALLEL_INDEX ?? 0)
  let cores: unknown
  try {
    cores = JSON.parse(readFileSync(file, 'utf8'))
  } catch (e) {
    throw new Error(`cannot read the cores file ${file} for worker ${index}: ${e}`)
  }
  if (!Array.isArray(cores)) throw new Error(`the cores file ${file} does not hold an array (worker ${index})`)
  if (!(index < cores.length)) throw new Error(`the cores file ${file} has no core for worker ${index}`)
  return cores[index] as Core
}

const core = ownCore()

export const test = base.extend({
  baseURL: async ({}, use) => {
    await use(core.url)
  },
})
export { expect }

export const coreUrl = core.url
export const password = core.password
export const scriptPath = core.sessionScript
export const work = core.workDir
export const home = core.home
export const quotaScriptPath = core.quotaScript
export const dataDir = core.dataDir
export const servicesPort = Number(core.servicesPort)

export function writeScript(script: Record<string, unknown>) {
  writeFileSync(scriptPath, JSON.stringify(script))
}

export function writeQuotaScript(script: Record<string, unknown>) {
  writeFileSync(quotaScriptPath, JSON.stringify(script))
}

export async function agentIdOf(page: Page, name: string): Promise<string> {
  const res = await page.request.get('/api/agents')
  await expectOk(res, 'GET /api/agents')
  const { agents } = (await res.json()) as { agents: { id: string; name: string }[] }
  const agent = agents.find((a) => a.name === name)
  if (!agent) throw new Error(`no agent named ${name}`)
  return agent.id
}

export function freshLog(name: string): string {
  const path = join(dirname(scriptPath), `calls-${name}.jsonl`)
  rmSync(path, { force: true })
  return path
}

export function callsIn(path: string): { call: string; [key: string]: unknown }[] {
  if (!existsSync(path)) return []
  return readFileSync(path, 'utf8')
    .split('\n')
    .filter((line) => line.trim() !== '')
    .map((line) => JSON.parse(line))
}

export async function signIn(page: Page) {
  await page.goto('/login')
  await page.getByLabel('Password').fill(password)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(sidebarOf(page)).toBeVisible()
}

export const sidebarOf = (page: Page) => page.getByRole('complementary', { name: 'Conversations' })
export const rowsOf = (page: Page) => sidebarOf(page).getByTestId('session')

export async function openDetails(page: Page) {
  await page.getByTestId('content').getByRole('button', { name: 'Conversation details' }).click()
  const details = page.getByTestId('more-menu')
  await expect(details).toBeVisible()
  return details
}

export async function endShown(page: Page) {
  const details = await openDetails(page)
  await details.getByTestId('end-session').click()
  await expect(page.getByTestId('ended')).toBeVisible()
}

export async function openSettings(
  page: Page,
  section:
    | 'thisDevice'
    | 'agents'
    | 'systemPrompt'
    | 'plugins'
    | 'services'
    | 'variables'
    | 'machines'
    | 'devices',
) {
  await sidebarOf(page).getByTestId('settings').click()
  const dialog = page.getByRole('dialog', { name: 'Settings', exact: true })
  await dialog.getByTestId(`settings-nav-${section}`).click()
  return dialog
}

export async function closeSettings(page: Page) {
  const dialog = page.getByRole('dialog', { name: 'Settings', exact: true })
  await dialog.getByRole('button', { name: 'Close' }).click()
  await expect(dialog).toBeHidden()
}

export const openAgentSettings = (page: Page) => openSettings(page, 'agents')

export async function signOut(page: Page) {
  const dialog = await openSettings(page, 'thisDevice')
  await dialog.getByRole('button', { name: 'Sign out' }).click()
}

export async function setTheme(page: Page, name: 'Dark' | 'Light') {
  const dialog = await openSettings(page, 'thisDevice')
  await dialog.getByRole('button', { name, exact: true }).click()
  await closeSettings(page)
}

export async function tabTo(page: Page, stop: Locator) {
  let reached = false
  for (let i = 0; i < 40 && !reached; i++) {
    await page.keyboard.press('Tab')
    reached = await stop.evaluate((el) => el === document.activeElement)
  }
  expect(reached, `Tab reaches ${stop}`).toBe(true)
  const shown = await stop.evaluate((el) => {
    const style = getComputedStyle(el)
    return style.outlineStyle !== 'none' || style.boxShadow !== 'none'
  })
  expect(shown, `focus shows on ${stop}`).toBe(true)
}

export async function addAgent(page: Page, folder: string, name: string) {
  const dialog = await openAgentSettings(page)
  const form = dialog.getByTestId('add-form')
  await expect(form.locator('#add-type')).toContainText('Claude Code')
  await form.getByLabel('Config folder').fill(folder)
  await form.getByLabel('Name').fill(name)
  await form.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(dialog.getByTestId('agent').getByTestId('name').filter({ hasText: name })).toHaveCount(1)
  await closeSettings(page)
}

export async function openNewConversation(page: Page, opener = sidebarOf(page).getByTestId('new-session')) {
  await opener.click()
  const dialog = page.getByRole('dialog', { name: 'New conversation' })
  await expect(dialog).toBeVisible()
  return dialog
}

export async function lastFolderFilledIn(page: Page, dialog: Locator) {
  const agent = await dialog.locator('#new-conversation-agent').innerText()
  const path = `/api/agents/${await agentIdOf(page, agent.trim())}/recent-folders`
  const res = await page.request.get(path)
  await expectOk(res, `GET ${path}`)
  const { folders } = (await res.json()) as { folders: { path: string }[] }
  await expect(dialog.getByLabel('Working folder')).toHaveValue(folders[0]?.path ?? '')
}

export async function addExisting(page: Page, title: string, folder = work) {
  const list = await page.request.get('/api/agents')
  await expectOk(list, 'GET /api/agents')
  const { agents, defaultAgentId } = (await list.json()) as {
    agents: { id: string; status: string }[]
    defaultAgentId: string | null
  }
  const usable = agents.filter((a) => a.status === 'ok')
  const agent = usable.find((a) => a.id === defaultAgentId) ?? usable[0]
  if (!agent) throw new Error('no agent is ready')

  const path = `/api/agents/${agent.id}/existing-sessions`
  const existing = await page.request.get(path, { params: { cwd: folder } })
  await expectOk(existing, `GET ${path}`)
  const { sessions } = (await existing.json()) as {
    sessions: { agentSessionId: string; title: string; added: boolean }[]
  }
  const found = sessions.find((s) => !s.added && (s.title || 'New conversation') === title)
  if (!found) throw new Error(`no conversation titled ${title} to add in ${folder}`)

  const imported = await page.request.post('/api/sessions/import', {
    data: { agentId: agent.id, agentSessionId: found.agentSessionId, cwd: folder },
  })
  await expectOk(imported, 'POST /api/sessions/import')
  const { id } = (await imported.json()) as { id: string }
  await sidebarOf(page).locator(`a[href="/sessions/${id}"]`).click()
  await expect(page).toHaveURL(`/sessions/${id}`)
}

export async function startConversation(page: Page, folder: string, text: string) {
  const dialog = await openNewConversation(page)
  const field = dialog.getByLabel('Working folder')
  // The folder used last can come in the middle of a fill, which then types after it.
  await expect(async () => {
    await field.fill(folder)
    await expect(field).toHaveValue(folder, { timeout: 500 })
  }).toPass({ timeout: 5000 })
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await page.getByTestId('chat-input').fill(text)
  await page.getByTestId('chat-input').press('Enter')
}

export async function expectOk(res: APIResponse, what: string) {
  if (!res.ok()) throw new Error(`${what}: ${res.status()} ${await res.text()}`)
}

/**
 * `page.request` shares its cookies with the page: a 401 there could clear the cookie `work` needs.
 */
export async function withOwnSignIn(work: (api: APIRequestContext) => Promise<void>) {
  const api = await request.newContext({ baseURL: core.url })
  try {
    await expectOk(
      await api.post('/api/auth/login', {
        data: { password },
        headers: { 'Content-Type': 'application/json' },
      }),
      'POST /api/auth/login',
    )
    await work(api)
  } finally {
    await api.dispose()
  }
}

export async function removeAgents(remove: (name: string) => boolean) {
  await withOwnSignIn(async (api) => {
    const res = await api.get('/api/agents')
    await expectOk(res, 'GET /api/agents')
    const { agents } = (await res.json()) as { agents: { id: string; name: string }[] }
    for (const agent of agents.filter((a) => remove(a.name))) {
      const path = `/api/agents/${agent.id}`
      await expectOk(
        await api.delete(path, {
          headers: { 'Content-Type': 'application/json' },
          timeout: 70_000,
        }),
        `DELETE ${path}`,
      )
    }
  })
}

export async function unfold(page: Page) {
  const content = page.getByTestId('content')
  await expect(content.getByTestId('conversation-body')).toBeVisible()
  await expect(content.getByTestId('items-loading')).toHaveCount(0)
  await expect(content.getByTestId('working')).toHaveCount(0)
  const folded = content.locator('[data-test=group-summary][aria-expanded=false]')
  while ((await folded.count()) > 0) await folded.first().click()
}

/**
 * Windows cannot remove a folder that is a running process's working folder (EPERM), and the core
 * runs git in a new conversation's folder.
 */
export async function gitAnsweredFor(page: Page) {
  const id = decodeURIComponent(new URL(page.url()).pathname.slice('/sessions/'.length))
  await expect
    .poll(async () => {
      const res = await page.request.get('/api/sessions')
      const { sessions } = (await res.json()) as {
        sessions: { id: string; folder: { kind: string; gitError: string | null } }[]
      }
      const folder = sessions.find((s) => s.id === id)?.folder
      return folder !== undefined && (folder.kind !== 'unknown' || folder.gitError !== null)
    })
    .toBe(true)
}
