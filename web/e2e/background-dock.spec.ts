import { expect, test, type Browser, type BrowserContext, type Page } from '@playwright/test'
import {
  addAgent,
  callsIn,
  freshLog,
  removeAgents,
  rowsOf,
  signIn,
  startConversation,
  work,
  writeScript,
} from './helpers'

// The background card above the composer (PRD-20), against the core's script driver (see
// helpers.ts): the script sends what runs in the background and plays the agent's answer to
// Stop; no real agent is needed. The card's title and rows, Stop and its answers, two cards
// above the composer, other windows and reloads, its height. Each test leaves without its agent,
// with the script empty and its extra windows closed.
const AGENT = 'e2e background'
// Changes within 2 seconds (PRD-19 decision 27).
const soon = expect.configure({ timeout: 2000 })

const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const done = { type: 'turn_ended', data: { reason: 'done' } }
const exited = (reason: string | null) => ({ type: 'exited', data: { reason } })
const background = (...items: object[]) => ({ type: 'background', data: { items } })
/** One piece of background work as the script sends it. */
const bg = (
  id: string,
  kind: string,
  description: string,
  startedAt: number | null,
  stoppable: boolean,
) => ({ id, kind, description, startedAt, stoppable })
/** `ms` before now (when the script is written: the elapsed times count from it). */
const ago = (ms: number) => Date.now() - ms
const sub = (id: string) => bg(id, 'subagent', `wait ${id}`, ago(10_000), true)

const contexts: BrowserContext[] = []

test.afterEach(async () => {
  writeScript({})
  for (const c of contexts.splice(0)) await c.close()
  await removeAgents((name) => name === AGENT)
})

/** The card of the conversation at `url` (`/sessions/<id>`). */
const cardAt = (page: Page, url: string) => rowsOf(page).and(page.locator(`[href="${url}"]`))

/** A new signed-in window, closed after the test. */
async function otherWindow(browser: Browser) {
  const context = await browser.newContext()
  contexts.push(context)
  const page = await context.newPage()
  await signIn(page)
  return page
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

/** Signed in with the agent, a conversation started saying `words`; answers its address. */
async function started(page: Page, words: string) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await startConversation(page, work, words)
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  return new URL(page.url()).pathname
}

const dockOf = (page: Page) => page.getByTestId('background-dock')
const toggleOf = (page: Page) => page.getByTestId('background-dock-toggle')
const titleOf = (page: Page) => page.getByTestId('background-dock-title')
const rowsIn = (page: Page) => page.getByTestId('background-item')
const namesIn = (page: Page) => page.getByTestId('background-name')
/** The row whose name is `name`. */
const rowNamed = (page: Page, name: string) =>
  rowsIn(page).filter({ has: page.getByTestId('background-name').getByText(name, { exact: true }) })
const stopIn = (page: Page, name: string) => rowNamed(page, name).getByTestId('background-stop')
const errorIn = (page: Page, name: string) =>
  rowNamed(page, name).getByTestId('background-stop-error')
/** What the element with the test id after the card's own is. */
const nextOf = (page: Page, testId: string) =>
  page
    .getByTestId(testId)
    .evaluate((el) => el.nextElementSibling?.getAttribute('data-test') ?? null)

async function openCard(page: Page) {
  await toggleOf(page).click()
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'true')
}

