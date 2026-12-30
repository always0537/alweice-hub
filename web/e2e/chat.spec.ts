import { existsSync, mkdirSync, rmSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { expect, type Page, type WebSocketRoute } from '@playwright/test'
import {
  addAgent,
  addExisting,
  callsIn,
  closeSettings,
  endShown,
  freshLog,
  gitAnsweredFor,
  home,
  lastFolderFilledIn,
  openAgentSettings,
  openDetails,
  openNewConversation,
  removeAgents,
  rowsOf,
  signIn,
  test,
  unfold,
  work,
  writeScript,
} from './helpers'

// Chatting in one window, against the core's script driver (see helpers.ts): each test writes
// the live part of the script it needs, logs the driver's calls to its own file, and leaves
// without its agents, with the script empty and the account signed in again.
const AGENT = 'e2e chat'
const OFF = 'e2e chat off'
const credentials = () => join(home, '.claude-e2e', '.credentials.json')

const S_OLD = '33333333-3333-4333-8333-333333333333'
const S_GONE = '44444444-4444-4444-8444-444444444444'

// Steps of the script.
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
const exited = (reason: string | null) => ({ type: 'exited', data: { reason } })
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
/** A turn that goes on until it is stopped. */
const longTurn = { steps: [text('m1', 'Working…'), delay(60_000), done] }

test.afterEach(async ({ page }) => {
  writeScript({})
  if (!existsSync(credentials())) writeFileSync(credentials(), '{}')
  await page.unrouteAll()
  await removeAgents((name) => name === AGENT || name === OFF)
})

const contentOf = (page: Page) => page.getByTestId('content')
const itemsOf = (page: Page) => contentOf(page).getByTestId('item')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/**
 * Starts a session in `folder`, waits until it is open, then sends `first` from the composer
 * (New conversation asks for no first message) and waits until that titled it.
 */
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
  // Nothing is started before Start conversation.
  expect(callsIn(log).filter((c) => c.call === 'start')).toHaveLength(0)
  await dialog.getByTestId('start-conversation').click()
  await expect(page).toHaveURL(/\/sessions\/[^/]+$/)
  // It opens empty and untitled; the first message is written in the conversation.
  await expect(page.getByTestId('narrow-title')).toHaveText('New conversation')
  await say(page, 'Hello there')

  // 1. The first piece shows while the rest is still to come.
  const assistant = contentOf(page).locator('[data-item=assistant]')
  await expect(assistant).toHaveText(['First part.'])
  await expect(itemsOf(page).first()).toHaveText('Hello there')
  // 3. The tool card shows at once, running, then done.
  const tool = contentOf(page).getByTestId('tool')
  await expect(tool.getByTestId('tool-title')).toHaveText('Read a.txt')
  await expect(tool).toHaveAttribute('data-state', 'running')
  // The turn ends: any group of tool calls opened to see the card and the first part.
  await unfold(page)
  await expect(tool).toHaveAttribute('data-state', 'done')
  await expect(assistant).toHaveText(['First part.', 'Second part.'])
  expect(callsIn(log).filter((c) => c.call === 'start')).toEqual([
    expect.objectContaining({ call: 'start', cwd: work, resume: null }),
  ])

  // 16. The agent's title replaces the first one, in the sidebar and on the narrow-screen bar
  // (PRD-07: no header).
  await expect(page.getByTestId('narrow-title')).toHaveText('Better title')
  await expect(rowsOf(page).getByTestId('session-title')).toHaveText(['Better title'])
})

