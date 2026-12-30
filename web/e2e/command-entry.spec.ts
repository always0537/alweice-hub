import { expect, type Browser, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  callsIn,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e commands'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const compactEnded = (ok: boolean) => ({ type: 'compact_ended', data: { ok } })
const failed = (message: string) => ({ type: 'turn_ended', data: { reason: 'error', message } })

const BUSY = 'A compaction is already queued or running'

const contexts: BrowserContext[] = []

test.afterEach(async () => {
  for (const context of contexts.splice(0)) await context.close()
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const inputOf = (page: Page) => page.getByTestId('chat-input')
const compactOf = (page: Page) => page.getByTestId('compact')
const dividerOf = (page: Page) => contentOf(page).getByTestId('compaction-divider')
const workingOf = (page: Page) => page.getByTestId('working')
const menuOf = (page: Page) => page.getByTestId('slash-menu')
const queuedOf = (page: Page) => contentOf(page).locator('[data-item=queued]')
const queuedRow = (page: Page, words: string) =>
  queuedOf(page).filter({ has: page.getByTestId('item-text').getByText(words, { exact: true }) })
const bubbleOf = (page: Page, words: string) =>
  contentOf(page)
    .locator('[data-item=user]')
    .filter({ has: page.getByTestId('item-text').getByText(words, { exact: true }) })

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function newSession(page: Page) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(inputOf(page)).toBeVisible()
}

async function sendMessage(page: Page, message: string) {
  await inputOf(page).fill(message)
  await inputOf(page).press('Enter')
}

async function sentTogether(pages: Page[]) {
  let sent = 0
  let allSent!: () => void
  const together = new Promise<void>((resolve) => (allSent = resolve))
  for (const p of pages) {
    await p.route(
      '**/api/sessions/*/commands',
      async (route) => {
        if (++sent === pages.length) allSent()
        await together
        await route.continue()
      },
      { times: 1 },
    )
  }
}

async function otherWindow(browser: Browser) {
  const context = await browser.newContext()
  contexts.push(context)
  const page = await context.newPage()
  await signIn(page)
  return page
}

test('the compact button compacts and comes back', async ({ page }) => {
  writeScript({
    log: freshLog('command-entry-button'),
    live: { commands: [{ steps: [delay(2000), compactEnded(true), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await expect(page.getByTestId('context-meter')).toHaveCount(0)
  await expect(compactOf(page)).toBeVisible()
  await expect(compactOf(page)).toBeEnabled()
  await expect(compactOf(page)).toHaveAttribute('data-tip', 'Compact conversation')

  await compactOf(page).click()
  await expect(bubbleOf(page, '/compact')).toBeVisible()
  await expect(workingOf(page)).toHaveText('Compacting conversation…')
  await expect(compactOf(page)).toBeDisabled()
  await expect(compactOf(page)).toHaveAttribute('data-tip', BUSY)
  await expect(compactOf(page)).toHaveAttribute('aria-label', 'Compact conversation')

  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
  await expect(workingOf(page)).toHaveCount(0)
  await expect(compactOf(page)).toBeEnabled()
  await expect(compactOf(page)).toHaveAttribute('data-tip', 'Compact conversation')

  writeScript({
    live: {
      commands: [
        { steps: [delay(1000), compactEnded(false), failed('Error: No messages to compact')] },
      ],
    },
  })
  await compactOf(page).click()
  await expect(compactOf(page)).toBeDisabled()
  await expect(contentOf(page).getByTestId('notice')).toHaveText(
    'This turn failed: Error: No messages to compact',
  )
  await expect(compactOf(page)).toBeEnabled()
  await expect(dividerOf(page)).toHaveCount(1)
})

test('slash compact runs a compaction and other slashes go as text', async ({ page }) => {
  const log = freshLog('command-entry-slash')
  writeScript({
    log,
    live: {
      commands: [{ steps: [compactEnded(true), done] }],
      prompts: [{ steps: [text('m1', 'OK.'), done] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)
  const input = inputOf(page)

  await input.fill('/')
  await expect(menuOf(page)).toBeVisible()
  await input.press('Enter')
  await expect(bubbleOf(page, '/')).toBeVisible()
  await expect(input).toHaveValue('')
  await expect(workingOf(page)).toHaveCount(0)
  await expect.poll(() => callsIn(log).filter((c) => c.call === 'prompt').map((c) => c.text)).toEqual(['/'])

  await input.fill('/')
  await expect(menuOf(page)).toBeVisible()
  await input.press('ArrowDown')
  const option = menuOf(page).getByTestId('slash-option').first()
  await expect(option).toHaveAttribute('data-name', 'compact')
  await expect(option).toHaveAttribute('aria-selected', 'true')
  await input.press('Enter')
  await expect(input).toHaveValue('/compact ')
  await expect(menuOf(page)).toBeHidden()
  await expect(input).toBeFocused()
  await page.keyboard.type('keep the API design')
  await expect(input).toHaveValue('/compact keep the API design')
  await input.press('Enter')
  await expect(bubbleOf(page, '/compact keep the API design')).toBeVisible()
  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
  await expect(workingOf(page)).toHaveCount(0)
  expect(callsIn(log).filter((c) => c.call === 'command')).toMatchObject([
    { call: 'command', name: 'compact', args: 'keep the API design' },
  ])

  await sendMessage(page, '/plan go')
  await expect(bubbleOf(page, '/plan go')).toBeVisible()
  await expect
    .poll(() => callsIn(log).some((c) => c.call === 'prompt' && c.text === '/plan go'))
    .toBe(true)
  expect(callsIn(log).filter((c) => c.call === 'command')).toHaveLength(1)
})

test('a queued compaction can be cancelled and runs in order', async ({ page }) => {
  test.setTimeout(90_000)
  const log = freshLog('command-entry-queue')
  writeScript({
    log,
    live: {
      prompts: [
        { match: 'long', steps: [delay(6000), done] },
        { steps: [text('m1', 'OK.'), done] },
      ],
      commands: [{ steps: [compactEnded(true), done] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await sendMessage(page, 'a long task')
  await expect(workingOf(page)).toHaveText('Working…')

  await compactOf(page).click()
  const compactRow = queuedRow(page, 'Compact')
  await expect(compactRow).toHaveCount(1)
  await expect(compactRow.getByTestId('queued')).toHaveText('Queued')
  const cancel = compactRow.getByTestId('cancel-queued')
  await expect(cancel).toHaveAttribute('aria-label', 'Cancel compaction')
  await expect(compactOf(page)).toBeDisabled()
  await sendMessage(page, '/compact')
  await expect(page.getByTestId('send-error')).toHaveText(BUSY)
  await expect(compactRow).toHaveCount(1)
  await sendMessage(page, 'a note')
  await expect(queuedRow(page, 'a note')).toHaveCount(1)
  await expect(queuedRow(page, 'a note').getByTestId('cancel-queued')).toHaveCount(0)

  await cancel.click()
  await expect(compactRow).toHaveCount(0)
  await expect(queuedRow(page, 'a note')).toHaveCount(1)
  await expect(inputOf(page)).toBeFocused()
  await expect(compactOf(page)).toBeEnabled()

  await compactOf(page).click()
  await expect(compactRow).toHaveCount(1)
  await sendMessage(page, 'after')
  await expect(queuedOf(page)).toHaveCount(3)
  await expect(queuedOf(page).getByTestId('item-text')).toHaveText(['a note', 'Compact', 'after'])
  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual', { timeout: 20_000 })
  await expect(bubbleOf(page, 'after')).toBeVisible({ timeout: 20_000 })
  await expect(workingOf(page)).toHaveCount(0, { timeout: 20_000 })
  const order = callsIn(log)
    .filter((c) => c.call === 'command' || c.call === 'prompt' || c.call === 'add_prompt')
    .map((c) => (c.call === 'command' ? 'command' : c.text))
  expect(order).toEqual(['a long task', 'a note', 'after', 'command'])

  writeScript({
    log,
    live: {
      prompts: [
        { match: 'long', steps: [delay(100_000_000)] },
        { steps: [text('m2', 'OK.'), done] },
      ],
      commands: [{ steps: [compactEnded(true), done] }],
    },
  })
  await sendMessage(page, 'long again')
  await expect(workingOf(page)).toHaveText('Working…')
  await compactOf(page).click()
  await expect(compactRow).toHaveCount(1)
  await sendMessage(page, 'dropped')
  await expect(queuedRow(page, 'dropped')).toHaveCount(1)
  await page.getByTestId('stop').click()
  await expect(queuedOf(page)).toHaveCount(0)
  await expect(bubbleOf(page, 'dropped').getByTestId('not-sent')).toHaveText('Not sent')
  await expect(contentOf(page).getByTestId('not-sent')).toHaveCount(1)
})

test('two windows share the queued compaction', async ({ page, browser }) => {
  test.setTimeout(90_000)
  const soon = expect.configure({ timeout: 2000 })
  writeScript({
    log: freshLog('command-entry-windows'),
    live: {
      commands: [{ steps: [delay(1000), compactEnded(true), done] }],
      prompts: [{ match: 'long', steps: [delay(100_000_000)] }, { steps: [done] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)
  const b = await otherWindow(browser)
  await b.goto(page.url())
  await expect(inputOf(b)).toBeVisible()
  await expect(compactOf(b)).toBeEnabled()

  await compactOf(page).click()
  await soon(dividerOf(b)).toHaveText('Conversation compacted · manual')
  await expect(workingOf(page)).toHaveCount(0)
  await expect(workingOf(b)).toHaveCount(0)

  await sendMessage(page, 'a long task')
  await expect(workingOf(page)).toHaveText('Working…')
  await expect(workingOf(b)).toHaveText('Working…')
  await compactOf(page).click()
  await soon(queuedRow(b, 'Compact')).toHaveCount(1)
  await soon(compactOf(b)).toBeDisabled()
  await queuedRow(b, 'Compact').getByTestId('cancel-queued').click()
  await soon(queuedRow(page, 'Compact')).toHaveCount(0)
  await soon(compactOf(page)).toBeEnabled()
  await soon(compactOf(b)).toBeEnabled()

  // A click waits for its button to be enabled: without the hold, the first request would disable
  // the other window's button before its click.
  await sentTogether([page, b])
  await Promise.all([compactOf(page).click(), compactOf(b).click()])
  for (const p of [page, b]) {
    await soon(queuedRow(p, 'Compact')).toHaveCount(1)
    await expect(compactOf(p)).toBeDisabled()
  }
  await expect(queuedOf(page)).toHaveCount(1)
  await expect(queuedOf(b)).toHaveCount(1)
})
