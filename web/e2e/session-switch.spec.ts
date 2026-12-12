import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  endShown,
  freshLog,
  removeAgents,
  rowsOf,
  signIn,
  startConversation,
  test,
  work,
  writeScript,
} from './helpers'

// Switching conversations shows them from the browser's cache: "Reading the conversation…" does
// not show, and a conversation comes back where the reader left it, with the turns they opened
// still open (PRD-14). Against the core's script driver (see helpers.ts). Each test leaves
// without its agent and with the script empty.
const AGENT = 'e2e switch'

const S_A = 'cccccccc-cccc-4ccc-8ccc-cccccccccccc'
const S_B = 'dddddddd-dddd-4ddd-8ddd-dddddddddddd'
const S_C = 'eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee'
const later = Math.floor(Date.now() / 1000) + 3600

// Steps of the script.
const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const thinking = (messageId: string, delta: string) => ({
  type: 'thinking',
  data: { messageId, delta },
})
const call = (toolCallId: string, target: string, kind = 'execute') => ({
  type: 'tool_call',
  data: { toolCallId, title: target, kind, target, input: null, diff: null, truncated: false },
})
const result = (toolCallId: string, ok = true, output = 'fine') => ({
  type: 'tool_result',
  data: { toolCallId, ok, output, diff: null, title: null, kind: null, target: null, truncated: false },
})

// Items of a history.
const user = (t: string) => ({ type: 'user', text: t })
const assistant = (t: string, messageId: string) => ({ type: 'assistant', text: t, messageId })
const tool = (toolCallId: string, target: string, kind = 'execute', ok = true, output = 'fine') => ({
  type: 'tool',
  title: target,
  ok,
  toolCallId,
  kind,
  target,
  input: null,
  output,
  diff: null,
  truncated: false,
})

/** A conversation of `turns` ended turns, each a question, two commands and an answer. */
const longHistory = (name: string, turns: number) =>
  Array.from({ length: turns }, (_, n) => [
    user(`${name} question ${n}`),
    tool(`${name}${n}a`, `step ${n} a`),
    tool(`${name}${n}b`, `step ${n} b`),
    assistant(`${name} answer ${n}`, `${name}m${n}`),
  ]).flat()

/** Three earlier conversations: a long one and two short ones; every prompt is answered. */
const script = (log: string, more: Record<string, unknown> = {}) => ({
  log,
  existing: [
    { agentSessionId: S_A, title: 'Alpha', updatedAt: later },
    { agentSessionId: S_B, title: 'Beta', updatedAt: later - 60 },
    { agentSessionId: S_C, title: 'Gamma', updatedAt: later - 120 },
  ],
  history: {
    [S_A]: { items: longHistory('alpha', 30), title: 'Alpha', updatedAt: later },
    [S_B]: { items: longHistory('beta', 3), title: 'Beta', updatedAt: later - 60 },
    [S_C]: { items: longHistory('gamma', 3), title: 'Gamma', updatedAt: later - 120 },
  },
  live: { prompts: [{ steps: [text('m1', 'A new answer.'), done] }] },
  ...more,
})

const contentOf = (page: Page) => page.getByTestId('content')
const scrollerOf = (page: Page) => page.getByTestId('scroller')
const rowOf = (page: Page, title: string) => rowsOf(page).filter({ hasText: title })

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/** Presses Resume and waits until the conversation can be written to. */
async function resume(page: Page) {
  await page.getByTestId('resume').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
}

/** Starts recording whether "Reading the conversation…" is put on the page; the result says. */
async function watchReading(page: Page): Promise<() => Promise<boolean>> {
  await page.evaluate(() => {
    const w = window as unknown as { readingSeen: boolean }
    w.readingSeen = false
    new MutationObserver((records) => {
      for (const r of records) {
        for (const n of r.addedNodes) {
          if (
            n instanceof Element &&
            (n.matches('[data-test=items-loading]') || n.querySelector('[data-test=items-loading]'))
          ) {
            w.readingSeen = true
          }
        }
      }
    }).observe(document.body, { childList: true, subtree: true })
  })
  return () => page.evaluate(() => (window as unknown as { readingSeen: boolean }).readingSeen)
}