test('starting a session: the form and its errors', async ({ page }) => {
  const log = freshLog('start-form')
  writeScript({ log })
  await signIn(page)

  // No agent to use: the way to Agent settings, which takes the place of this dialog.
  let dialog = await openNewConversation(page)
  await expect(dialog.getByTestId('no-available-agents')).toContainText('No available agents.')
  await dialog.getByTestId('no-available-agents').getByRole('button', { name: 'Agent settings' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(1)
  await expect(page.getByRole('dialog', { name: 'Settings', exact: true })).toBeVisible()
  await closeSettings(page)
  await expect(page.getByRole('dialog')).toHaveCount(0)

  // 2. Start needs a working folder.
  await addAgent(page, '~/.claude-e2e', AGENT)
  await addAgent(page, '', OFF)
  dialog = await openNewConversation(page)
  const start = dialog.getByTestId('start-conversation')
  await expect(start).toHaveText('Start conversation')
  await expect(start).toBeDisabled()
  await lastFolderFilledIn(page, dialog)
  await dialog.getByLabel('Working folder').fill('   ')
  await expect(start).toBeDisabled()

  // 14. A folder that does not exist; what was typed stays.
  const missing = join(work, 'nope')
  await dialog.getByLabel('Working folder').fill(missing)
  await start.click()
  await expect(dialog.getByTestId('start-error')).toHaveText(
    `Couldn't start the conversation: ${missing} doesn't exist or isn't a folder.`,
  )
  await expect(dialog.getByLabel('Working folder')).toHaveValue(missing)
  await expect(dialog.locator('#new-conversation-agent')).toContainText(AGENT)

  // 19. The CLI does not start.
  writeScript({ log, live: { start: { error: { kind: 'spawn', message: 'boom' } } } })
  await dialog.getByLabel('Working folder').fill(work)
  await start.click()
  await expect(dialog.getByTestId('start-error')).toHaveText(
    "Couldn't start the conversation: Couldn't start the CLI: boom",
  )
  await expect(start).toHaveText('Start conversation')
  expect(callsIn(log).filter((c) => c.call === 'start')).toHaveLength(1)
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

  // 4. The agent's options as buttons; the sidebar says it needs you.
  const card = contentOf(page).getByTestId('request')
  await expect(card.getByTestId('request-title')).toHaveText('Edit a.txt')
  await expect(card.getByTestId('request-option')).toHaveText(['Allow once', 'Deny'])
  await expect(rowsOf(page).first()).toHaveAttribute('data-status', 'waiting')
  await expect(rowsOf(page).first().getByRole('img', { name: 'Needs you' })).toBeVisible()
  await card.getByRole('button', { name: 'Allow once' }).click()
  const answered = contentOf(page).getByTestId('answered-request')
  await expect(answered.first().getByTestId('request-label')).toHaveText('Allow once')

  // Questions: Send answers once each has an answer.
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

test('a message typed in the card of a request, on a narrow screen', async ({ page }) => {
  writeScript({
    log: freshLog('request-reply'),
    live: {
      prompts: [{ steps: [permission] }],
      addPrompts: [{ steps: [text('m1', 'Because of the tests.'), done] }],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Go')
  const card = contentOf(page).getByTestId('request')
  await expect(card).toBeVisible()

  await page.setViewportSize({ width: 320, height: 640 })
  const field = card.getByTestId('reply-text')
  const button = card.getByTestId('send-reply')
  await field.click()
  await field.fill('Why do you need this?')
  await button.scrollIntoViewIfNeeded()
  const edges = (await card.boundingBox())!
  for (const part of [field, button]) {
    await expect(part).toBeInViewport({ ratio: 1 })
    const box = (await part.boundingBox())!
    expect(box.x).toBeGreaterThanOrEqual(edges.x)
    expect(box.x + box.width).toBeLessThanOrEqual(edges.x + edges.width)
  }
  await button.click()

  await expect(card).toHaveCount(0)
  await expect(contentOf(page).locator('[data-item=assistant]')).toHaveText([
    'Because of the tests.',
  ])
  await unfold(page)
  await expect(
    contentOf(page).getByTestId('answered-request').getByTestId('request-label'),
  ).toHaveText('Replied')
  await expect(itemsOf(page).getByText('Why do you need this?')).toBeVisible()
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

  // 19. Queued while the agent answers.
  await say(page, 'Next, please')

  // 5. Stopping…, then the turn ends: what was queued was not sent; another can be sent.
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

test('Stop can be pressed again after 10 seconds', async ({ page }) => {
  const log = freshLog('stop-wait')
  writeScript({ log, live: { prompts: [longTurn], interrupt: { endTurn: false } } })
  await page.clock.install()
  await signedInWithAgent(page)
  await newSession(page, 'A long task')
  const stop = page.getByTestId('stop')
  await expect(stop).toHaveAccessibleName('Stop')
  await stop.click()
  await expect(stop).toHaveAccessibleName('Stopping…')
  // The agent took it, but the turn goes on.
  await expect.poll(() => callsIn(log).some((c) => c.call === 'interrupt')).toBe(true)
  await page.waitForTimeout(500)
  await expect(stop).toHaveAccessibleName('Stopping…')
  await page.clock.fastForward(10_000)
  await expect(stop).toHaveAccessibleName('Stop')
  await expect(stop).toBeEnabled()
})

test('a Stop the agent refuses', async ({ page }) => {
  writeScript({
    log: freshLog('stop-refused'),
    // The turn waits on a request, not on a delay: a refusal is answered after the steps
    // handed out before it.
    live: {
      prompts: [{ steps: [text('m1', 'Working…'), permission] }],
      interrupt: { reply: 'reject', message: 'busy' },
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'A long task')
  await expect(contentOf(page).getByTestId('request')).toBeVisible()
  const stop = page.getByTestId('stop')
  await stop.click()
  // 5, 19. Why, and Stop at once.
  await expect(page.getByTestId('stop-error')).toHaveText("Couldn't stop: busy")
  await expect(stop).toHaveAccessibleName('Stop')
  await expect(stop).toBeEnabled()
})

test('model and mode menus', async ({ page }) => {
  const log = freshLog('menus')
  const start = {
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
  }
  writeScript({ log, live: { start } })
  await signedInWithAgent(page)
  await newSession(page, 'Hi')

  // 6. The script's lists; switching shows the new value.
  const model = page.locator('[id$=session-model]')
  const mode = page.locator('[id$=session-mode]')
  // PRD-07: chips on the composer's toolbar, named Model and Permission mode.
  await expect(model).toHaveAccessibleName(/^Model/)
  await expect(mode).toHaveAccessibleName(/^Permission mode/)
  await expect(model).toContainText('Small')
  await expect(mode).toContainText('Ask first')
  await model.click()
  await expect(page.getByRole('option')).toHaveText(['Small', 'Big'])
  await page.getByRole('option', { name: 'Big' }).click()
  await expect(model).toContainText('Big')
  await mode.click()
  await page.getByRole('option', { name: 'Plan only' }).click()
  await expect(mode).toContainText('Plan only')
  expect(callsIn(log).filter((c) => c.call === 'set_model')).toEqual([
    expect.objectContaining({ model: 'big' }),
  ])

  // 19. Refused: why, and back to what it was.
  writeScript({ log, live: { start, setModel: { reply: 'reject', message: 'no such model' } } })
  await model.click()
  await page.getByRole('option', { name: 'Small' }).click()
  await expect(page.getByTestId('switch-error')).toHaveText(
    "The agent didn't accept this setting: no such model",
  )
  await expect(model).toContainText('Big')

  // No lists: no menus.
  writeScript({ log })
  await newSession(page, 'Plain')
  await expect(page.getByTestId('model-menu')).toHaveCount(0)
  await expect(page.getByTestId('mode-menu')).toHaveCount(0)
})

test('the effort, next to the model and the mode, at 320 px', async ({ page }) => {
  const log = freshLog('effort')
  writeScript({
    log,
    live: {
      start: {
        models: [
          { id: 'small', name: 'Small' },
          { id: 'default', name: 'Default (recommended)' },
        ],
        model: 'default',
        modes: [
          { id: 'ask', name: 'Ask before edits' },
          { id: 'plan', name: 'Plan' },
        ],
        mode: 'ask',
        efforts: [
          { id: 'high', name: 'High' },
          { id: 'xhigh', name: 'Extra high' },
        ],
        effort: 'xhigh',
        events: [{ type: 'usage', data: { used: 46210, size: 200000 } }],
      },
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'Hi')
  await expect(page.getByTestId('context-meter')).toBeVisible()
  const effort = page.locator('[id$=session-effort]')
  await expect(effort).toHaveAccessibleName(/^Effort/)
  await expect(effort).toContainText('Extra high')

  await page.setViewportSize({ width: 320, height: 640 })
  const chat = page.getByTestId('chat')
  // So that Send can be pressed.
  await page.getByTestId('chat-input').fill('More')
  const buttons = await chat.getByRole('button').all()
  // The three menus, the details, compact and Send.
  expect(buttons.length).toBeGreaterThanOrEqual(6)
  for (const button of buttons) {
    await expect(button).toBeInViewport({ ratio: 1 })
    // Nothing lies over it.
    await button.click({ trial: true })
  }
  for (const menu of ['model', 'effort', 'mode']) {
    // Some of its name can be read.
    const name = chat.locator(`[id$=session-${menu}] .truncate`)
    expect((await name.boundingBox())!.width, menu).toBeGreaterThan(20)
  }
  const slides = await page.evaluate(() => {
    const box = document.querySelector('[data-test=chat]')!
    return [document.documentElement, box].some((el) => el.scrollWidth > el.clientWidth)
  })
  expect(slides).toBe(false)

  await effort.click()
  await expect(page.getByRole('option')).toHaveText(['High', 'Extra high'])
  await page.getByRole('option', { name: 'High', exact: true }).click()
  await expect(effort).toHaveText('High')
  expect(callsIn(log).filter((c) => c.call === 'set_effort')).toEqual([
    expect.objectContaining({ effort: 'high' }),
  ])

  await page.reload()
  await expect(effort).toHaveText('High')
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

  // PRD-07 (decision 8) replaces "running first": the one added later is on top, ended or not.
  await addExisting(page, 'Earlier work')
  await expect(rowsOf(page)).toHaveCount(2)
  await expect(rowsOf(page).nth(0)).toHaveAttribute('data-state', 'ended')
  await expect(rowsOf(page).nth(0).getByTestId('session-title')).toHaveText('Earlier work')
  await expect(rowsOf(page).nth(1)).toHaveAttribute('data-state', 'running')
  const oldUrl = page.url()

  // 7. End (in the details): greyed in the sidebar, the ended bar with Resume below, and the
  // CLI was asked to close.
  await page.goto(newUrl)
  await endShown(page)
  const resume = page.getByTestId('resume')
  await expect(page.getByTestId('exited')).toHaveCount(0)
  await expect(page.locator('[data-test=session][data-state=running]')).toHaveCount(0)
  expect(callsIn(log).some((c) => c.call === 'close')).toBe(true)

  // 8. Resuming the added session from two pages at once starts it once; it goes on from its
  // history.
  await page.goto(oldUrl)
  const other = await context.newPage()
  await other.goto(oldUrl)
  await expect(resume).toBeEnabled()
  await expect(other.getByTestId('resume')).toBeEnabled()
  // Both requests are held until both were made, so they reach the core together.
  let release!: () => void
  const both = new Promise<void>((resolve) => (release = resolve))
  for (const p of [page, other]) {
    await p.route('**/resume', async (route) => {
      await both
      await route.continue()
    })
  }
  await resume.click()
  // 19. Resuming… (PRD-07 wording)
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

  // 19. Resuming fails: the history is gone; Retry once it is back.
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

test('when the agent exits', async ({ page }) => {
  writeScript({
    log: freshLog('exits'),
    live: {
      prompts: [
        { match: 'boom', steps: [permission, delay(3000), exited('exit code 1: boom')] },
        { match: 'quiet', steps: [delay(500), exited(null)] },
      ],
    },
  })
  await signedInWithAgent(page)
  await newSession(page, 'boom')
  await expect(contentOf(page).getByTestId('request')).toBeVisible()
  await say(page, 'Never sent')
  await expect(contentOf(page).locator('[data-item=queued]')).toHaveCount(1)

  // 10. Why it exited, above Resume; what waited is marked.
  await expect(page.getByTestId('exited')).toHaveText(`${AGENT} exited: exit code 1: boom`)
  await expect(page.getByTestId('resume')).toBeVisible()
  await unfold(page)
  const notSent = itemsOf(page).filter({ has: page.getByTestId('not-sent') })
  await expect(notSent.getByTestId('item-text')).toHaveText('Never sent')
  const cancelled = contentOf(page).getByTestId('answered-request')
  await expect(cancelled.getByTestId('request-title')).toHaveText('Edit a.txt')
  await expect(cancelled.getByTestId('request-cancelled')).toHaveText('Cancelled')
  await expect(contentOf(page).getByTestId('request')).toHaveCount(0)
  await expect(page.getByTestId('chat-input')).toHaveCount(0)

  // Exited without a reason: the ended bar's own sentence.
  await newSession(page, 'quiet')
  await expect(page.getByTestId('resume')).toBeVisible()
  await expect(page.getByTestId('exited')).toHaveCount(0)
  await expect(page.getByTestId('ended')).toContainText('This conversation has ended.')
})

test('removing a running session or its agent says it ends', async ({ page }) => {
  writeScript({ log: freshLog('remove') })
  await signedInWithAgent(page)
  await newSession(page, 'Hi')
  const title = (await page.getByTestId('narrow-title').textContent())!.trim()

  // 11. PRD-07 (decision 14): removing is on the sidebar card's ×.
  await rowsOf(page).first().locator('..').getByTestId('delete-session').click()
  await expect(page.getByTestId('remove-session-text')).toHaveText(
    `End and remove "${title}" from Alweice Hub? The agent will be stopped. The conversation stays in ${AGENT}'s own history; you can bring it back later with /resume.`,
  )
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click()

  // 12.
  await openAgentSettings(page)
  await page
    .getByTestId('agent')
    .filter({ hasText: AGENT })
    .getByRole('button', { name: 'Remove' })
    .click()
  await expect(page.getByTestId('remove-text')).toContainText(
    'Its 1 conversation(s) will also be removed from the list. 1 of them are running and will be ended.',
  )
  await page.getByRole('dialog').getByRole('button', { name: 'Cancel' }).click()
})

test('Resume cannot be pressed when it would not work', async ({ page }) => {
  const gone = join(work, 'gone-e2e')
  mkdirSync(gone, { recursive: true })
  const later = Math.floor(Date.now() / 1000)
  writeScript({
    log: freshLog('not-resumable'),
    existing: [
      { agentSessionId: S_OLD, title: 'Earlier work', updatedAt: later },
      { agentSessionId: S_GONE, title: 'Moved away', updatedAt: later },
    ],
    history: {
      [S_OLD]: oldHistory(later),
      [S_GONE]: { ...oldHistory(later), title: 'Moved away' },
    },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Earlier work')
  const resume = page.getByTestId('resume')
  await expect(resume).toBeEnabled()

  // 13. Not signed in: why, and what to do; signed in again: it can be pressed.
  rmSync(credentials())
  await page.reload()
  await expect(resume).toBeDisabled()
  await expect(page.getByTestId('not-resumable')).toContainText('Not signed in')
  writeFileSync(credentials(), '{}')
  await page.reload()
  await expect(resume).toBeEnabled()
  await expect(page.getByTestId('not-resumable')).toHaveCount(0)

  // 14. Its working folder is gone.
  await addExisting(page, 'Moved away', gone)
  await expect(resume).toBeEnabled()
  await gitAnsweredFor(page)
  rmSync(gone, { recursive: true, force: true })
  await page.reload()
  await expect(resume).toBeDisabled()
  await expect(page.getByTestId('not-resumable')).toHaveText(
    `${gone} doesn't exist or isn't a folder.`,
  )
})

// PRD-07 removed the tabs (decision 6); what "closing a tab" kept is that leaving a conversation
// for another does not end it.
test('switching to another conversation leaves the first running', async ({ page }) => {
  const log = freshLog('switch')
  writeScript({ log })
  await signedInWithAgent(page)
  await newSession(page, 'Hi')
  const first = page.url()
  await newSession(page, 'Again')
  expect(page.url()).not.toBe(first)
  await expect(rowsOf(page)).toHaveCount(2)
  // The first one (now second in the list): open it, then the other one again.
  await rowsOf(page).nth(1).click()
  await expect(page).toHaveURL(first)
  await rowsOf(page).nth(0).click()
  await expect(page).not.toHaveURL(first)
  // 17. Not ended: no close for the CLI, still running in the sidebar.
  await page.waitForTimeout(1000)
  expect(callsIn(log).some((c) => c.call === 'close')).toBe(false)
  await expect(rowsOf(page).nth(1)).toHaveAttribute('data-state', 'running')
  await expect(rowsOf(page).nth(0)).toHaveAttribute('data-state', 'running')
})

test('Reconnecting… while the live connection is down', async ({ page }) => {
  let down = false
  const connected: WebSocketRoute[] = []
  await page.routeWebSocket(/\/api\/events/, (ws) => {
    if (down) {
      ws.close()
      return
    }
    ws.connectToServer()
    connected.push(ws)
  })
  await signIn(page)
  await expect.poll(() => connected.length).toBe(1)
  const banner = page.getByTestId('reconnecting')
  await page.waitForTimeout(500)
  await expect(banner).toHaveCount(0)

  // 19. Dropped: shown while it tries again; gone once it is back.
  down = true
  await connected[0]!.close()
  await expect(banner).toHaveText('Lost the connection to Alweice Hub. Reconnecting…')
  await page.waitForTimeout(2500)
  await expect(banner).toHaveText('Lost the connection to Alweice Hub. Reconnecting…')
  down = false
  await expect(banner).toHaveCount(0)
  expect(connected.length).toBe(2)
})
