// What the session specs share. `cargo xtask e2e` gives the core a session script
// (HUB_E2E_SESSION_SCRIPT) that it reads again on every call, so rewriting the file changes what
// the agents' histories hold and how their live sessions answer; a home folder (HUB_E2E_HOME)
// with a signed-in `.claude-e2e` next to the default `.claude`, which is not signed in; and an
// empty working folder (HUB_E2E_WORK_DIR). The specs share one core, so each leaves no agent
// behind and the script empty.
import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { expect, type APIRequestContext, type Page } from '@playwright/test'

export const password = process.env.HUB_E2E_PASSWORD ?? ''
export const scriptPath = process.env.HUB_E2E_SESSION_SCRIPT ?? ''
export const work = process.env.HUB_E2E_WORK_DIR ?? ''
export const home = process.env.HUB_E2E_HOME ?? ''

export function writeScript(script: Record<string, unknown>) {
  writeFileSync(scriptPath, JSON.stringify(script))
}

/**
 * The file the script driver logs its calls to for the test `name` (top-level `"log"`), next to
 * the script. Emptied when asked for, so each test reads only its own calls.
 */
export function freshLog(name: string): string {
  const path = join(dirname(scriptPath), `calls-${name}.jsonl`)
  rmSync(path, { force: true })
  return path
}

/** The calls the script driver logged to `path`, oldest first. */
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

/** Goes to the agent page through the sidebar's Agent settings button. */
export async function openAgentPage(page: Page) {
  await sidebarOf(page).getByTestId('agent-settings').click()
  await expect(page.getByRole('heading', { name: 'Agents' })).toBeVisible()
}

/**
 * Registers a Claude agent through the agent page (reached from the sidebar's Agent settings);
 * an empty folder is the default one.
 */
export async function addAgent(page: Page, folder: string, name: string) {
  await openAgentPage(page)
  await page.getByTestId('add-agent').click()
  const dialog = page.getByRole('dialog')
  await dialog.getByLabel('Folder').fill(folder)
  await dialog.getByLabel('Name').fill(name)
  await dialog.getByRole('button', { name: 'Add', exact: true }).click()
  await expect(dialog).toBeHidden()
}

/**
 * Signs in through the API and removes the agents whose names `remove` picks (which ends their
 * running sessions first).
 */
export async function removeAgentsVia(
  request: APIRequestContext,
  remove: (name: string) => boolean,
) {
  await request.post('/api/auth/login', {
    data: { password },
    headers: { 'Content-Type': 'application/json' },
  })
  const res = await request.get('/api/agents')
  const { agents } = (await res.json()) as { agents: { id: string; name: string }[] }
  for (const agent of agents.filter((a) => remove(a.name))) {
    await request.delete(`/api/agents/${agent.id}`, {
      headers: { 'Content-Type': 'application/json' },
      timeout: 70_000,
    })
  }
}
