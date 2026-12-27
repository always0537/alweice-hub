import { expect, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  endShown,
  openNewConversation,
  freshLog,
  lastFolderFilledIn,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  test,
  unfold,
  work,
  writeScript,
} from './helpers'

// Two windows on one session, each with its own sign-in: what one does shows in the other
// within 2 seconds (O4), through the core's events. Against the script driver (see helpers.ts).
const AGENT = 'e2e sync'
const soon = expect.configure({ timeout: 2000 })

const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const delay = (delayMs: number) => ({ delayMs })
const done = { type: 'turn_ended', data: { reason: 'done' } }
// `allow`/`deny` are the option ids: the `answers` rule `match: 'allow'` looks for them in the
// answer. Pass other ids for a request whose answer must not start another request.
const permission = (requestId: string, title: string, allow = 'allow', deny = 'deny') => ({
  type: 'request',
  data: {
    requestId,
    kind: 'permission',
    title,
    body: null,
    options: [
      { id: allow, label: 'Allow once' },
      { id: deny, label: 'Deny' },
    ],
  },
})

const live = {
  start: {
    models: [
      { id: 'small', name: 'Small' },
      { id: 'big', name: 'Big' },
    ],
    model: 'small',
    modes: [
      { id: 'ask', name: 'Ask first' },
      { id: 'plan', name: 'Plan only' },
    ],
    mode: 'ask',
    canSendNow: true,
  },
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
    { match: 'ask', steps: [permission('r1', 'First request')] },
    {
      match: 'plan A',
      steps: [text('m5', 'On plan A.'), delay(60_000), text('m6', 'On plan B now.'), done],
    },
    { match: 'slow', steps: [text('m3', 'Slowly…'), delay(60_000), done] },
    { steps: [text('m4', 'OK.'), done] },
  ],
  // A message sent in a turn stays queued: sent at the very start of `slow`, it would else be read
  // at once.
  addPrompts: [{ read: 'never' }],
  // Long enough for both windows to show Sending…, and under the 2 seconds after which the core
  // forces it.
  sendNow: { delayMs: 1500 },
  answers: [
    // Only an answer to r1 asks again. When A and B answer r2 at once, the first answer closes
    // r2 and the second must find nothing open; if allowing r2 asked again (as `r2`, the same
    // id), the second answer would be taken too, and three answered requests would show.
    { match: 'allow', steps: [permission('r2', 'Second request', 'yes', 'no')] },
    { steps: [done] },
  ],
}

const contexts: BrowserContext[] = []

test.afterEach(async () => {
  writeScript({})
  for (const c of contexts.splice(0)) await c.close()
  await removeAgents((name) => name === AGENT)
})

/** Two signed-in windows on one new session (started by the first, opened by the second). */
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
  // New conversation asks for no first message: it is written in the conversation.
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
    // The answer while it is written, and the tool card.
    await soon(p.locator('[data-item=assistant]').nth(1)).toHaveText('Thinking')
  }
  for (const p of [a, b]) {
    // The tool runs for a second before the answer ends the turn: the first window may wait for
    // it, the second must follow soon.
    await (p === a ? expect : soon)(p.locator('[data-item=assistant]').last()).toHaveText(
      'Done thinking.',
    )
    // The turn ended: any group of tool calls opened to see the tool card.
    await unfold(p)
    await soon(p.getByTestId('tool-title')).toHaveText('Read b.txt')
    await soon(p.getByTestId('tool')).toHaveAttribute('data-state', 'done')
  }
})

test('sent at the same time: one after the other, in the same order', async ({ browser }) => {
  const { a, b } = await twoWindows(browser, 'sync-order')
  await a.getByTestId('chat-input').fill('slow from A')
  await b.getByTestId('chat-input').fill('slow from B')
  await Promise.all([
    a.getByTestId('chat-input').press('Enter'),
    b.getByTestId('chat-input').press('Enter'),
  ])
  for (const p of [a, b]) {
    await soon(p.locator('[data-item=user]')).toHaveCount(2)
    await soon(p.locator('[data-item=queued]')).toHaveCount(1)
    await soon(p.locator('[data-item=queued]').getByTestId('queued')).toHaveText('Queued')
  }
  const order = async (p: Page) => [
    await p.locator('[data-item=user]').last().textContent(),
    await p.locator('[data-item=queued]').getByTestId('item-text').textContent(),
  ]
  const first = await order(a)
  expect(new Set(first.map((t) => t?.trim()))).toEqual(new Set(['slow from A', 'slow from B']))
  expect(await order(b)).toEqual(first)
})

