import { expect, test, type Page } from '@playwright/test'
import {
  addAgent,
  endShown,
  freshLog,
  openNewConversation,
  removeAgentsVia,
  signIn,
  work,
  writeScript,
} from './helpers'

// The agent's thinking in a live conversation (PRD-12), against the core's script driver (see
// helpers.ts): a folded `Thinking` row while the turn runs, kept inside a group of tool calls,
// gone once the turn folds, skipped by find; and the final answer kept out of the fold when the
// to-dos are updated after it. Each test leaves without its agent and with the script empty.
const AGENT = 'e2e thinking'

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
const noChange = { output: null, diff: null, title: null, kind: null, target: null, truncated: false }
type Todo = { id: string | null; text: string | null; status: string | null }
const todos = (op: string, items: Todo[]) => ({ op, items })

/** A to-do call and its result, as `task-dock.spec.ts` has them. */
function todoCall(id: string, title: string, call: unknown, after: unknown = null) {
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
    { type: 'tool_result', data: { toolCallId: id, ok: true, ...noChange, todos: after } },
  ]
}

test.afterEach(async ({ page }) => {
  writeScript({})
  await removeAgentsVia(page.request, (name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const toggles = (page: Page) => contentOf(page).getByTestId('thinking-toggle')
const turnSummaries = (page: Page) => contentOf(page).getByTestId('turn-summary')
const groupSummaries = (page: Page) => contentOf(page).getByTestId('group-summary')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/** Starts a session in the work folder and sends `first` from the composer. */
async function newSession(page: Page, first: string) {
  const dialog = await openNewConversation(page)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill(first)
  await page.getByTestId('chat-input').press('Enter')
}

/** What the conversation shows, top to bottom (as `turns.spec.ts` has it, with the kinds). */
function shown(page: Page): Promise<string[]> {
  return contentOf(page).evaluate((root) => {
    const found = root.querySelectorAll(
      '[data-test=item], [data-test=turn-summary], [data-test=group-summary]',
    )
    return [...found].map((el) => {
      const test = el.getAttribute('data-test')
      if (test === 'turn-summary') return 'S'
      if (test === 'group-summary') {
        return `G${el.closest('[data-test=group]')!.getAttribute('data-group-key')}`
      }
      return `${el.getAttribute('data-index') ?? '?'}:${el.getAttribute('data-item')}`
    })
  })
}

test('thinking shows while the turn runs', async ({ page }) => {
  writeScript({
    log: freshLog('thinking-live'),
    live: {
      prompts: [
        {
          steps: [
            delay(1500),
            thinking('m1', 'Weighing '),
            delay(1500),
            thinking('m1', 'the options.'),
            call('c1', 'cargo build'),
            result('c1'),
            delay(60_000),
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Plan it')

  // No row before the first piece.
  await expect(page.getByTestId('working')).toBeVisible()
  await expect(toggles(page)).toHaveCount(0)

  // The first piece: one folded row, still coming.
  const row = toggles(page)
  await expect(row).toHaveCount(1)
  await expect(row).toHaveText('Thinking…')
  await expect(row).toHaveAttribute('aria-expanded', 'false')
  await row.click()
  const shownText = contentOf(page).getByTestId('thinking-text')
  await expect(shownText).toHaveText('Weighing')
  await expect(shownText).toHaveText('Weighing the options.')

  // A tool call came after it: done thinking.
  await expect(contentOf(page).getByTestId('tool')).toHaveCount(1)
  await expect(row).toHaveText('Thinking')

  // Read again: still there.
  await page.reload()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(toggles(page)).toHaveCount(1)
  await expect(toggles(page)).toHaveText('Thinking')

  // The conversation ends: the turn folds and its thinking goes.
  await endShown(page)
  await expect(toggles(page)).toHaveCount(0)
})

test('thinking inside a group and gone once folded', async ({ page }) => {
  writeScript({
    log: freshLog('thinking-group'),
    live: {
      prompts: [
        {
          steps: [
            call('c1', 'cargo build'),
            result('c1'),
            thinking('m1', 'Now the tests.'),
            call('c2', 'cargo test'),
            delay(2000),
            result('c2'),
            text('m2', 'Done.'),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Build it')

  // Running: one group, the thinking not counted and not splitting it.
  const group = groupSummaries(page)
  await expect(contentOf(page).getByTestId('group-current')).toHaveText('Run cargo test')
  await expect(group).toHaveCount(1)
  await expect(group).toContainText('2 commands')
  await group.click()
  expect(await shown(page)).toEqual(['0:user', 'G1', '1:tool', '2:thinking', '3:tool'])

  // Ended at the bottom: folded, the same summary; opened, its one group is drawn as plain rows,
  // with no thinking.
  const summary = turnSummaries(page)
  await expect(summary).toHaveAttribute('aria-expanded', 'false')
  await expect(summary.getByTestId('turn-text')).toHaveText('2 commands')
  await summary.click()
  await expect(group).toHaveCount(0)
  expect(await shown(page)).toEqual(['0:user', 'S', '1:tool', '3:tool', '4:assistant'])
  await expect(toggles(page)).toHaveCount(0)
})

test('thinking waits for the reader to come back down', async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 500 })
  const long = Array.from({ length: 40 }, (_, i) => `Paragraph ${i + 1}.`).join('\n\n')
  writeScript({
    log: freshLog('thinking-scroll'),
    live: {
      prompts: [
        {
          steps: [
            text('m1', long),
            thinking('m2', 'Which check next?'),
            call('c1', 'cargo clippy'),
            delay(3000),
            result('c1'),
            text('m3', 'All green.'),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Check everything')
  await expect(contentOf(page).getByTestId('tool')).toHaveCount(1)
  await expect(toggles(page)).toHaveCount(1)

  // Scrolled up as it ends: the thinking stays.
  await page.getByTestId('scroller').evaluate((el) => el.scrollTo({ top: 0 }))
  const jump = page.getByTestId('jump-latest')
  await expect(jump).toBeVisible()
  await expect(page.getByTestId('stop')).toHaveCount(0, { timeout: 15_000 })
  await expect(turnSummaries(page)).toHaveAttribute('aria-expanded', 'true')
  await expect(toggles(page)).toHaveCount(1)
  await expect(toggles(page)).toHaveText('Thinking')

  // Back at the bottom: folded, the thinking gone.
  await jump.click()
  await expect(turnSummaries(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(toggles(page)).toHaveCount(0)
})

test('find skips thinking', async ({ page }) => {
  writeScript({
    log: freshLog('thinking-find'),
    live: {
      prompts: [
        {
          steps: [
            thinking('m1', 'A zebra crossing.'),
            text('m2', 'Looking around.'),
            delay(60_000),
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Look around')
  await expect(toggles(page)).toHaveCount(1)
  const answer = contentOf(page).getByText('Looking around.', { exact: true })
  await expect(answer).toBeVisible()

  await answer.click()
  await page.keyboard.press('Control+F')
  const input = page.getByTestId('find-input')
  await expect(input).toBeFocused()
  const count = page.getByTestId('find-count')

  // Search works here, just not on the thinking.
  await input.fill('around')
  await expect(count).toHaveText(/^[12]\/2$/)
  await input.fill('zebra')
  await expect(count).toHaveText('No results')
  await expect(toggles(page)).toHaveAttribute('aria-expanded', 'false')
  await input.fill('thinking')
  await expect(count).toHaveText('No results')
  await expect(toggles(page)).toHaveAttribute('aria-expanded', 'false')

  await page.keyboard.press('Escape')
  await endShown(page)
})

test('the answer stays out when to-dos update last', async ({ page }) => {
  writeScript({
    log: freshLog('thinking-todos'),
    live: {
      prompts: [
        {
          steps: [
            text('m1', 'Here is the answer.'),
            ...todoCall(
              't1',
              'TodoWrite',
              todos('replace', [
                { id: null, text: 'Write the answer', status: 'completed' },
                { id: null, text: 'Check it', status: 'completed' },
              ]),
            ),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Answer me')
  await expect(page.getByTestId('stop')).toHaveCount(0)

  const summary = turnSummaries(page)
  await expect(summary).toHaveAttribute('aria-expanded', 'false')
  await expect(summary.getByTestId('turn-text')).toHaveText('1 task update')
  await expect(contentOf(page).getByText('Here is the answer.', { exact: true })).toBeVisible()
  expect(await shown(page)).toEqual(['0:user', 'S', '1:assistant'])
})
