import { mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, type Page, type Worker } from '@playwright/test'
import {
  addAgent,
  password,
  removeAgents,
  sidebarOf,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// The service worker (PRD-25) in a real browser against a real core: that /sw.js registers and
// controls the page, and that what the real worker posts to the page (`alweice-open`, as on a
// click on a notice) reaches the page's bridge and lands on the conversation through the real
// lock and conversation list. The worker's own decisions and the bridge's are vitest's (fakes);
// what only a browser shows is here. Each test leaves without its agent, with the script empty
// and its folder deleted; the sign-in goes with the test's browser context.
const AGENT = 'e2e sw'
const root = join(work, 'sw-e2e')

const done = { type: 'turn_ended', data: { reason: 'done' } }
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const live = { prompts: [{ steps: [text('m1', 'OK.'), done] }], answers: [{ steps: [done] }] }

test.beforeEach(() => {
  mkdirSync(root, { recursive: true })
})

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
  rmSync(root, { recursive: true, force: true, maxRetries: 5 })
})

/** Waits until the page is controlled by its service worker; answers that worker. */
async function controlled(page: Page): Promise<Worker> {
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
  const context = page.context()
  return context.serviceWorkers()[0] ?? (await context.waitForEvent('serviceworker'))
}

/** Starts a conversation saying `words`; answers its id. */
async function start(page: Page, words: string): Promise<string> {
  await startConversation(page, root, words)
  await expect(page).toHaveURL(/\/sessions\/[^/?]+$/)
  return decodeURIComponent(new URL(page.url()).pathname.slice('/sessions/'.length))
}

/** Has the real worker post `alweice-open` for `id` to its most recent tab, as a click does. */
async function openFromWorker(sw: Worker, id: string) {
  await sw.evaluate(async (session) => {
    // This runs in the service worker, whose types this project does not have.
    const scope = self as unknown as {
      clients: {
        matchAll(o: object): Promise<{ postMessage(m: unknown): void }[]>
      }
    }
    const tabs = await scope.clients.matchAll({ type: 'window', includeUncontrolled: true })
    tabs[0]!.postMessage({ type: 'alweice-open', session })
  }, id)
}

test('the service worker registers and takes over', async ({ page }) => {
  await signIn(page)
  await controlled(page)
  const scriptURL = await page.evaluate(() => navigator.serviceWorker.controller!.scriptURL)
  expect(new URL(scriptURL).pathname).toBe('/sw.js')
  expect(scriptURL.endsWith('/sw.js')).toBe(true)
})

/** Signed in with two conversations, A and B, A shown; answers the worker and both ids. */
async function twoConversations(page: Page) {
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const b = await start(page, 'first')
  const a = await start(page, 'second')
  await expect(page).toHaveURL(new RegExp(`/sessions/${a}$`))
  const sw = await controlled(page)
  return { sw, a, b }
}

test('a click from the worker switches the conversation', async ({ page }) => {
  const { sw, b } = await twoConversations(page)
  await openFromWorker(sw, b)
  await expect(page).toHaveURL(new RegExp(`/sessions/${b}$`))
  expect(new URL(page.url()).search).toBe('')
  await expect(page.getByTestId('conversation')).toBeVisible()
})

test('locked: lands on the conversation after unlocking', async ({ page }) => {
  const { sw, b } = await twoConversations(page)
  await sidebarOf(page).getByTestId('lock-now').click()
  await expect(page.getByText('Alweice Hub is locked')).toBeVisible()
  await openFromWorker(sw, b)
  await expect(page).toHaveURL(new RegExp(`/sessions/${b}\\?from=notification$`))
  await expect(page.getByText('Alweice Hub is locked')).toBeVisible()
  await expect(sidebarOf(page)).toHaveCount(0)

  await page.getByTestId('lock-password').fill(password)
  await page.getByTestId('lock-unlock').click()
  await expect(sidebarOf(page)).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`/sessions/${b}$`))
  await expect(page.getByTestId('conversation')).toBeVisible()
})

test('a gone conversation goes home', async ({ page }) => {
  await signIn(page)
  const sw = await controlled(page)
  await openFromWorker(sw, '01JF9Q0000000000000000000')
  await expect(page).toHaveURL(/\/$/)
  await expect(page.getByText('That conversation no longer exists.')).toBeVisible()
})