test('send now shows in both windows', async ({ browser }) => {
  const { a, b } = await twoWindows(browser, 'sync-send-now')
  await say(a, 'plan A')
  for (const p of [a, b]) {
    await soon(p.locator('[data-item=assistant]').last()).toHaveText('On plan A.')
  }
  await say(a, 'Use B')
  for (const p of [a, b]) {
    const queued = p.locator('[data-item=queued]')
    await soon(queued.getByTestId('item-text')).toHaveText('Use B')
    await soon(queued.getByTestId('queued')).toHaveText('Queued')
    await soon(queued.getByTestId('send-now')).toHaveText('Send now')
  }

  await a.getByTestId('send-now').click()
  // Together: the first window must not use up the time the second one shows it.
  await Promise.all(
    [a, b].map(async (p) => {
      await soon(p.getByTestId('send-now')).toHaveText('Sending…')
      await expect(p.getByTestId('send-now')).toBeDisabled()
    }),
  )

  for (const p of [a, b]) {
    await expect(p.locator('[data-item=queued]')).toHaveCount(0)
    // Read in the turn that was running, which goes on.
    const turn = p.getByTestId('turn').last()
    await soon(turn.locator('[data-item=user], [data-item=assistant]')).toHaveText([
      'plan A',
      'On plan A.',
      'Use B',
      'On plan B now.',
    ])
    await expect(p.getByTestId('send-now-error')).toHaveCount(0)
    await expect(p.getByTestId('send-error')).toHaveCount(0)
  }
})

test('the first answer counts', async ({ browser }) => {
  const { a, b } = await twoWindows(browser, 'sync-answer')
  await say(a, 'ask')
  for (const p of [a, b]) {
    await soon(p.getByTestId('request').getByTestId('request-title')).toHaveText('First request')
  }
  // A answers: B's card is answered, with A's choice.
  await a.getByTestId('request').getByRole('button', { name: 'Allow once' }).click()
  const answeredB = b.getByTestId('answered-request')
  await soon(answeredB.getByTestId('request-label')).toHaveText('Allow once')

  // Both answer the next one at once: one counts, and neither shows an error.
  for (const p of [a, b]) {
    await soon(p.getByTestId('request').getByTestId('request-title')).toHaveText(
      'Second request',
    )
  }
  // Both answers are held until both were given, so they reach the core together.
  let release!: () => void
  const both = new Promise<void>((resolve) => (release = resolve))
  for (const p of [a, b]) {
    await p.route('**/requests/**', async (route) => {
      await both
      await route.continue()
    })
  }
  await a.getByTestId('request').getByRole('button', { name: 'Deny' }).click()
  await b.getByTestId('request').getByRole('button', { name: 'Allow once' }).click()
  release()
  for (const p of [a, b]) {
    await soon(p.getByTestId('request')).toHaveCount(0)
    await unfold(p)
    await soon(p.getByTestId('answered-request')).toHaveCount(2)
    await soon(p.getByTestId('request-error')).toHaveCount(0)
  }
  const second = (p: Page) => p.getByTestId('answered-request').nth(1).getByTestId('request-label')
  const label = await second(a).textContent()
  await soon(second(b)).toHaveText(label!.trim())
})

test('Stop, the menus and End show in both windows', async ({ browser }) => {
  const { a, b } = await twoWindows(browser, 'sync-controls')
  await say(a, 'slow')
  await soon(b.getByTestId('stop')).toHaveAccessibleName('Stop')
  await a.getByTestId('stop').click()
  await soon(b.getByTestId('stop')).toHaveCount(0)
  await soon(b.getByTestId('notice')).toHaveText('Interrupted.')

  await a.locator('[id$=session-model]').click()
  await a.getByRole('option', { name: 'Big' }).click()
  await soon(b.locator('[id$=session-model]')).toContainText('Big')
  await a.locator('[id$=session-mode]').click()
  await a.getByRole('option', { name: 'Plan only' }).click()
  await soon(b.locator('[id$=session-mode]')).toContainText('Plan only')

  await endShown(a)
  await soon(b.getByTestId('resume')).toBeVisible()
  await soon(b.getByTestId('chat-input')).toHaveCount(0)
  await soon(b.getByTestId('model-menu')).toHaveCount(0)
  await soon(rowsOf(b).first()).toHaveAttribute('data-state', 'ended')
})

test('removing in one window closes it in the other', async ({ browser }) => {
  const { a, b } = await twoWindows(browser, 'sync-remove')
  await expect(b.getByTestId('conversation')).toBeVisible()
  // PRD-07 (decision 14): removing is on the sidebar card's ×.
  await rowsOf(a).first().locator('..').getByTestId('delete-session').click()
  await a.getByTestId('confirm-remove-session').click()
  await soon(rowsOf(b)).toHaveCount(0)
  // B's tab closes and the address goes back to /, which shows the empty state.
  await soon(b.getByTestId('conversation')).toHaveCount(0)
  await expect(b.getByTestId('empty-title')).toHaveText('No conversations yet')
  expect(new URL(b.url()).pathname).toBe('/')
})