test('background work above the composer', async ({ page }) => {
  const mixed = [
    bg('a1', 'subagent', 'wait 2 minutes', ago(45_000), true),
    bg('b1', 'shell', 'sleep 120', ago(3 * 60_000), true),
    bg('m1', 'monitor', 'watch the log', ago(65 * 60_000), true),
    bg('c1', 'scheduled', 'reply tick', null, false),
    bg('d1', 'shell', 'sleep 60; echo done', ago(10_000), false),
  ]
  writeScript({
    log: freshLog('background-dock'),
    live: {
      prompts: [
        { match: 'mixed', steps: [background(...mixed), done] },
        { match: 'less', steps: [background(mixed[1]!), done] },
        { match: 'none', steps: [background(), done] },
      ],
    },
  })
  await started(page, 'mixed')

  // Closed: the count by kind, no rows.
  await expect(titleOf(page)).toHaveText('1 subagent · 2 shells · 1 monitor · 1 scheduled')
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(toggleOf(page)).toHaveAttribute('aria-label', 'Show background tasks')
  await expect(rowsIn(page)).toHaveCount(0)

  // Open: one row each, in the agent's order.
  await openCard(page)
  await expect(toggleOf(page)).toHaveAttribute('aria-label', 'Hide background tasks')
  await expect(namesIn(page)).toHaveText([
    'wait 2 minutes',
    'sleep 120',
    'watch the log',
    'reply tick',
    'sleep 60; echo done',
  ])
  await expect(page.getByTestId('background-kind')).toHaveText([
    'subagent',
    'shell',
    'monitor',
    'scheduled',
    'shell',
  ])
  const elapsedOf = (i: number) => rowsIn(page).nth(i).getByTestId('background-elapsed')
  await expect(elapsedOf(0)).toHaveText(/^\d+s$/)
  await expect(elapsedOf(1)).toHaveText(/^[34]m$/)
  await expect(elapsedOf(2)).toHaveText(/^1h [56]m$/)
  await expect(elapsedOf(3)).toHaveCount(0)
  await expect(elapsedOf(4)).toHaveText(/^\d+s$/)
  // It counts on.
  const seconds = async () => Number.parseInt((await elapsedOf(0).textContent()) ?? '', 10)
  const first = await seconds()
  await expect.poll(seconds, { timeout: 4000 }).toBeGreaterThanOrEqual(first + 2)
  // Stop only where the agent can stop it.
  const stops = [0, 1, 2, 3, 4].map((i) => rowsIn(page).nth(i).getByTestId('background-stop'))
  for (const i of [0, 1, 2]) await expect(stops[i]!).toHaveText('Stop')
  for (const i of [3, 4]) await expect(stops[i]!).toHaveCount(0)

  // Fewer: the others go.
  await say(page, 'less')
  await expect(namesIn(page)).toHaveText(['sleep 120'])
  await expect(titleOf(page)).toHaveText('1 shell')

  // None: no card.
  await say(page, 'none')
  await expect(dockOf(page)).toHaveCount(0)
})

