import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  endShown,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e turns'

const S_OLD = '77777777-7777-4777-8777-777777777777'
const S_LIVE = '88888888-8888-4888-8888-888888888888'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const call = (toolCallId: string, target: string, kind = 'execute') => ({
  type: 'tool_call',
  data: { toolCallId, title: target, kind, target, input: null, diff: null, truncated: false },
})
const result = (toolCallId: string, ok = true, output = 'fine') => ({
  type: 'tool_result',
  data: { toolCallId, ok, output, diff: null, title: null, kind: null, target: null, truncated: false },
})

const user = (t: string, sent?: boolean) => ({ type: 'user', text: t, ...(sent === false ? { sent } : {}) })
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
const request = (title: string, label: string | null) => ({ type: 'request', kind: 'permission', title, label })

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const groupSummaries = (page: Page) => contentOf(page).getByTestId('group-summary')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function newSession(page: Page, first: string) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill(first)
  await page.getByTestId('chat-input').press('Enter')
}

function shown(page: Page, kinds = false): Promise<string[]> {
  return contentOf(page).evaluate((root, kinds) => {
    const found = root.querySelectorAll('[data-test=item], [data-test=group-summary]')
    return [...found].map((el) => {
      if (el.getAttribute('data-test') === 'group-summary') {
        return `G${el.closest('[data-test=group]')!.getAttribute('data-group-key')}`
      }
      const index = el.getAttribute('data-index') ?? '?'
      return kinds ? `${index}:${el.getAttribute('data-item')}` : index
    })
  }, kinds)
}

const oldItems = [
  user('Fix the build'),
  assistant('Looking.', 'h1'),
  tool('c1', 'cargo build'),
  tool('c2', 'src/main.rs', 'read'),
  request('Edit src/main.rs', 'Allow'),
  user('Also the tests', false),
  tool('c3', 'cargo test'),
  assistant('Fixed.', 'h2'),
]

