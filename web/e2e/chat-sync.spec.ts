import { expect, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  openNewConversation,
  freshLog,
  lastFolderFilledIn,
  removeAgents,
  signIn,
  test,
  unfold,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e sync'
const soon = expect.configure({ timeout: 2000 })

const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const delay = (delayMs: number) => ({ delayMs })
const done = { type: 'turn_ended', data: { reason: 'done' } }

const live = {
  prompts: [
    {
      match: 'tool',
      steps: [
        text('m1', 'Thinking'),
        delay(1000),
        { type: 'tool_call', data: { toolCallId: 't1', title: 'Read b.txt' } },
        delay(1000),
        { type: 'tool_result', data: { toolCallId: 't1', ok: true } },
        text('m2', 'Done thinking.'),
        done,
      ],
    },
    { steps: [text('m4', 'OK.'), done] },
  ],
  addPrompts: [{ read: 'never' }],
}

const contexts: BrowserContext[] = []

test.afterEach(async () => {
  writeScript({})
  for (const c of contexts.splice(0)) await c.close()
  await removeAgents((name) => name === AGENT)
})

async function twoWindows(browser: import('@playwright/test').Browser, name: string) {
  writeScript({ log: freshLog(name), live })
  const pages: Page[] = []
  for (let i = 0; i < 2; i++) {
    const context = await browser.newContext()
    contexts.push(context)
    const page = await context.newPage()
    await signIn(page)
    pages.push(page)
  }
  const [a, b] = pages as [Page, Page]
  await addAgent(a, '~/.claude-e2e', AGENT)
  const dialog = await openNewConversation(a)
  await lastFolderFilledIn(a, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(a).toHaveURL(/\/sessions\/[^/]+$/)
  await say(a, 'Hello')
  await expect(a.locator('[data-item=assistant]')).toHaveText(['OK.'])
  await b.goto(a.url())
  await expect(b.locator('[data-item=assistant]')).toHaveText(['OK.'])
  return { a, b }
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

test('what is said shows in both windows', async ({ browser }) => {
  const { a, b } = await twoWindows(browser, 'sync-content')
  await say(a, 'Use a tool')
  for (const p of [a, b]) {
    await soon(p.locator('[data-item=user]').last()).toHaveText('Use a tool')
    await soon(p.locator('[data-item=assistant]').nth(1)).toHaveText('Thinking')
  }
  for (const p of [a, b]) {
    await (p === a ? expect : soon)(p.locator('[data-item=assistant]').last()).toHaveText(
      'Done thinking.',
    )
    await unfold(p)
    await soon(p.getByTestId('tool-title')).toHaveText('Read b.txt')
    await soon(p.getByTestId('tool')).toHaveAttribute('data-state', 'done')
  }
})
