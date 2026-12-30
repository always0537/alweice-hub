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
  unfold,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e steps'

const S_OLD = '88888888-8888-4888-8888-888888888888'

const delay = (delayMs: number) => ({ delayMs })
type Step = [text: string, status: 'pending' | 'in_progress' | 'completed']
const items = (steps: Step[]) => steps.map(([text, status]) => ({ id: null, text, status }))
const todos = (steps: Step[]) => ({ op: 'replace', items: items(steps) })
const input = (steps: Step[]) =>
  JSON.stringify({ steps: steps.map(([title, status]) => ({ status, title })) }, null, 2)

const TITLE = 'Run update_steps'

function stepsCall(id: string, steps: Step[]) {
  return [
    {
      type: 'tool_call',
      data: {
        toolCallId: id,
        title: TITLE,
        kind: 'todos',
        target: TITLE,
        input: input(steps),
        diff: null,
        todos: todos(steps),
        truncated: false,
      },
    },
    {
      type: 'tool_result',
      data: {
        toolCallId: id,
        ok: true,
        output: null,
        diff: null,
        title: TITLE,
        kind: 'todos',
        target: TITLE,
        todos: null,
        truncated: false,
      },
    },
  ]
}

const FIRST: Step[] = [
  ['A', 'in_progress'],
  ['B', 'pending'],
]
const SECOND: Step[] = [
  ['A', 'completed'],
  ['B', 'in_progress'],
]
const THIRD: Step[] = [
  ['A', 'completed'],
  ['B', 'completed'],
]

const STEP_MS = 2000

test.afterEach(async () => {
  writeScript({})
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')

test('agent steps drive the tasks card', async ({ page }) => {
  const steps = [
    ...stepsCall('s1', FIRST),
    delay(STEP_MS),
    ...stepsCall('s2', SECOND),
    delay(STEP_MS),
    ...stepsCall('s3', THIRD),
    delay(60000),
  ]
  writeScript({ log: freshLog('plan-tasks'), live: { prompts: [{ steps }] } })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await page.getByTestId('chat-input').fill('Make the files')
  await page.getByTestId('chat-input').press('Enter')

  const dock = contentOf(page).getByTestId('task-dock')
  const title = dock.getByTestId('task-dock-title')
  await expect(title).toHaveText('Tasks 0/2')
  await expect(title).toHaveText('Tasks 1/2')
  await expect(dock).toHaveCount(0)

  const tools = contentOf(page).getByTestId('tool')
  await contentOf(page).getByTestId('group-summary').click()
  await expect(tools).toHaveCount(3)
  await expect(contentOf(page).getByTestId('todo-change')).toHaveText([
    'Created 2 tasks',
    'Tasks: 1 completed · 1 started',
    'Completed: B',
  ])
  const shown = contentOf(page).getByTestId('items')
  await expect(shown).not.toContainText('Check to-dos')
  await expect(shown).not.toContainText('steps')

  await endShown(page)
  await expect(dock).toHaveCount(0)
})

test('steps in history show what changed', async ({ page }) => {
  const tool = (toolCallId: string, steps: Step[]) => ({
    type: 'tool',
    title: TITLE,
    ok: true,
    toolCallId,
    kind: 'todos',
    target: TITLE,
    input: input(steps),
    output: null,
    diff: null,
    todos: todos(steps),
    truncated: false,
  })
  const history = {
    items: [{ type: 'user', text: 'Make the files' }, tool('h1', FIRST), tool('h2', SECOND)],
    title: 'Steps',
    updatedAt: Math.floor(Date.now() / 1000) + 3600,
  }
  writeScript({
    log: freshLog('plan-tasks-history'),
    existing: [{ agentSessionId: S_OLD, title: history.title, updatedAt: history.updatedAt }],
    history: { [S_OLD]: history },
  })
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addExisting(page, history.title)
  await expect(page.getByTestId('resume')).toBeVisible()

  await unfold(page)
  await expect(contentOf(page).getByTestId('todo-change')).toHaveText([
    'Created 2 tasks',
    'Tasks: 1 completed · 1 started',
  ])
  await expect(contentOf(page).getByTestId('task-dock')).toHaveCount(0)
})
