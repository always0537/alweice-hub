import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  callsIn,
  endShown,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  signIn,
  test,
  unfold,
  work,
  writeScript,
} from './helpers'

// How the entries of a conversation look, against the core's script driver (see helpers.ts):
// tool cards that open to a diff or an output, and answers as Markdown. Each test leaves without
// its agent and with the script empty.
const AGENT = 'e2e items'

const S_NEW = '55555555-5555-4555-8555-555555555555'

const done = { type: 'turn_ended', data: { reason: 'done' } }
const delay = (delayMs: number) => ({ delayMs })
const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const noChange = { output: null, diff: null, title: null, kind: null, target: null, truncated: false }

const editDiff = { path: 'a.rs', oldText: 'old\n', newText: 'new\n' }
const runInput = '{\n  "command": "ls"\n}'
const toolSteps = [
  {
    type: 'tool_call',
    data: {
      toolCallId: 't1',
      title: 'Edit a.rs',
      kind: 'edit',
      target: 'a.rs',
      input: null,
      diff: editDiff,
      truncated: false,
    },
  },
  delay(1500),
  { type: 'tool_result', data: { toolCallId: 't1', ok: true, ...noChange } },
  {
    type: 'tool_call',
    data: {
      toolCallId: 't2',
      title: 'Run ls',
      kind: 'execute',
      target: 'ls',
      input: runInput,
      diff: null,
      truncated: false,
    },
  },
  { type: 'tool_result', data: { toolCallId: 't2', ok: true, ...noChange, output: 'a.rs\nb.rs' } },
  done,
]
// The same two calls as the agent's history keeps them.
const toolHistory = {
  items: [
    { type: 'user', text: 'Use tools' },
    {
      type: 'tool',
      title: 'Edit a.rs',
      ok: true,
      toolCallId: 't1',
      kind: 'edit',
      target: 'a.rs',
      input: null,
      output: null,
      diff: editDiff,
      truncated: false,
    },
    {
      type: 'tool',
      title: 'Run ls',
      ok: true,
      toolCallId: 't2',
      kind: 'execute',
      target: 'ls',
      input: runInput,
      output: 'a.rs\nb.rs',
      diff: null,
      truncated: false,
    },
  ],
  title: 'Use tools',
  updatedAt: Math.floor(Date.now() / 1000),
}

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const itemsOf = (page: Page) => contentOf(page).getByTestId('item')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/**
 * Starts a session in the work folder, waits until it is open, then sends `first` from the
 * composer (New conversation asks for no first message).
 */
async function newSession(page: Page, first: string) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await say(page, first)
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

/** Both cards are closed, and open to the edit's diff and the command's output. */
async function cardsOpen(page: Page) {
  // Once the turn ended, the two calls are a group: opened.
  await unfold(page)
  const tools = contentOf(page).getByTestId('tool')
  await expect(tools).toHaveCount(2)
  const [edit, run] = [tools.nth(0), tools.nth(1)]
  await expect(edit).toHaveAttribute('data-state', 'done')
  await expect(run).toHaveAttribute('data-state', 'done')
  await expect(contentOf(page).getByTestId('tool-body')).toHaveCount(0)
  await expect(edit.getByTestId('tool-title')).toHaveText('Edit a.rs')
  await expect(edit.getByTestId('tool-diffstat')).toHaveText(/\+1\s*−1/)
  await edit.getByRole('button', { expanded: false }).click()
  const rows = edit.getByTestId('tool-body').locator('[data-row]')
  await expect(rows).toHaveText(['−old', '+new'])
  await expect(rows.nth(0)).toHaveAttribute('data-row', 'del')
  await expect(rows.nth(1)).toHaveAttribute('data-row', 'add')
  await expect(run.getByTestId('tool-title')).toHaveText('Run ls')
  await run.getByRole('button', { expanded: false }).click()
  await expect(run.getByTestId('tool-body').locator('pre')).toHaveText('a.rs\nb.rs')
}

test('tool cards open to diffs and output', async ({ page }) => {
  const log = freshLog('items-tools')
  writeScript({
    log,
    history: { [S_NEW]: toolHistory },
    live: { start: { agentSessionId: S_NEW }, prompts: [{ steps: toolSteps }] },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Use tools')

  // 6. One line: running first, then done, with the lines added and removed; closed.
  const edit = contentOf(page).getByTestId('tool').first()
  await expect(edit.getByTestId('tool-title')).toHaveText('Edit a.rs')
  await expect(edit).toHaveAttribute('data-state', 'running')
  await expect(edit.locator('.mark-working')).toHaveAttribute('aria-label', 'Running')
  await expect(page.getByTestId('stop')).toHaveCount(0)
  await unfold(page)
  await expect(edit).toHaveAttribute('data-state', 'done')
  await expect(edit.locator('.mark-working')).toHaveCount(0)
  await cardsOpen(page)

  // After a reload (the live snapshot), and from the history once it has ended.
  await page.reload()
  await cardsOpen(page)
  await endShown(page)
  await expect(page.getByTestId('resume')).toBeVisible()
  await page.reload()
  await expect(page.getByTestId('resume')).toBeVisible()
  await expect(itemsOf(page).first()).toHaveText('Use tools')
  await cardsOpen(page)
  expect(callsIn(log).some((c) => c.call === 'close')).toBe(true)
})

test('answers render as markdown', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const answer = [
    'Some **bold** words.',
    '',
    '- one',
    '- two',
    '',
    '| a | b |',
    '|---|---|',
    '| 1 | 2 |',
    '',
    '```js',
    'const x = 1',
    '```',
  ].join('\n')
  writeScript({
    log: freshLog('items-markdown'),
    live: { prompts: [{ steps: [text('m1', answer.slice(0, 40)), text('m1', answer.slice(40)), done] }] },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Say **x** please')

  // 16. The user's words as typed; the answer formatted, without its marks.
  const user = contentOf(page).locator('[data-item=user]').first()
  await expect(user).toHaveText('Say **x** please')
  await expect(user.locator('strong')).toHaveCount(0)
  const reply = contentOf(page).locator('[data-item=assistant]')
  await expect(reply.locator('strong')).toHaveText('bold')
  await expect(reply.locator('ul li')).toHaveText(['one', 'two'])
  await expect(reply.locator('table td')).toHaveText(['1', '2'])
  await expect(reply.locator('.code-block pre')).toHaveText('const x = 1')
  for (const raw of ['**', '|---|', '```']) await expect(reply).not.toContainText(raw)

  // Copy code copies the block as it was written.
  await reply.getByRole('button', { name: 'Copy code' }).click()
  await expect(reply.locator('.code-block button')).toContainText('Copied')
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('const x = 1')
})
