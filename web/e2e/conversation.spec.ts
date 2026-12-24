import { readFileSync } from 'node:fs'
import { expect, type Locator, type Page } from '@playwright/test'
import {
  addAgent,
  addExisting,
  callsIn,
  endShown,
  freshLog,
  openAgentSettings,
  openDetails,
  openNewConversation,
  removeAgents,
  rowsOf,
  sidebarOf,
  signIn,
  test,
  work,
  writeScript,
} from './helpers'

// The conversation area as in V1 (PRD-07), against the core's script driver (see helpers.ts):
// no header, the details menu, the ended bar and resuming, the composer's one Send or Stop,
// keeping the reader's place, the two themes, narrow screens, focus and reduced motion. Each test
// leaves without its agent, with the script empty.
const AGENT = 'e2e conversation'

const S_LONG = '66666666-6666-4666-8666-666666666661'

const text = (messageId: string, delta: string) => ({ type: 'text', data: { messageId, delta } })
const delay = (delayMs: number) => ({ delayMs })
const done = { type: 'turn_ended', data: { reason: 'done' } }
const exited = (reason: string | null) => ({ type: 'exited', data: { reason } })
const longTurn = { steps: [text('m1', 'On it.'), delay(60_000), done] }
/** A turn the agent starts by itself: `turn_started` with no prompt sent. */
const ownTurn = { type: 'turn_started', data: {} }

