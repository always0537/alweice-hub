import { expect, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  callsIn,
  endShown,
  freshLog,
  lastFolderFilledIn,
  openNewConversation,
  removeAgents,
  rowsOf,
  signIn,
  test,
  unfold,
  work,
  writeScript,
} from './helpers'

const AGENT = 'e2e chat'

const S_OLD = '33333333-3333-4333-8333-333333333333'

const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const delay = (delayMs: number) => ({ delayMs })
const done = { type: 'turn_ended', data: { reason: 'done' } }
const toolCall = (toolCallId: string, title: string) => ({
  type: 'tool_call',
  data: { toolCallId, title },
})
const toolResult = (toolCallId: string, ok: boolean) => ({
  type: 'tool_result',
  data: { toolCallId, ok },
})
const permission = {
  type: 'request',
  data: {
    requestId: 'r1',
    kind: 'permission',
    title: 'Edit a.txt',
    body: null,
    options: [
      { id: 'allow', label: 'Allow once' },
      { id: 'deny', label: 'Deny' },
    ],
  },
}
const question = {
  type: 'request',
  data: {
    requestId: 'q1',
    kind: 'question',
    title: 'Two questions',
    body: null,
    options: [],
    questions: [
      {
        id: '0',
        text: 'Which colour?',
        multi: false,
        options: [
          { id: '0', label: 'Red' },
          { id: '1', label: 'Blue' },
        ],
      },
      {
        id: '1',
        text: 'Which pets?',
        multi: true,
        options: [
          { id: '0', label: 'Cats' },
          { id: '1', label: 'Dogs' },
        ],
      },
    ],
  },
}
const longTurn = { steps: [text('m1', 'Working…'), delay(60_000), done] }