/** The Hub id of the conversation shown. */
const shownId = (page: Page) => new URL(page.url()).pathname.split('/').at(-1)!

/** Waits for the conversation `id` to be read from the core. */
const readOf = (page: Page, id: string) =>
  page.waitForResponse((r) => new URL(r.url()).pathname === `/api/sessions/${id}/items`)

/** The first turn whose bottom is below the top of the scroller, and how far its top is from it. */
const topTurn = (page: Page) =>
  scrollerOf(page).evaluate((el) => {
    const top = el.getBoundingClientRect().top
    const turn = [...el.querySelectorAll<HTMLElement>('[data-turn-key]')].find(
      (t) => t.getBoundingClientRect().bottom > top,
    )!
    return { key: turn.dataset.turnKey!, offset: turn.getBoundingClientRect().top - top }
  })

/** Scrolls the conversation shown to the middle. */
async function toMiddle(page: Page) {
  await scrollerOf(page).evaluate((el) => {
    el.scrollTop = el.scrollHeight / 2
    el.dispatchEvent(new Event('scroll'))
  })
  await expect(page.getByTestId('jump-latest')).toBeVisible()
}

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

test('switching between live conversations never shows reading', async ({ page, context }) => {
  const log = freshLog('switch-live')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Alpha')
  await resume(page)
  const a = shownId(page)
  await addExisting(page, 'Beta')
  await resume(page)
  const b = shownId(page)

  // Reloaded: both are loaded ahead.
  const reads = Promise.all([readOf(page, a), readOf(page, b)])
  await page.reload()
  await reads
  await expect(page.getByTestId('chat-input')).toBeVisible()

  const seen = await watchReading(page)
  await rowOf(page, 'Alpha').click()
  await expect(contentOf(page).getByText('alpha answer 29', { exact: true })).toBeVisible()
  await rowOf(page, 'Beta').click()
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()
  await rowOf(page, 'Alpha').click()
  await expect(contentOf(page).getByText('alpha answer 29', { exact: true })).toBeVisible()
  await rowOf(page, 'Beta').click()
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()
  expect(await seen()).toBe(false)

  // Started in another window: loaded ahead here too.
  const other = await context.newPage()
  await other.goto('/')
  const fresh = page.waitForResponse(
    (r) =>
      /^\/api\/sessions\/[^/]+\/items$/.test(new URL(r.url()).pathname) &&
      ![a, b].some((id) => r.url().includes(id)),
  )
  await startConversation(other, work, 'Hello there')
  await fresh
  const seen2 = await watchReading(page)
  await rowsOf(page).first().click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  expect(await seen2()).toBe(false)
  await other.close()
})

test('an ended conversation seen before comes back at once', async ({ page }) => {
  const log = freshLog('switch-ended')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Beta')
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()
  await addExisting(page, 'Gamma')
  await expect(contentOf(page).getByText('gamma answer 2', { exact: true })).toBeVisible()
  const seen = await watchReading(page)
  await rowOf(page, 'Beta').click()
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()
  expect(await seen()).toBe(false)
})

test('the place and the open groups stay across a switch', async ({ page }) => {
  const log = freshLog('switch-place')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Alpha')
  await addExisting(page, 'Beta')
  await rowOf(page, 'Alpha').click()
  await expect(contentOf(page).getByText('alpha answer 29', { exact: true })).toBeVisible()

  await toMiddle(page)
  const before = await topTurn(page)
  const summary = contentOf(page).locator(`[data-turn-key="${before.key}"] [data-test=group-summary]`)
  await summary.click()
  await expect(summary).toHaveAttribute('aria-expanded', 'true')
  const place = await topTurn(page)

  await rowOf(page, 'Beta').click()
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()
  await rowOf(page, 'Alpha').click()
  await expect(summary).toHaveAttribute('aria-expanded', 'true')
  const back = await topTurn(page)
  expect(back.key).toBe(place.key)
  expect(Math.abs(back.offset - place.offset)).toBeLessThanOrEqual(2)
  await expect(page.getByTestId('jump-latest')).toBeVisible()

  // Reloaded: at the bottom, the group shut again (shown for the first time).
  await page.reload()
  await expect(contentOf(page).getByText('alpha answer 29', { exact: true })).toBeVisible()
  await expect(page.getByTestId('jump-latest')).toHaveCount(0)
  await expect(summary).toHaveAttribute('aria-expanded', 'false')
})