test('stopping one piece of work', async ({ page }) => {
  test.setTimeout(120_000)
  const a1 = bg('a1', 'subagent', 'wait a1', ago(10_000), true)
  const b1 = bg('b1', 'shell', 'sleep b1', ago(10_000), true)
  const m1 = bg('m1', 'monitor', 'watch m1', ago(10_000), true)
  const log = freshLog('background-dock-stop')
  const prompts = [{ steps: [background(a1, b1, m1), done] }]
  const script = (a1Rule: object) => ({
    log,
    live: {
      prompts,
      stopTask: [
        { match: 'b1', reply: 'ok', steps: [background(a1, m1)] },
        { match: 'm1', reply: 'ok' },
        { match: 'a1', ...a1Rule },
      ],
    },
  })
  writeScript(script({ reply: 'reject', message: 'busy' }))
  const url = await started(page, 'go')
  await expect(titleOf(page)).toHaveText('1 subagent · 1 shell · 1 monitor')
  await openCard(page)
  const count = cardAt(page, url).getByTestId('background-count')
  await expect(count).toHaveText('3')

  // Stopped: the row goes, the others stay; the sidebar counts one less.
  await stopIn(page, 'sleep b1').click()
  await soon(rowNamed(page, 'sleep b1')).toHaveCount(0)
  await expect(namesIn(page)).toHaveText(['wait a1', 'watch m1'])
  await expect(count).toHaveText('2')
  const stopCalls = () => callsIn(log).filter((c) => c.call === 'stop_task')
  expect(stopCalls()).toHaveLength(1)
  expect(stopCalls()[0]!.taskId).toBe('b1')

  // Taken but still listed: Stopping…, then Stop again after the wait, with no error.
  const pressed = Date.now()
  await stopIn(page, 'watch m1').click()
  await expect(stopIn(page, 'watch m1')).toHaveText('Stopping…')
  await expect(stopIn(page, 'watch m1')).toBeDisabled()
  await expect(stopIn(page, 'watch m1')).toHaveText('Stop', { timeout: 15_000 })
  const waited = Date.now() - pressed
  expect(waited).toBeGreaterThanOrEqual(9000)
  expect(waited).toBeLessThanOrEqual(15_000)
  await expect(page.getByTestId('background-stop-error')).toHaveCount(0)

  // Refused: why, under that row only.
  await stopIn(page, 'wait a1').click()
  await expect(errorIn(page, 'wait a1')).toHaveText("Couldn't stop: busy")
  await expect(errorIn(page, 'wait a1')).toHaveAttribute('role', 'alert')
  await expect(page.getByTestId('background-stop-error')).toHaveCount(1)
  await expect(stopIn(page, 'wait a1')).toHaveText('Stop')

  // No answer: the line goes at the press; the core gives up after 8 seconds.
  writeScript(script({ reply: 'hang' }))
  await stopIn(page, 'wait a1').click()
  await expect(errorIn(page, 'wait a1')).toHaveCount(0)
  await expect(stopIn(page, 'wait a1')).toHaveText('Stopping…')
  await expect(errorIn(page, 'wait a1')).toHaveText(
    "Couldn't stop: no reply to stop within 8s",
    { timeout: 15_000 },
  )
})

test('stopping a foreground subagent leaves the turn', async ({ page }) => {
  const [a1, a2, a3] = [sub('a1'), sub('a2'), sub('a3')]
  writeScript({
    log: freshLog('background-dock-turn'),
    live: {
      // No end: the turn runs on.
      prompts: [{ steps: [background(a1, a2, a3)] }],
      stopTask: [{ match: 'a2', reply: 'ok', steps: [background(a1, a3)] }],
    },
  })
  await started(page, 'three')
  await expect(titleOf(page)).toHaveText('3 subagents')
  await openCard(page)
  await expect(page.getByTestId('background-stop')).toHaveCount(3)
  await stopIn(page, 'wait a2').click()
  await expect(rowNamed(page, 'wait a2')).toHaveCount(0)
  await expect(namesIn(page)).toHaveText(['wait a1', 'wait a3'])
  await expect(page.getByTestId('working')).toBeVisible()
  await expect(page.getByTestId('stop')).toBeVisible()
})

/** A to-do call and its result (as in task-dock.spec.ts). */
function todoCall(id: string, title: string, call: unknown) {
  const noChange = { output: null, diff: null, title: null, kind: null, target: null, truncated: false }
  return [
    {
      type: 'tool_call',
      data: {
        toolCallId: id,
        title,
        kind: 'todos',
        target: null,
        input: `{\n  "tool": "${title}"\n}`,
        diff: null,
        todos: call,
        truncated: false,
      },
    },
    { type: 'tool_result', data: { toolCallId: id, ok: true, ...noChange, todos: null } },
  ]
}

test('two cards above the composer', async ({ page }) => {
  const todos = {
    op: 'replace',
    items: [
      { id: null, text: 'Read the code', status: 'completed' },
      { id: null, text: 'Write the fix', status: 'pending' },
    ],
  }
  writeScript({
    log: freshLog('background-dock-two'),
    live: {
      prompts: [
        { match: 'plan', steps: [...todoCall('t1', 'TodoWrite', todos), background(sub('a1')), done] },
        { steps: [text('m1', 'OK.'), done] },
      ],
    },
  })
  const first = await started(page, 'plan')
  await expect(dockOf(page)).toBeVisible()
  await expect(page.getByTestId('task-dock')).toBeVisible()
  expect(await nextOf(page, 'background-dock')).toBe('task-dock')
  expect(await nextOf(page, 'task-dock')).toBe('chat')

  // Each opens by itself.
  const tasksToggle = page.getByTestId('task-dock-toggle')
  await openCard(page)
  await expect(tasksToggle).toHaveAttribute('aria-expanded', 'false')
  await tasksToggle.click()
  await expect(tasksToggle).toHaveAttribute('aria-expanded', 'true')
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'true')

  // Another conversation and back: closed again.
  await startConversation(page, work, 'hello')
  await expect(page).not.toHaveURL(first)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await cardAt(page, first).click()
  await expect(page).toHaveURL(first)
  await expect(toggleOf(page)).toHaveAttribute('aria-expanded', 'false')
})

