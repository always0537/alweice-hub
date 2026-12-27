import { expect, type Browser, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  rowsOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// Compacting a conversation (PRD-21), against the core's script driver (see helpers.ts): the
// divider where a compaction succeeded, "Compacting conversation…" while it runs, nothing when it
// fails or is stopped, and a queued compaction that is dropped. The compaction is started through
// the API (`POST /api/sessions/{id}/commands`); the button is in command-entry.spec.ts. No text of the
// scripts or of the messages holds "compacted", "manual" or "API design" except the instructions
// of the one compaction that asks for them. Each test leaves without its agent and with the
// script empty.
const AGENT = 'e2e compaction'

// Steps of the script.
const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const usage = (used: number, size: number) => ({ type: 'usage', data: { used, size } })
const compactStarted = (trigger: 'manual' | 'auto') => ({
  type: 'compact_started',
  data: { trigger },
})
const compactEnded = (ok: boolean) => ({ type: 'compact_ended', data: { ok } })
const failed = (message: string) => ({ type: 'turn_ended', data: { reason: 'error', message } })

const contexts: BrowserContext[] = []

test.afterEach(async () => {
  for (const context of contexts.splice(0)) await context.close()
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const percentOf = (page: Page) => page.getByTestId('context-percent')
const dividerOf = (page: Page) => contentOf(page).getByTestId('compaction-divider')
const workingOf = (page: Page) => page.getByTestId('working')
/** The user message that reads `words`, by its `<li>`. */
const bubbleOf = (page: Page, words: string) =>
  contentOf(page)
    .locator('[data-item=user]')
    .filter({ has: page.getByTestId('item-text').getByText(words, { exact: true }) })
/** The card of the conversation at `url` (`/sessions/<id>`). */
const cardAt = (page: Page, url: string) => rowsOf(page).and(page.locator(`[href="${url}"]`))

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/** Starts a session in the work folder; waits for the composer. */
async function newSession(page: Page) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
}

async function sendMessage(page: Page, message: string) {
  await page.getByTestId('chat-input').fill(message)
  await page.getByTestId('chat-input').press('Enter')
}

/** Asks the core to compact the open conversation, without the button. */
async function compact(page: Page, args?: string) {
  const id = decodeURIComponent(new URL(page.url()).pathname.split('/').pop()!)
  const res = await page.request.post(`/api/sessions/${id}/commands`, {
    data: args === undefined ? { name: 'compact' } : { name: 'compact', args },
    headers: { 'Content-Type': 'application/json' },
  })
  expect(res.status()).toBe(202)
}

/** A new signed-in window, closed after the test. */
async function otherWindow(browser: Browser) {
  const context = await browser.newContext()
  contexts.push(context)
  const page = await context.newPage()
  await signIn(page)
  return page
}

const indexOf = async (el: ReturnType<Page['locator']>) => Number(await el.getAttribute('data-index'))
const yOf = async (el: ReturnType<Page['locator']>) => (await el.boundingBox())!.y

/** The script of a manual compaction that succeeds after 2 seconds, then a plain answer. */
const manualScript = (log: string) => ({
  log: freshLog(log),
  live: {
    start: { events: [usage(180000, 200000)] },
    commands: [{ steps: [delay(2000), compactEnded(true), done, usage(46000, 200000)] }],
    prompts: [{ steps: [text('m1', 'After the compaction.'), done] }],
  },
})

/** Runs the manual compaction of `manualScript` with its instructions, up to the divider. */
async function compactedWithInstructions(page: Page) {
  await signedInWithAgent(page)
  await newSession(page)
  await expect(percentOf(page)).toHaveText('Ctx 90%')
  await compact(page, 'keep the API design')
  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
  await expect(workingOf(page)).toHaveCount(0)
}

test('a manual compaction draws a divider below its message', async ({ page }) => {
  writeScript(manualScript('compaction-manual'))
  await signedInWithAgent(page)
  await newSession(page)
  const url = new URL(page.url()).pathname
  await expect(percentOf(page)).toHaveText('Ctx 90%')

  await compact(page, 'keep the API design')
  const bubble = bubbleOf(page, '/compact keep the API design')
  await expect(bubble).toBeVisible()
  await expect(workingOf(page)).toHaveText('Compacting conversation…')
  await expect(cardAt(page, url)).toHaveAttribute('data-status', 'working')
  await expect(dividerOf(page)).toHaveCount(0)

  // Done: the divider below the message, the context smaller, nothing running.
  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
  await expect(percentOf(page)).toHaveText('Ctx 23%')
  await expect(workingOf(page)).toHaveCount(0)
  const divider = contentOf(page).locator('[data-item=compaction]')
  await expect(divider).toHaveCount(1)
  expect(await indexOf(bubble)).toBeLessThan(await indexOf(divider))
  expect(await yOf(bubble)).toBeLessThan(await yOf(divider))

  // What comes after it is below it, also once the page is loaded again.
  await sendMessage(page, 'Go on')
  const reply = contentOf(page).getByText('After the compaction.', { exact: true })
  await expect(reply).toBeVisible()
  await expect(workingOf(page)).toHaveCount(0)
  const check = async () => {
    const next = bubbleOf(page, 'Go on')
    const answer = contentOf(page).locator('[data-item=assistant]')
    await expect(bubble).toBeVisible()
    await expect(divider).toHaveCount(1)
    await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
    await expect(answer).toHaveText(['After the compaction.'])
    const indexes = [bubble, divider, next, answer]
    const at = await Promise.all(indexes.map(indexOf))
    expect(at).toEqual([...at].sort((x, y) => x - y))
    expect(new Set(at).size).toBe(4)
    const ys = await Promise.all(indexes.map(yOf))
    expect(ys).toEqual([...ys].sort((x, y) => x - y))
  }
  await check()
  await page.reload()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await check()
})

test('an automatic compaction mid-turn draws a divider in place', async ({ page }) => {
  writeScript({
    log: freshLog('compaction-auto'),
    live: {
      prompts: [
        {
          steps: [
            text('m1', 'Before.'),
            compactStarted('auto'),
            delay(2000),
            compactEnded(true),
            text('m2', 'After.'),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await sendMessage(page, 'Look around')
  await expect(workingOf(page)).toHaveText('Compacting conversation…')
  await expect(dividerOf(page)).toHaveCount(0)

  const check = async () => {
    await expect(dividerOf(page)).toHaveText('Conversation compacted · auto')
    const before = contentOf(page).getByText('Before.', { exact: true })
    const after = contentOf(page).getByText('After.', { exact: true })
    await expect(after).toBeVisible()
    const y = await yOf(dividerOf(page))
    expect(await yOf(before)).toBeLessThan(y)
    expect(y).toBeLessThan(await yOf(after))
  }
  await check()
  await expect(workingOf(page)).toHaveCount(0)
  await page.reload()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await check()
})

test('stopping a compaction leaves no divider', async ({ page }) => {
  writeScript({
    log: freshLog('compaction-stop'),
    live: {
      start: { events: [usage(180000, 200000)] },
      commands: [{ steps: [delay(100_000_000)] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await expect(percentOf(page)).toHaveText('Ctx 90%')
  await compact(page)
  await expect(workingOf(page)).toHaveText('Compacting conversation…')
  const stop = page.getByTestId('stop')
  await expect(stop).toBeVisible()
  await expect(stop).toBeEnabled()
  await stop.click()
  await expect(contentOf(page).getByTestId('notice')).toHaveText('Interrupted.')
  await expect(workingOf(page)).toHaveCount(0)
  await expect(dividerOf(page)).toHaveCount(0)
  await expect(percentOf(page)).toHaveText('Ctx 90%')
})

test('a failed compaction reads the same in both windows', async ({ page, browser }) => {
  writeScript({
    log: freshLog('compaction-failed'),
    live: {
      commands: [
        {
          steps: [delay(4000), compactEnded(false), failed('Error: No messages to compact')],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await compact(page)
  await expect(workingOf(page)).toHaveText('Compacting conversation…')

  // Opened while it runs: the message and the compacting line too.
  const b = await otherWindow(browser)
  await b.goto(page.url())
  await expect(b.getByTestId('chat-input')).toBeVisible()
  await expect(bubbleOf(b, '/compact')).toBeVisible()
  await expect(workingOf(b)).toHaveText('Compacting conversation…')

  for (const p of [page, b]) {
    await expect(contentOf(p).getByTestId('notice')).toHaveText(
      'This turn failed: Error: No messages to compact',
    )
    await expect(workingOf(p)).toHaveCount(0)
    await expect(bubbleOf(p, '/compact')).toBeVisible()
    await expect(dividerOf(p)).toHaveCount(0)
  }
})

test('find skips the divider and reaches the instruction', async ({ page }) => {
  writeScript(manualScript('compaction-find'))
  await compactedWithInstructions(page)

  const bubble = bubbleOf(page, '/compact keep the API design')
  await bubble.getByTestId('item-text').click()
  await page.keyboard.press('Control+F')
  const input = page.getByTestId('find-input')
  await expect(input).toBeFocused()
  const count = page.getByTestId('find-count')
  await input.fill('compacted')
  await expect(count).toHaveText('No results')
  await input.fill('manual')
  await expect(count).toHaveText('No results')
  await input.fill('API design')
  await expect(count).toHaveText('1/1')
  await page.keyboard.press('Escape')
  await expect(page.getByTestId('find-bar')).toBeHidden()
})

test("a divider above the reply keeps the reader's place", async ({ page }) => {
  const reply = Array.from({ length: 40 }, (_, i) => `Paragraph ${i + 1}.`).join('\n\n')
  writeScript({
    log: freshLog('compaction-scroll'),
    live: { commands: [{ steps: [text('m1', reply), delay(3000), compactEnded(true), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await compact(page)
  await expect(contentOf(page).getByText('Paragraph 40.', { exact: true })).toBeVisible()
  await expect(dividerOf(page)).toHaveCount(0)

  // Scrolled up into the middle of the reply.
  const middle = contentOf(page).getByText('Paragraph 20.', { exact: true })
  await page.getByTestId('scroller').evaluate((scroller, el) => {
    const top = el!.getBoundingClientRect().top - scroller.getBoundingClientRect().top
    scroller.scrollTop += top - scroller.clientHeight / 2
  }, await middle.elementHandle())
  await expect(page.getByTestId('jump-latest')).toBeVisible()
  const before = await yOf(middle)

  // The divider comes above the reply; what the reader reads stays where it is.
  await expect(dividerOf(page)).toHaveText('Conversation compacted · manual')
  await expect(workingOf(page)).toHaveCount(0)
  const divider = await yOf(dividerOf(page))
  const first = await yOf(contentOf(page).getByText('Paragraph 1.', { exact: true }))
  expect(divider).toBeLessThan(first)
  const after = await yOf(middle)
  expect(Math.abs(after - before)).toBeLessThan(1)
})

test('stop drops a queued compaction without not sent', async ({ page }) => {
  writeScript({
    log: freshLog('compaction-dropped'),
    live: { prompts: [{ steps: [delay(100_000_000)] }] },
  })
  await signedInWithAgent(page)
  await newSession(page)
  await sendMessage(page, 'A long task')
  await expect(workingOf(page)).toHaveText('Working…')

  await compact(page)
  await sendMessage(page, 'later')
  const queued = contentOf(page).locator('[data-item=queued]')
  await expect(queued).toHaveCount(2)
  // A queued command shows as the command list says (PRD21-S6).
  await expect(queued.getByTestId('item-text')).toHaveText(['Compact', 'later'])

  await page.getByTestId('stop').click()
  await expect(contentOf(page).getByTestId('notice')).toHaveText('Interrupted.')
  await expect(queued).toHaveCount(0)
  const notSent = contentOf(page).getByTestId('not-sent')
  await expect(notSent).toHaveCount(1)
  await expect(notSent).toHaveText('Not sent')
  await expect(bubbleOf(page, 'later').getByTestId('not-sent')).toHaveCount(1)
  await expect(contentOf(page).getByTestId('item-text').getByText('/compact', { exact: true })).toHaveCount(0)
  await expect(dividerOf(page)).toHaveCount(0)
})
