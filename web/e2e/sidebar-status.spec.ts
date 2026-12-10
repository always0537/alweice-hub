import { mkdirSync, renameSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { expect, test, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  home,
  removeAgentsVia,
  rowsOf,
  sidebarOf,
  signIn,
  startConversation,
  work,
  writeScript,
} from './helpers'

// The statuses on the sidebar's cards (Needs you, Failed, Done and the rest), grouping by status,
// the sort, and pinning, against the core's script driver (see helpers.ts). Each test leaves
// without its agents (so without their conversations), with the script empty and its folders
// deleted.
const AGENT = 'e2e status'
// The agent of the "can't be used" checks, in a config folder of its own: the shared ones stay
// as they are.
const PIN_AGENT = 'e2e status pin'
const pinHome = join(home, '.claude-e2e-pin')
// Where the conversations run, inside the shared working folder.
const root = join(work, 'status-e2e')
// Changes of status within 2 seconds (PRD decision 27).
const soon = expect.configure({ timeout: 2000 })

const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const done = { type: 'turn_ended', data: { reason: 'done' } }
const failedTurn = { type: 'turn_ended', data: { reason: 'error', message: 'boom' } }
const crash = { type: 'exited', data: { reason: 'exit code 1: boom' } }
const permission = (requestId: string, title: string) => ({
  type: 'request',
  data: {
    requestId,
    kind: 'permission',
    title,
    body: null,
    options: [
      { id: 'allow', label: 'Allow' },
      { id: 'deny', label: 'Deny' },
    ],
  },
})

// What the agent does, picked by a word of what is said. A turn that ends while the conversation
// is not open waits 3 seconds first: time to leave it.
const live = {
  prompts: [
    { match: 'ask', steps: [permission('r1', 'May I?')] },
    { match: 'fail', steps: [delay(3000), failedTurn] },
    { match: 'crash', steps: [delay(3000), crash] },
    { match: 'later', steps: [delay(3000), done] },
    { match: 'slow', steps: [delay(8000), done] },
    { match: 'long', steps: [delay(60_000), done] },
    { steps: [text('m1', 'OK.'), done] },
  ],
  answers: [{ steps: [done] }],
}

const contexts: BrowserContext[] = []

test.beforeEach(() => {
  mkdirSync(root, { recursive: true })
})

test.afterEach(async ({ page }) => {
  writeScript({})
  for (const c of contexts.splice(0)) await c.close()
  await removeAgentsVia(page.request, (name) => name === AGENT || name === PIN_AGENT)
  rmSync(root, { recursive: true, force: true, maxRetries: 5 })
  for (const folder of [pinHome, `${pinHome}-gone`]) {
    rmSync(folder, { recursive: true, force: true, maxRetries: 5 })
  }
})

/** The card of the conversation at `url` (`/sessions/<id>`). */
const cardAt = (page: Page, url: string) => rowsOf(page).and(page.locator(`[href="${url}"]`))

/** A new signed-in window, closed after the test. */
async function otherWindow(browser: import('@playwright/test').Browser) {
  const context = await browser.newContext()
  contexts.push(context)
  const page = await context.newPage()
  await signIn(page)
  return page
}

/**
 * Starts a conversation in `folder` saying `words`, and waits until its card is on the list with
 * the status `status`; returns its address.
 */
async function start(page: Page, folder: string, words: string, status: string) {
  await startConversation(page, folder, words)
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  const url = new URL(page.url()).pathname
  await expect(cardAt(page, url)).toHaveAttribute('data-status', status)
  return url
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

/**
 * Records every status the card at `url` takes from now on (Playwright only sees the last one):
 * `statusesOf` answers them, the current one first.
 */
async function recordStatuses(page: Page, url: string) {
  await cardAt(page, url).evaluate((card) => {
    const seen = [card.getAttribute('data-status') ?? '']
    ;(window as unknown as { statuses: string[] }).statuses = seen
    new MutationObserver(() => seen.push(card.getAttribute('data-status') ?? '')).observe(card, {
      attributes: true,
      attributeFilter: ['data-status'],
    })
  })
}
const statusesOf = (page: Page) =>
  page.evaluate(() => (window as unknown as { statuses: string[] }).statuses)

/**
 * Puts the tab in the background or in front. Playwright has no way to, so the page's
 * `document.visibilityState` is overridden and the event the app listens to is sent.
 */
async function setVisibility(page: Page, state: 'hidden' | 'visible') {
  await page.evaluate((value) => {
    Object.defineProperty(document, 'visibilityState', { value, configurable: true })
    document.dispatchEvent(new Event('visibilitychange'))
  }, state)
}

test('statuses on the cards', async ({ page, browser }) => {
  test.setTimeout(180_000)
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)

  // 9. Needs you: still there once looked at, gone once answered.
  const ask = await start(page, root, 'ask me', 'waiting')
  await expect(cardAt(page, ask).getByRole('img', { name: 'Needs you' })).toBeVisible()
  await page.goto('/')
  await cardAt(page, ask).click()
  const request = page.getByTestId('request')
  await expect(request).toBeVisible()
  await page.waitForTimeout(1000)
  await expect(cardAt(page, ask)).toHaveAttribute('data-status', 'waiting')
  await request.getByRole('button', { name: 'Allow' }).click()
  await soon(cardAt(page, ask)).not.toHaveAttribute('data-status', 'waiting')

  // 10. Failed: a turn that ends in an error while the conversation is not open; seen, it is
  // idle.
  const fail = await start(page, root, 'fail now', 'working')
  await page.goto('/')
  await expect(cardAt(page, fail)).toHaveAttribute('data-status', 'failed', { timeout: 5000 })
  await expect(cardAt(page, fail).getByRole('img', { name: 'Failed' })).toBeVisible()
  await cardAt(page, fail).click()
  await soon(cardAt(page, fail)).toHaveAttribute('data-status', 'idle')
  // The CLI ending with an error on its own: failed too; seen, it is ended.
  const crashed = await start(page, root, 'crash now', 'working')
  await page.goto('/')
  await expect(cardAt(page, crashed)).toHaveAttribute('data-status', 'failed', { timeout: 5000 })
  await cardAt(page, crashed).click()
  await soon(cardAt(page, crashed)).toHaveAttribute('data-status', 'ended')

  // 11. Done: a turn that ends while the tab is in the background; seen once it is in front.
  const later = await start(page, root, 'later please', 'working')
  await setVisibility(page, 'hidden')
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'done', { timeout: 5000 })
  await expect(cardAt(page, later).getByRole('img', { name: 'Done' })).toBeVisible()
  await setVisibility(page, 'visible')
  await soon(cardAt(page, later)).toHaveAttribute('data-status', 'idle')
  // Open, in front: never done.
  await recordStatuses(page, later)
  await say(page, 'later again')
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'working')
  await expect(cardAt(page, later)).toHaveAttribute('data-status', 'idle', { timeout: 5000 })
  expect(await statusesOf(page)).toContain('working')
  expect(await statusesOf(page)).not.toContain('done')

  // 12. Stopped while not open: idle, never done or failed. Stopped through the API: the stop
  // button is in the conversation, and an open conversation shows no Done anyway.
  const long = await start(page, root, 'long one', 'working')
  await page.goto('/')
  await recordStatuses(page, long)
  const stopped = await page.request.post(`/api${long}/interrupt`, {
    data: {},
    headers: { 'Content-Type': 'application/json' },
  })
  expect(stopped.ok()).toBe(true)
  await soon(cardAt(page, long)).toHaveAttribute('data-status', 'idle')
  await page.waitForTimeout(1000)
  expect(await statusesOf(page)).not.toContain('done')
  expect(await statusesOf(page)).not.toContain('failed')

  // 13. Seen in another browser: gone in this one too, without reloading.
  const b = await otherWindow(browser)
  const both = await start(page, root, 'later for both', 'working')
  await page.goto('/')
  await expect(cardAt(b, both)).toHaveAttribute('data-status', 'done', { timeout: 5000 })
  await expect(cardAt(page, both)).toHaveAttribute('data-status', 'done')
  await cardAt(page, both).click()
  await soon(cardAt(b, both)).not.toHaveAttribute('data-status', 'done')

  // 14. An agent that can't be used (not signed in, its config folder gone, its CLI not found) is
  // not an error. Its own agent, the only one then, so New conversation picks it.
  await removeAgentsVia(page.request, (name) => name === AGENT)
  mkdirSync(pinHome, { recursive: true })
  writeFileSync(join(pinHome, '.credentials.json'), '{}')
  await page.goto('/')
  await addAgent(page, '~/.claude-e2e-pin', PIN_AGENT)
  const idle = await start(page, root, 'hello', 'idle')
  await page.goto('/')
  /** What the core says of the agent now. */
  const agentStatus = async () => {
    const res = await page.request.get('/api/agents')
    const { agents } = (await res.json()) as { agents: { name: string; status: string }[] }
    return agents.find((a) => a.name === PIN_AGENT)?.status
  }
  /** Once the core sees the agent as `status`, the card stays idle for 3 seconds, reload too. */
  const staysIdle = async (status: string) => {
    await expect.poll(agentStatus).toBe(status)
    await page.waitForTimeout(3000)
    await expect(cardAt(page, idle)).toHaveAttribute('data-status', 'idle')
    await page.reload()
    await expect(cardAt(page, idle)).toHaveAttribute('data-status', 'idle')
  }
  expect(await agentStatus()).toBe('ok')
  rmSync(join(pinHome, '.credentials.json'))
  await staysIdle('not_signed_in')
  writeFileSync(join(pinHome, '.credentials.json'), '{}')
  renameSync(pinHome, `${pinHome}-gone`)
  try {
    await staysIdle('dir_missing')
  } finally {
    renameSync(`${pinHome}-gone`, pinHome)
  }
  // Last: the fake CLI is every agent's, so it is put back before anything else.
  const cli = join(dirname(home), 'bin', process.platform === 'win32' ? 'claude.cmd' : 'claude')
  renameSync(cli, `${cli}.gone`)
  try {
    await staysIdle('cli_not_found')
  } finally {
    renameSync(`${cli}.gone`, cli)
  }
  await expect.poll(agentStatus).toBe('ok')
})