test('a turn that ended while away keeps its thinking until the reader is back down', async ({ page }) => {
  const log = freshLog('switch-fold-later')
  writeScript(
    script(log, {
      live: {
        prompts: [
          {
            steps: [
              thinking('w0', 'Taking it slow.'),
              call('w1', 'slow one'),
              result('w1'),
              call('w2', 'slow two'),
              result('w2'),
              delay(4000),
              text('w3', 'Slow answer.'),
              done,
            ],
          },
        ],
      },
    }),
  )
  await signedInWithAgent(page)
  await addExisting(page, 'Alpha')
  await resume(page)
  await addExisting(page, 'Beta')
  await rowOf(page, 'Alpha').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill('Go slow')
  await page.getByTestId('chat-input').press('Enter')
  await expect(page.getByTestId('working')).toBeVisible()

  // Left in the middle while the turn runs; it ends while away.
  await toMiddle(page)
  await rowOf(page, 'Beta').click()
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()
  await expect(rowOf(page, 'Alpha')).not.toHaveAttribute('data-status', 'working', { timeout: 15_000 })

  await rowOf(page, 'Alpha').click()
  const thinkingRow = contentOf(page).locator('[data-test=turn]').last().getByTestId('thinking-toggle')
  await expect(thinkingRow).toHaveCount(1)
  await page.getByTestId('jump-latest').click()
  await expect(thinkingRow).toHaveCount(0)
})

test('ending, resuming and removing elsewhere show on coming back', async ({ page, context }) => {
  const log = freshLog('switch-elsewhere')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Alpha')
  await resume(page)
  const a = shownId(page)
  await addExisting(page, 'Beta')
  await addExisting(page, 'Gamma')
  const c = shownId(page)
  await rowOf(page, 'Beta').click()
  await expect(contentOf(page).getByText('beta answer 2', { exact: true })).toBeVisible()

  // Ended in another window.
  const other = await context.newPage()
  await other.goto(`/sessions/${a}`)
  await endShown(other)
  await rowOf(page, 'Alpha').click()
  await expect(page.getByTestId('ended')).toBeVisible()
  await expect(page.getByTestId('chat-input')).toHaveCount(0)

  // Resumed in the other window.
  await rowOf(page, 'Beta').click()
  await resume(other)
  await rowOf(page, 'Alpha').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(page.getByTestId('ended')).toHaveCount(0)
  await expect(contentOf(page).getByTestId('resumed-notice')).toHaveCount(0)

  // Removed elsewhere.
  await rowOf(page, 'Beta').click()
  await page.request.delete(`/api/sessions/${c}`, { headers: { 'Content-Type': 'application/json' } })
  await expect(rowOf(page, 'Gamma')).toHaveCount(0)

  // As after a reload.
  await page.reload()
  await rowOf(page, 'Alpha').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(rowOf(page, 'Gamma')).toHaveCount(0)
  await other.close()
})

test('resuming keeps the conversation and the place', async ({ page }) => {
  const log = freshLog('switch-resume')
  writeScript(script(log))
  await signedInWithAgent(page)
  await addExisting(page, 'Alpha')
  await expect(contentOf(page).getByText('alpha answer 29', { exact: true })).toBeVisible()
  await toMiddle(page)
  const place = await topTurn(page)
  const seen = await watchReading(page)
  await resume(page)
  expect(await seen()).toBe(false)
  const after = await topTurn(page)
  expect(after.key).toBe(place.key)
  expect(Math.abs(after.offset - place.offset)).toBeLessThanOrEqual(2)
})
