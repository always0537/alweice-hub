// What the session specs share. `cargo xtask e2e` starts one core for each Playwright worker and
// passes, in HUB_E2E_CORES, the path of a JSON array whose element i is the core of the worker
// with parallelIndex i; the specs of a worker use its core alone, through what this file exports.
// Each core has a session script (`sessionScript`) that it reads again on every call, so
// rewriting the file changes what the agents' histories hold and how their live sessions answer;
// a home folder (`home`) with a signed-in `.claude-e2e` next to the default `.claude`, which is
// not signed in; an empty working folder (`workDir`); and a quota script (`quotaScript`) the core
// reads instead of the agents' real quota, again on every read: by agent id, a quota or an error
// (an agent not in it reads as unavailable). It offers one service, Fake, on a port of 127.0.0.1
// (`servicesPort`) where nothing listens unless a spec does. The specs of a worker share its core,
// so each leaves no agent and no sign-in to the service behind, and both scripts empty.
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

/** One element of the cores file (`cargo xtask e2e` writes it). */
interface Core {
  url: string
  password: string
  sessionScript: string
  quotaScript: string
  workDir: string
  home: string
  /** The core's data folder (the remote-machine spec puts the core's SSH key there). */
  dataDir: string
  /** Where the core looks for the service Fake. */
  servicesPort: string
}

/**
 * The core of this worker: element `TEST_PARALLEL_INDEX` of the cores file. The main process
 * loads this file too, to list the tests, without TEST_PARALLEL_INDEX; it takes element 0.
 */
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

/** Playwright's `test` with `baseURL` set to this worker's core; every spec takes `test` here. */
export const test = base.extend({
  baseURL: async ({}, use) => {
    await use(core.url)
  },
})
export { expect }

/** This worker's core, `http://127.0.0.1:<port>` (the specs' `baseURL`). */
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

/** Writes the quota script: `{"<agentId>": {"quota": …} | {"error": …}}`. */
export function writeQuotaScript(script: Record<string, unknown>) {
  writeFileSync(quotaScriptPath, JSON.stringify(script))
}

/** The id of the agent named `name`, asked with the page's own sign-in. */
export async function agentIdOf(page: Page, name: string): Promise<string> {
  const res = await page.request.get('/api/agents')
  await expectOk(res, 'GET /api/agents')
  const { agents } = (await res.json()) as { agents: { id: string; name: string }[] }
  const agent = agents.find((a) => a.name === name)
  if (!agent) throw new Error(`no agent named ${name}`)
  return agent.id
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

/**
 * Opens the details ("⋯", Conversation details) of the conversation shown; answers the panel with
 * the agent, the session id and Copy, the working folder, and End while it runs.
 */
export async function openDetails(page: Page) {
  await page.getByTestId('content').getByRole('button', { name: 'Conversation details' }).click()
  const details = page.getByTestId('more-menu')
  await expect(details).toBeVisible()
  return details
}

/** Ends the conversation shown, with End in its details. */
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

/** Presses Tab until `stop` has the focus; then the focus must be seen on it. */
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

/**
 * Registers a Claude agent in Agents of Settings (opened with the sidebar's button), then closes
 * it; an empty folder is the default one.
 */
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

/** Opens New conversation with the sidebar's + (or `opener`); answers the dialog. */
export async function openNewConversation(page: Page, opener = sidebarOf(page).getByTestId('new-session')) {
  await opener.click()
  const dialog = page.getByRole('dialog', { name: 'New conversation' })
  await expect(dialog).toBeVisible()
  return dialog
}

/**
 * Waits until New conversation, open with an agent that is ready, has filled in the folder that
 * agent used last (nothing, when it has none), as the core says it. Call it before typing a folder:
 * the dialog reads the folder after it opens, and one that comes just as another is typed leaves
 * both in the field.
 */
export async function lastFolderFilledIn(page: Page, dialog: Locator) {
  const agent = await dialog.locator('#new-conversation-agent').innerText()
  const path = `/api/agents/${await agentIdOf(page, agent.trim())}/recent-folders`
  const res = await page.request.get(path)
  await expectOk(res, `GET ${path}`)
  const { folders } = (await res.json()) as { folders: { path: string }[] }
  await expect(dialog.getByLabel('Working folder')).toHaveValue(folders[0]?.path ?? '')
}

/**
 * Puts the earlier conversation titled `title` ("New conversation": one without a title) that the
 * default agent (or the first ready one) has in `folder` on Hub's list, and opens it. It is ended:
 * `/resume` would go back to it at once, so this asks the core directly.
 */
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
  // By address: two rows can have the same title.
  await sidebarOf(page).locator(`a[href="/sessions/${id}"]`).click()
  await expect(page).toHaveURL(`/sessions/${id}`)
}

/**
 * Starts a new conversation with the selected agent in `folder`, then sends `text` from the
 * composer (New conversation asks for no first message).
 */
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

/** Throws, with what the core answered, unless `res` is a 2xx. */
export async function expectOk(res: APIResponse, what: string) {
  if (!res.ok()) throw new Error(`${what}: ${res.status()} ${await res.text()}`)
}

/**
 * Runs `work` signed in on a request context of its own. Signing in again ends the sign-in this
 * context already had, so a page sharing it (`page.request`) could get a 401 that clears the cookie
 * `work` needs; a context of its own shares no cookie with any page.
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

/**
 * Removes the agents whose names `remove` picks (which ends their running sessions first),
 * signed in on its own (`withOwnSignIn`). A request that fails throws, so a test fails here instead
 * of leaving an agent behind.
 */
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

/**
 * Waits until the conversation shown is read and no turn runs in it, then opens every folded group
 * of tool calls in it, so that every item is on the page (consecutive tool calls fold into a group,
 * PRD-11). Until the conversation is read (right after a reload, say), neither its groups nor its
 * running turn are on the page: counting the groups then would find none and open nothing.
 */
export async function unfold(page: Page) {
  const content = page.getByTestId('content')
  await expect(content.getByTestId('conversation-body')).toBeVisible()
  await expect(content.getByTestId('items-loading')).toHaveCount(0)
  await expect(content.getByTestId('working')).toHaveCount(0)
  const folded = content.locator('[data-test=group-summary][aria-expanded=false]')
  while ((await folded.count()) > 0) await folded.first().click()
}

/**
 * Waits until git has answered for the working folder of the conversation shown (its `folder` is
 * no longer `unknown`, or says why git could not be read), asked with the page's own sign-in. The
 * core runs `git -C <folder>` as soon as a conversation is put in a new folder, and on Windows a
 * folder that is a running process's working folder cannot be removed (EPERM) until it ends.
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
