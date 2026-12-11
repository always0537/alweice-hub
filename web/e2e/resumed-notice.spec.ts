import { expect, test, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  endShown,
  freshLog,
  removeAgentsVia,
  rowsOf,
  signIn,
  writeScript,
} from './helpers'

// After a resume, only the window that pressed Resume shows one line at the end of the
// conversation; it goes once a message is sent, the conversation ends, another conversation is
// shown or the page is reloaded (PRD-13). Against the core's script driver (see helpers.ts). Each
// test leaves without its agent and with the script empty.
const AGENT = 'e2e resumed'

const S_OLD = 'aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa'
const S_EMPTY = 'bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb'
const LINE = 'Resumed this conversation.'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const later = Math.floor(Date.now() / 1000) + 3600

/** Two earlier conversations: one with two items, one with none; every prompt is answered. */
const script = (log: string, more: Record<string, unknown> = {}) => ({
  log,
  existing: [
    { agentSessionId: S_OLD, title: 'Earlier items', updatedAt: later },
    { agentSessionId: S_EMPTY, title: 'Nothing yet', updatedAt: later - 60 },
  ],
  history: {
    [S_OLD]: {
      items: [
        { type: 'user', text: 'From before.' },
        { type: 'assistant', text: 'An old answer.', messageId: 'h1' },
      ],
      title: 'Earlier items',
      updatedAt: later,
    },
    [S_EMPTY]: { items: [], title: 'Nothing yet', updatedAt: later - 60 },
  },
  live: { prompts: [{ steps: [text('m1', 'A new answer.'), done] }] },
  ...more,
})

const contentOf = (page: Page) => page.getByTestId('content')
const itemsOf = (page: Page) => contentOf(page).getByTestId('item')
const lineOf = (page: Page) => contentOf(page).getByTestId('resumed-notice')
/** The last row of the conversation's list. */
const lastRowOf = (page: Page) => contentOf(page).locator('[data-test=items] > li').last()
const rowOf = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

/** Presses Resume and waits until the conversation can be written to. */
async function resume(page: Page) {
  await page.getByTestId('resume').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
}

test.afterEach(async ({ page }) => {
  writeScript({})
  await removeAgentsVia(page.request, (name) => name === AGENT)
})

test('the line shows after a resume and goes once a message is sent', async ({ page }) => {
  const log = freshLog('resumed-send')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Earlier items')
  await expect(page.getByTestId('resume')).toBeEnabled()
  await expect(lineOf(page)).toHaveCount(0)

  // At the end, after the last item from before.
  await resume(page)
  await expect(lineOf(page)).toHaveText(LINE)
  await expect(lastRowOf(page)).toHaveAttribute('data-test', 'resumed-notice')
  await expect(itemsOf(page).last()).toHaveText('An old answer.')

  // Reloaded: gone.
  await page.reload()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(itemsOf(page).last()).toHaveText('An old answer.')
  await expect(lineOf(page)).toHaveCount(0)

  await endShown(page)
  await resume(page)
  await expect(lineOf(page)).toHaveCount(1)

  // Gone as the message is sent, before the core answers, and not back once the agent answered.
  let release!: () => void
  const held = new Promise<void>((r) => (release = r))
  await page.route('**/prompts', async (route) => {
    await held
    await route.continue()
  })
  await say(page, 'Go on')
  await expect(lineOf(page)).toHaveCount(0)
  release()
  await expect(contentOf(page).locator('[data-item=assistant]').last()).toHaveText('A new answer.')
  await expect(lineOf(page)).toHaveCount(0)
  await page.unroute('**/prompts')

  // Ended and resumed again: one line, at the end.
  await endShown(page)
  await resume(page)
  await expect(lineOf(page)).toHaveCount(1)
  await expect(lastRowOf(page)).toHaveAttribute('data-test', 'resumed-notice')
})

test('no line when resuming fails; gone when sending fails', async ({ page }) => {
  const log = freshLog('resumed-fail')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Earlier items')
  await expect(page.getByTestId('resume')).toBeEnabled()

  // The agent has no such conversation: resuming fails.
  writeScript({ ...script(log), history: {} })
  await page.getByTestId('resume').click()
  await expect(page.getByTestId('resume-error')).toBeVisible()
  await expect(lineOf(page)).toHaveCount(0)

  writeScript(script(log))
  await page.getByTestId('resume-retry').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(lineOf(page)).toHaveText(LINE)

  // Sending fails: the line goes all the same.
  await page.route('**/prompts', (route) =>
    route.fulfill({
      status: 409,
      contentType: 'application/json',
      body: JSON.stringify({ error: { code: 'BUSY', message: 'Not now.' } }),
    }),
  )
  await say(page, 'Go on')
  await expect(page.getByTestId('send-error')).toHaveText('Not now.')
  await expect(lineOf(page)).toHaveCount(0)
  await page.unroute('**/prompts')
})

test('switching away, ending and an empty conversation', async ({ page }) => {
  const log = freshLog('resumed-switch')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Nothing yet')
  await expect(contentOf(page).getByTestId('no-content')).toBeVisible()
  await addExisting(page, 'Earlier items')

  await resume(page)
  await expect(lineOf(page)).toHaveCount(1)

  // Away and back: gone.
  await rowOf(page, 'Nothing yet').click()
  await expect(contentOf(page).getByTestId('no-content')).toBeVisible()
  await rowOf(page, 'Earlier items').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(itemsOf(page).last()).toHaveText('An old answer.')
  await expect(lineOf(page)).toHaveCount(0)

  // Ended: gone, only the ended bar left.
  await endShown(page)
  await resume(page)
  await expect(lineOf(page)).toHaveCount(1)
  await endShown(page)
  await expect(lineOf(page)).toHaveCount(0)

  // Nothing in it: the line alone, without the no-content text.
  await rowOf(page, 'Nothing yet').click()
  await expect(contentOf(page).getByTestId('no-content')).toBeVisible()
  await resume(page)
  await expect(lineOf(page)).toHaveText(LINE)
  await expect(contentOf(page).getByTestId('no-content')).toHaveCount(0)
  await expect(contentOf(page).locator('[data-test=items] > li')).toHaveCount(1)
})

test('the agent ending by itself takes the line', async ({ page }) => {
  const log = freshLog('resumed-exit')
  // Resumed, the CLI exits on its own 3 seconds later.
  writeScript(
    script(log, {
      live: { start: { events: [{ delayMs: 3000 }, { type: 'exited', data: { reason: null } }] } },
    }),
  )
  await signedInWithAgent(page)
  await addExisting(page, 'Earlier items')
  await resume(page)
  await expect(lineOf(page)).toHaveCount(1)
  await expect(page.getByTestId('ended')).toBeVisible({ timeout: 10_000 })
  await expect(lineOf(page)).toHaveCount(0)
})

test('only the window that resumed shows the line', async ({ page, context }) => {
  const log = freshLog('resumed-windows')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Earlier items')
  const other = await context.newPage()
  await other.goto(page.url())
  await expect(other.getByTestId('resume')).toBeEnabled()

  // Resumed here: the other window can write too, without the line.
  await resume(page)
  await expect(lineOf(page)).toHaveCount(1)
  await expect(other.getByTestId('chat-input')).toBeVisible()
  await expect(itemsOf(other).last()).toHaveText('An old answer.')
  await expect(lineOf(other)).toHaveCount(0)

  // A message from the other window takes this window's line.
  await say(other, 'From the other window')
  await expect(contentOf(page).locator('[data-item=user]').last()).toHaveText(
    'From the other window',
  )
  await expect(lineOf(page)).toHaveCount(0)
  await other.close()
})