const models = {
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

test.afterEach(async ({ page }) => {
  writeScript({})
  await page.unrouteAll()
  await page.emulateMedia({ reducedMotion: null })
  await removeAgents((name) => name === AGENT)
})

const contentOf = (page: Page) => page.getByTestId('content')

async function signedInWithAgent(page: Page) {
  await signIn(page)
  await addAgent(page, '~/.claude-e2e', AGENT)
}

/**
 * Starts a conversation in the shared folder, waits until it can be written to, then sends
 * `first` from the composer (New conversation asks for no first message).
 */
async function newConversation(page: Page, first: string) {
  const dialog = await openNewConversation(page)
  await dialog.getByLabel('Working folder').fill(work)
  await dialog.getByTestId('start-conversation').click()
  await expect(dialog).toBeHidden()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await say(page, first)
}

async function say(page: Page, words: string) {
  await page.getByTestId('chat-input').fill(words)
  await page.getByTestId('chat-input').press('Enter')
}

/** A history of `n` exchanges, long enough to scroll. */
const longHistory = (n: number) => ({
  items: Array.from({ length: n }, (_, i) => [
    { type: 'user', text: `Question ${i + 1}` },
    { type: 'assistant', text: `Answer ${i + 1}.\n\nWith a second paragraph.`, messageId: `h${i}` },
  ]).flat(),
  title: 'Long talk',
  updatedAt: Math.floor(Date.now() / 1000),
})

test('details, End, Resume and exits', async ({ page }) => {
  // An earlier conversation, so it has a history to resume from; starting takes 1.5 seconds.
  writeScript({
    log: freshLog('conversation-area'),
    existing: [{ agentSessionId: S_LONG, title: 'Long talk', updatedAt: 1765000000 }],
    history: { [S_LONG]: longHistory(2) },
    live: {
      start: { delayMs: 1500 },
      prompts: [
        { match: 'boom', steps: [delay(300), exited('exit code 1: boom')] },
        { steps: [text('m1', 'Hi.'), done] },
      ],
    },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Long talk')

  // 14. On a wide screen the narrow-screen bar is hidden.
  await expect(page.getByTestId('narrow-bar')).toBeHidden()

  // 7. Not running: the ended bar, and its details without End.
  const bar = page.getByTestId('ended')
  await expect(bar).toContainText('This conversation has ended.')
  await expect(page.getByTestId('chat-input')).toHaveCount(0)
  let details = await openDetails(page)
  await expect(details.getByTestId('session-agent')).toHaveText(AGENT)
  await expect(details.getByTestId('session-id')).toHaveText(S_LONG)
  await expect(details.getByTestId('session-cwd')).toHaveText(work)
  await expect(details.getByTestId('end-session')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(details).toBeHidden()

  // Resuming: the line on the bar's own top edge, the conversation faded; then the field has
  // the focus.
  await bar.getByRole('button', { name: 'Resume conversation' }).click()
  await expect(bar.getByTestId('resume-progress')).toBeVisible()
  const body = contentOf(page).getByTestId('conversation-body')
  await expect(body).toHaveAttribute('data-resuming', 'true')
  await expect(body).toHaveCSS('opacity', '0.5')
  await expect(bar.getByTestId('resuming')).toHaveText(
    `Resuming… reading the conversation and starting ${AGENT}`,
  )
  // The line is inside the bar, at its top, not at the top of the conversation area.
  const [line, box] = await Promise.all([
    bar.getByTestId('resume-progress').boundingBox(),
    bar.boundingBox(),
  ])
  expect(Math.abs(line!.y - box!.y)).toBeLessThanOrEqual(2)
  await expect(page.getByTestId('chat-input')).toBeFocused()
  await expect(bar).toHaveCount(0)
  await expect(body).toHaveCSS('opacity', '1')

  // Running: the details have End; Escape gives the focus back to the button.
  details = await openDetails(page)
  await expect(details.getByTestId('session-id')).toHaveText(S_LONG)
  await expect(details.getByTestId('end-session')).toHaveText('End')
  await page.keyboard.press('Escape')
  await expect(details).toBeHidden()
  await expect(contentOf(page).getByRole('button', { name: 'Conversation details' })).toBeFocused()

  // End: the bar again, and no End in its details.
  await endShown(page)
  await expect(bar).toContainText('This conversation has ended.')
  await openDetails(page)
  await expect(page.getByTestId('end-session')).toHaveCount(0)
  await page.keyboard.press('Escape')

  // The agent exits by itself: why, on the bar.
  await bar.getByRole('button', { name: 'Resume conversation' }).click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await say(page, 'boom')
  await expect(page.getByTestId('exited')).toHaveText(`${AGENT} exited: exit code 1: boom`)
  await expect(page.getByTestId('ended')).not.toContainText('This conversation has ended.')
})

test('one Send or Stop, and queued while the agent works', async ({ page }) => {
  writeScript({ log: freshLog('conversation-composer'), live: { prompts: [longTurn] } })
  await signedInWithAgent(page)
  await newConversation(page, 'A long task')
  const input = page.getByTestId('chat-input')
  const stop = page.getByTestId('stop')

  // 20. A turn runs: only Stop, the busy hint, and Working… at the end of the conversation.
  await expect(stop).toHaveAccessibleName('Stop')
  await expect(page.getByTestId('send')).toHaveCount(0)
  await expect(input).toHaveAttribute(
    'placeholder',
    'The agent is still working; it reads your message after this step',
  )
  await expect(page.getByTestId('working')).toHaveText('Working…')
  await expect(page.getByTestId('chat-hint')).toHaveText(
    'Enter to send, Shift + Enter for a new line',
  )

  // Enter sends all the same.
  await say(page, 'And then this')
  const queued = contentOf(page).locator('[data-item=queued]')
  await expect(queued.getByTestId('item-text')).toHaveText('And then this')
  await expect(queued.getByTestId('queued')).toHaveText('Queued')

  // Stopped: Send in the same place, disabled while the field is empty.
  await stop.click()
  await expect(stop).toHaveCount(0)
  const send = page.getByTestId('send')
  await expect(send).toHaveAccessibleName('Send')
  await expect(send).toBeDisabled()
  await expect(input).toHaveAttribute('placeholder', 'Type a message')
  await expect(page.getByTestId('working')).toHaveCount(0)
})

test('the reader keeps their place', async ({ page }) => {
  writeScript({
    log: freshLog('conversation-scroll'),
    existing: [{ agentSessionId: S_LONG, title: 'Long talk', updatedAt: 1765000000 }],
    history: { [S_LONG]: longHistory(40) },
    live: { prompts: [{ steps: [delay(1500), text('m9', 'A late answer.'), done] }] },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Long talk')
  await page.getByRole('button', { name: 'Resume conversation' }).click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  const scroller = page.getByTestId('scroller')
  const distance = () =>
    scroller.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight)
  // Opened at the end.
  await expect.poll(distance).toBeLessThanOrEqual(1)
  const jump = page.getByRole('button', { name: 'Jump to latest' })
  await expect(jump).toHaveCount(0)

  // 6. Scrolled up: what arrives does not move the reader; Jump to latest takes them down.
  // A long conversation is drawn from its end, and reaching the top draws more above while
  // keeping the reader's place (PRD-14), which moves `scrollTop`. So first scroll to the top
  // until all of it is drawn (its first item shows); only then is `scrollTop` 0 a fixed place.
  await expect
    .poll(
      async () => {
        await scroller.evaluate((el) => (el.scrollTop = 0))
        return contentOf(page).locator('[data-index="0"]').count()
      },
      { timeout: 15_000 },
    )
    .toBe(1)
  await scroller.evaluate((el) => (el.scrollTop = 0))
  await expect(jump).toBeVisible()
  await say(page, 'One more')
  await expect(contentOf(page).locator('[data-item=assistant]').last()).toHaveText(
    'A late answer.',
  )
  expect(await scroller.evaluate((el) => el.scrollTop)).toBe(0)
  await jump.click()
  await expect.poll(distance).toBeLessThanOrEqual(1)
  await expect(jump).toHaveCount(0)
})

// A turn the agent starts by itself (`turn_started` with no prompt sent, PRD-19): the
// conversation shows it as one the Hub sent (DESIGN-19 D12).
test('a turn the agent starts itself: Stop, queued, Not sent', async ({ page }) => {
  const log = freshLog('conversation-own-turn')
  writeScript({
    log,
    live: {
      prompts: [
        {
          steps: [
            text('m1', 'Started.'),
            done,
            delay(1500),
            ownTurn,
            text('m2', 'Back on my own.'),
            delay(60_000),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await newConversation(page, 'Start it')
  const stop = page.getByTestId('stop')
  const working = page.getByTestId('working')
  const card = rowsOf(page).and(page.locator('[aria-current=page]'))
  const soon = expect.configure({ timeout: 2000 })
  // The first turn ends.
  await expect(contentOf(page).getByText('Started.')).toBeVisible()
  await expect(working).toHaveCount(0)

  // The agent starts a turn: Stop, Working…, and the card works.
  await expect(stop).toHaveAccessibleName('Stop')
  await expect(page.getByTestId('send')).toHaveCount(0)
  await expect(working).toHaveText('Working…')
  await expect(contentOf(page).getByText('Back on my own.')).toBeVisible()
  await expect(card).toHaveAttribute('data-status', 'working')

  // A message waits in the queue.
  await say(page, 'And then this')
  const queued = contentOf(page).locator('[data-item=queued]')
  await expect(queued.getByTestId('item-text')).toHaveText('And then this')
  await expect(queued.getByTestId('queued')).toHaveText('Queued')

  // Stopped: the queued message is not sent, and the card is idle.
  await stop.click()
  await expect(stop).toHaveCount(0)
  await expect(contentOf(page).getByTestId('not-sent')).toHaveText('Not sent')
  await expect(working).toHaveCount(0)
  await soon(card).toHaveAttribute('data-status', 'idle')
  const calls = callsIn(log)
  expect(calls.filter((c) => c.call === 'prompt').map((c) => c.text)).toEqual(['Start it'])
  expect(calls.filter((c) => c.call === 'interrupt')).toHaveLength(1)
})

test('the reader keeps their place when the agent starts a turn itself', async ({ page }) => {
  writeScript({
    log: freshLog('conversation-own-turn-scroll'),
    existing: [{ agentSessionId: S_LONG, title: 'Long talk', updatedAt: 1765000000 }],
    history: { [S_LONG]: longHistory(40) },
    live: {
      prompts: [
        {
          steps: [
            text('m8', 'On it.'),
            done,
            delay(1500),
            ownTurn,
            text('m9', 'Back on my own.'),
            delay(3000),
            done,
          ],
        },
      ],
    },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Long talk')
  await page.getByRole('button', { name: 'Resume conversation' }).click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  const scroller = page.getByTestId('scroller')
  const distance = () =>
    scroller.evaluate((el) => el.scrollHeight - el.scrollTop - el.clientHeight)
  const jump = page.getByRole('button', { name: 'Jump to latest' })
  const working = contentOf(page).getByTestId('working')

  // Scrolled to the top until all of it is drawn, as in `the reader keeps their place`.
  await expect
    .poll(
      async () => {
        await scroller.evaluate((el) => (el.scrollTop = 0))
        return contentOf(page).locator('[data-index="0"]').count()
      },
      { timeout: 15_000 },
    )
    .toBe(1)
  await scroller.evaluate((el) => (el.scrollTop = 0))
  await expect(jump).toBeVisible()

  // The turn the agent starts after this one does not move the reader.
  await say(page, 'One more')
  await expect(contentOf(page).locator('[data-item=assistant]').last()).toHaveText(
    'Back on my own.',
  )
  await expect(working).toHaveCount(1)
  expect(await scroller.evaluate((el) => el.scrollTop)).toBe(0)
  await expect(working).toHaveCount(0)
  expect(await scroller.evaluate((el) => el.scrollTop)).toBe(0)
  await jump.click()
  await expect.poll(distance).toBeLessThanOrEqual(1)
  await expect(jump).toHaveCount(0)
})

/** Every theme variable in style.css, by name. */
const themeVariables = [
  ...new Set(
    [...readFileSync(new URL('../src/style.css', import.meta.url), 'utf8').matchAll(/^\s*(--[\w-]+):/gm)]
      .map((m) => m[1]!)
      .filter((name) => !name.startsWith('--color-') && !name.startsWith('--sh')),
  ),
]

/**
 * Checks that what is on screen is drawn only in the current theme's colors: the background of
 * `keys` (name → [element, variable]) is that variable's color, and no element's background or
 * text color comes from anywhere else (Tailwind's white, black or slate).
 */
async function inThemeColors(page: Page, keys: [Locator, string][]) {
  const colors = await page.evaluate((names) => {
    const probe = document.createElement('div')
    document.body.append(probe)
    const out: Record<string, string> = {}
    for (const name of names) {
      probe.style.color = ''
      probe.style.color = `var(${name})`
      out[name] = getComputedStyle(probe).color
    }
    probe.remove()
    return out
  }, themeVariables)
  for (const [el, name] of keys) {
    await expect(el).toHaveCSS('background-color', colors[name]!)
  }
  const allowed = new Set([...Object.values(colors), 'rgba(0, 0, 0, 0)'])
  const strays = await page.evaluate((ok) => {
    const allowedSet = new Set(ok)
    const found: string[] = []
    for (const el of document.querySelectorAll('body *')) {
      if (el instanceof SVGElement && !(el instanceof SVGSVGElement)) continue
      const style = getComputedStyle(el)
      if (style.display === 'none') continue
      for (const [what, value] of [
        ['background', style.backgroundColor],
        ['color', style.color],
      ]) {
        if (!allowedSet.has(value!)) {
          found.push(`${el.tagName.toLowerCase()}.${el.className}: ${what} ${value}`)
        }
      }
    }
    return found
  }, [...allowed])
  expect(strays).toEqual([])
}

test('both themes use V1 colors everywhere', async ({ page, browser }) => {
  writeScript({
    existing: [{ agentSessionId: S_LONG, title: 'Long talk', updatedAt: 1765000000 }],
    history: { [S_LONG]: longHistory(2) },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Long talk')
  const conversationUrl = page.url()

  for (const theme of ['light', 'monokai']) {
    await page.evaluate((t) => localStorage.setItem('alweice-hub-theme', t), theme)

    // The conversation with its ended bar, and the sidebar.
    await page.goto(conversationUrl)
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme)
    await expect(page.getByTestId('ended')).toBeVisible()
    await inThemeColors(page, [
      [page.locator('body'), '--bg'],
      [page.getByTestId('ended'), '--surface'],
      [sidebarOf(page), '--rail-bg'],
    ])
    // A conversation that runs, with its composer.
    writeScript({
      existing: [{ agentSessionId: S_LONG, title: 'Long talk', updatedAt: 1765000000 }],
      history: { [S_LONG]: longHistory(2) },
      live: { start: models },
    })
    await page.getByRole('button', { name: 'Resume conversation' }).click()
    await expect(page.getByTestId('chat-input')).toBeVisible()
    await inThemeColors(page, [[page.getByTestId('chat').locator('> div').first(), '--surface']])
    await endShown(page)

    // An empty state.
    await page.goto('/')
    await expect(page.getByTestId('empty-title')).toHaveText('Pick a conversation')
    await inThemeColors(page, [[page.locator('body'), '--bg']])

    // The two dialogs.
    const settings = await openAgentSettings(page)
    await inThemeColors(page, [[settings, '--surface']])
    await settings.getByRole('button', { name: 'Done' }).click()
    const start = await openNewConversation(page)
    await inThemeColors(page, [[start, '--surface']])
    await start.getByRole('button', { name: 'Cancel' }).click()

    // The sign-in page, in a window that is not signed in.
    const fresh = await browser.newContext()
    try {
      const other = await fresh.newPage()
      await other.goto(new URL('/login', page.url()).href)
      await other.evaluate((t) => localStorage.setItem('alweice-hub-theme', t), theme)
      await other.reload()
      await expect(other.getByLabel('Password')).toBeVisible()
      await inThemeColors(other, [[other.locator('body'), '--bg']])
      // A core that can't be reached.
      await other.route('**/api/auth/state', (r) => r.abort())
      await other.reload()
      await expect(other.getByTestId('unreachable')).toContainText("Can't reach Alweice Hub")
      await inThemeColors(other, [[other.locator('body'), '--bg']])
    } finally {
      await fresh.close()
    }
  }
})

/** Inline code wherever Markdown can put it, next to a code block that must stay as it is. */
const inlineCodeAnswer = [
  '## Heading with `h2Code`',
  '',
  'Plain `plainCode` and **bold `boldCode`** and [link `linkCode`](https://example.com).',
  '',
  '- item `listCode`',
  '',
  '> quoted `quoteCode`',
  '',
  '| head `thCode` | b |',
  '| --- | --- |',
  '| cell `tdCode` | 2 |',
  '',
  '```js',
  'const block = 1',
  '```',
].join('\n')

const plan = {
  type: 'request',
  data: {
    requestId: 'p1',
    kind: 'plan',
    title: 'Plan ready',
    body: 'Run `cargo test` first.',
    options: [
      { id: 'approve', label: 'Approve' },
      { id: 'keep', label: 'Keep planning' },
    ],
  },
}

test('inline code is colored in both themes', async ({ page }) => {
  writeScript({
    live: {
      prompts: [{ steps: [text('m1', inlineCodeAnswer), plan] }],
      answers: [{ match: 'approve', steps: [done] }],
    },
  })
  await signedInWithAgent(page)
  await newConversation(page, 'go')

  const html = page.locator('html')
  const reply = contentOf(page).locator('[data-item=assistant]')
  const body = contentOf(page).getByTestId('request-body')
  const replyCode = reply.locator(':not(pre) > code')
  const bodyCode = body.locator(':not(pre) > code')
  await expect(html).toHaveAttribute('data-theme', 'monokai')
  await expect(replyCode).toHaveCount(8)
  await expect(bodyCode).toHaveCount(1)

  // The theme's value of each variable, as the browser computes it.
  const variables = () =>
    page.evaluate(() => {
      const names = [
        '--code-inline',
        '--code-inline-bg',
        '--accent',
        '--muted',
        '--text',
        '--code-bg',
      ]
      const probe = document.createElement('div')
      document.body.append(probe)
      const out: Record<string, string> = {}
      for (const name of names) {
        probe.style.color = `var(${name})`
        out[name] = getComputedStyle(probe).color
      }
      probe.remove()
      return out
    })
  const inlineCodeIn = async (code: Locator, v: Record<string, string>) => {
    for (const el of await code.all()) {
      await expect(el).toHaveCSS('color', v['--code-inline']!)
      await expect(el).toHaveCSS('background-color', v['--code-inline-bg']!)
      await expect(el).toHaveCSS('border-top-color', 'rgba(0, 0, 0, 0)')
      await expect(el).toHaveCSS('border-top-width', '1px')
    }
  }
  const neighboursUnchanged = async (v: Record<string, string>) => {
    await expect(reply.locator('a')).toHaveCSS('color', v['--accent']!)
    await expect(reply.locator('blockquote')).toHaveCSS('color', v['--muted']!)
    await expect(reply.locator('th').first()).toHaveCSS('color', v['--muted']!)
    await expect(reply.locator('h2')).toHaveCSS('color', v['--text']!)
    await expect(reply.locator('strong')).toHaveCSS('color', v['--text']!)
    await expect(reply.locator('.md > p')).toHaveCSS('color', v['--text']!)
    await expect(reply.locator('.code-block pre')).toHaveCSS('background-color', v['--code-bg']!)
    await expect(reply.locator('.code-block pre')).toHaveCSS('color', v['--text']!)
    await expect(reply.locator('.code-block pre > code')).toHaveCSS(
      'background-color',
      'rgba(0, 0, 0, 0)',
    )
    await expect(body.locator('.md > p')).toHaveCSS('color', v['--text']!)
  }

  const monokai = await variables()
  await inlineCodeIn(replyCode, monokai)
  await inlineCodeIn(bodyCode, monokai)
  await neighboursUnchanged(monokai)
  await inThemeColors(page, [[page.locator('body'), '--bg']])

  // Switched from the sidebar, without reloading: the colors follow at once.
  const themeButton = sidebarOf(page).getByRole('button', { name: 'Color theme' })
  await themeButton.click()
  await expect(html).toHaveAttribute('data-theme', 'light')
  const light = await variables()
  await inlineCodeIn(replyCode, light)
  await inlineCodeIn(bodyCode, light)
  await neighboursUnchanged(light)
  await inThemeColors(page, [[page.locator('body'), '--bg']])

  await themeButton.click()
  await expect(html).toHaveAttribute('data-theme', 'monokai')
  const back = await variables()
  await expect(replyCode.first()).toHaveCSS('color', back['--code-inline']!)

  await contentOf(page).getByTestId('request').getByRole('button', { name: 'Approve' }).click()
  await expect(contentOf(page).getByTestId('request')).toHaveCount(0)
})

/** Presses Tab until `stop` has the focus; then the focus must be seen on it. */
async function tabTo(page: Page, stop: Locator) {
  let reached = false
  for (let i = 0; i < 40 && !reached; i++) {
    await page.keyboard.press('Tab')
    reached = await stop.evaluate((el) => el === document.activeElement)
  }
  expect(reached, `Tab reaches ${stop}`).toBe(true)
  const shown = await stop.evaluate((el) => {
    const style = getComputedStyle(el)
    return style.outlineStyle !== 'none' || style.boxShadow !== 'none'
  })
  expect(shown, `focus shows on ${stop}`).toBe(true)
}

test('narrow, focus and reduced motion in the conversation', async ({ page }) => {
  writeScript({
    existing: [{ agentSessionId: S_LONG, title: 'Long talk', updatedAt: 1765000000 }],
    history: { [S_LONG]: longHistory(3) },
    live: { start: { ...models, delayMs: 1500 }, prompts: [longTurn] },
  })
  await signedInWithAgent(page)
  await addExisting(page, 'Long talk')
  const conversationUrl = page.url()

  // 9. A phone: nothing wider than the screen.
  await page.setViewportSize({ width: 375, height: 700 })
  await page.reload()
  const bar = page.getByTestId('narrow-bar')
  await expect(bar).toBeVisible()
  await expect(bar.getByTestId('narrow-title')).toHaveText('Long talk')
  await expect(bar.getByRole('img', { name: 'Ended' })).toBeVisible()
  const fits = () =>
    page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)
  expect(await fits()).toBe(true)
  await page.getByRole('button', { name: 'Resume conversation' }).click()
  await expect(page.getByTestId('chat-input')).toBeVisible()
  // A phone keeps the keyboard down: the field is not focused.
  await expect(page.getByTestId('chat-input')).not.toBeFocused()
  expect(await fits()).toBe(true)

  // 10. Focus shows on the composer's toolbar, the details menu and the dialogs' buttons.
  await page.setViewportSize({ width: 1280, height: 720 })
  await page.goto(conversationUrl)
  const input = page.getByTestId('chat-input')
  await input.click()
  await input.fill('x')
  const more = contentOf(page).getByRole('button', { name: 'Conversation details' })
  await tabTo(page, page.locator('[id$=session-model]'))
  await tabTo(page, page.locator('[id$=session-mode]'))
  await tabTo(page, more)
  await tabTo(page, page.getByTestId('send'))
  await more.focus()
  await page.keyboard.press('Enter')
  const details = page.getByTestId('more-menu')
  await expect(details).toBeVisible()
  await tabTo(page, details.getByTestId('copy-id'))
  await tabTo(page, details.getByTestId('end-session'))
  await page.keyboard.press('Escape')
  await openNewConversation(page)
  await tabTo(page, page.getByRole('dialog').getByRole('button', { name: 'Cancel' }))
  await page.keyboard.press('Escape')
  await openAgentSettings(page)
  await tabTo(page, page.getByRole('dialog').getByRole('button', { name: 'Done' }))
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)

  // Nothing moves when reduced motion is asked for: not while resuming, not while answering.
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await endShown(page)
  await page.getByRole('button', { name: 'Resume conversation' }).click()
  await expect(page.getByTestId('resuming')).toBeVisible()
  await page.waitForTimeout(300)
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0)
  await expect(page.getByTestId('chat-input')).toBeVisible()
  await say(page, 'go on')
  await expect(page.getByTestId('working')).toBeVisible()
  await expect(rowsOf(page).first()).toHaveAttribute('data-status', 'working')
  await page.waitForTimeout(300)
  expect(await page.evaluate(() => document.getAnimations().length)).toBe(0)
})
