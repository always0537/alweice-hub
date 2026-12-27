import { expect, type Page } from '@playwright/test'
import {
  addAgent,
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

// The agent's to-do list in a live conversation, against the core's script driver (see
// helpers.ts): the Tasks card above the composer follows the list while the turn runs, each to-do
// call says what it changed, and the card is gone once the conversation ended. The test leaves
// without its agent and with the script empty.
const AGENT = 'e2e tasks'

const delay = (delayMs: number) => ({ delayMs })
const noChange = { output: null, diff: null, title: null, kind: null, target: null, truncated: false }
type Todo = { id: string | null; text: string | null; status: string | null }
const todos = (op: string, items: Todo[]) => ({ op, items })

/** A to-do call and its result; `after` is the to-do change only the result knows. */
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

const STEP_MS = 2000
const steps = [
  // A whole list written: one of three done.
  ...todoCall(
    't1',
    'TodoWrite',
    todos('replace', [
      { id: null, text: 'Read the code', status: 'completed' },
      { id: null, text: 'Write the fix', status: 'in_progress' },
      { id: null, text: 'Run the tests', status: 'pending' },
    ]),
  ),
  delay(STEP_MS),
  // Tasks one by one: created (the ids only the result knows), then one completed, then read.
  ...todoCall(
    't2',
    'TaskCreate',
    null,
    todos('add', [
      { id: '1', text: 'Plan the work', status: 'pending' },
      { id: '2', text: 'Ship it', status: 'pending' },
    ]),
  ),
  delay(STEP_MS),
  ...todoCall('t3', 'TaskUpdate', todos('update', [{ id: '1', text: null, status: 'completed' }])),
  delay(STEP_MS),
  ...todoCall('t4', 'TaskList', todos('read', [])),
  // The turn keeps running, so the card stays.
  delay(60000),
]

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')

test('tasks dock and todo changes', async ({ page }) => {
  writeScript({ log: freshLog('task-dock'), live: { prompts: [{ steps }] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill('Plan it')
  await page.getByTestId('chat-input').press('Enter')

  // The card, above the composer, closed; it follows the list as it changes.
  const dock = contentOf(page).getByTestId('task-dock')
  const title = dock.getByTestId('task-dock-title')
  const toggle = dock.getByTestId('task-dock-toggle')
  const tasks = dock.getByTestId('task-item')
  await expect(title).toHaveText('Tasks 1/3')
  await expect(tasks).toHaveCount(0)
  await expect(toggle).toHaveAttribute('aria-label', 'Show tasks')
  await toggle.click()
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  await expect(tasks).toHaveText(['Read the code', 'Write the fix', 'Run the tests'])
  await expect(tasks.nth(0)).toHaveClass(/line-through/)
  await expect(tasks.nth(1)).not.toHaveClass(/line-through/)

  // The tasks made one by one are the latest list; it changes in place, still open.
  await expect(title).toHaveText('Tasks 0/2')
  await expect(tasks).toHaveText(['Plan the work', 'Ship it'])
  await expect(title).toHaveText('Tasks 1/2')
  await expect(tasks.nth(0)).toHaveClass(/line-through/)
  await expect(tasks.nth(1)).not.toHaveClass(/line-through/)
  await expect(toggle).toHaveAttribute('aria-label', 'Hide tasks')
  await expect(contentOf(page).getByTestId('task-dock')).toHaveCount(1)
  // The card sits right above the composer.
  const below = await dock.evaluate((el) => el.nextElementSibling?.getAttribute('data-test'))
  expect(below).toBe('chat')

  // In the conversation, the calls are one group (folded while the turn runs); opened, each
  // says what it changed.
  const tools = contentOf(page).getByTestId('tool')
  await expect(tools).toHaveCount(0)
  await contentOf(page).getByTestId('group-summary').click()
  await expect(tools).toHaveCount(4)
  await expect(contentOf(page).getByTestId('todo-change')).toHaveText([
    'Created 3 tasks',
    'Created 2 tasks',
    'Completed: Plan the work',
    'Checked tasks',
  ])
  await expect(contentOf(page).getByTestId('items')).not.toContainText('Check to-dos')

  // Ended: no card.
  await endShown(page)
  await expect(contentOf(page).getByTestId('task-dock')).toHaveCount(0)
})