test('the card goes when the CLI ends', async ({ page }) => {
  writeScript({
    log: freshLog('background-dock-exit'),
    live: { prompts: [{ steps: [background(sub('a1')), done, delay(3000), exited('exit code 1: boom')] }] },
  })
  await started(page, 'go')
  await expect(dockOf(page)).toBeVisible()
  await expect(page.getByTestId('ended')).toBeVisible({ timeout: 10_000 })
  await expect(dockOf(page)).toHaveCount(0)
})

test('the card follows other windows and reloads', async ({ page, browser }) => {
  const a1 = sub('a1')
  const old = bg('h1', 'shell', 'long build', ago((2 * 60 + 5) * 60_000), true)
  writeScript({
    log: freshLog('background-dock-windows'),
    live: {
      prompts: [
        { match: 'more', steps: [background(a1, old), done] },
        { steps: [background(a1), done] },
      ],
    },
  })
  const url = await started(page, 'go')
  await expect(titleOf(page)).toHaveText('1 subagent')

  // Another window, open on the same conversation, follows within 2 seconds.
  const b = await otherWindow(browser)
  await b.goto(url)
  await openCard(b)
  await expect(rowsIn(b)).toHaveCount(1)
  await say(page, 'more')
  await soon(titleOf(b)).toHaveText('1 subagent · 1 shell')
  await soon(rowsIn(b)).toHaveCount(2)
  await soon(rowNamed(b, 'long build')).toHaveCount(1)

  // Loaded again: closed, and the elapsed time still counts from when it started.
  await b.reload()
  await expect(toggleOf(b)).toHaveAttribute('aria-expanded', 'false')
  await openCard(b)
  await expect(rowNamed(b, 'long build').getByTestId('background-elapsed')).toHaveText(/^2h [56]m$/)
})

test('five rows fit, the sixth scrolls', async ({ page }) => {
  const items = ['a1', 'a2', 'a3', 'a4', 'a5', 'a6'].map(sub)
  writeScript({
    log: freshLog('background-dock-height'),
    live: {
      prompts: [
        { match: 'six', steps: [background(...items), done] },
        { steps: [background(...items.slice(0, 5)), done] },
      ],
    },
  })
  await started(page, 'five')
  await openCard(page)
  await expect(rowsIn(page)).toHaveCount(5)
  const list = page.getByTestId('background-list')
  const sizes = () =>
    list.evaluate((el) => ({
      scroll: el.scrollHeight,
      client: el.clientHeight,
      height: el.getBoundingClientRect().height,
      rows: [...el.querySelectorAll('[data-test=background-item]')].map(
        (r) => r.getBoundingClientRect().height,
      ),
    }))
  const five = await sizes()
  expect(five.scroll).toBeLessThanOrEqual(five.client)
  expect(Math.abs(five.height - 148)).toBeLessThanOrEqual(0.5)
  for (const h of five.rows) expect(Math.abs(h - 28)).toBeLessThanOrEqual(0.5)

  await say(page, 'six')
  await expect(rowsIn(page)).toHaveCount(6)
  const six = await sizes()
  expect(six.scroll).toBeGreaterThan(six.client)
  expect(Math.abs(six.height - 148)).toBeLessThanOrEqual(0.5)
})
