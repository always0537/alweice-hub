import { mkdirSync, rmSync } from 'node:fs'
import { join } from 'node:path'
import { expect, type Page, type Worker } from '@playwright/test'
import {
  addAgent,
  gitAnsweredFor,
  removeAgents,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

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

async function controlled(page: Page): Promise<Worker> {
  await page.waitForFunction(() => navigator.serviceWorker.controller !== null)
  const context = page.context()
  return context.serviceWorkers()[0] ?? (await context.waitForEvent('serviceworker'))
}

async function start(page: Page, words: string): Promise<string> {
  await startConversation(page, root, words)
  await expect(page).toHaveURL(/\/sessions\/[^/?]+$/)
  await gitAnsweredFor(page)
  return decodeURIComponent(new URL(page.url()).pathname.slice('/sessions/'.length))
}

async function openFromWorker(sw: Worker, id: string) {
  await sw.evaluate(async (session) => {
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

test('a click from the worker switches the conversation', async ({ page }) => {
  writeScript({ live })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const b = await start(page, 'first')
  const a = await start(page, 'second')
  await expect(page).toHaveURL(new RegExp(`/sessions/${a}$`))
  const sw = await controlled(page)
  await openFromWorker(sw, b)
  await expect(page).toHaveURL(new RegExp(`/sessions/${b}$`))
  expect(new URL(page.url()).search).toBe('')
  await expect(page.getByTestId('conversation')).toBeVisible()
})