test('ended turns stay open', async ({ page }) => {
  const later = Math.floor(Date.now() / 1000) + 3600
  writeScript({
    log: freshLog('turns-ended'),
    existing: [{ agentSessionId: S_OLD, title: 'Earlier build', updatedAt: later }],
    history: { [S_OLD]: { items: oldItems, title: 'Earlier build', updatedAt: later } },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Earlier build')
  await expect(page.getByTestId('resume')).toBeVisible()

  const group = groupSummaries(page)
  await expect(group).toHaveAttribute('aria-expanded', 'false')
  expect(await shown(page)).toEqual(['0', '1', 'G2', '4', '5', '6', '7'])
  await expect(contentOf(page).locator('[data-test=turn-summary]')).toHaveCount(0)
  await expect(contentOf(page).getByTestId('not-sent')).toHaveText('Not sent')
  await expect(group).toHaveText('1 command · 1 read')
  await group.click()
  await expect(group).toHaveAttribute('aria-expanded', 'true')
  expect(await shown(page)).toEqual(['0', '1', 'G2', '2', '3', '4', '5', '6', '7'])
  await group.click()
  await expect(group).toHaveAttribute('aria-expanded', 'false')
  expect(await shown(page)).toEqual(['0', '1', 'G2', '4', '5', '6', '7'])

  await group.click()
  await page.reload()
  await expect(page.getByTestId('resume')).toBeVisible()
  await expect(groupSummaries(page)).toHaveAttribute('aria-expanded', 'false')
  expect(await shown(page)).toEqual(['0', '1', 'G2', '4', '5', '6', '7'])
})

test('live and reopened show the same', async ({ page }) => {
  const items = [
    user('Build it'),
    assistant('On it.', 'm1'),
    tool('c1', 'cargo build'),
    tool('c2', 'cargo test'),
    assistant('Now the docs.', 'm2'),
    tool('c3', 'README.md', 'edit'),
    assistant('Done.', 'm3'),
  ]
  writeScript({
    log: freshLog('turns-same'),
    history: { [S_LIVE]: { items, title: 'Build it', updatedAt: Math.floor(Date.now() / 1000) } },
    live: {
      start: { agentSessionId: S_LIVE },
      prompts: [
        {
          steps: [
            text('m1', 'On it.'),
            call('c1', 'cargo build'),
            result('c1'),
            call('c2', 'cargo test'),
            result('c2'),
            text('m2', 'Now the docs.'),
            call('c3', 'README.md', 'edit'),
            result('c3'),
            text('m3', 'Done.'),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Build it')
  await expect(page.getByTestId('stop')).toHaveCount(0)
  await expect(contentOf(page).getByTestId('changed-files')).toBeVisible()
  const live = await shown(page, true)
  expect(live).toEqual(['0:user', '1:assistant', 'G2', '4:assistant', '5:tool', '6:assistant'])
  await expect(contentOf(page).locator('[data-test=turn-summary]')).toHaveCount(0)

  await endShown(page)
  await page.reload()
  await expect(page.getByTestId('resume')).toBeVisible()
  await expect(contentOf(page).getByTestId('changed-files')).toBeVisible()
  expect(await shown(page, true)).toEqual(live)
})

test('the running turn and scrolling up', async ({ page }) => {
  await page.setViewportSize({ width: 1000, height: 500 })
  const long = Array.from({ length: 40 }, (_, i) => `Paragraph ${i + 1}.`).join('\n\n')
  writeScript({
    log: freshLog('turns-running'),
    live: {
      prompts: [
        {
          steps: [
            text('m1', long),
            call('c1', 'cargo build'),
            result('c1'),
            call('c2', 'cargo test'),
            delay(2000),
            result('c2'),
            call('c3', 'cargo clippy'),
            delay(3000),
            result('c3'),
            text('m2', 'All green.'),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Check everything')

  const group = groupSummaries(page)
  const current = contentOf(page).getByTestId('group-current')
  await expect(current).toHaveText('Run cargo test')
  await expect(current.locator('.mark-working')).toHaveAttribute('aria-label', 'Running')
  await expect(group).toContainText('2 commands')
  await expect(current).toHaveText('Run cargo clippy')
  await expect(group).toContainText('3 commands')

  const scroller = page.getByTestId('scroller')
  await scroller.evaluate((el) => el.scrollTo({ top: 0 }))
  const jump = page.getByTestId('jump-latest')
  await expect(jump).toBeVisible()
  await expect(page.getByTestId('stop')).toHaveCount(0, { timeout: 15_000 })
  await expect(current).toHaveCount(0)
  await expect(contentOf(page).getByText('Paragraph 1.', { exact: true })).toBeVisible()
  await expect(group).toBeAttached()

  await jump.click()
  await expect(jump).toBeHidden()
  expect(await shown(page)).toEqual(['0', '1', 'G2', '5'])
})

test('failures and interrupted turns', async ({ page }) => {
  const later = Math.floor(Date.now() / 1000) + 3600
  writeScript({
    log: freshLog('turns-failed'),
    existing: [{ agentSessionId: S_OLD, title: 'Failing build', updatedAt: later }],
    history: {
      [S_OLD]: {
        items: [
          user('Build'),
          tool('c1', 'cargo build', 'execute', false, 'error: boom'),
          tool('c2', 'cargo test', 'execute', false, 'error: bang'),
          tool('c3', 'cargo fmt'),
          assistant('It fails.', 'h1'),
        ],
        title: 'Failing build',
        updatedAt: later,
      },
    },
    live: {
      prompts: [{ steps: [call('d1', 'ls'), result('d1'), call('d2', 'pwd'), result('d2'), delay(60_000), done] }],
      interrupt: { delayMs: 500 },
    },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Failing build')

  const group = groupSummaries(page)
  await expect(group).toHaveAttribute('aria-expanded', 'false')
  await expect(group.getByTestId('group-failed')).toHaveText('· 2 failed')
  await expect(group.getByTestId('group-failed')).toHaveClass(/text-error/)
  expect(await shown(page)).toEqual(['0', 'G1', '4'])
  await group.click()
  await expect(group).toHaveAttribute('aria-expanded', 'true')
  expect(await shown(page)).toEqual(['0', 'G1', '1', '2', '3', '4'])
  const failed = contentOf(page).locator('[data-test=tool][data-state=failed]')
  await expect(failed).toHaveCount(2)
  await expect(failed.getByTestId('tool-body')).toHaveCount(2)
  await expect(failed.first().getByTestId('tool-body')).toContainText('error: boom')

  await newSession(page, 'List things')
  await expect(groupSummaries(page)).toContainText('2 commands')
  await page.getByTestId('stop').click()
  await expect(contentOf(page).getByTestId('notice')).toHaveText('Interrupted.')
  expect(await shown(page, true)).toEqual(['0:user', 'G1', '3:notice'])
  await expect(contentOf(page).locator('[data-test=turn-summary]')).toHaveCount(0)
})

test('ending mid-turn keeps the turn as it was', async ({ page }) => {
  writeScript({
    log: freshLog('turns-end'),
    live: {
      prompts: [{ steps: [call('e1', 'ls'), result('e1'), call('e2', 'pwd'), result('e2'), delay(60_000), done] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Look around')
  await expect(groupSummaries(page)).toContainText('2 commands')

  await endShown(page)
  await expect(page.getByTestId('ended')).toBeVisible()
  expect(await shown(page)).toEqual(['0', 'G1'])
  await expect(groupSummaries(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(contentOf(page).locator('[data-test=turn-summary]')).toHaveCount(0)
  await expect(contentOf(page).getByTestId('tool')).toHaveCount(0)
})