test.afterEach(async ({ page }) => {
  writeScript({})
  await page.unrouteAll()
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')
const itemsOf = (page: Page) => contentOf(page).getByTestId('item')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

async function newSession(page: Page, first: string, folder = work) {
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(folder)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await say(page, first)
  await expect(page.getByTestId('narrow-title')).not.toHaveText('New conversation')
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

const oldHistory = (updatedAt: number) => ({
  items: [
    { type: 'user', text: 'From before.' },
    { type: 'assistant', text: 'An old answer.', messageId: 'h1' },
  ],
  title: 'Earlier work',
  updatedAt,
})

test('a new session answers piece by piece', async ({ page }) => {
  const log = freshLog('stream')
  writeScript({
    log,
    live: {
      prompts: [
        {
          steps: [
            text('m1', 'First part.'),
            delay(1500),
            toolCall('t1', 'Read a.txt'),
            delay(1500),
            toolResult('t1', true),
            text('m2', 'Second part.'),
            { type: 'title', data: { title: 'Better title' } },
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  const dialog = await openNewConversation(page)
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill(work)
  expect(callsIn(log).filter((c) => c.call === 'start')).toHaveLength(0)
  await dialog.getByTestId('start-conversation').click()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  await expect(page.getByTestId('narrow-title')).toHaveText('New conversation')
  await say(page, 'Hello there')

  const assistant = contentOf(page).locator('[data-item=assistant]')
  await expect(assistant).toHaveText(['First part.'])
  await expect(itemsOf(page).first()).toHaveText('Hello there')
  const tool = contentOf(page).getByTestId('tool')
  await expect(tool.getByTestId('tool-title')).toHaveText('Read a.txt')
  await expect(tool).toHaveAttribute('data-state', 'running')
  await unfold(page)
  await expect(tool).toHaveAttribute('data-state', 'done')
  await expect(assistant).toHaveText(['First part.', 'Second part.'])
  expect(callsIn(log).filter((c) => c.call === 'start')).toEqual([
    expect.objectContaining({ call: 'start', cwd: work, resume: null }),
  ])

  await expect(page.getByTestId('narrow-title')).toHaveText('Better title')
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Better title'])
})

test('requests wait for an answer', async ({ page }) => {
  writeScript({
    log: freshLog('requests'),
    live: {
      prompts: [{ steps: [permission] }],
      answers: [
        { match: 'allow', steps: [question] },
        { match: 'answers', steps: [text('m1', 'All set.'), done] },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Go')

  const card = contentOf(page).getByTestId('request')
  await expect(card.getByTestId('request-title')).toHaveText('Edit a.txt')
  await expect(card.getByTestId('request-option')).toHaveText(['Allow once', 'Deny'])
  await expect(rowsOf(page).first()).toHaveAttribute('data-status', 'waiting')
  await expect(rowsOf(page).first().getByRole('img', { name: 'Needs you' })).toBeVisible()
  await card.getByRole('button', { name: 'Allow once' }).click()
  const answered = contentOf(page).getByTestId('answered-request')
  await expect(answered.first().getByTestId('request-label')).toHaveText('Allow once')

  await expect(card.getByTestId('request-title')).toHaveText('Two questions')
  const submit = card.getByTestId('submit-answer')
  await expect(submit).toHaveText('Send answers')
  await expect(submit).toBeDisabled()
  await card.getByLabel('Red').check()
  await expect(submit).toBeDisabled()
  await card.getByLabel('Cats').check()
  await card.getByLabel('Dogs').check()
  await expect(submit).toBeEnabled()
  await submit.click()
  await expect(card).toHaveCount(0)
  await unfold(page)
  await expect(answered).toHaveCount(2)
  await expect(contentOf(page).locator('[data-item=assistant]')).toHaveText(['All set.'])
  await expect(rowsOf(page).first()).not.toHaveAttribute('data-status', 'waiting')
  await expect(rowsOf(page).first().getByRole('img', { name: 'Needs you' })).toHaveCount(0)
})

test('stopping a turn', async ({ page }) => {
  writeScript({
    log: freshLog('stop'),
    live: {
      prompts: [{ match: 'long', ...longTurn }, { steps: [text('m2', 'Again.'), done] }],
      interrupt: { delayMs: 1500 },
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'A long task')
  await expect(contentOf(page).locator('[data-item=assistant]')).toHaveText(['Working…'])
  const stop = page.getByTestId('stop')

  await say(page, 'Next, please')

  await stop.click()
  await expect(stop).toHaveAccessibleName('Stopping…')
  await expect(stop).toBeDisabled()
  await expect(contentOf(page).getByTestId('notice')).toHaveText('Interrupted.')
  await expect(stop).toHaveCount(0)
  await unfold(page)
  const notSent = itemsOf(page).filter({ has: page.getByTestId('not-sent') })
  await expect(notSent.getByTestId('item-text')).toHaveText('Next, please')
  await expect(notSent.getByTestId('not-sent')).toHaveText('Not sent')
  await say(page, 'Try again')
  await expect(contentOf(page).locator('[data-item=assistant]')).toHaveText(['Working…', 'Again.'])
})

test('end and resume', async ({ page, context }) => {
  const log = freshLog('end-resume')
  const later = Math.floor(Date.now() / 1000) + 3600
  const existing = [{ agentSessionId: S_OLD, title: 'Earlier work', updatedAt: later }]
  const withHistory = {
    log,
    existing,
    history: { [S_OLD]: oldHistory(later) },
    live: { start: { delayMs: 1500 } },
  }
  writeScript(withHistory)
  await signedInWithAgent(page)
  await newSession(page, 'First')
  const newUrl = page.url()

  await addExisting(page, 'Earlier work')
  await expect(rowsOf(page)).toHaveCount(2)
  await expect(rowsOf(page).nth(0)).toHaveAttribute('data-state', 'ended')
  await expect(rowsOf(page).nth(0).getByTestId('session-title')).toHaveText('Earlier work')
  await expect(rowsOf(page).nth(1)).toHaveAttribute('data-state', 'running')
  const oldUrl = page.url()

  await page.goto(newUrl)
  await endShown(page)
  const resume = page.getByTestId('resume')
  await expect(page.getByTestId('exited')).toHaveCount(0)
  await expect(page.locator('[data-test=session][data-state=running]')).toHaveCount(0)
  expect(callsIn(log).some((c) => c.call === 'close')).toBe(true)

  await page.goto(oldUrl)
  const other = await context.newPage()
  await other.goto(oldUrl)
  await expect(resume).toBeEnabled()
  await expect(other.getByTestId('resume')).toBeEnabled()
  let release!: () => void
  const both = new Promise<void>((resolve) => (release = resolve))
  for (const p of [page, other]) {
    await p.route('**/resume', async (route) => {
      await both
      await route.continue()
    })
  }
  await resume.click()
  const resuming = `Resuming… reading the conversation and starting ${AGENT}`
  await expect(page.getByTestId('resuming')).toHaveText(resuming)
  await expect(resume).toBeDisabled()
  await other.getByTestId('resume').click()
  await expect(other.getByTestId('resuming')).toHaveText(resuming)
  release()
  for (const p of [page, other]) {
    await expect(p.getByTestId('chat-input')).toBeVisible()
    await expect(itemsOf(p).first()).toHaveText('From before.')
  }
  await other.close()
  await page.unroute('**/resume')
  const resumes = callsIn(log).filter((c) => c.call === 'start' && c.resume === S_OLD)
  expect(resumes).toHaveLength(1)

  await endShown(page)
  await expect(resume).toBeEnabled()
  writeScript({ ...withHistory, history: {} })
  await resume.click()
  await expect(page.getByTestId('resume-error')).toContainText(
    "Couldn't resume: This session's history is no longer available.",
  )
  writeScript(withHistory)
  await page.getByTestId('resume-retry').click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await expect(page.getByTestId('resume-error')).toHaveCount(0)
})

test('switching to another conversation leaves the first running', async ({ page }) => {
  const log = freshLog('switch')
  writeScript({ log })
  await signedInWithAgent(page)
  await newSession(page, 'Hi')
  const first = page.url()
  await newSession(page, 'Again')
  expect(page.url()).not.toBe(first)
  await expect(rowsOf(page)).toHaveCount(2)
  await rowsOf(page).nth(1).click()
  await expect(page).toHaveURL(first)
  await rowsOf(page).nth(0).click()
  await expect(page).not.toHaveURL(first)
  await page.waitForTimeout(1000)
  expect(callsIn(log).some((c) => c.call === 'close')).toBe(false)
  await expect(rowsOf(page).nth(1)).toHaveAttribute('data-state', 'running')
  await expect(rowsOf(page).nth(0)).toHaveAttribute('data-state', 'running')
})
